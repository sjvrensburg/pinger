// phosphor_display.wgsl: one display frame of CRT phosphor persistence (P1-05).
//
// A literal port of `pinger_acoustics::phosphor::phosphor_cell` /
// `PhosphorGrid::update`. The CPU reference is canonical: read the
// `phosphor.rs` module docs before changing anything here, and keep the
// floating-point operation order exactly as written there. Decay factors are
// precomputed per palette slot on the CPU (`PhosphorParams::build`), so there is
// no `pow` here. `gpu_fdtd_matches_cpu` (P1-09) checks parity.
//
// Bindings, entry points and dispatch sizes: `assets/shaders/README.md`.
//
// Line map (CPU function -> WGSL function):
//
//   pinger_core::CellCoord::toroidal_index        -> toroidal_index
//   (i32)::rem_euclid(n)                           -> wrap_i
//   PhosphorGrid::update (xw, xe, ys, yn)          -> neighbour_indices
//   PhosphorGrid::update (wx, wy)                  -> world_of_storage
//   gpu::palette_slot                              -> palette_slot
//   u32::from(c.density) >= solid_density_min      -> is_solid
//   phosphor::edge_slot                            -> edge_slot
//   phosphor::echo_delay                           -> echo_delay
//   phosphor::phosphor_cell                        -> phosphor_cell
//   PhosphorGrid::update                           -> phosphor_update
//   PhosphorGrid::scroll_to / clear                -> clear_rect
//
// Differences from the CPU that are deliberate:
// * `phosphor_update` also writes the displayed value (green, amber) into the
//   `display` storage texture for the CRT composite. The `state` buffer
//   (4 x f32 per cell) is the canonical state; the texture is output only.
// * The state is updated in place: a cell reads only its own previous texel
//   (neighbours contribute material only), so no ping-pong is needed.
// * The ghost (amber) input is a buffer; the host binds zeros until P2-10.
// * WGSL may fuse `a * b + c` into an FMA, and `/` and `sqrt` need not be
//   correctly rounded; only `echo_delay` is affected, so with
//   `echo_delayed_reveal` off the update is exact for identical inputs.

// keep in sync with pinger_acoustics::phosphor::PhosphorSlot
struct PhosphorSlot {
    reflection: f32,    // offset  0
    edge_gain: f32,     // offset  4
    decay_green: f32,   // offset  8
    decay_amber: f32,   // offset 12
}                       // size 16 (uniform array stride 16)

// keep in sync with pinger_acoustics::phosphor::PhosphorParams
struct PhosphorParams {
    slots: array<PhosphorSlot, 8>,  // offset   0, stride 16
    listener_pos: vec2<f32>,        // offset 128, world metres
    window_origin: vec2<i32>,       // offset 136
    grid_size: u32,                 // offset 144
    solid_density_min: u32,         // offset 148
    water_gain: f32,                // offset 152
    amber_gain: f32,                // offset 156
    dt: f32,                        // offset 160
    sound_speed_mps: f32,           // offset 164
    echo_delayed_reveal: u32,       // offset 168
    _pad0: u32,                     // offset 172
}                                   // size 176

// keep in sync with pinger_acoustics::gpu::ClearRect
struct ClearRect {
    origin: vec2<i32>,  // offset  0, world cell of the rectangle's first corner
    size: vec2<u32>,    // offset  8, width and height in cells (each <= grid_size)
    grid_size: u32,     // offset 16
    _pad0: u32,         // offset 20
    _pad1: u32,         // offset 24
    _pad2: u32,         // offset 28
}                       // size 32

// keep in sync with pinger_core::units::CELL_SIZE_M
const CELL_SIZE_M: f32 = 1.0;
// `edge_slot` result for "no solid neighbour" (the CPU's `None`).
const NO_EDGE: u32 = 0xffffffffu;

@group(0) @binding(0) var<uniform> params: PhosphorParams;
// The frame's envelope (fdtd_wave_step.wgsl binding 5), toroidal storage order.
@group(0) @binding(1) var<storage, read> envelope: array<f32>;
// One cell per u32: `material | density << 8` (gpu::pack_cell).
@group(0) @binding(2) var<storage, read> material: array<u32>;
// Ghost-contour energy for the amber channel (P2-10); zeros until then.
@group(0) @binding(3) var<storage, read> ghost: array<f32>;
// Canonical state, PhosphorTexel (green, amber, pending, reveal_in) per cell.
@group(0) @binding(4) var<storage, read_write> state: array<vec4<f32>>;
// Display copy for the CRT composite, toroidally addressed like `state`:
// texel (x, y) is storage cell (x, y). r = green, g = amber, b = 0, a = 1.
@group(0) @binding(5) var display: texture_storage_2d<rgba16float, write>;

// Only `clear_rect` uses group 1.
@group(1) @binding(0) var<uniform> clear: ClearRect;

// ---- BEGIN SHARED toroidal (verbatim in fdtd_wave_step.wgsl and phosphor_display.wgsl)
// keep in sync with pinger_core::CellCoord::toroidal_index and pinger_acoustics::fdtd::WaveGrid (neighbours, world_of)

// `a.rem_euclid(n)` for n > 0 (WGSL `%` truncates like Rust's).
fn wrap_i(a: i32, n: i32) -> i32 {
    let r = a % n;
    return select(r, r + n, r < 0);
}

// Storage index of a world cell: `CellCoord::toroidal_index(n)`.
fn toroidal_index(world: vec2<i32>, n: u32) -> u32 {
    let ni = i32(n);
    return u32(wrap_i(world.y, ni)) * n + u32(wrap_i(world.x, ni));
}

// Storage indices of the W, E, S, N neighbours of storage cell `s`, wrapped mod n.
fn neighbour_indices(s: vec2<u32>, n: u32) -> vec4<u32> {
    let xw = select(s.x - 1u, n - 1u, s.x == 0u);
    let xe = select(s.x + 1u, 0u, s.x + 1u == n);
    let ys = select(s.y - 1u, n - 1u, s.y == 0u);
    let yn = select(s.y + 1u, 0u, s.y + 1u == n);
    return vec4<u32>(s.y * n + xw, s.y * n + xe, ys * n + s.x, yn * n + s.x);
}

// Logical window position (0..n) of storage cell `s`: `(s - origin).rem_euclid(n)`.
fn logical_of_storage(s: vec2<u32>, origin: vec2<i32>, n: u32) -> vec2<i32> {
    let ni = i32(n);
    return vec2<i32>(wrap_i(i32(s.x) - origin.x, ni), wrap_i(i32(s.y) - origin.y, ni));
}

// World cell stored at storage cell `s`: `WaveGrid::world_of`.
fn world_of_storage(s: vec2<u32>, origin: vec2<i32>, n: u32) -> vec2<i32> {
    return origin + logical_of_storage(s, origin, n);
}
// ---- END SHARED toroidal

// keep in sync with pinger_acoustics::gpu::palette_slot
fn palette_slot(cell: u32) -> u32 {
    return cell & 7u;
}

// keep in sync with pinger_acoustics::phosphor (`u32::from(c.density) >= solid_density_min`)
fn is_solid(cell: u32) -> bool {
    return ((cell >> 8u) & 0xffu) >= params.solid_density_min;
}

// keep in sync with pinger_acoustics::phosphor::edge_slot
// Strongest solid reflector among [W, E, S, N]; ties go to the first. NO_EDGE if none.
fn edge_slot(nb: vec4<u32>) -> u32 {
    var faces = array<u32, 4>(material[nb.x], material[nb.y], material[nb.z], material[nb.w]);
    var edge = NO_EDGE;
    var best_r = -1.0;
    for (var j = 0u; j < 4u; j = j + 1u) {
        let c = faces[j];
        if is_solid(c) {
            let s = palette_slot(c);
            let r = params.slots[s].reflection;
            if r > best_r {
                edge = s;
                best_r = r;
            }
        }
    }
    return edge;
}

// keep in sync with pinger_acoustics::phosphor::echo_delay
fn echo_delay(world: vec2<i32>) -> f32 {
    let cx = (f32(world.x) + 0.5) * CELL_SIZE_M;
    let cy = (f32(world.y) + 0.5) * CELL_SIZE_M;
    let dx = cx - params.listener_pos.x;
    let dy = cy - params.listener_pos.y;
    return sqrt(dx * dx + dy * dy) / params.sound_speed_mps;
}

// keep in sync with pinger_acoustics::phosphor::phosphor_cell
// `prev` and the result are (green, amber, pending, reveal_in).
fn phosphor_cell(cell: u32, nb: vec4<u32>, world: vec2<i32>, env: f32, ghost_in: f32, prev: vec4<f32>) -> vec4<f32> {
    if is_solid(cell) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let edge = edge_slot(nb);
    var gain: f32;
    var d: u32;
    if edge != NO_EDGE {
        gain = params.slots[edge].edge_gain;
        d = edge;
    } else {
        gain = params.water_gain;
        d = palette_slot(cell);
    }
    let ret = env * gain;
    let ghost_v = ghost_in * params.amber_gain;
    var green = prev.x * params.slots[d].decay_green;
    let amber = max(prev.y * params.slots[d].decay_amber, ghost_v);
    var pending = prev.z;
    var reveal_in = prev.w;
    if params.echo_delayed_reveal != 0u && edge != NO_EDGE {
        if pending > 0.0 {
            reveal_in = reveal_in - params.dt;
        }
        if ret > pending {
            pending = ret;
            reveal_in = echo_delay(world);
        }
        if pending > 0.0 && reveal_in <= 0.0 {
            green = max(green, pending);
            pending = 0.0;
            reveal_in = 0.0;
        }
    } else {
        green = max(green, max(pending, ret));
        pending = 0.0;
        reveal_in = 0.0;
    }
    return vec4<f32>(green, amber, pending, reveal_in);
}

// One display frame, after the frame's FDTD substeps.
// Dispatch ceil(n / 16) x ceil(n / 16) x 1 workgroups.
@compute @workgroup_size(16, 16, 1)
fn phosphor_update(@builtin(global_invocation_id) gid: vec3<u32>) {
    let n = params.grid_size;
    if gid.x >= n || gid.y >= n {
        return;
    }
    let s = gid.xy;
    let i = s.y * n + s.x;
    let out = phosphor_cell(
        material[i],
        neighbour_indices(s, n),
        world_of_storage(s, params.window_origin, n),
        envelope[i],
        ghost[i],
        state[i],
    );
    state[i] = out;
    textureStore(display, vec2<i32>(s), vec4<f32>(out.x, out.y, 0.0, 1.0));
}

// Darken a rectangle of world cells (strips that scrolled into the window,
// `PhosphorGrid::scroll_to`): state and display texel go to zero.
// Dispatch ceil(size.x / 16) x ceil(size.y / 16) x 1.
@compute @workgroup_size(16, 16, 1)
fn clear_rect(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= clear.size.x || gid.y >= clear.size.y {
        return;
    }
    let n = clear.grid_size;
    let i = toroidal_index(clear.origin + vec2<i32>(gid.xy), n);
    state[i] = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    textureStore(display, vec2<i32>(i32(i % n), i32(i / n)), vec4<f32>(0.0, 0.0, 0.0, 1.0));
}

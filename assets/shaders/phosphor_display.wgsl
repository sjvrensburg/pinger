// phosphor_display.wgsl: one display frame of CRT phosphor persistence (P1-05,
// fixed lifetime and first arrival per ping since P1-16, ghost contours in
// amber since P2-10).
//
// A literal port of `pinger_acoustics::phosphor::phosphor_cell` /
// `PhosphorGrid::update`. The CPU reference is canonical: read the
// `phosphor.rs` module docs before changing anything here, and keep the
// floating-point operation order exactly as written there. Lifetimes, their
// inverses, the amber fade step and the ping arming radii are precomputed on
// the CPU (`PhosphorParams::build`), so there is no `pow` and no division
// here. The ghost contour test is a port of `pinger_acoustics::ghost`. `gpu_phosphor_matches_cpu` (P1-09) checks parity.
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
//   phosphor::arming_ping                          -> arming_ping
//   phosphor::glow                                 -> glow
//   ghost::dash_lit                                -> dash_lit
//   ghost::ghost_contour (solid / water closures)  -> ghost_contour (ghost_solid, ghost_water)
//   phosphor::phosphor_cell                        -> phosphor_cell
//   PhosphorGrid::update                           -> phosphor_update
//   PhosphorGrid::scroll_to / clear                -> clear_rect
//
// Differences from the CPU that are deliberate:
// * `phosphor_update` also writes the displayed value (green, amber, and the
//   green of a creature's outline apart, PhosphorTexel::display) into the
//   `display` storage texture for the CRT composite. The `state` buffer
//   (one PhosphorTexel per cell) is the canonical state; the texture is
//   output only.
// * The state is updated in place: a cell reads only its own previous texel
//   (neighbours contribute material only), so no ping-pong is needed.
// * The ghost slices are one buffer of packed ghost cells
//   (`ghost::pack_ghost`: above in the low 16 bits, below in the high 16),
//   `ghost_size²` of them in toroidal order on ghost coordinates; the CPU
//   reads two `Cell` slices. `ghost_contour` is only evaluated when its
//   result can matter (armed, unlocked, envelope at the threshold), which
//   changes nothing: it is a pure function of the inputs.
// * The arming and ghost contour tests are integer arithmetic and no float
//   expression has the `a * b + c` shape a GPU may fuse into an FMA, so with
//   `echo_delayed_reveal` off the update is exact for identical inputs. Only
//   `echo_delay` uses `sqrt` and `/`, which need not be correctly rounded.

// keep in sync with pinger_acoustics::phosphor::PhosphorSlot
struct PhosphorSlot {
    reflection: f32,    // offset  0
    lifetime: f32,      // offset  4
    inv_lifetime: f32,  // offset  8
    body: u32,          // offset 12, 1: a creature's body, opaque to the scope
}                       // size 16 (uniform array stride 16)

// keep in sync with pinger_acoustics::phosphor::PhosphorPing
struct PhosphorPing {
    cell: vec2<i32>,  // offset  0, the ping's origin cell
    reach_sq: i32,    // offset  8, cells within sqrt(reach_sq) are armed (-1: none)
    id: u32,          // offset 12, never 0
}                     // size 16

// keep in sync with pinger_acoustics::phosphor::PhosphorParams
struct PhosphorParams {
    slots: array<PhosphorSlot, 8>,  // offset   0, stride 16
    pings: array<PhosphorPing, 8>,  // offset 128, stride 16, newest first
    listener_pos: vec2<f32>,        // offset 256, world metres
    window_origin: vec2<i32>,       // offset 264
    grid_size: u32,                 // offset 272
    solid_density_min: u32,         // offset 276
    water_gain: f32,                // offset 280
    edge_gain: f32,                 // offset 284
    amber_intensity: f32,           // offset 288
    dt: f32,                        // offset 292
    sound_speed_mps: f32,           // offset 296
    echo_delayed_reveal: u32,       // offset 300
    ping_count: u32,                // offset 304
    lock_fraction: f32,             // offset 308
    lock_after_m: f32,              // offset 312
    lock_min_peak: f32,             // offset 316
    frame_travel_m: f32,            // offset 320
    ghost_size: u32,                // offset 324, 0: no ghost slices
    ghost_origin: vec2<i32>,        // offset 328, lowest ghost cell
    ghost_threshold: f32,           // offset 336
    amber_step: f32,                // offset 340
    dash_above: vec2<u32>,          // offset 344, (on, period) world cells
    dash_below: vec2<u32>,          // offset 352
    body_echo: f32,                 // offset 360, shown per step of a live body cell (Q334)
    body_trail: f32,                // offset 364
}                                   // size 368

// keep in sync with pinger_acoustics::phosphor::PhosphorTexel
struct PhosphorTexel {
    green: f32,     // offset  0, displayed
    amber: f32,     // offset  4, displayed
    peak: f32,      // offset  8, strike brightness the green fades from
    age: f32,       // offset 12, seconds since that strike (< 0: waiting)
    arm_peak: f32,  // offset 16, highest return since armed
    ping: u32,      // offset 20, id of the arming ping (0: none)
    quiet_m: f32,   // offset 24, metres below the lock threshold
    locked: u32,    // offset 28
    body: u32,      // offset 32, 1: the glow is a creature's outline (Q303)
}                   // size 36 (storage array stride 36)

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
// keep in sync with pinger_acoustics::phosphor::PHOSPHOR_PINGS
const PHOSPHOR_PINGS: u32 = 8u;
// keep in sync with pinger_acoustics::phosphor::MIN_RETURN
const MIN_RETURN: f32 = 1e-20;
// `edge_slot` result for "no solid neighbour" (the CPU's `None`).
const NO_EDGE: u32 = 0xffffffffu;
// keep in sync with pinger_acoustics::ghost::GHOST_ABOVE / GHOST_BELOW
const GHOST_ABOVE: u32 = 0u;
const GHOST_BELOW: u32 = 1u;

@group(0) @binding(0) var<uniform> params: PhosphorParams;
// The frame's envelope (fdtd_wave_step.wgsl binding 5), toroidal storage order.
@group(0) @binding(1) var<storage, read> envelope: array<f32>;
// One cell per u32: `material | density << 8` (gpu::pack_cell).
@group(0) @binding(2) var<storage, read> material: array<u32>;
// The ghost slices (P2-10): one packed ghost cell per u32
// (`ghost::pack_ghost`), `ghost_size²`, toroidal order on ghost coordinates.
@group(0) @binding(3) var<storage, read> ghost: array<u32>;
// Canonical state, one PhosphorTexel per cell.
@group(0) @binding(4) var<storage, read_write> state: array<PhosphorTexel>;
// Display copy for the CRT composite, toroidally addressed like `state`:
// texel (x, y) is storage cell (x, y). r = green of walls and water, g = amber,
// b = green of a creature's outline (Q303), a = 1.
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

// A creature's body cell that draws itself (Q334): density byte 1 + echo.
fn is_live_body(cell: u32) -> bool {
    return ((cell >> 8u) & 0xffu) != 0u;
}

// keep in sync with pinger_acoustics::phosphor::edge_slot
// Strongest opaque (solid or still body) reflector among [W, E, S, N]; ties go to the first. NO_EDGE if none.
fn edge_slot(nb: vec4<u32>) -> u32 {
    var faces = array<u32, 4>(material[nb.x], material[nb.y], material[nb.z], material[nb.w]);
    var edge = NO_EDGE;
    var best_r = -1.0;
    for (var j = 0u; j < 4u; j = j + 1u) {
        let c = faces[j];
        let s = palette_slot(c);
        if is_solid(c) || (params.slots[s].body != 0u && !is_live_body(c)) {
            let r = params.slots[s].reflection;
            if r > best_r {
                edge = s;
                best_r = r;
            }
        }
    }
    return edge;
}

// keep in sync with pinger_acoustics::phosphor::beside_body
// 1 if one of [W, E, S, N] is a creature's body cell (Q303), else 0.
fn beside_body(nb: vec4<u32>) -> u32 {
    var faces = array<u32, 4>(material[nb.x], material[nb.y], material[nb.z], material[nb.w]);
    for (var j = 0u; j < 4u; j = j + 1u) {
        if params.slots[palette_slot(faces[j])].body != 0u && !is_live_body(faces[j]) {
            return 1u;
        }
    }
    return 0u;
}

// keep in sync with pinger_acoustics::phosphor::echo_delay
fn echo_delay(world: vec2<i32>) -> f32 {
    let cx = (f32(world.x) + 0.5) * CELL_SIZE_M;
    let cy = (f32(world.y) + 0.5) * CELL_SIZE_M;
    let dx = cx - params.listener_pos.x;
    let dy = cy - params.listener_pos.y;
    return sqrt(dx * dx + dy * dy) / params.sound_speed_mps;
}

// keep in sync with pinger_acoustics::phosphor::arming_ping
// Id of the newest ping whose front has reached `world`; 0 if none.
fn arming_ping(world: vec2<i32>) -> u32 {
    let count = min(params.ping_count, PHOSPHOR_PINGS);
    for (var k = 0u; k < count; k = k + 1u) {
        let p = params.pings[k];
        let dx = clamp(world.x - p.cell.x, -32767, 32767);
        let dy = clamp(world.y - p.cell.y, -32767, 32767);
        if dx * dx + dy * dy <= p.reach_sq {
            return p.id;
        }
    }
    return 0u;
}

// keep in sync with pinger_acoustics::phosphor::glow
fn glow(peak: f32, age: f32, d: u32) -> f32 {
    return peak * ((params.slots[d].lifetime - age) * params.slots[d].inv_lifetime);
}

// keep in sync with pinger_acoustics::ghost::dash_lit
// Whether position `t` along an edge is inside a dash of (on, period) `dash`.
fn dash_lit(t: i32, dash: vec2<u32>) -> bool {
    return u32(wrap_i(t, i32(dash.y))) < dash.x;
}

// Layer `layer` of packed ghost cell `packed`, in `pack_cell` form.
fn ghost_layer(packed: u32, layer: u32) -> u32 {
    return (packed >> (16u * layer)) & 0xffffu;
}

// keep in sync with pinger_acoustics::ghost::ghost_contour (`solid`)
// Ghost cell at window position `l` (inside the window) of `layer` is solid.
fn ghost_solid(l: vec2<i32>, layer: u32) -> bool {
    let g = params.ghost_origin + l;
    return is_solid(ghost_layer(ghost[toroidal_index(g, params.ghost_size)], layer));
}

// keep in sync with pinger_acoustics::ghost::ghost_contour (`water`)
// Inside the ghost window and not solid (outside: unknown, not water).
fn ghost_water(l: vec2<i32>, layer: u32) -> bool {
    let m = i32(params.ghost_size);
    if l.x < 0 || l.y < 0 || l.x >= m || l.y >= m {
        return false;
    }
    return !ghost_solid(l, layer);
}

// keep in sync with pinger_acoustics::ghost::ghost_contour
// Bit GHOST_ABOVE / GHOST_BELOW: that layer's dashed contour covers `world`.
fn ghost_contour(world: vec2<i32>) -> u32 {
    let m = i32(params.ghost_size);
    if m == 0 {
        return 0u;
    }
    // Arithmetic shift: `div_euclid(2)`.
    let l = (world >> vec2<u32>(1u)) - params.ghost_origin;
    if l.x < 0 || l.y < 0 || l.x >= m || l.y >= m {
        return 0u;
    }
    var mask = 0u;
    for (var layer = GHOST_ABOVE; layer <= GHOST_BELOW; layer = layer + 1u) {
        if !ghost_solid(l, layer) {
            continue;
        }
        let along_x = ghost_water(l + vec2<i32>(0, -1), layer) || ghost_water(l + vec2<i32>(0, 1), layer);
        let along_y = ghost_water(l + vec2<i32>(-1, 0), layer) || ghost_water(l + vec2<i32>(1, 0), layer);
        if !(along_x || along_y) {
            continue;
        }
        let t = select(world.y, world.x, along_x);
        let dash = select(params.dash_below, params.dash_above, layer == GHOST_ABOVE);
        if dash_lit(t, dash) {
            mask = mask | (1u << layer);
        }
    }
    return mask;
}

// keep in sync with pinger_acoustics::phosphor::phosphor_cell
fn phosphor_cell(cell: u32, nb: vec4<u32>, world: vec2<i32>, env: f32, prev: PhosphorTexel) -> PhosphorTexel {
    var out = PhosphorTexel(0.0, 0.0, 0.0, 0.0, 0.0, 0u, 0.0, 0u, 0u);
    if is_solid(cell) {
        return out;
    }
    if params.slots[palette_slot(cell)].body != 0u {
        // A creature's body: dark, and locked for the newest ping that reached it.
        var body_ping = prev.ping;
        let body_id = arming_ping(world);
        if body_id != 0u {
            body_ping = body_id;
        }
        if is_live_body(cell) {
            // A swimming body: its echo of the moment over its afterglow.
            var trail_peak = prev.peak;
            var trail_age = max(prev.age + params.dt, 0.0);
            if prev.body == 0u || !(trail_peak > 0.0) || trail_age >= params.slots[0].lifetime {
                trail_peak = 0.0;
                trail_age = 0.0;
            }
            let lit = f32(((cell >> 8u) & 0xffu) - 1u) * params.body_echo;
            var shown = glow(trail_peak, trail_age, 0u);
            let trail = lit * params.body_trail;
            if trail > shown {
                trail_peak = trail;
                trail_age = 0.0;
                shown = trail;
            }
            let green = max(lit, shown);
            return PhosphorTexel(green, 0.0, trail_peak, trail_age, 0.0, body_ping, 0.0, 1u, select(0u, 1u, green > 0.0));
        }
        return PhosphorTexel(0.0, 0.0, 0.0, 0.0, 0.0, body_ping, 0.0, 1u, 0u);
    }
    let edge = edge_slot(nb);
    var gain: f32;
    var d: u32;
    if edge != NO_EDGE {
        gain = params.edge_gain * params.slots[edge].reflection;
        d = edge;
    } else {
        gain = params.water_gain;
        d = palette_slot(cell);
    }
    var ret = env * gain;
    if !(ret >= MIN_RETURN) {
        ret = 0.0;
    }
    var amber = max(prev.amber - params.amber_step, 0.0);
    let delayed = params.echo_delayed_reveal != 0u && edge != NO_EDGE;
    let life = params.slots[d].lifetime;

    // 1. Age the glow.
    var peak = prev.peak;
    var age = prev.age + params.dt;
    var body = prev.body;
    if !delayed {
        age = max(age, 0.0);
    }
    if !(peak > 0.0) || age >= life {
        peak = 0.0;
        age = 0.0;
        body = 0u;
    }

    // 2. Arm.
    var ping = prev.ping;
    var arm_peak = prev.arm_peak;
    var quiet_m = prev.quiet_m;
    var locked = prev.locked;
    let id = arming_ping(world);
    if id != 0u && id != ping {
        ping = id;
        arm_peak = 0.0;
        quiet_m = 0.0;
        locked = 0u;
    }

    // 2b. Ghost contours: lit by a rising first arrival of a ping.
    if ping != 0u && locked == 0u && ret > arm_peak && env >= params.ghost_threshold && params.ghost_size > 0u {
        if ghost_contour(world) != 0u {
            amber = params.amber_intensity;
        }
    }

    // 3. Follow the first arrival.
    if ping != 0u && locked == 0u {
        if ret > arm_peak {
            arm_peak = ret;
            quiet_m = 0.0;
            var shown = peak;
            if !(age < 0.0) {
                shown = glow(peak, age, d);
            }
            if ret > shown {
                peak = ret;
                if delayed {
                    age = -echo_delay(world);
                } else {
                    age = 0.0;
                }
                body = beside_body(nb);
            }
        } else if ret >= params.lock_fraction * arm_peak {
            quiet_m = 0.0;
        } else {
            quiet_m = quiet_m + params.frame_travel_m;
            if arm_peak > params.lock_min_peak && quiet_m >= params.lock_after_m {
                locked = 1u;
            }
        }
    }

    // 4. Display.
    var green = 0.0;
    if !(age < 0.0) {
        green = glow(peak, age, d);
    }
    out = PhosphorTexel(green, amber, peak, age, arm_peak, ping, quiet_m, locked, body);
    return out;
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
        state[i],
    );
    state[i] = out;
    // A creature's outline goes to `b`, every other green glow to `r`
    // (PhosphorTexel::display).
    var wall = out.green;
    var contact = 0.0;
    if out.body != 0u {
        wall = 0.0;
        contact = out.green;
    }
    textureStore(display, vec2<i32>(s), vec4<f32>(wall, out.amber, contact, 1.0));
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
    state[i] = PhosphorTexel(0.0, 0.0, 0.0, 0.0, 0.0, 0u, 0.0, 0u, 0u);
    textureStore(display, vec2<i32>(i32(i % n), i32(i / n)), vec4<f32>(0.0, 0.0, 0.0, 1.0));
}

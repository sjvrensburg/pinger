// fdtd_wave_step.wgsl: one FDTD substep of the wave window (P1-05).
//
// A literal port of `pinger_acoustics::fdtd::WaveGrid::step`. The CPU reference
// is canonical: read the `fdtd.rs` module docs before changing anything here,
// and keep the floating-point operation order of every expression below exactly
// as written there. `gpu_fdtd_matches_cpu` (P1-09) checks parity.
//
// Bindings, entry points and dispatch sizes: `assets/shaders/README.md`.
//
// Line map (CPU function -> WGSL function):
//
//   pinger_core::CellCoord::toroidal_index        -> toroidal_index
//   (i32)::rem_euclid(n)                           -> wrap_i
//   WaveGrid::neighbours, Kernel::row (ys, yn,
//     the two toroidal edge columns)               -> neighbour_indices
//   WaveGrid::rebuild_coefficient (neighbour loop) -> stencil_walls   [STENCIL block]
//   fdtd::update (lap), Kernel::row (W/E/S/N)      -> laplacian       [STENCIL block]
//   WaveGrid::world_of, Kernel::apply_sources (wy) -> world_of_storage
//   WaveGrid::sponge (logical position)            -> logical_of_storage
//   WaveGrid::sponge (depth closure)               -> sponge_depth
//   WaveGrid::sponge                               -> sponge
//   gpu::palette_slot                              -> palette_slot
//   gpu::is_solid                                  -> is_solid
//   WaveGrid::rebuild_coefficient (sigma, damp, inv) -> coefficients
//   fdtd::update (p_next)                          -> pressure_update
//   Kernel::apply_sources                          -> apply_sources
//   Kernel::row (envelope loop), finish_step swap  -> wave_step (tail)
//   WaveGrid::step                                 -> wave_step
//   WaveGrid::scroll_to / refill_logical (field)   -> clear_rect
//
// The stencil (neighbour set, wall count, Laplacian) lives only in the block
// between `BEGIN STENCIL` and `END STENCIL`, so it can be swapped (P1-15:
// isotropic 9-point) without touching the rest of the kernel.
//
// Differences from the CPU that are deliberate:
// * The CPU caches the coefficients (k, damp, inv) per cell and rebuilds them
//   only when something changes; the GPU recomputes them every substep from
//   `material`, `palette` and the sponge, in the same operation order.
// * The GPU never skips a substep (no quiescence test) and does not compute the
//   CPU's max |p| / max |p_next - p| statistics.
// * Solid cells write `p_next = 0.0` through an early return; the CPU's zero
//   coefficients give +-0.0.
// * The CPU only visits world columns near an emitter; the GPU tests every
//   cell. Cells the CPU skips have `wgt <= 0` anyway.
// * WGSL may fuse `a * b + c` into an FMA, and `/` and `sqrt` need not be
//   correctly rounded, so parity holds to a tolerance, not bit for bit.

// keep in sync with pinger_acoustics::gpu::SimParams
struct SimParams {
    window_origin: vec2<i32>,   // offset  0
    grid_size: u32,             // offset  8
    courant_sq: f32,            // offset 12
    sponge_width: u32,          // offset 16
    sponge_max: f32,            // offset 20
    solid_density_min: u32,     // offset 24
    emitter_count: u32,         // offset 28
    frame: u32,                 // offset 32
    substep: u32,               // offset 36
    _pad0: u32,                 // offset 40
    _pad1: u32,                 // offset 44
}                               // size 48

// keep in sync with pinger_acoustics::gpu::GpuMaterial
struct GpuMaterial {
    absorption: f32,     // offset  0
    wall_loss: f32,      // offset  4
    reflection: f32,     // offset  8
    ambient_noise: f32,  // offset 12
    phosphor_hold: f32,  // offset 16
    _pad0: f32,          // offset 20
    _pad1: f32,          // offset 24
    _pad2: f32,          // offset 28
}                        // size 32 (array stride 32)

// keep in sync with pinger_acoustics::gpu::GpuPalette (PALETTE_SLOTS = 8)
struct GpuPalette {
    materials: array<GpuMaterial, 8>,  // offset 0, stride 32
}                                      // size 256

// keep in sync with pinger_acoustics::gpu::GpuEmitter
struct GpuEmitter {
    pos: vec2<f32>,    // offset 0, world metres
    amplitude: f32,    // offset 8, this substep's sample
    radius: f32,       // offset 12, metres
}                      // size 16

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

@group(0) @binding(0) var<uniform> params: SimParams;
@group(0) @binding(1) var<uniform> palette: GpuPalette;
// (p, p_prev) per cell, toroidal storage order. Ping-pong: the next substep
// binds `state_out` as its `state_in`.
@group(0) @binding(2) var<storage, read> state_in: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read_write> state_out: array<vec2<f32>>;
// One cell per u32: `material | density << 8` (gpu::pack_cell).
@group(0) @binding(4) var<storage, read> material: array<u32>;
// Max |p| over the frame's substeps; cleared by the host at frame start.
@group(0) @binding(5) var<storage, read_write> envelope: array<f32>;
// Emitter samples laid out [substep][emitter]; this substep reads row
// `params.substep`, `params.emitter_count` entries wide.
@group(0) @binding(6) var<storage, read> emitters: array<GpuEmitter>;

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

// keep in sync with pinger_acoustics::fdtd::WaveGrid::sponge
// `w.saturating_sub(min(l, n - 1 - l))` for a logical coordinate `l` in 0..n.
fn sponge_depth(l: i32, n: u32, w: u32) -> u32 {
    let e = u32(min(l, i32(n) - 1 - l));
    return select(0u, w - e, w > e);
}

// keep in sync with pinger_acoustics::fdtd::WaveGrid::sponge
fn sponge(logical: vec2<i32>, n: u32, w: u32, sponge_max: f32) -> f32 {
    let d = max(sponge_depth(logical.x, n, w), sponge_depth(logical.y, n, w));
    if d == 0u {
        return 0.0;
    }
    let t = f32(d) / f32(w);
    return sponge_max * (t * t);
}

// keep in sync with pinger_acoustics::gpu::palette_slot
fn palette_slot(cell: u32) -> u32 {
    return cell & 7u;
}

// keep in sync with pinger_acoustics::gpu::is_solid
fn is_solid(cell: u32) -> bool {
    return ((cell >> 8u) & 0xffu) >= params.solid_density_min;
}

// ---- BEGIN STENCIL (5-point; the only code that knows the neighbour set)
// Swapping the Laplacian (e.g. for a 9-point stencil) means editing this block
// only: `stencil_walls` (which neighbours count as walls, and their weights in
// `k`) and `laplacian` (the neighbour gather and the sum). The rest of the
// kernel sees just `(k, wall)` and `lap`.

// keep in sync with pinger_acoustics::fdtd::WaveGrid::rebuild_coefficient
// (the neighbour loop). Rigid-mirror walls: a solid neighbour holds p = 0 and
// contributes p_i through `k`. Returns (k, wall) for a water cell at storage `s`.
fn stencil_walls(s: vec2<u32>, n: u32) -> vec2<f32> {
    let nb = neighbour_indices(s, n);
    var faces = array<u32, 4>(material[nb.x], material[nb.y], material[nb.z], material[nb.w]);
    var nsolid = 0u;
    var wall = 0.0;
    for (var j = 0u; j < 4u; j = j + 1u) {
        let c = faces[j];
        if is_solid(c) {
            nsolid = nsolid + 1u;
            wall = wall + palette.materials[palette_slot(c)].wall_loss;
        }
    }
    let k = f32(nsolid) - 4.0;
    return vec2<f32>(k, wall);
}

// keep in sync with pinger_acoustics::fdtd::update (the `lap` line) and
// Kernel::row (the W, E, S, N gather). `k` comes from `stencil_walls`.
fn laplacian(s: vec2<u32>, n: u32, p: f32, k: f32) -> f32 {
    let nb = neighbour_indices(s, n);
    let w = state_in[nb.x].x;
    let e = state_in[nb.y].x;
    let so = state_in[nb.z].x;
    let nn = state_in[nb.w].x;
    return ((w + e) + (so + nn)) + k * p;
}
// ---- END STENCIL

// keep in sync with pinger_acoustics::fdtd::WaveGrid::rebuild_coefficient
// (water cells only; solid cells return early in `wave_step`).
// Returns (k, damp, inv).
fn coefficients(cell: u32, s: vec2<u32>, logical: vec2<i32>) -> vec3<f32> {
    let kw = stencil_walls(s, params.grid_size);
    let sponge_i = sponge(logical, params.grid_size, params.sponge_width, params.sponge_max);
    let sigma = (palette.materials[palette_slot(cell)].absorption + sponge_i) + kw.y;
    let damp = 1.0 - sigma;
    let inv = 1.0 / (1.0 + sigma);
    return vec3<f32>(kw.x, damp, inv);
}

// keep in sync with pinger_acoustics::fdtd::update (after `lap`)
fn pressure_update(lap: f32, p: f32, prev: f32, damp: f32, inv: f32, c2: f32) -> f32 {
    return ((2.0 * p - damp * prev) + c2 * lap) * inv;
}

// keep in sync with pinger_acoustics::fdtd::Kernel::apply_sources
// Adds every active emitter of this substep to `p_next` of world cell `world`
// (a water cell), in array order.
fn apply_sources(p_next_in: f32, world: vec2<i32>) -> f32 {
    var p_next = p_next_in;
    let cy = (f32(world.y) + 0.5) * CELL_SIZE_M;
    let cx = (f32(world.x) + 0.5) * CELL_SIZE_M;
    let base = params.substep * params.emitter_count;
    let len = arrayLength(&emitters);
    for (var e = 0u; e < params.emitter_count; e = e + 1u) {
        if base + e >= len {
            break;
        }
        let em = emitters[base + e];
        // GpuEmitter::is_active
        if !(em.amplitude != 0.0 && em.radius > 0.0) {
            continue;
        }
        let dy = cy - em.pos.y;
        if abs(dy) >= em.radius {
            continue;
        }
        let dx = cx - em.pos.x;
        let dist = sqrt(dx * dx + dy * dy);
        let wgt = 1.0 - dist / em.radius;
        if wgt > 0.0 {
            p_next = p_next + em.amplitude * wgt;
        }
    }
    return p_next;
}

// One substep. Dispatch ceil(n / 16) x ceil(n / 16) x 1 workgroups.
@compute @workgroup_size(16, 16, 1)
fn wave_step(@builtin(global_invocation_id) gid: vec3<u32>) {
    let n = params.grid_size;
    if gid.x >= n || gid.y >= n {
        return;
    }
    let s = gid.xy;
    let i = s.y * n + s.x;
    let here = state_in[i];
    let p = here.x;
    let prev = here.y;
    let cell = material[i];
    if is_solid(cell) {
        // Solid cells hold p = 0; their envelope is max(env, 0) = env.
        state_out[i] = vec2<f32>(0.0, p);
        return;
    }
    let logical = logical_of_storage(s, params.window_origin, n);
    let coef = coefficients(cell, s, logical);
    let lap = laplacian(s, n, p, coef.x);
    var p_next = pressure_update(lap, p, prev, coef.y, coef.z, params.courant_sq);
    if params.emitter_count > 0u {
        // world_of_storage(s, ...), reusing `logical`.
        p_next = apply_sources(p_next, params.window_origin + logical);
    }
    envelope[i] = max(envelope[i], abs(p_next));
    // After the swap, p_prev holds the old p.
    state_out[i] = vec2<f32>(p_next, p);
}

// Zero the field of a rectangle of world cells (strips that scrolled into the
// window, see README). Bind the group-0 bind group whose `state_out` is the
// *current* state buffer (the one the next `wave_step` reads as `state_in`),
// and the rectangle in group 1. Dispatch ceil(size.x / 16) x ceil(size.y / 16) x 1.
@compute @workgroup_size(16, 16, 1)
fn clear_rect(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= clear.size.x || gid.y >= clear.size.y {
        return;
    }
    let i = toroidal_index(clear.origin + vec2<i32>(gid.xy), clear.grid_size);
    state_out[i] = vec2<f32>(0.0, 0.0);
    envelope[i] = 0.0;
}

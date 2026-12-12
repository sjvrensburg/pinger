// sample_listeners.wgsl: wave-field listener sampling (P3-02).
//
// A literal port of `pinger_acoustics::listener::ListenerBank::record`. The
// CPU reference is canonical: read the `listener.rs` module docs before
// changing anything here, and keep the operation order. Diagnostic only
// (open question Q30): gameplay never reads what this produces.
//
// Run once after every FDTD substep, with `field` bound to the state buffer
// that substep wrote (its `state_out`). One workgroup of 64 threads; thread i
// updates listener slot i, thread 0 also the bank header. The host zeroes the
// bank (`clear_buffer`) before the first substep of each rendered frame, so the
// bank holds the peak since the frame started; it is read back with Bevy's
// `Readback` (ADR 0002).
//
// Listener sites (four storage indices and the bilinear weights) are resolved
// on the CPU with `CellCoord::toroidal_index` (ADR 0003), so this kernel only
// gathers: it needs neither the window origin nor the toroidal helpers.
//
// Line map (CPU function -> WGSL function):
//
//   GpuListener::sample             -> bilinear
//   record_slot (listener.rs)       -> sample_listeners (per thread)
//   ListenerBank::record (header)   -> sample_listeners (thread 0)
//
// Differences from the CPU that are deliberate: WGSL may fuse `a + b * c` into
// an FMA, so parity holds to a tolerance, not bit for bit.

// keep in sync with pinger_acoustics::listener::GpuListener
struct GpuListener {
    cells: vec4<u32>,   // offset  0, storage indices of (x0,y0), (x1,y0), (x0,y1), (x1,y1)
    frac: vec2<f32>,    // offset 16, bilinear weights (fx, fy)
    id: u32,            // offset 24
    enabled: u32,       // offset 28, 0 = not sampled this tick
}                       // size 32

// keep in sync with pinger_acoustics::listener::ListenerStep
struct ListenerStep {
    first: u32,         // offset  0, first GpuListener of this tick
    count: u32,         // offset  4, listeners this tick (<= 64)
    substep_lo: u32,    // offset  8, absolute substep index (low, high word)
    substep_hi: u32,    // offset 12
    tick_lo: u32,       // offset 16, fixed tick (low, high word)
    tick_hi: u32,       // offset 20
    _pad0: u32,         // offset 24
    _pad1: u32,         // offset 28
}                       // size 32

// keep in sync with pinger_acoustics::listener::ListenerSlot
struct ListenerSlot {
    max_env: f32,             // offset  0, peak |p| (bilinear)
    id: u32,                  // offset  4
    max_substep_lo: u32,      // offset  8, absolute substep of the peak
    max_substep_hi: u32,      // offset 12
    grad_at_max: vec2<f32>,   // offset 16, gradient at the peak, per metre
    samples: u32,             // offset 24, substeps sampled (0 = no hearing)
    _pad0: u32,               // offset 28
}                             // size 32

// keep in sync with pinger_acoustics::listener::ListenerBank (MAX_LISTENERS = 64)
struct ListenerBank {
    first_tick_lo: u32,       // offset  0
    first_tick_hi: u32,       // offset  4
    tick_lo: u32,             // offset  8
    tick_hi: u32,             // offset 12
    first_substep_lo: u32,    // offset 16
    first_substep_hi: u32,    // offset 20
    substeps: u32,            // offset 24
    count: u32,               // offset 28
    slots: array<ListenerSlot, 64>,  // offset 32, stride 32
}                             // size 2080

// keep in sync with pinger_core::units::CELL_SIZE_M
const CELL_SIZE_M: f32 = 1.0;

@group(0) @binding(0) var<uniform> params: ListenerStep;
// The FDTD state buffer the substep just wrote: (p, p_prev) per cell.
@group(0) @binding(1) var<storage, read> field: array<vec2<f32>>;
// Every listener site of the frame's ticks; this substep reads
// `listeners[params.first .. params.first + params.count]`.
@group(0) @binding(2) var<storage, read> listeners: array<GpuListener>;
@group(0) @binding(3) var<storage, read_write> bank: ListenerBank;

// keep in sync with pinger_acoustics::listener::GpuListener::sample
// Returns (v, grad.x, grad.y).
fn bilinear(l: GpuListener) -> vec3<f32> {
    let p00 = field[l.cells.x].x;
    let p10 = field[l.cells.y].x;
    let p01 = field[l.cells.z].x;
    let p11 = field[l.cells.w].x;
    let fx = l.frac.x;
    let fy = l.frac.y;
    let d0 = p10 - p00;
    let d1 = p11 - p01;
    let a = p00 + fx * d0;
    let b = p01 + fx * d1;
    let v = a + fy * (b - a);
    let gx = (d0 + fy * (d1 - d0)) / CELL_SIZE_M;
    let gy = (b - a) / CELL_SIZE_M;
    return vec3<f32>(v, gx, gy);
}

// One substep. Dispatch 1 x 1 x 1 workgroups.
@compute @workgroup_size(64, 1, 1)
fn sample_listeners(@builtin(local_invocation_index) i: u32) {
    if i == 0u {
        if bank.substeps == 0u {
            bank.first_tick_lo = params.tick_lo;
            bank.first_tick_hi = params.tick_hi;
            bank.first_substep_lo = params.substep_lo;
            bank.first_substep_hi = params.substep_hi;
        }
        bank.tick_lo = params.tick_lo;
        bank.tick_hi = params.tick_hi;
        bank.substeps = bank.substeps + 1u;
        bank.count = params.count;
    }
    if i >= params.count || i >= 64u {
        return;
    }
    let k = params.first + i;
    if k >= arrayLength(&listeners) {
        return;
    }
    let l = listeners[k];
    var s = bank.slots[i];
    if s.id != l.id {
        s = ListenerSlot(0.0, l.id, 0u, 0u, vec2<f32>(0.0, 0.0), 0u, 0u);
    }
    if l.enabled != 0u {
        let r = bilinear(l);
        let e = abs(r.x);
        if s.samples == 0u || e > s.max_env {
            s.max_env = e;
            s.max_substep_lo = params.substep_lo;
            s.max_substep_hi = params.substep_hi;
            s.grad_at_max = r.yz;
        }
        s.samples = s.samples + 1u;
    }
    bank.slots[i] = s;
}

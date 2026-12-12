//! Wave-field listener sampling (P3-02): what the simulated pressure field
//! sounds like at up to [`MAX_LISTENERS`] points of the window.
//!
//! This is the CPU reference of `assets/shaders/sample_listeners.wgsl`, the
//! same way [`crate::fdtd`] is the reference of the FDTD kernel. The game's
//! CPU backend runs it in the main world after every substep; the GPU backend
//! runs the kernel (one 64-thread workgroup) after every substep and reads the
//! [`ListenerBank`] back.
//!
//! **Diagnostic only** (open question Q30, decided): gameplay hearing comes
//! from the analytic ledger (P3-01). These measurements feed debug overlays,
//! presentation and the calibration of the ledger's constants, never
//! `FixedUpdate` gameplay state or a determinism checksum, because the GPU
//! readback arrives a variable number of frames late.
//!
//! # Where a listener samples
//!
//! [`GpuListener::resolve`] turns a world position (metres) into the four
//! cells around it and the bilinear weights, on the CPU, once per tick, with
//! [`CellCoord::toroidal_index`] (ADR 0003: the one Rust toroidal mapping; the
//! kernel only gathers). Cell centres sit at `(x + 0.5, y + 0.5)` metres, so
//! with `u = pos / CELL_SIZE_M - 0.5`:
//!
//! ```text
//! x0 = floor(u.x), fx = u.x - x0          (same for y)
//! cells = [(x0, y0), (x0 + 1, y0), (x0, y0 + 1), (x0 + 1, y0 + 1)]
//! ```
//!
//! A listener whose four cells are not all in the window's **interior** (the
//! window minus the sponge, where the field is damped on purpose) is inactive
//! and reads as `None`, and so is one off the active slice (the game decides
//! that; see `crates/pinger/src/wave/listeners.rs`).
//!
//! # The envelope
//!
//! The envelope is the **peak `|p|`** at the listener: after every substep the
//! bilinear pressure `v` is taken, and the slot keeps the largest `|v|`, the
//! absolute substep it occurred on (`frame_of_max` in the plan, at substep
//! resolution) and the pressure gradient there. No smoothing, so the peak's
//! substep is the arrival of the loudest half-cycle of a ping. Operation
//! order (the WGSL kernel is a literal port; it may fuse `a + b * c` into an
//! FMA, so parity holds to a tolerance):
//!
//! ```text
//! d0 = p10 - p00;  d1 = p11 - p01
//! a  = p00 + fx * d0;  b = p01 + fx * d1
//! v  = a + fy * (b - a)
//! grad = ((d0 + fy * (d1 - d0)) / CELL_SIZE_M, (b - a) / CELL_SIZE_M)
//! e  = |v|;  if samples == 0 || e > max_env { max_env = e; substep_of_max = s; grad_at_max = grad }
//! samples += 1
//! ```
//!
//! Ties keep the earliest substep. The gradient at the peak points along the
//! arrival axis, but for a plane wave it is small and its sign is arbitrary
//! there (the peak of `p` is where `∂p/∂n` changes sign): it is a direction
//! hint for overlays, not a bearing.
//!
//! # When the peak resets
//!
//! A [`ListenerBank`] holds the peak **since it was last cleared**: one
//! readback window. The game clears it before each tick on the CPU (so a
//! hearing covers exactly one tick) and before each rendered frame's ticks on
//! the GPU (one tick per frame in headless runs; none or several when the
//! windowed game skips or catches up), so no peak is ever lost between two
//! readbacks. The header says which ticks and substeps a window covers.
//! A slot whose listener id changes within a window starts over.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use pinger_core::CellCoord;
use pinger_core::units::CELL_SIZE_M;

/// Most listeners sampled per tick: one 64-thread workgroup.
pub const MAX_LISTENERS: usize = 64;

/// One listener's sampling site for one tick (storage array in the kernel,
/// `listeners: array<GpuListener>`; precomputed on the CPU).
///
/// WGSL twin (`sample_listeners.wgsl`):
/// ```wgsl
/// struct GpuListener {
///     cells: vec4<u32>,   // offset  0, storage indices of (x0,y0), (x1,y0), (x0,y1), (x1,y1)
///     frac: vec2<f32>,    // offset 16, bilinear weights (fx, fy) in [0, 1)
///     id: u32,            // offset 24
///     enabled: u32,       // offset 28, 0 = not sampled this tick
/// }                       // size 32
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct GpuListener {
    /// Toroidal storage indices of the four cells around the listener:
    /// `(x0, y0)`, `(x0 + 1, y0)`, `(x0, y0 + 1)`, `(x0 + 1, y0 + 1)`.
    pub cells: [u32; 4],
    /// Bilinear weights `(fx, fy)`, each in `[0, 1)`.
    pub frac: Vec2,
    /// The listener's stable id (what the readback is matched on).
    pub id: u32,
    /// 1 when sampled this tick, 0 when out of the window interior or off
    /// the active slice.
    pub enabled: u32,
}

impl GpuListener {
    /// The site of a listener at world position `pos` (metres) in an
    /// `n`-cell window at `origin` whose outer `margin` cells (the sponge)
    /// do not count. Inactive (`enabled = 0`, cells and weights zero) if any
    /// of its four cells lies outside the interior or `pos` is not finite.
    pub fn resolve(id: u32, pos: Vec2, origin: CellCoord, n: u32, margin: u32) -> Self {
        let inactive = Self {
            id,
            ..Self::default()
        };
        let u = pos / CELL_SIZE_M - Vec2::splat(0.5);
        if !u.is_finite() || u.abs().max_element() > 1.0e9 {
            return inactive;
        }
        let f = u.floor();
        let (x0, y0) = (f.x as i32, f.y as i32);
        let lo = i64::from(margin);
        let hi = i64::from(n) - i64::from(margin);
        let inside = |c: i32, o: i32| {
            let l = i64::from(c) - i64::from(o);
            l >= lo && l + 1 < hi
        };
        if !(inside(x0, origin.0.x) && inside(y0, origin.0.y)) {
            return inactive;
        }
        let idx = |dx: i32, dy: i32| CellCoord::new(x0 + dx, y0 + dy).toroidal_index(n) as u32;
        Self {
            cells: [idx(0, 0), idx(1, 0), idx(0, 1), idx(1, 1)],
            frac: u - f,
            id,
            enabled: 1,
        }
    }

    /// Whether this listener is sampled this tick.
    pub fn is_active(&self) -> bool {
        self.enabled != 0
    }

    /// The bilinear pressure and its gradient (per metre) from the field `p`
    /// (any storage-ordered slice, indexed through `p`). The module docs give
    /// the operation order.
    pub fn sample(&self, p: impl Fn(usize) -> f32) -> (f32, Vec2) {
        let [i00, i10, i01, i11] = self.cells.map(|i| i as usize);
        let (p00, p10, p01, p11) = (p(i00), p(i10), p(i01), p(i11));
        let (fx, fy) = (self.frac.x, self.frac.y);
        let d0 = p10 - p00;
        let d1 = p11 - p01;
        let a = p00 + fx * d0;
        let b = p01 + fx * d1;
        let v = a + fy * (b - a);
        let grad = Vec2::new((d0 + fy * (d1 - d0)) / CELL_SIZE_M, (b - a) / CELL_SIZE_M);
        (v, grad)
    }
}

/// Per-substep parameters of the kernel (a uniform, one dynamic-offset slot
/// per substep).
///
/// WGSL twin:
/// ```wgsl
/// struct ListenerStep {
///     first: u32,        // offset  0, first GpuListener of this tick
///     count: u32,        // offset  4, listeners this tick (<= 64)
///     substep_lo: u32,   // offset  8, absolute substep index (low, high word)
///     substep_hi: u32,   // offset 12
///     tick_lo: u32,      // offset 16, fixed tick (low, high word)
///     tick_hi: u32,      // offset 20
///     _pad0: u32,        // offset 24
///     _pad1: u32,        // offset 28
/// }                      // size 32
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Pod, Zeroable)]
pub struct ListenerStep {
    /// Index of this tick's first [`GpuListener`] in the listener array.
    pub first: u32,
    /// Listeners this tick (at most [`MAX_LISTENERS`]).
    pub count: u32,
    /// Absolute substep index, low word.
    pub substep_lo: u32,
    /// Absolute substep index, high word.
    pub substep_hi: u32,
    /// Fixed tick, low word.
    pub tick_lo: u32,
    /// Fixed tick, high word.
    pub tick_hi: u32,
    /// Padding to a 16-byte multiple.
    pub _pad: [u32; 2],
}

impl ListenerStep {
    /// The step of absolute substep `substep` in fixed tick `tick`, for
    /// `count` listeners starting at `first`.
    pub fn new(first: u32, count: u32, substep: u64, tick: u64) -> Self {
        let (substep_lo, substep_hi) = split(substep);
        let (tick_lo, tick_hi) = split(tick);
        Self {
            first,
            count,
            substep_lo,
            substep_hi,
            tick_lo,
            tick_hi,
            _pad: [0; 2],
        }
    }

    /// The absolute substep index.
    pub fn substep(&self) -> u64 {
        join(self.substep_lo, self.substep_hi)
    }

    /// The fixed tick.
    pub fn tick(&self) -> u64 {
        join(self.tick_lo, self.tick_hi)
    }
}

/// One listener's peak in the current window.
///
/// WGSL twin:
/// ```wgsl
/// struct ListenerSlot {
///     max_env: f32,         // offset  0, peak |p| (bilinear)
///     id: u32,              // offset  4, listener id this slot holds
///     max_substep_lo: u32,  // offset  8, absolute substep of the peak (low, high word)
///     max_substep_hi: u32,  // offset 12
///     grad_at_max: vec2<f32>, // offset 16, pressure gradient at the peak, per metre
///     samples: u32,         // offset 24, substeps sampled (0 = none: no hearing)
///     _pad0: u32,           // offset 28
/// }                         // size 32
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct ListenerSlot {
    /// Peak `|p|` (bilinear) since the window started.
    pub max_env: f32,
    /// The listener id this slot holds.
    pub id: u32,
    /// Absolute substep of the peak, low word.
    pub max_substep_lo: u32,
    /// Absolute substep of the peak, high word.
    pub max_substep_hi: u32,
    /// Pressure gradient (per metre) at the peak.
    pub grad_at_max: Vec2,
    /// Substeps sampled in this window (0: never active, no hearing).
    pub samples: u32,
    /// Padding.
    pub _pad: u32,
}

impl ListenerSlot {
    /// Absolute substep of the peak (`frame_of_max` in the plan).
    pub fn substep_of_max(&self) -> u64 {
        join(self.max_substep_lo, self.max_substep_hi)
    }
}

/// Every listener's peak in one readback window, plus which ticks and
/// substeps the window covers. The GPU kernel's `bank` storage buffer, read
/// back whole; the CPU backend keeps one too.
///
/// WGSL twin:
/// ```wgsl
/// struct ListenerBank {
///     first_tick_lo: u32,     // offset  0, first tick sampled in the window
///     first_tick_hi: u32,     // offset  4
///     tick_lo: u32,           // offset  8, last tick sampled
///     tick_hi: u32,           // offset 12
///     first_substep_lo: u32,  // offset 16, first substep sampled
///     first_substep_hi: u32,  // offset 20
///     substeps: u32,          // offset 24, substeps sampled (0 = empty window)
///     count: u32,             // offset 28, listeners of the last sampled tick
///     slots: array<ListenerSlot, 64>, // offset 32
/// }                           // size 2080
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ListenerBank {
    /// First tick sampled in the window, low word.
    pub first_tick_lo: u32,
    /// First tick sampled in the window, high word.
    pub first_tick_hi: u32,
    /// Last tick sampled, low word.
    pub tick_lo: u32,
    /// Last tick sampled, high word.
    pub tick_hi: u32,
    /// First substep sampled, low word.
    pub first_substep_lo: u32,
    /// First substep sampled, high word.
    pub first_substep_hi: u32,
    /// Substeps sampled in the window (0: nothing sampled yet).
    pub substeps: u32,
    /// Listeners of the last sampled tick (slots `0..count` are valid).
    pub count: u32,
    /// One slot per listener, in the tick's listener order.
    pub slots: [ListenerSlot; MAX_LISTENERS],
}

impl Default for ListenerBank {
    fn default() -> Self {
        Self::zeroed()
    }
}

impl ListenerBank {
    /// Size in bytes (the GPU buffer's).
    pub const SIZE: usize = std::mem::size_of::<Self>();

    /// Start a new window (what the GPU's `clear_buffer` does).
    pub fn clear(&mut self) {
        *self = Self::zeroed();
    }

    /// First tick sampled in the window.
    pub fn first_tick(&self) -> u64 {
        join(self.first_tick_lo, self.first_tick_hi)
    }

    /// Last tick sampled in the window.
    pub fn tick(&self) -> u64 {
        join(self.tick_lo, self.tick_hi)
    }

    /// First substep sampled in the window.
    pub fn first_substep(&self) -> u64 {
        join(self.first_substep_lo, self.first_substep_hi)
    }

    /// Whether anything was sampled since the last [`Self::clear`].
    pub fn is_empty(&self) -> bool {
        self.substeps == 0
    }

    /// The valid slots (`0..count`).
    pub fn active_slots(&self) -> &[ListenerSlot] {
        &self.slots[..(self.count as usize).min(MAX_LISTENERS)]
    }

    /// Decode a read-back buffer. `None` if `bytes` is shorter than the bank.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytemuck::try_pod_read_unaligned(bytes.get(..Self::SIZE)?).ok()
    }

    /// Sample one substep: the kernel's work for every thread, in order.
    /// `listeners` is the whole listener array, `p` the field after the
    /// substep, indexed by storage index.
    pub fn record(
        &mut self,
        step: &ListenerStep,
        listeners: &[GpuListener],
        p: impl Fn(usize) -> f32,
    ) {
        // Thread 0: the header.
        if self.substeps == 0 {
            self.first_tick_lo = step.tick_lo;
            self.first_tick_hi = step.tick_hi;
            self.first_substep_lo = step.substep_lo;
            self.first_substep_hi = step.substep_hi;
        }
        self.tick_lo = step.tick_lo;
        self.tick_hi = step.tick_hi;
        self.substeps += 1;
        self.count = step.count;
        // Threads 0..count: one slot each.
        let count = (step.count as usize).min(MAX_LISTENERS);
        for (i, slot) in self.slots.iter_mut().enumerate().take(count) {
            let Some(l) = listeners.get(step.first as usize + i) else {
                break;
            };
            record_slot(slot, l, step, &p);
        }
    }
}

/// One thread of the kernel.
fn record_slot(
    slot: &mut ListenerSlot,
    l: &GpuListener,
    step: &ListenerStep,
    p: &impl Fn(usize) -> f32,
) {
    if slot.id != l.id {
        *slot = ListenerSlot {
            id: l.id,
            ..ListenerSlot::default()
        };
    }
    if !l.is_active() {
        return;
    }
    let (v, grad) = l.sample(p);
    let e = v.abs();
    if slot.samples == 0 || e > slot.max_env {
        slot.max_env = e;
        slot.max_substep_lo = step.substep_lo;
        slot.max_substep_hi = step.substep_hi;
        slot.grad_at_max = grad;
    }
    slot.samples += 1;
}

fn split(v: u64) -> (u32, u32) {
    (v as u32, (v >> 32) as u32)
}

fn join(lo: u32, hi: u32) -> u64 {
    u64::from(lo) | (u64::from(hi) << 32)
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    #[test]
    fn layouts() {
        assert_eq!(size_of::<GpuListener>(), 32);
        assert_eq!(offset_of!(GpuListener, cells), 0);
        assert_eq!(offset_of!(GpuListener, frac), 16);
        assert_eq!(offset_of!(GpuListener, id), 24);
        assert_eq!(offset_of!(GpuListener, enabled), 28);
        assert_eq!(size_of::<ListenerStep>(), 32);
        assert_eq!(offset_of!(ListenerStep, substep_lo), 8);
        assert_eq!(offset_of!(ListenerStep, tick_lo), 16);
        assert_eq!(size_of::<ListenerSlot>(), 32);
        assert_eq!(offset_of!(ListenerSlot, max_substep_lo), 8);
        assert_eq!(offset_of!(ListenerSlot, grad_at_max), 16);
        assert_eq!(offset_of!(ListenerSlot, samples), 24);
        assert_eq!(size_of::<ListenerBank>(), 32 + 64 * 32);
        assert_eq!(offset_of!(ListenerBank, slots), 32);
        assert_eq!(ListenerBank::SIZE, 2080);
    }

    #[test]
    fn words_round_trip() {
        for v in [
            0u64,
            1,
            u64::from(u32::MAX),
            1 << 32,
            u64::MAX,
            0x1234_5678_9abc_def0,
        ] {
            let s = ListenerStep::new(0, 0, v, v ^ 7);
            assert_eq!(s.substep(), v);
            assert_eq!(s.tick(), v ^ 7);
        }
    }

    /// A field whose value at a world cell is a plane: `p = 3 + 2x - 5y`.
    fn plane(origin: CellCoord, n: u32) -> Vec<f32> {
        let mut p = vec![0.0; (n * n) as usize];
        for ly in 0..n as i32 {
            for lx in 0..n as i32 {
                let c = CellCoord::new(origin.0.x + lx, origin.0.y + ly);
                // Cell centres at +0.5.
                let (x, y) = (c.0.x as f32 + 0.5, c.0.y as f32 + 0.5);
                p[c.toroidal_index(n)] = 3.0 + 2.0 * x - 5.0 * y;
            }
        }
        p
    }

    /// Bilinear interpolation reproduces a linear field exactly (up to
    /// rounding) at any point, with its gradient, across the storage seam.
    #[test]
    fn bilinear_is_exact_on_a_plane() {
        let n = 16;
        for origin in [
            CellCoord::new(0, 0),
            CellCoord::new(-7, 11),
            CellCoord::new(13, -30),
        ] {
            let p = plane(origin, n);
            let o = origin.0.as_vec2();
            for pos in [
                Vec2::new(4.5, 4.5),
                Vec2::new(4.0, 7.25),
                Vec2::new(10.9, 3.1),
                // Lands on cells that straddle the toroidal storage seam
                // for the shifted origins.
                Vec2::new(7.3, 5.6),
                Vec2::new(12.0, 13.0),
            ] {
                let w = o + pos;
                let l = GpuListener::resolve(1, w, origin, n, 2);
                assert!(l.is_active(), "{w} in window at {origin:?}");
                let (v, g) = l.sample(|i| p[i]);
                let want = 3.0 + 2.0 * w.x - 5.0 * w.y;
                assert!(
                    (v - want).abs() < 1e-3 * want.abs().max(1.0),
                    "{w}: {v} vs {want}"
                );
                assert!((g - Vec2::new(2.0, -5.0)).length() < 1e-3, "{w}: grad {g}");
            }
        }
    }

    #[test]
    fn weights_and_cells() {
        let n = 8;
        let origin = CellCoord::new(0, 0);
        // On a cell centre: all weight on (x0, y0).
        let l = GpuListener::resolve(3, Vec2::new(2.5, 3.5), origin, n, 0);
        assert_eq!(l.frac, Vec2::ZERO);
        assert_eq!(l.cells[0] as usize, CellCoord::new(2, 3).toroidal_index(n));
        let (v, _) = l.sample(|i| if i == l.cells[0] as usize { 7.0 } else { 100.0 });
        assert_eq!(v, 7.0);
        // Between four centres: the mean.
        let l = GpuListener::resolve(3, Vec2::new(3.0, 4.0), origin, n, 0);
        assert_eq!(l.frac, Vec2::splat(0.5));
        let vals = [1.0, 2.0, 3.0, 6.0];
        let (v, g) = l.sample(|i| {
            vals[l
                .cells
                .iter()
                .position(|&c| c as usize == i)
                .expect("one of the four")]
        });
        assert_eq!(v, 3.0);
        assert_eq!(g, Vec2::new(2.0, 3.0));
    }

    /// The window wraps around storage: a listener near the logical edge of a
    /// shifted window reads the cells stored at the far side of the buffer.
    #[test]
    fn toroidal_wrap() {
        let n = 16;
        let origin = CellCoord::new(10, -4);
        // World x 25 and 26 are logical 15 and 16 → 16 is outside.
        assert!(!GpuListener::resolve(0, Vec2::new(26.0, 0.5), origin, n, 0).is_active());
        // World x 24.6 → cells 24 and 25 (logical 14, 15), stored at 8 and 9.
        let l = GpuListener::resolve(0, Vec2::new(25.0, 0.5), origin, n, 0);
        assert!(l.is_active());
        assert_eq!(l.cells[0] % n, 8);
        assert_eq!(l.cells[1] % n, 9);
        // World x 15.5..16.5 crosses the storage seam (15 → slot 15, 16 → slot 0).
        let l = GpuListener::resolve(0, Vec2::new(16.0, 0.5), origin, n, 0);
        assert_eq!((l.cells[0] % n, l.cells[1] % n), (15, 0));
        // y = 0.5 is world row 0 → storage row 0; row -4 → storage row 12.
        let l = GpuListener::resolve(0, Vec2::new(16.0, -3.0), origin, n, 0);
        assert_eq!(l.cells[0] / n, 12);
        assert_eq!(l.cells[2] / n, 13);
    }

    #[test]
    fn outside_the_interior_is_inactive() {
        let n = 32;
        let origin = CellCoord::new(-16, -16);
        let margin = 4;
        let at = |x: f32, y: f32| GpuListener::resolve(9, Vec2::new(x, y), origin, n, margin);
        assert!(at(0.0, 0.0).is_active());
        // Interior is logical 4..28 → world -12..12; the four cells must fit.
        assert!(at(-11.5, 0.0).is_active());
        assert!(!at(-11.6, 0.0).is_active());
        // A point on the last interior centre still needs the next cell.
        assert!(at(11.4, 0.0).is_active());
        assert!(!at(11.5, 0.0).is_active());
        assert!(!at(0.0, 40.0).is_active());
        assert!(!at(f32::NAN, 0.0).is_active());
        assert!(!at(f32::INFINITY, 0.0).is_active());
        assert!(!at(1e20, 0.0).is_active());
        let off = at(0.0, -100.0);
        assert_eq!(off.id, 9);
        assert_eq!(off.cells, [0; 4]);
        // No margin: the whole window.
        let l = GpuListener::resolve(0, Vec2::new(15.4, -15.4), origin, n, 0);
        assert!(l.is_active());
    }

    #[test]
    fn bank_keeps_the_peak_and_resets_per_window_and_id() {
        let listeners = [
            GpuListener {
                cells: [0, 0, 0, 0],
                id: 5,
                enabled: 1,
                ..Default::default()
            },
            GpuListener {
                id: 6,
                ..Default::default()
            },
        ];
        let mut bank = ListenerBank::default();
        assert!(bank.is_empty());
        let seq = [0.5f32, -2.0, 1.0, 2.0, -0.25];
        for (k, &v) in seq.iter().enumerate() {
            bank.record(
                &ListenerStep::new(0, 2, 100 + k as u64, 40 + k as u64 / 2),
                &listeners,
                |_| v,
            );
        }
        assert_eq!(bank.first_tick(), 40);
        assert_eq!(bank.tick(), 42);
        assert_eq!(bank.first_substep(), 100);
        assert_eq!(bank.substeps, 5);
        assert_eq!(bank.count, 2);
        let s = bank.slots[0];
        assert_eq!((s.id, s.max_env, s.samples), (5, 2.0, 5));
        // The first of two equal peaks (|-2| at 101, 2 at 103) wins.
        assert_eq!(s.substep_of_max(), 101);
        // The inactive listener holds its id and nothing else.
        assert_eq!(
            bank.slots[1],
            ListenerSlot {
                id: 6,
                ..Default::default()
            }
        );
        // A different listener in slot 0 starts over within the window.
        let other = [GpuListener {
            id: 8,
            enabled: 1,
            ..Default::default()
        }];
        bank.record(&ListenerStep::new(0, 1, 105, 43), &other, |_| 0.1);
        assert_eq!(bank.slots[0].id, 8);
        assert_eq!(bank.slots[0].samples, 1);
        assert_eq!(bank.slots[0].max_env, 0.1);
        assert_eq!(bank.active_slots().len(), 1);
        // Clearing starts a new window.
        bank.clear();
        assert!(bank.is_empty());
        bank.record(&ListenerStep::new(1, 1, 200, 50), &listeners, |_| -0.5);
        assert_eq!(bank.first_tick(), 50);
        assert_eq!(bank.slots[0].id, 6);
        assert_eq!(bank.slots[0].samples, 0);
    }

    #[test]
    fn bytes_round_trip() {
        let mut bank = ListenerBank::default();
        bank.record(
            &ListenerStep::new(0, 1, 7, 3),
            &[GpuListener {
                id: 2,
                enabled: 1,
                ..Default::default()
            }],
            |_| 0.75,
        );
        let mut bytes = vec![0xAAu8];
        bytes.extend_from_slice(bytemuck::bytes_of(&bank));
        // Unaligned on purpose.
        assert_eq!(ListenerBank::from_bytes(&bytes[1..]), Some(bank));
        assert_eq!(ListenerBank::from_bytes(&bytes[1..100]), None);
    }
}

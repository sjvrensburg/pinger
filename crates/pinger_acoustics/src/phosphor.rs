//! CPU reference model of the CRT phosphor: wave envelope in, persistence out.
//!
//! This is the canonical display model. `assets/shaders/phosphor_display.wgsl`
//! (P1-05) ports [`phosphor_cell`] literally, the GPU parity test (P1-09)
//! compares against it, and the software scope raster for agents (P1-13) runs it.
//!
//! # Inputs and outputs
//!
//! Once per displayed frame, after the frame's FDTD substeps:
//!
//! * the frame's **envelope** (max `|p|` over the frame's substeps,
//!   [`WaveGrid::envelope`]; review A4.1: instantaneous `|p|` flickers),
//! * the **material window** ([`WaveGrid::material`]),
//! * an optional **ghost** input for the amber channel (ghost contours, P2-10),
//! * a per-frame [`PhosphorParams`] built from the tunables, the palette, the
//!   frame time, the current [`WaveTiming`] and the listener position.
//!
//! The state is one [`PhosphorTexel`] `(green, amber, pending, reveal_in)` per
//! cell, in toroidal storage order like the `WaveGrid` buffers
//! (`CellCoord::toroidal_index(n)`, ADR 0003). On the GPU it is one `vec4<f32>`
//! storage-buffer element (`x, y, z, w` in that order); the shader also copies
//! `green` and `amber` into a display texture. Only those two are displayed;
//! `pending` and `reveal_in` belong to the `echo_delayed_reveal` experiment.
//!
//! # Per-frame coefficients ([`PhosphorParams::build`])
//!
//! Transcendentals stay out of the per-cell kernel. For each of the 8 palette
//! slots `s` (5 materials, padded like [`crate::gpu::GpuPalette`]):
//! ```text
//! reflection  = palette[s].reflection                          (0 for padding slots)
//! edge_gain   = tuning.edge_gain * palette[s].reflection
//! decay_green = green_decay_per_s ^ (dt / palette[s].phosphor_hold)
//! decay_amber = amber_decay_per_s ^ (dt / palette[s].phosphor_hold)
//! ```
//! The powers are evaluated in `f64` with only `+ - * /` and exact
//! power-of-two scaling ([`frame_decay`]), then rounded to `f32`, so every
//! platform gets the same bits. A slot with `phosphor_hold <= 0` (the padding
//! slots) decays to 0 at once; `dt <= 0` gives a factor of 1.
//!
//! Decay is **per second**, not per frame: a frame of `dt` seconds multiplies
//! by `decay_per_s ^ (dt / hold)`, so after `t` seconds a glow has fallen to
//! `decay_per_s ^ (t / hold)` at any frame rate. `decay_per_s` is the fraction
//! left after one second at `hold = 1`; metal (`hold` 1.8) lingers, silt (0.6)
//! fades fast.
//!
//! # Per-cell update ([`phosphor_cell`])
//!
//! Neighbours of storage cell `(x, y)` are `W = x-1`, `E = x+1`, `S = y-1`,
//! `N = y+1`, wrapped mod `n`, exactly as in `fdtd.rs`. A cell is solid if
//! `density >= solid_density_min` (128). `slot(c) = c.material & 7`.
//! `prev = (green, amber, pending, reveal_in)` is the texel from the last frame.
//! All values are `f32`:
//! ```text
//! solid cell:  out = (0.0, 0.0, 0.0, 0.0)
//! water cell:
//!   edge = NONE; best_r = -1.0
//!   for j in [W, E, S, N]:
//!       if solid(j) { s = slot(j); if slots[s].reflection > best_r { edge = s; best_r = slots[s].reflection } }
//!   if edge != NONE { gain = slots[edge].edge_gain; d = edge }
//!   else            { gain = water_gain;            d = slot(i) }
//!   ret   = env * gain
//!   ghost = ghost_in * amber_gain
//!   green = green * slots[d].decay_green
//!   amber = max(amber * slots[d].decay_amber, ghost)
//!   if echo_delayed_reveal != 0 && edge != NONE:
//!       if pending > 0.0 { reveal_in = reveal_in - dt }
//!       if ret > pending { pending = ret; reveal_in = echo_delay(i) }
//!       if pending > 0.0 && reveal_in <= 0.0 { green = max(green, pending); pending = 0.0; reveal_in = 0.0 }
//!   else:
//!       green = max(green, max(pending, ret)); pending = 0.0; reveal_in = 0.0
//!   out = (green, amber, pending, reveal_in)
//! echo_delay(i):   (wx, wy: world cell of storage cell i)
//!   cx = ((wx as f32) + 0.5) * CELL_SIZE_M;  cy likewise
//!   dx = cx - listener_pos.x;  dy = cy - listener_pos.y
//!   echo_delay = sqrt(dx * dx + dy * dy) / sound_speed_mps
//! ```
//! `max` is only ever applied to finite, non-negative values here, so Rust's
//! `f32::max` and WGSL's `max` agree. Rust never fuses `a * b + c`; WGSL may,
//! and `sqrt` and `/` need not be correctly rounded on the GPU, so P1-09 checks
//! parity within a tolerance.
//!
//! # Decisions (see `docs/design/open-questions.md`)
//!
//! * **"Near wall"** is a water cell with a solid 4-neighbour. Its return uses
//!   the strongest reflector among those neighbours (ties: first in W, E, S, N
//!   order), and so does its decay: the edge glows and fades like the wall
//!   material, so a metal wreck outlasts the rock around it. Other water cells
//!   use `water_gain` and the hold of their own material slot (normally water;
//!   a sub-threshold rock cell keeps rock's hold, matching how the solver uses
//!   the cell's own absorption).
//! * **Solid cells show nothing** and their texel is held at zero. The lit
//!   outline is the row of water cells along the wall (one cell, 1 m, thick).
//!   A cell that turns solid loses its glow at once.
//! * **Amber** uses the same decay slot as green (so a ghost contour over metal
//!   lingers like metal), its own gain and its own per-second decay. It ignores
//!   the near-wall rule: its input (ghost contours, P2-10) describes other
//!   slices, not this slice's walls. It is never delayed.
//! * **`echo_delayed_reveal`** (experiment, off by default): the glow of an edge
//!   cell appears only once the echo has had time to travel from the cell back
//!   to the listener (`dist / c`, `c` read from the [`WaveTiming`] passed in each
//!   frame, never cached; ADR 0004). A new strike is held in `pending`, and
//!   `reveal_in` counts down the seconds until it is shown. A stronger strike
//!   while one is pending raises `pending` and restarts the countdown, so the
//!   glow appears `dist / c` after the strike's *peak*. Open-water cells (the
//!   outgoing wavefront) are never delayed. Turning the flag off flushes every
//!   pending strike on the next frame.
//! * Persistence is linear and unbounded; the CRT composite (P1-07) maps it to
//!   screen brightness.
//!
//! # Frame-rate independence
//!
//! The decay is exact per second, but the envelope is sampled per frame: a
//! strike is seen at the *end* of the frame it happened in, so its glow starts
//! decaying up to one frame late (at most `decay_per_s ^ (1/30 / hold)` per
//! strike at 30 fps, about 2 % with the defaults, and half that on average).

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Vec2};
use pinger_core::units::CELL_SIZE_M;
use pinger_core::{Cell, CellCoord, MaterialPalette};
use serde::{Deserialize, Serialize};

use crate::fdtd::WaveGrid;
use crate::gpu::{PALETTE_SLOTS, palette_slot, solid_density_min};
use crate::timing::WaveTiming;

/// Tunables of the phosphor model (`assets/tuning/phosphor.ron`).
///
/// Brightness is in envelope units times a gain: the CRT composite (P1-07)
/// maps it to the screen. P1-11 tunes these against the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhosphorTuning {
    /// Gain of the open-water return (the outgoing wavefront). The GDD's 0.35.
    pub water_gain: f32,
    /// Gain of a wall return, multiplied by the wall material's `reflection`.
    pub edge_gain: f32,
    /// Fraction of the green glow left after one second at `phosphor_hold` 1.
    /// In `(0, 1]`; `1` never fades.
    pub green_decay_per_s: f32,
    /// Gain of the ghost (amber) input.
    pub amber_gain: f32,
    /// Fraction of the amber glow left after one second at `phosphor_hold` 1.
    pub amber_decay_per_s: f32,
    /// Experiment: show a wall's glow only once its echo could have reached the
    /// listener (`dist / c` after the strike). See the [module docs](self).
    pub echo_delayed_reveal: bool,
}

impl Default for PhosphorTuning {
    fn default() -> Self {
        // GDD section 10 had 0.988 per frame at 60 fps (~0.48 per second); the
        // M1 sandbox playtest (P1-11) halved it to 0.25 so old returns clear
        // faster. Amber decays to ~0.20 per second. Edge gain makes a rock
        // wall (R 0.92) ~8x brighter than the water it borders.
        Self {
            water_gain: 0.35,
            edge_gain: 3.0,
            green_decay_per_s: 0.25,
            amber_gain: 1.0,
            amber_decay_per_s: 0.2,
            echo_delayed_reveal: false,
        }
    }
}

impl PhosphorTuning {
    /// Reject values the display cannot run with: gains must be finite and
    /// non-negative, decays in `(0, 1]`.
    pub fn validate(&self) -> Result<(), String> {
        for (name, gain) in [
            ("water_gain", self.water_gain),
            ("edge_gain", self.edge_gain),
            ("amber_gain", self.amber_gain),
        ] {
            if !(gain.is_finite() && gain >= 0.0) {
                return Err(format!("{name} {gain} must be finite and >= 0"));
            }
        }
        for (name, decay) in [
            ("green_decay_per_s", self.green_decay_per_s),
            ("amber_decay_per_s", self.amber_decay_per_s),
        ] {
            if !(decay > 0.0 && decay <= 1.0) {
                return Err(format!("{name} {decay} must be in (0, 1]"));
            }
        }
        Ok(())
    }
}

/// Per-palette-slot phosphor coefficients for one frame.
///
/// WGSL twin (in `assets/shaders/phosphor_display.wgsl`):
/// ```wgsl
/// struct PhosphorSlot {
///     reflection: f32,    // offset  0
///     edge_gain: f32,     // offset  4
///     decay_green: f32,   // offset  8
///     decay_amber: f32,   // offset 12
/// }                       // size 16 (uniform array stride 16)
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct PhosphorSlot {
    /// The material's reflection `R`; picks the strongest wall at an edge.
    pub reflection: f32,
    /// `edge_gain * R`: return gain of an edge cell whose strongest wall is this material.
    pub edge_gain: f32,
    /// Green multiplier for this frame: `green_decay_per_s ^ (dt / hold)`.
    pub decay_green: f32,
    /// Amber multiplier for this frame: `amber_decay_per_s ^ (dt / hold)`.
    pub decay_amber: f32,
}

/// Everything one phosphor frame needs (a uniform), rebuilt every frame by
/// [`PhosphorParams::build`].
///
/// WGSL twin (in `assets/shaders/phosphor_display.wgsl`):
/// ```wgsl
/// struct PhosphorParams {
///     slots: array<PhosphorSlot, 8>,  // offset   0, stride 16
///     listener_pos: vec2<f32>,        // offset 128, world metres
///     window_origin: vec2<i32>,       // offset 136
///     grid_size: u32,                 // offset 144
///     solid_density_min: u32,         // offset 148
///     water_gain: f32,                // offset 152
///     amber_gain: f32,                // offset 156
///     dt: f32,                        // offset 160
///     sound_speed_mps: f32,           // offset 164
///     echo_delayed_reveal: u32,       // offset 168
///     _pad0: u32,                     // offset 172
/// }                                   // size 176
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct PhosphorParams {
    /// Slot `i` holds `MaterialId` `i`; slots 5..8 are zero (dark, instant decay).
    pub slots: [PhosphorSlot; PALETTE_SLOTS],
    /// Where echoes are heard (the sub's hydrophone), world metres.
    pub listener_pos: Vec2,
    /// World cell of the window's logical (0, 0) corner.
    pub window_origin: IVec2,
    /// Window side `n` in cells.
    pub grid_size: u32,
    /// Density byte at or above which a cell is solid.
    pub solid_density_min: u32,
    /// Open-water return gain.
    pub water_gain: f32,
    /// Ghost (amber) input gain.
    pub amber_gain: f32,
    /// Seconds since the last phosphor frame.
    pub dt: f32,
    /// Game sound speed this frame (from [`WaveTiming`], never cached).
    pub sound_speed_mps: f32,
    /// `1` enables `echo_delayed_reveal`, `0` disables it.
    pub echo_delayed_reveal: u32,
    /// Padding to a 16-byte multiple.
    pub _pad: u32,
}

impl PhosphorParams {
    /// Build this frame's parameters. Call it every frame: `dt` and the sound
    /// speed change, and nothing derived from them may be cached (ADR 0004).
    ///
    /// `frame_dt` is the display frame time in seconds; `listener_pos` the
    /// sub's position in world metres; `window_origin` and `grid_size` describe
    /// the wave window the envelope comes from.
    pub fn build(
        tuning: &PhosphorTuning,
        palette: &MaterialPalette,
        timing: &WaveTiming,
        frame_dt: f32,
        listener_pos: Vec2,
        window_origin: CellCoord,
        grid_size: u32,
    ) -> Self {
        let mut slots = [PhosphorSlot::default(); PALETTE_SLOTS];
        for (slot, m) in slots.iter_mut().zip(palette.entries.iter()) {
            *slot = PhosphorSlot {
                reflection: m.reflection,
                edge_gain: tuning.edge_gain * m.reflection,
                decay_green: frame_decay(tuning.green_decay_per_s, frame_dt, m.phosphor_hold),
                decay_amber: frame_decay(tuning.amber_decay_per_s, frame_dt, m.phosphor_hold),
            };
        }
        Self {
            slots,
            listener_pos,
            window_origin: window_origin.0,
            grid_size,
            solid_density_min: u32::from(solid_density_min()),
            water_gain: tuning.water_gain,
            amber_gain: tuning.amber_gain,
            dt: frame_dt,
            sound_speed_mps: timing.sound_speed_mps,
            echo_delayed_reveal: u32::from(tuning.echo_delayed_reveal),
            _pad: 0,
        }
    }
}

/// One cell's phosphor state; one `vec4<f32>` on the GPU (`x, y, z, w`).
///
/// WGSL twin: `vec4<f32>(green, amber, pending, reveal_in)`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct PhosphorTexel {
    /// Displayed primary (green) persistence.
    pub green: f32,
    /// Displayed ghost (amber) persistence.
    pub amber: f32,
    /// `echo_delayed_reveal`: strongest strike not shown yet (0 = none).
    pub pending: f32,
    /// `echo_delayed_reveal`: seconds until `pending` is shown.
    pub reveal_in: f32,
}

impl PhosphorTexel {
    /// No glow, nothing pending.
    pub const DARK: Self = Self {
        green: 0.0,
        amber: 0.0,
        pending: 0.0,
        reveal_in: 0.0,
    };
}

/// One frame's multiplier `decay_per_s ^ (dt / hold)`, computed in `f64` with
/// only `+ - * /`, rounding and exact power-of-two scaling, so it is the same
/// on every platform (no libm). `hold <= 0` (or non-finite) gives 0,
/// `dt <= 0` gives 1, `decay_per_s <= 0` gives 0.
pub fn frame_decay(decay_per_s: f32, dt: f32, hold: f32) -> f32 {
    if !(hold.is_finite() && hold > 0.0) || decay_per_s <= 0.0 || decay_per_s.is_nan() {
        return 0.0;
    }
    if dt.is_nan() || dt <= 0.0 {
        return 1.0;
    }
    let e = f64::from(dt) / f64::from(hold);
    pow_det(f64::from(decay_per_s), e) as f32
}

/// `base ^ e` for `base > 0`, finite `e`: `exp(e * ln(base))`.
fn pow_det(base: f64, e: f64) -> f64 {
    exp_det(e * ln_det(base))
}

/// Natural log for finite `x > 0` (series; no libm). Subnormals give `-inf`.
fn ln_det(x: f64) -> f64 {
    if x < f64::MIN_POSITIVE {
        return f64::NEG_INFINITY;
    }
    if x.is_infinite() {
        return f64::INFINITY;
    }
    // x = m * 2^k with m in [sqrt(1/2), sqrt(2)): both steps are exact.
    let bits = x.to_bits();
    let mut k = ((bits >> 52) & 0x7ff) as i64 - 1023;
    let mut m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    if m > std::f64::consts::SQRT_2 {
        m *= 0.5;
        k += 1;
    }
    // ln(m) = 2 atanh(s), |s| <= 0.172: 20 odd terms reach far below f64 epsilon.
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let mut power = s;
    let mut sum = 0.0;
    for j in 0..20 {
        sum += power / f64::from(2 * j + 1);
        power *= s2;
    }
    2.0 * sum + (k as f64) * std::f64::consts::LN_2
}

/// `e^y` (Taylor series after exact range reduction by powers of two; no libm).
fn exp_det(y: f64) -> f64 {
    if y.is_nan() {
        return f64::NAN;
    }
    if y < -745.0 {
        return 0.0;
    }
    if y > 709.0 {
        return f64::INFINITY;
    }
    // y = k ln2 + r, |r| <= ln2 / 2.
    let k = (y / std::f64::consts::LN_2).round();
    let r = y - k * std::f64::consts::LN_2;
    let mut term = 1.0;
    let mut sum = 1.0;
    for j in 1..24 {
        term *= r / f64::from(j);
        sum += term;
    }
    let k = k as i64;
    if k < -1022 {
        // Below the normal range: far under anything an f32 can hold.
        return 0.0;
    }
    sum * f64::from_bits(((k + 1023) as u64) << 52)
}

/// Strongest solid reflector among the 4-neighbours `[W, E, S, N]`: its palette
/// slot, or `None` if no neighbour is solid. Ties go to the first in that order.
#[inline]
pub fn edge_slot(params: &PhosphorParams, neighbours: [Cell; 4]) -> Option<usize> {
    let mut edge = None;
    let mut best_r = -1.0f32;
    for c in neighbours {
        if u32::from(c.density) >= params.solid_density_min {
            let s = palette_slot(c.material);
            let r = params.slots[s].reflection;
            if r > best_r {
                edge = Some(s);
                best_r = r;
            }
        }
    }
    edge
}

/// Seconds for an echo from world cell `at` to reach the listener.
#[inline]
pub fn echo_delay(params: &PhosphorParams, at: CellCoord) -> f32 {
    let cx = (at.0.x as f32 + 0.5) * CELL_SIZE_M;
    let cy = (at.0.y as f32 + 0.5) * CELL_SIZE_M;
    let dx = cx - params.listener_pos.x;
    let dy = cy - params.listener_pos.y;
    (dx * dx + dy * dy).sqrt() / params.sound_speed_mps
}

/// The per-cell update, in the documented operation order (see the
/// [module docs](self)). `neighbours` is `[W, E, S, N]`, `at` the cell's world
/// coordinate, `env` its envelope this frame, `ghost_in` its amber input.
#[inline]
pub fn phosphor_cell(
    params: &PhosphorParams,
    cell: Cell,
    neighbours: [Cell; 4],
    at: CellCoord,
    env: f32,
    ghost_in: f32,
    prev: PhosphorTexel,
) -> PhosphorTexel {
    if u32::from(cell.density) >= params.solid_density_min {
        return PhosphorTexel::DARK;
    }
    let edge = edge_slot(params, neighbours);
    let (gain, d) = match edge {
        Some(s) => (params.slots[s].edge_gain, s),
        None => (params.water_gain, palette_slot(cell.material)),
    };
    let ret = env * gain;
    let ghost = ghost_in * params.amber_gain;
    let mut green = prev.green * params.slots[d].decay_green;
    let amber = (prev.amber * params.slots[d].decay_amber).max(ghost);
    let mut pending = prev.pending;
    let mut reveal_in = prev.reveal_in;
    if params.echo_delayed_reveal != 0 && edge.is_some() {
        if pending > 0.0 {
            reveal_in -= params.dt;
        }
        if ret > pending {
            pending = ret;
            reveal_in = echo_delay(params, at);
        }
        if pending > 0.0 && reveal_in <= 0.0 {
            green = green.max(pending);
            pending = 0.0;
            reveal_in = 0.0;
        }
    } else {
        green = green.max(pending.max(ret));
        pending = 0.0;
        reveal_in = 0.0;
    }
    PhosphorTexel {
        green,
        amber,
        pending,
        reveal_in,
    }
}

/// One frame of input to [`PhosphorGrid::update`]: slices in toroidal storage
/// order, each `n * n` long.
#[derive(Debug, Clone, Copy)]
pub struct PhosphorInput<'a> {
    /// The frame's envelope ([`WaveGrid::envelope`]).
    pub envelope: &'a [f32],
    /// The material window ([`WaveGrid::material`]).
    pub material: &'a [Cell],
    /// Ghost-contour energy for the amber channel (P2-10); `None` means zero.
    pub ghost: Option<&'a [f32]>,
}

/// Phosphor persistence of one wave window. See the [module docs](self).
///
/// World-anchored and toroidal like [`WaveGrid`]: keep it at the same origin
/// as the wave window ([`PhosphorGrid::scroll_to`]).
#[derive(Debug, Clone)]
pub struct PhosphorGrid {
    n: usize,
    origin: CellCoord,
    texels: Vec<PhosphorTexel>,
    /// Max of `green`, `amber` and `pending` over every texel after the last
    /// update (an upper bound after scrolling, which only darkens).
    peak: f32,
}

impl PhosphorGrid {
    /// A dark window of side `n` at `origin`.
    ///
    /// # Panics
    /// If `n < 3` (the neighbour wrap needs three distinct columns).
    pub fn new(n: u32, origin: CellCoord) -> Self {
        assert!(n >= 3, "phosphor window must be at least 3 cells");
        Self {
            n: n as usize,
            origin,
            texels: vec![PhosphorTexel::DARK; (n as usize) * (n as usize)],
            peak: 0.0,
        }
    }

    /// A dark window matching `wave`'s size and origin.
    pub fn for_wave(wave: &WaveGrid) -> Self {
        Self::new(wave.n(), wave.origin())
    }

    /// Window side in cells.
    pub fn n(&self) -> u32 {
        self.n as u32
    }

    /// World cell at the window's logical (0, 0) corner.
    pub fn origin(&self) -> CellCoord {
        self.origin
    }

    /// All texels, toroidal storage order.
    pub fn texels(&self) -> &[PhosphorTexel] {
        &self.texels
    }

    /// Max of `green`, `amber` and `pending` over every texel after the last
    /// [`PhosphorGrid::update`] (0 after [`PhosphorGrid::clear`]; an upper
    /// bound after [`PhosphorGrid::scroll_to`]). `0` means every texel is
    /// [`PhosphorTexel::DARK`]: then an update with a zero envelope and no
    /// ghost input changes nothing, so a caller may skip it (the headless CPU
    /// backend, P1-12, does).
    pub fn peak(&self) -> f32 {
        self.peak
    }

    /// Texel at world cell `at`, if it is inside the window.
    pub fn texel_at(&self, at: CellCoord) -> Option<PhosphorTexel> {
        let d = at.0 - self.origin.0;
        let n = self.n as i32;
        ((0..n).contains(&d.x) && (0..n).contains(&d.y))
            .then(|| self.texels[at.toroidal_index(self.n as u32)])
    }

    /// Green persistence at world cell `at` (0 outside the window).
    pub fn green_at(&self, at: CellCoord) -> f32 {
        self.texel_at(at).map_or(0.0, |t| t.green)
    }

    /// Amber persistence at world cell `at` (0 outside the window).
    pub fn amber_at(&self, at: CellCoord) -> f32 {
        self.texel_at(at).map_or(0.0, |t| t.amber)
    }

    /// Darken every cell and drop every pending echo.
    pub fn clear(&mut self) {
        self.texels.fill(PhosphorTexel::DARK);
        self.peak = 0.0;
    }

    /// Move the window like [`WaveGrid::scroll_to`]: cells that stay keep their
    /// glow, cells that enter start dark.
    pub fn scroll_to(&mut self, new_origin: CellCoord) {
        let d = new_origin.0 - self.origin.0;
        self.origin = new_origin;
        let n = self.n as i32;
        if d.x.abs() >= n || d.y.abs() >= n {
            self.clear();
            return;
        }
        let new_cols = if d.x > 0 { (n - d.x)..n } else { 0..-d.x };
        let new_rows = if d.y > 0 { (n - d.y)..n } else { 0..-d.y };
        let o = new_origin.0;
        for lx in new_cols {
            for ly in 0..n {
                let i = CellCoord::new(o.x + lx, o.y + ly).toroidal_index(self.n as u32);
                self.texels[i] = PhosphorTexel::DARK;
            }
        }
        for ly in new_rows {
            for lx in 0..n {
                let i = CellCoord::new(o.x + lx, o.y + ly).toroidal_index(self.n as u32);
                self.texels[i] = PhosphorTexel::DARK;
            }
        }
    }

    /// Advance one display frame (serial, canonical).
    ///
    /// # Panics
    /// If a slice is not `n * n` long, or `params` describes another window
    /// (`grid_size` / `window_origin`).
    pub fn update(&mut self, input: PhosphorInput<'_>, params: &PhosphorParams) {
        self.check(&input, params);
        let n = self.n;
        let origin = self.origin;
        let mut peak = 0.0f32;
        for (y, row) in self.texels.chunks_exact_mut(n).enumerate() {
            peak = peak.max(update_row(n, origin, y, row, &input, params));
        }
        self.peak = peak;
    }

    /// [`PhosphorGrid::update`] split by rows across the current rayon pool.
    /// Bit-identical to `update` for any thread count (every cell depends only
    /// on its own texel and the inputs).
    #[cfg(feature = "rayon")]
    pub fn update_par(&mut self, input: PhosphorInput<'_>, params: &PhosphorParams) {
        use rayon::prelude::*;
        /// Rows per rayon task.
        const ROWS_PER_TASK: usize = 16;
        self.check(&input, params);
        let n = self.n;
        let origin = self.origin;
        self.peak = self
            .texels
            .par_chunks_mut(n * ROWS_PER_TASK)
            .enumerate()
            .map(|(chunk, rows)| {
                let mut peak = 0.0f32;
                for (r, row) in rows.chunks_exact_mut(n).enumerate() {
                    let y = chunk * ROWS_PER_TASK + r;
                    peak = peak.max(update_row(n, origin, y, row, &input, params));
                }
                peak
            })
            .reduce(|| 0.0, f32::max);
    }

    fn check(&self, input: &PhosphorInput<'_>, params: &PhosphorParams) {
        let n = self.n;
        let len = n * n;
        assert_eq!(input.envelope.len(), len, "envelope size");
        assert_eq!(input.material.len(), len, "material size");
        if let Some(g) = input.ghost {
            assert_eq!(g.len(), len, "ghost size");
        }
        assert_eq!(
            params.grid_size as usize, n,
            "params for another window size"
        );
        assert_eq!(
            params.window_origin, self.origin.0,
            "params for another window origin"
        );
    }

    /// [`PhosphorGrid::update`] from `wave`'s envelope and materials.
    ///
    /// # Panics
    /// If `wave` is another window (size or origin) than this grid.
    pub fn update_from_wave(
        &mut self,
        wave: &WaveGrid,
        ghost: Option<&[f32]>,
        params: &PhosphorParams,
    ) {
        assert_eq!(wave.n() as usize, self.n, "wave window size");
        assert_eq!(wave.origin(), self.origin, "wave window origin");
        self.update(
            PhosphorInput {
                envelope: wave.envelope(),
                material: wave.material(),
                ghost,
            },
            params,
        );
    }

    /// [`PhosphorGrid::update_par`] from `wave`'s envelope and materials.
    ///
    /// # Panics
    /// If `wave` is another window (size or origin) than this grid.
    #[cfg(feature = "rayon")]
    pub fn update_from_wave_par(
        &mut self,
        wave: &WaveGrid,
        ghost: Option<&[f32]>,
        params: &PhosphorParams,
    ) {
        assert_eq!(wave.n() as usize, self.n, "wave window size");
        assert_eq!(wave.origin(), self.origin, "wave window origin");
        self.update_par(
            PhosphorInput {
                envelope: wave.envelope(),
                material: wave.material(),
                ghost,
            },
            params,
        );
    }
}

/// One storage row `y` of [`PhosphorGrid::update`]; returns the row's max of
/// `green`, `amber` and `pending`.
fn update_row(
    n: usize,
    origin: CellCoord,
    y: usize,
    row: &mut [PhosphorTexel],
    input: &PhosphorInput<'_>,
    params: &PhosphorParams,
) -> f32 {
    let ni = n as i32;
    let o = origin.0;
    let mat = input.material;
    let ys = if y == 0 { n - 1 } else { y - 1 };
    let yn = if y + 1 == n { 0 } else { y + 1 };
    let wy = o.y + (y as i32 - o.y).rem_euclid(ni);
    let mut peak = 0.0f32;
    for (x, texel) in row.iter_mut().enumerate() {
        let xw = if x == 0 { n - 1 } else { x - 1 };
        let xe = if x + 1 == n { 0 } else { x + 1 };
        let i = y * n + x;
        let wx = o.x + (x as i32 - o.x).rem_euclid(ni);
        let neighbours = [
            mat[y * n + xw],
            mat[y * n + xe],
            mat[ys * n + x],
            mat[yn * n + x],
        ];
        let ghost = input.ghost.map_or(0.0, |g| g[i]);
        let t = phosphor_cell(
            params,
            mat[i],
            neighbours,
            CellCoord::new(wx, wy),
            input.envelope[i],
            ghost,
            *texel,
        );
        peak = peak.max(t.green).max(t.amber).max(t.pending);
        *texel = t;
    }
    peak
}

#[cfg(test)]
mod tests;

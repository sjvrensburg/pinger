//! CPU reference model of the CRT phosphor: wave envelope in, persistence out.
//!
//! This is the canonical display model. `assets/shaders/phosphor_display.wgsl`
//! (P1-05) ports [`phosphor_cell`] literally, the GPU parity test (P1-09)
//! compares against it, and the CPU wave backend (P1-12) runs it for the
//! software scope raster (P1-13).
//!
//! # The model (P1-16)
//!
//! A wall glows for a **fixed lifetime** after the **first arrival of each
//! ping**, then goes dark:
//!
//! * **Fixed lifetime.** A strike sets the texel's `peak` and restarts its
//!   `age`; the shown glow is `peak * (1 - age / lifetime)`, so it reaches
//!   exactly 0 at `age = lifetime`, whatever its brightness and whatever the
//!   sound speed. `lifetime = glow_lifetime_s * phosphor_hold` of the cell's
//!   decay slot (metal lingers, silt is short).
//! * **First arrival per ping.** A cell is *armed* by a ping once that ping's
//!   front has (nearly) reached it: `front_m + arm_lead_m >= distance`, the
//!   front measured in metres from the substeps since the ping's emission
//!   centre ([`PingFront`]), so it does not depend on the sound speed. While
//!   armed it follows the rising first arrival: every return above the
//!   highest one since arming (`arm_peak`) is a rising strike. Once the
//!   return has stayed below `lock_fraction * arm_peak` for `lock_after_m`
//!   metres of wave travel (and `arm_peak` was visible, above
//!   `lock_min_peak`), the cell *locks* and ignores its input until a newer
//!   ping arms it. Reverberation therefore never relights a cell, and a new
//!   ping re-arms cells only as its own front passes them.
//!
//! Before P1-16 the glow decayed exponentially per second and every return
//! (reverb included) could relight it; reverb lasts a fixed *distance*, so the
//! glow outlived a ping by a time that scaled with `1 / c`, and bright returns
//! outlived dim ones.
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
//!   current [`WaveTiming`] and a [`PhosphorFrame`] (frame time, substeps run,
//!   listener, window, and the [`PingFront`]s of the newest pings).
//!
//! The state is one [`PhosphorTexel`] per cell, in toroidal storage order like
//! the `WaveGrid` buffers (`CellCoord::toroidal_index(n)`, ADR 0003); on the
//! GPU it is the WGSL struct of the same name, 8 words. Only `green` and
//! `amber` are displayed (the shader also copies them into a display texture);
//! the rest is the lifetime and first-arrival bookkeeping.
//!
//! # Per-frame coefficients ([`PhosphorParams::build`])
//!
//! Transcendentals and divisions stay out of the per-cell kernel. For each of
//! the 8 palette slots `s` (5 materials, padded like [`crate::gpu::GpuPalette`]):
//! ```text
//! reflection   = palette[s].reflection                          (0 for padding slots)
//! lifetime     = glow_lifetime_s * palette[s].phosphor_hold     (0 if hold <= 0)
//! inv_lifetime = 1 / lifetime                                   (0 if lifetime is 0)
//! decay_amber  = amber_decay_per_s ^ (dt / palette[s].phosphor_hold)
//! ```
//! The amber power is evaluated in `f64` with only `+ - * /` and exact
//! power-of-two scaling ([`frame_decay`]), then rounded to `f32`, so every
//! platform gets the same bits. A slot with `phosphor_hold <= 0` (the padding
//! slots) is dark at once; `dt <= 0` gives an amber factor of 1.
//!
//! Per frame: `frame_travel_m = substeps * courant * CELL_SIZE_M` (how far
//! sound travelled during the frame's substeps; 0 while paused), and for each
//! of the newest [`PHOSPHOR_PINGS`] pings, newest first, a [`PhosphorPing`]:
//! ```text
//! cell     = CellCoord::from_world(origin)                   (the ping's origin cell)
//! reach    = front_m + arm_lead_m                            (f64)
//! reach_sq = reach < 0 ? -1 : min(floor((reach / CELL_SIZE_M)^2), i32::MAX)
//! ```
//!
//! # Per-cell update ([`phosphor_cell`])
//!
//! Neighbours of storage cell `(x, y)` are `W = x-1`, `E = x+1`, `S = y-1`,
//! `N = y+1`, wrapped mod `n`, exactly as in `fdtd.rs`. A cell is solid if
//! `density >= solid_density_min` (128). `slot(c) = c.material & 7`. `prev` is
//! the texel from the last frame. Floats are `f32`, `ping` and `locked` `u32`,
//! distances `i32`:
//! ```text
//! solid cell:  out = DARK (every field 0)
//! water cell:
//!   edge = NONE; best_r = -1.0
//!   for j in [W, E, S, N]:
//!       if solid(j) { s = slot(j); if slots[s].reflection > best_r { edge = s; best_r = slots[s].reflection } }
//!   if edge != NONE { gain = edge_gain * slots[edge].reflection; d = edge }
//!   else            { gain = water_gain;                         d = slot(i) }
//!   ret = env * gain
//!   if !(ret >= MIN_RETURN) { ret = 0.0 }
//!   ghost = ghost_in * amber_gain
//!   amber = max(prev.amber * slots[d].decay_amber, ghost)
//!   delayed = echo_delayed_reveal != 0 && edge != NONE
//!   life = slots[d].lifetime; inv = slots[d].inv_lifetime
//!   // 1. Age the glow.
//!   peak = prev.peak; age = prev.age + dt
//!   if !delayed { age = max(age, 0.0) }
//!   if !(peak > 0.0) || age >= life { peak = 0.0; age = 0.0 }
//!   // 2. Arm: the newest ping whose front has reached the cell.
//!   ping = prev.ping; arm_peak = prev.arm_peak; quiet_m = prev.quiet_m; locked = prev.locked
//!   for k in 0..min(ping_count, 8):
//!       dx = clamp(wx - pings[k].cell.x, -32767, 32767)   (wrapping i32 subtraction)
//!       dy = clamp(wy - pings[k].cell.y, -32767, 32767)
//!       if dx * dx + dy * dy <= pings[k].reach_sq:
//!           id = pings[k].id
//!           if id != 0 && id != ping { ping = id; arm_peak = 0.0; quiet_m = 0.0; locked = 0 }
//!           break
//!   // 3. Follow the first arrival.
//!   if ping != 0 && locked == 0:
//!       if ret > arm_peak:
//!           arm_peak = ret; quiet_m = 0.0
//!           shown = age < 0.0 ? peak : peak * ((life - age) * inv)
//!           if ret > shown { peak = ret; age = delayed ? -echo_delay(i) : 0.0 }
//!       else if ret >= lock_fraction * arm_peak:
//!           quiet_m = 0.0
//!       else:
//!           quiet_m = quiet_m + frame_travel_m
//!           if arm_peak > lock_min_peak && quiet_m >= lock_after_m { locked = 1 }
//!   // 4. Display.
//!   green = age < 0.0 ? 0.0 : peak * ((life - age) * inv)
//!   out = (green, amber, peak, age, arm_peak, ping, quiet_m, locked)
//! echo_delay(i):   (wx, wy: world cell of storage cell i)
//!   cx = ((wx as f32) + 0.5) * CELL_SIZE_M;  cy likewise
//!   dx = cx - listener_pos.x;  dy = cy - listener_pos.y
//!   echo_delay = sqrt(dx * dx + dy * dy) / sound_speed_mps
//! ```
//! `MIN_RETURN` ([`MIN_RETURN`], `1e-20`) drops returns far below anything
//! visible, so no decision ever depends on a subnormal (GPUs may flush those
//! to zero). `max` is only ever applied to finite values here, so Rust's
//! `f32::max` and WGSL's `max` agree. The arming test is integer arithmetic,
//! and no float expression has the `a * b + c` shape a GPU may fuse into an
//! FMA, so with `echo_delayed_reveal` off the GPU update is bit-exact for
//! identical inputs. `echo_delay` uses `sqrt` and `/`, which need not be
//! correctly rounded on the GPU, so P1-09 checks that path within a tolerance.
//!
//! # Decisions (see `docs/design/open-questions.md`)
//!
//! * **A strike raises the glow, never lowers it.** A rising strike (above
//!   `arm_peak`) restarts the lifetime only if it is brighter than what the
//!   cell shows now. So a new ping's weak return (a Sweep's back lobe, say)
//!   does not wipe out a brighter glow from the last ping, and the old glow
//!   simply runs out. Every glow still goes dark exactly `lifetime` after the
//!   strike that set it.
//! * **The lock waits `lock_after_m`.** The envelope is the max of `|p|` over a
//!   frame's substeps, which at one or two substeps per frame still dips at the
//!   pressure's zero crossings. Locking on the first dip would cut a Ricker's
//!   main lobe off after its side lobe; the return must stay low for a
//!   distance (speed-independent) first.
//! * **Unarmed cells ignore their input.** A cell no ping has reached since it
//!   entered the window (`ping == 0`) shows nothing. Only pings arm cells (the
//!   ping record in the game, P1-16); sounds that are not pings (creature
//!   calls, later) do not light the scope unless they get record entries.
//! * **Pings drop out of the record** when more than [`PHOSPHOR_PINGS`] newer
//!   ones exist. A cell keeps its state when no ping in the record reaches it.
//! * **"Near wall"** is a water cell with a solid 4-neighbour. Its return uses
//!   the strongest reflector among those neighbours (ties: first in W, E, S, N
//!   order), and so does its lifetime: the edge glows and fades like the wall
//!   material, so a metal wreck outlasts the rock around it. Other water cells
//!   use `water_gain` and the hold of their own material slot (normally water;
//!   a sub-threshold rock cell keeps rock's hold, matching how the solver uses
//!   the cell's own absorption).
//! * **Solid cells show nothing** and their texel is held at zero. The lit
//!   outline is the row of water cells along the wall (one cell, 1 m, thick).
//!   A cell that turns solid loses its glow at once.
//! * **Amber** uses the same slot as green (so a ghost contour over metal
//!   lingers like metal), its own gain and its own per-second exponential
//!   decay (ghost contours, P2-10, are not pings). It ignores the near-wall
//!   rule and the first-arrival logic, and it is never delayed.
//! * **`echo_delayed_reveal`** (experiment, off by default): the glow of an edge
//!   cell appears only once the echo has had time to travel from the cell back
//!   to the listener (`dist / c`, `c` read from the [`WaveTiming`] passed in each
//!   frame, never cached; ADR 0004). A strike starts at the negative age
//!   `-dist / c` and nothing is shown while the age is negative; a rising
//!   strike restarts the wait, so the glow appears `dist / c` after the first
//!   arrival's *peak*, then lives its full lifetime. Open-water cells (the
//!   outgoing wavefront) are never delayed. Turning the flag off shows every
//!   waiting strike on the next frame.
//! * Persistence is linear and unbounded; the CRT composite (P1-07) maps it to
//!   screen brightness.
//!
//! # Frame-rate independence
//!
//! Ages advance by `dt` per frame and the glow is a function of the age, so a
//! glow goes dark at the first frame at or after `lifetime` seconds past its
//! strike, at any frame rate. The envelope is sampled per frame, so a strike
//! is seen at the *end* of the frame it happened in: the dark frame moves by
//! at most one frame. `lock_after_m` is counted in metres of wave travel, so
//! frames without substeps (paused, or display rates above the substep rate)
//! never lock a cell.
//!
//! # Skipping updates
//!
//! [`PhosphorGrid::is_idle`] says when an update with a zero envelope and no
//! ghost input would change nothing a viewer can see: no glow, no waiting
//! strike, no amber, and no unlocked cell that a quiet frame could lock. The
//! only state such an update could still change is the arming (a front
//! passing a dark cell), and re-arming is recomputed from the ping record on
//! every update, so skipping it is exact as long as the arming ping is still
//! in the record when updates resume.

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Vec2};
use pinger_core::units::CELL_SIZE_M;
use pinger_core::{Cell, CellCoord, MaterialPalette};
use serde::{Deserialize, Serialize};

use crate::fdtd::WaveGrid;
use crate::gpu::{PALETTE_SLOTS, palette_slot, solid_density_min};
use crate::timing::WaveTiming;

/// Pings the phosphor tracks (the newest; [`PhosphorParams::pings`]).
pub const PHOSPHOR_PINGS: usize = 8;

/// Returns below this are treated as 0: far below anything visible, and above
/// the subnormal range, so CPU and GPU (which may flush subnormals) agree.
pub const MIN_RETURN: f32 = 1.0e-20;

/// Tunables of the phosphor model (`assets/tuning/phosphor.ron`).
///
/// Brightness is in envelope units times a gain: the CRT composite (P1-07)
/// maps it to the screen. Distances are in metres (ADR 0004).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhosphorTuning {
    /// Gain of the open-water return (the outgoing wavefront). The GDD's 0.35.
    pub water_gain: f32,
    /// Gain of a wall return, multiplied by the wall material's `reflection`.
    pub edge_gain: f32,
    /// Seconds a green glow lives after the strike that set it, at
    /// `phosphor_hold` 1 (scaled by each material's hold). It fades linearly
    /// to exactly 0. `0` shows nothing.
    pub glow_lifetime_s: f32,
    /// Metres ahead of a ping's front (its emission centre) at which the ping
    /// arms a cell: covers the wavelet's leading half and a Sweep's array.
    pub arm_lead_m: f32,
    /// An armed cell locks once its return stays below this share of the
    /// highest return since arming (`0..=1`; 0 never locks).
    pub lock_fraction: f32,
    /// ... for this many metres of wave travel.
    pub lock_after_m: f32,
    /// Only a first arrival above this (a visible one) locks the cell; below
    /// it, the cell keeps waiting for a brighter return (a wall lit only by a
    /// reflection).
    pub lock_min_peak: f32,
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
        // P1-16 (after the M1 playtest, P1-11): a short, fixed glow per ping;
        // darkness between pings is the point. Amber decays to ~0.20 per
        // second. Edge gain makes a rock wall (R 0.92) ~8x brighter than the
        // water it borders.
        Self {
            water_gain: 0.35,
            edge_gain: 3.0,
            glow_lifetime_s: 1.5,
            arm_lead_m: 8.0,
            lock_fraction: 0.5,
            lock_after_m: 6.0,
            lock_min_peak: 0.02,
            amber_gain: 1.0,
            amber_decay_per_s: 0.2,
            echo_delayed_reveal: false,
        }
    }
}

impl PhosphorTuning {
    /// Reject values the display cannot run with: gains, the lifetime and the
    /// distances must be finite and non-negative, `lock_fraction` in `[0, 1]`,
    /// the amber decay in `(0, 1]`.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("water_gain", self.water_gain),
            ("edge_gain", self.edge_gain),
            ("amber_gain", self.amber_gain),
            ("glow_lifetime_s", self.glow_lifetime_s),
            ("arm_lead_m", self.arm_lead_m),
            ("lock_after_m", self.lock_after_m),
            ("lock_min_peak", self.lock_min_peak),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{name} {v} must be finite and >= 0"));
            }
        }
        if !(0.0..=1.0).contains(&self.lock_fraction) {
            return Err(format!(
                "lock_fraction {} must be in [0, 1]",
                self.lock_fraction
            ));
        }
        let decay = self.amber_decay_per_s;
        if !(decay > 0.0 && decay <= 1.0) {
            return Err(format!("amber_decay_per_s {decay} must be in (0, 1]"));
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
///     lifetime: f32,      // offset  4
///     inv_lifetime: f32,  // offset  8
///     decay_amber: f32,   // offset 12
/// }                       // size 16 (uniform array stride 16)
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct PhosphorSlot {
    /// The material's reflection `R`; picks the strongest wall at an edge and
    /// scales its return (`edge_gain * R`).
    pub reflection: f32,
    /// Seconds a green glow lives: `glow_lifetime_s * hold` (0: dark at once).
    pub lifetime: f32,
    /// `1 / lifetime` (0 when `lifetime` is 0).
    pub inv_lifetime: f32,
    /// Amber multiplier for this frame: `amber_decay_per_s ^ (dt / hold)`.
    pub decay_amber: f32,
}

/// One recent ping as the phosphor sees it this frame (WGSL twin
/// `PhosphorPing`, in `phosphor_display.wgsl`):
/// ```wgsl
/// struct PhosphorPing {
///     cell: vec2<i32>,  // offset  0, the ping's origin cell
///     reach_sq: i32,    // offset  8, cells within sqrt(reach_sq) are armed (-1: none)
///     id: u32,          // offset 12, never 0
/// }                     // size 16
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Pod, Zeroable)]
pub struct PhosphorPing {
    /// World cell of the ping's origin.
    pub cell: IVec2,
    /// Squared arming radius in cells (`-1`: arms nothing yet).
    pub reach_sq: i32,
    /// The ping's id (non-zero; 0 marks an unarmed texel).
    pub id: u32,
}

impl PhosphorPing {
    /// The GPU form of `front` with the arming lead `arm_lead_m` (see the
    /// [module docs](self#per-frame-coefficients-phosphorparamsbuild)).
    pub fn new(front: &PingFront, arm_lead_m: f32) -> Self {
        let reach = f64::from(front.front_m) + f64::from(arm_lead_m);
        let reach_sq = if reach < 0.0 || reach.is_nan() {
            -1
        } else {
            let r = reach / f64::from(CELL_SIZE_M);
            (r * r).floor().min(f64::from(i32::MAX)) as i32
        };
        Self {
            cell: CellCoord::from_world(front.origin).0,
            reach_sq,
            id: front.id,
        }
    }
}

/// How far one recent ping's front has travelled this frame. The game keeps
/// the record of recent pings (gameplay state); this is its per-frame view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PingFront {
    /// The ping's id: non-zero, newer pings get other ids.
    pub id: u32,
    /// Firing position, world metres.
    pub origin: Vec2,
    /// Distance the front has travelled from the emission centre, metres
    /// (negative before the centre).
    pub front_m: f32,
}

impl PingFront {
    /// The front at the end of a frame whose last substep is
    /// `frame_end_substep - 1`, for a ping centred on substep
    /// `centre_substep` ([`crate::waveform::PingSchedule::centre_substep`]):
    /// `(frame_end_substep - centre_substep) * courant * CELL_SIZE_M`. In
    /// metres, so it does not depend on the sound speed; build it every frame
    /// (ADR 0004).
    pub fn at(
        id: u32,
        origin: Vec2,
        centre_substep: f64,
        frame_end_substep: u64,
        timing: &WaveTiming,
    ) -> Self {
        let substeps = frame_end_substep as f64 - centre_substep;
        Self {
            id,
            origin,
            front_m: (substeps * f64::from(timing.courant) * f64::from(CELL_SIZE_M)) as f32,
        }
    }
}

/// The per-frame values [`PhosphorParams::build`] needs besides the tunables.
#[derive(Debug, Clone, Copy)]
pub struct PhosphorFrame<'a> {
    /// Seconds since the last phosphor frame (0 while paused).
    pub dt: f32,
    /// FDTD substeps the frame's envelope covers (0 while paused).
    pub substeps: u32,
    /// Where echoes are heard (the sub's hydrophone), world metres.
    pub listener_pos: Vec2,
    /// World cell of the window's logical (0, 0) corner.
    pub window_origin: CellCoord,
    /// Window side `n` in cells.
    pub grid_size: u32,
    /// The newest pings, **newest first**; only the first [`PHOSPHOR_PINGS`]
    /// are used.
    pub pings: &'a [PingFront],
}

/// Everything one phosphor frame needs (a uniform), rebuilt every frame by
/// [`PhosphorParams::build`].
///
/// WGSL twin (in `assets/shaders/phosphor_display.wgsl`):
/// ```wgsl
/// struct PhosphorParams {
///     slots: array<PhosphorSlot, 8>,  // offset   0, stride 16
///     pings: array<PhosphorPing, 8>,  // offset 128, stride 16, newest first
///     listener_pos: vec2<f32>,        // offset 256, world metres
///     window_origin: vec2<i32>,       // offset 264
///     grid_size: u32,                 // offset 272
///     solid_density_min: u32,         // offset 276
///     water_gain: f32,                // offset 280
///     edge_gain: f32,                 // offset 284
///     amber_gain: f32,                // offset 288
///     dt: f32,                        // offset 292
///     sound_speed_mps: f32,           // offset 296
///     echo_delayed_reveal: u32,       // offset 300
///     ping_count: u32,                // offset 304
///     lock_fraction: f32,             // offset 308
///     lock_after_m: f32,              // offset 312
///     lock_min_peak: f32,             // offset 316
///     frame_travel_m: f32,            // offset 320
///     _pad0: u32,                     // offset 324
///     _pad1: u32,                     // offset 328
///     _pad2: u32,                     // offset 332
/// }                                   // size 336
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct PhosphorParams {
    /// Slot `i` holds `MaterialId` `i`; slots 5..8 are zero (dark at once).
    pub slots: [PhosphorSlot; PALETTE_SLOTS],
    /// The newest pings, newest first; `ping_count` of them are valid.
    pub pings: [PhosphorPing; PHOSPHOR_PINGS],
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
    /// Wall return gain (times the wall's reflection).
    pub edge_gain: f32,
    /// Ghost (amber) input gain.
    pub amber_gain: f32,
    /// Seconds since the last phosphor frame.
    pub dt: f32,
    /// Game sound speed this frame (from [`WaveTiming`], never cached).
    pub sound_speed_mps: f32,
    /// `1` enables `echo_delayed_reveal`, `0` disables it.
    pub echo_delayed_reveal: u32,
    /// Valid entries of `pings`.
    pub ping_count: u32,
    /// See [`PhosphorTuning::lock_fraction`].
    pub lock_fraction: f32,
    /// See [`PhosphorTuning::lock_after_m`].
    pub lock_after_m: f32,
    /// See [`PhosphorTuning::lock_min_peak`].
    pub lock_min_peak: f32,
    /// Metres sound travelled during this frame's substeps.
    pub frame_travel_m: f32,
    /// Padding to a 16-byte multiple.
    pub _pad: [u32; 3],
}

impl PhosphorParams {
    /// Build this frame's parameters. Call it every frame: `dt`, the
    /// substeps, the ping fronts and the sound speed change, and nothing
    /// derived from them may be cached (ADR 0004).
    pub fn build(
        tuning: &PhosphorTuning,
        palette: &MaterialPalette,
        timing: &WaveTiming,
        frame: &PhosphorFrame<'_>,
    ) -> Self {
        let mut slots = [PhosphorSlot::default(); PALETTE_SLOTS];
        for (slot, m) in slots.iter_mut().zip(palette.entries.iter()) {
            let lifetime = if m.phosphor_hold.is_finite() && m.phosphor_hold > 0.0 {
                tuning.glow_lifetime_s * m.phosphor_hold
            } else {
                0.0
            };
            *slot = PhosphorSlot {
                reflection: m.reflection,
                lifetime,
                inv_lifetime: if lifetime > 0.0 { 1.0 / lifetime } else { 0.0 },
                decay_amber: frame_decay(tuning.amber_decay_per_s, frame.dt, m.phosphor_hold),
            };
        }
        let mut pings = [PhosphorPing::default(); PHOSPHOR_PINGS];
        let count = frame.pings.len().min(PHOSPHOR_PINGS);
        for (out, front) in pings.iter_mut().zip(frame.pings) {
            *out = PhosphorPing::new(front, tuning.arm_lead_m);
        }
        Self {
            slots,
            pings,
            listener_pos: frame.listener_pos,
            window_origin: frame.window_origin.0,
            grid_size: frame.grid_size,
            solid_density_min: u32::from(solid_density_min()),
            water_gain: tuning.water_gain,
            edge_gain: tuning.edge_gain,
            amber_gain: tuning.amber_gain,
            dt: frame.dt,
            sound_speed_mps: timing.sound_speed_mps,
            echo_delayed_reveal: u32::from(tuning.echo_delayed_reveal),
            ping_count: count as u32,
            lock_fraction: tuning.lock_fraction,
            lock_after_m: tuning.lock_after_m,
            lock_min_peak: tuning.lock_min_peak,
            frame_travel_m: frame.substeps as f32 * timing.courant * CELL_SIZE_M,
            _pad: [0; 3],
        }
    }
}

/// One cell's phosphor state; the WGSL struct `PhosphorTexel` (8 words, in
/// this order) on the GPU.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct PhosphorTexel {
    /// Displayed primary (green) persistence.
    pub green: f32,
    /// Displayed ghost (amber) persistence.
    pub amber: f32,
    /// Brightness of the strike the green glow fades from (0: no glow).
    pub peak: f32,
    /// Seconds since that strike; negative while an `echo_delayed_reveal`
    /// strike waits to be shown.
    pub age: f32,
    /// Highest return since the cell was armed.
    pub arm_peak: f32,
    /// Id of the ping that armed the cell (0: none yet).
    pub ping: u32,
    /// Metres of wave travel the return has stayed below the lock threshold.
    pub quiet_m: f32,
    /// `1` once the cell ignores input until a newer ping arms it.
    pub locked: u32,
}

impl PhosphorTexel {
    /// No glow, never armed.
    pub const DARK: Self = Self {
        green: 0.0,
        amber: 0.0,
        peak: 0.0,
        age: 0.0,
        arm_peak: 0.0,
        ping: 0,
        quiet_m: 0.0,
        locked: 0,
    };

    /// The same texel with no glow (green, amber, strike) but its arming kept.
    pub fn without_glow(self) -> Self {
        Self {
            green: 0.0,
            amber: 0.0,
            peak: 0.0,
            age: 0.0,
            ..self
        }
    }

    /// Whether a quiet frame (zero return) could still lock this cell.
    pub fn may_lock(&self, lock_min_peak: f32) -> bool {
        self.ping != 0 && self.locked == 0 && self.arm_peak > lock_min_peak
    }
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

/// The id of the newest ping in `params` whose front has reached world cell
/// `at` (see the [module docs](self)), if any.
#[inline]
pub fn arming_ping(params: &PhosphorParams, at: CellCoord) -> Option<u32> {
    let count = (params.ping_count as usize).min(PHOSPHOR_PINGS);
    params.pings[..count].iter().find_map(|p| {
        let dx = at.0.x.wrapping_sub(p.cell.x).clamp(-32767, 32767);
        let dy = at.0.y.wrapping_sub(p.cell.y).clamp(-32767, 32767);
        (dx * dx + dy * dy <= p.reach_sq).then_some(p.id)
    })
}

/// The green glow `peak` shows at `age` in `slot` (0 at and after the
/// lifetime; the caller handles negative ages).
#[inline]
fn glow(peak: f32, age: f32, slot: &PhosphorSlot) -> f32 {
    peak * ((slot.lifetime - age) * slot.inv_lifetime)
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
        Some(s) => (params.edge_gain * params.slots[s].reflection, s),
        None => (params.water_gain, palette_slot(cell.material)),
    };
    let mut ret = env * gain;
    // `!(ret >= MIN_RETURN)` in the WGSL (NaN included).
    if ret.is_nan() || ret < MIN_RETURN {
        ret = 0.0;
    }
    let ghost = ghost_in * params.amber_gain;
    let slot = &params.slots[d];
    let amber = (prev.amber * slot.decay_amber).max(ghost);
    let delayed = params.echo_delayed_reveal != 0 && edge.is_some();

    // 1. Age the glow.
    let mut peak = prev.peak;
    let mut age = prev.age + params.dt;
    if !delayed {
        age = age.max(0.0);
    }
    // `!(peak > 0.0) || ...` in the WGSL (NaN included).
    if peak.is_nan() || peak <= 0.0 || age >= slot.lifetime {
        peak = 0.0;
        age = 0.0;
    }

    // 2. Arm.
    let mut ping = prev.ping;
    let mut arm_peak = prev.arm_peak;
    let mut quiet_m = prev.quiet_m;
    let mut locked = prev.locked;
    if let Some(id) = arming_ping(params, at)
        && id != 0
        && id != ping
    {
        ping = id;
        arm_peak = 0.0;
        quiet_m = 0.0;
        locked = 0;
    }

    // 3. Follow the first arrival.
    if ping != 0 && locked == 0 {
        if ret > arm_peak {
            arm_peak = ret;
            quiet_m = 0.0;
            let shown = if age < 0.0 {
                peak
            } else {
                glow(peak, age, slot)
            };
            if ret > shown {
                peak = ret;
                age = if delayed {
                    -echo_delay(params, at)
                } else {
                    0.0
                };
            }
        } else if ret >= params.lock_fraction * arm_peak {
            quiet_m = 0.0;
        } else {
            quiet_m += params.frame_travel_m;
            if arm_peak > params.lock_min_peak && quiet_m >= params.lock_after_m {
                locked = 1;
            }
        }
    }

    // 4. Display.
    let green = if age < 0.0 {
        0.0
    } else {
        glow(peak, age, slot)
    };
    PhosphorTexel {
        green,
        amber,
        peak,
        age,
        arm_peak,
        ping,
        quiet_m,
        locked,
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
    /// Max of `green`, `amber` and `peak` over every texel after the last
    /// update (an upper bound after scrolling, which only darkens).
    peak: f32,
    /// Some texel could still lock on a quiet frame after the last update
    /// ([`PhosphorTexel::may_lock`]; an upper bound after scrolling).
    may_lock: bool,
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
            may_lock: false,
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

    /// Max of `green`, `amber` and `peak` (the strike brightness, also of a
    /// strike still waiting under `echo_delayed_reveal`) over every texel
    /// after the last [`PhosphorGrid::update`] (0 after
    /// [`PhosphorGrid::clear`]; an upper bound after
    /// [`PhosphorGrid::scroll_to`]). `0` means nothing glows or waits to.
    pub fn peak(&self) -> f32 {
        self.peak
    }

    /// Whether an update with a zero envelope and no ghost input would change
    /// nothing a viewer can see, so a caller may skip it (the headless CPU
    /// backend, P1-12, does): nothing glows ([`PhosphorGrid::peak`] is 0) and
    /// no texel could lock on a quiet frame. See the
    /// [module docs](self#skipping-updates).
    pub fn is_idle(&self) -> bool {
        self.peak == 0.0 && !self.may_lock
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

    /// Darken every cell, drop every waiting echo and forget every arming.
    pub fn clear(&mut self) {
        self.texels.fill(PhosphorTexel::DARK);
        self.peak = 0.0;
        self.may_lock = false;
    }

    /// Darken every cell (green, amber, strikes) but keep the arming and the
    /// locks, so the reverberation still cannot relight a locked cell
    /// ([`PhosphorTexel::without_glow`]). The CPU backend's flush.
    pub fn clear_glow(&mut self) {
        for t in &mut self.texels {
            *t = t.without_glow();
        }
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
        let mut sum = RowSummary::default();
        for (y, row) in self.texels.chunks_exact_mut(n).enumerate() {
            sum = sum.merge(update_row(n, origin, y, row, &input, params));
        }
        (self.peak, self.may_lock) = (sum.peak, sum.may_lock);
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
        let sum = self
            .texels
            .par_chunks_mut(n * ROWS_PER_TASK)
            .enumerate()
            .map(|(chunk, rows)| {
                let mut sum = RowSummary::default();
                for (r, row) in rows.chunks_exact_mut(n).enumerate() {
                    let y = chunk * ROWS_PER_TASK + r;
                    sum = sum.merge(update_row(n, origin, y, row, &input, params));
                }
                sum
            })
            .reduce(RowSummary::default, RowSummary::merge);
        (self.peak, self.may_lock) = (sum.peak, sum.may_lock);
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

/// What [`update_row`] reports about a row.
#[derive(Debug, Clone, Copy, Default)]
struct RowSummary {
    /// Max of `green`, `amber` and `peak`.
    peak: f32,
    /// Some texel may still lock on a quiet frame.
    may_lock: bool,
}

impl RowSummary {
    fn merge(self, o: Self) -> Self {
        Self {
            peak: self.peak.max(o.peak),
            may_lock: self.may_lock || o.may_lock,
        }
    }
}

/// One storage row `y` of [`PhosphorGrid::update`].
fn update_row(
    n: usize,
    origin: CellCoord,
    y: usize,
    row: &mut [PhosphorTexel],
    input: &PhosphorInput<'_>,
    params: &PhosphorParams,
) -> RowSummary {
    let ni = n as i32;
    let o = origin.0;
    let mat = input.material;
    let ys = if y == 0 { n - 1 } else { y - 1 };
    let yn = if y + 1 == n { 0 } else { y + 1 };
    let wy = o.y + (y as i32 - o.y).rem_euclid(ni);
    let mut sum = RowSummary::default();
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
        sum.peak = sum.peak.max(t.green).max(t.amber).max(t.peak);
        sum.may_lock |= t.may_lock(params.lock_min_peak);
        *texel = t;
    }
    sum
}

#[cfg(test)]
mod tests;

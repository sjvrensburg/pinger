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
//! * the two **ghost slices** for the amber channel (ghost contours, P2-10,
//!   [`crate::ghost`]), when the trench streams them,
//! * a per-frame [`PhosphorParams`] built from the tunables, the palette, the
//!   current [`WaveTiming`] and a [`PhosphorFrame`] (frame time, substeps run,
//!   listener, window, and the [`PingFront`]s of the newest pings).
//!
//! The state is one [`PhosphorTexel`] per cell, in toroidal storage order like
//! the `WaveGrid` buffers (`CellCoord::toroidal_index(n)`, ADR 0003); on the
//! GPU it is the WGSL struct of the same name, 9 words. Only `green` and
//! `amber` are displayed, and `body` says in which colour the green shows
//! (the shader also copies them into a display texture: `r` the green of a
//! wall or of open water, `g` the amber, `b` the green of a creature's
//! outline; [`PhosphorTexel::display`]); the rest is the lifetime and
//! first-arrival bookkeeping.
//!
//! # Per-frame coefficients ([`PhosphorParams::build`])
//!
//! Transcendentals and divisions stay out of the per-cell kernel. For each of
//! the 8 palette slots `s` (5 materials, padded like [`crate::gpu::GpuPalette`]):
//! ```text
//! reflection   = palette[s].reflection                          (0 for padding slots)
//! lifetime     = glow_lifetime_s * palette[s].phosphor_hold     (0 if hold <= 0)
//! inv_lifetime = 1 / lifetime                                   (0 if lifetime is 0)
//! ```
//! A slot with `phosphor_hold <= 0` (the padding slots) is dark at once.
//!
//! The amber channel (ghost contours, [`crate::ghost`]): `amber_intensity`,
//! `ghost_threshold` and the dash patterns come from [`GhostTuning`],
//! `amber_step = amber_intensity * dt / amber_lifetime_s` (0 when `dt <= 0`),
//! and `ghost_origin` / `ghost_size` from [`PhosphorFrame::ghost`]
//! (`ghost_size` 0: no ghost slices, no contours).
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
//! still(c)  = !solid(c) && slots[slot(c)].body != 0 && c.density == 0   (a creature's body, Q253)
//! live(c)   = !solid(c) && slots[slot(c)].body != 0 && c.density > 0    (a swimming body, Q334)
//! opaque(c) = solid(c) || still(c)
//! solid cell:  out = DARK (every field 0)
//! live cell:
//!   ping = as for a still cell
//!   peak = prev.peak; age = max(prev.age + dt, 0.0)
//!   if prev.body == 0 || !(peak > 0.0) || age >= slots[0].lifetime { peak = 0.0; age = 0.0 }
//!   lit = (c.density - 1) as f32 * body_echo
//!   shown = peak * ((slots[0].lifetime - age) * slots[0].inv_lifetime)
//!   trail = lit * body_trail
//!   if trail > shown { peak = trail; age = 0.0; shown = trail }
//!   green = max(lit, shown)
//!   out = (green, 0, peak, age, 0, ping, 0, 1, green > 0.0 ? 1 : 0)
//! still cell:
//!   ping = prev.ping
//!   (arm as in step 2 below: ping = the newest ping that reaches the cell)
//!   out = (0, 0, 0, 0, 0, ping, 0, 1, 0)                 (dark, and locked for that ping)
//! water cell:
//!   edge = NONE; best_r = -1.0
//!   for j in [W, E, S, N]:
//!       if opaque(j) { s = slot(j); if slots[s].reflection > best_r { edge = s; best_r = slots[s].reflection } }
//!   if edge != NONE { gain = edge_gain * slots[edge].reflection; d = edge }
//!   else            { gain = water_gain;                         d = slot(i) }
//!   beside_body = any j in [W, E, S, N] with still(j)                      (Q303)
//!   ret = env * gain
//!   if !(ret >= MIN_RETURN) { ret = 0.0 }
//!   amber = max(prev.amber - amber_step, 0.0)
//!   delayed = echo_delayed_reveal != 0 && edge != NONE
//!   life = slots[d].lifetime; inv = slots[d].inv_lifetime
//!   // 1. Age the glow.
//!   peak = prev.peak; age = prev.age + dt; body = prev.body
//!   if !delayed { age = max(age, 0.0) }
//!   if !(peak > 0.0) || age >= life { peak = 0.0; age = 0.0; body = 0 }
//!   // 2. Arm: the newest ping whose front has reached the cell.
//!   ping = prev.ping; arm_peak = prev.arm_peak; quiet_m = prev.quiet_m; locked = prev.locked
//!   for k in 0..min(ping_count, 8):
//!       dx = clamp(wx - pings[k].cell.x, -32767, 32767)   (wrapping i32 subtraction)
//!       dy = clamp(wy - pings[k].cell.y, -32767, 32767)
//!       if dx * dx + dy * dy <= pings[k].reach_sq:
//!           id = pings[k].id
//!           if id != 0 && id != ping { ping = id; arm_peak = 0.0; quiet_m = 0.0; locked = 0 }
//!           break
//!   // 2b. Ghost contours (amber): a rising first arrival on a contour cell.
//!   if ping != 0 && locked == 0 && ret > arm_peak && env >= ghost_threshold && ghost_contour(i) != 0:
//!       amber = amber_intensity
//!   // 3. Follow the first arrival.
//!   if ping != 0 && locked == 0:
//!       if ret > arm_peak:
//!           arm_peak = ret; quiet_m = 0.0
//!           shown = age < 0.0 ? peak : peak * ((life - age) * inv)
//!           if ret > shown { peak = ret; age = delayed ? -echo_delay(i) : 0.0; body = beside_body ? 1 : 0 }
//!       else if ret >= lock_fraction * arm_peak:
//!           quiet_m = 0.0
//!       else:
//!           quiet_m = quiet_m + frame_travel_m
//!           if arm_peak > lock_min_peak && quiet_m >= lock_after_m { locked = 1 }
//!   // 4. Display.
//!   green = age < 0.0 ? 0.0 : peak * ((life - age) * inv)
//!   out = (green, amber, peak, age, arm_peak, ping, quiet_m, locked, body)
//! echo_delay(i):   (wx, wy: world cell of storage cell i)
//!   cx = ((wx as f32) + 0.5) * CELL_SIZE_M;  cy likewise
//!   dx = cx - listener_pos.x;  dy = cy - listener_pos.y
//!   echo_delay = sqrt(dx * dx + dy * dy) / sound_speed_mps
//! ghost_contour(i): crate::ghost::ghost_contour at the world cell of i (integer only)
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
//! * **Bodies** (Q253). A creature's body is written into the material
//!   window as a *body material* (`MaterialId::is_body`: flesh, a shoal's
//!   fish) over water. The solver never treats it as a wall (it is not
//!   solid), but here it counts as one: the body cell is dark, and the water
//!   cells around it are edge cells that light on a ping's first arrival
//!   with the body material's reflection and hold. So a ping paints a
//!   creature's outline where it was when the front passed, and nothing
//!   shows between pings. Unlike a solid cell, a body cell keeps its arming:
//!   it is locked for the newest ping that reached it, so the water a moving
//!   body uncovers stays dark until the next ping (reverberation cannot
//!   light it).
//! * **A body's outline has its own colour** (Q303). A strike on a water
//!   cell beside a body cell sets the texel's `body` flag, and the flag
//!   lasts as long as that glow (a later strike sets it again from the
//!   neighbours of that moment). The display shows a flagged glow in its own
//!   channel, so a creature's outline is not the colour of a wall, also
//!   after the creature has moved on from where the ping caught it. Beside
//!   both rock and a body the cell is flagged: the creature shows against
//!   the wall it lies along.
//! * **A live body draws itself** (Q334). An outline struck once is a still
//!   picture of something that swims. So a body whose cells carry a density
//!   byte above 0 (never solid: below `solid_density_min`) is not outlined by
//!   its neighbours: byte `1 + e` says how strongly that cell of the body
//!   answers the last ping *now* (`e` 0: dark, 126: full), and the cell shows
//!   `e * body_echo` in the contact colour. Whoever writes the material
//!   window decides the echo each frame and lets it die away; the phosphor
//!   only shows it, and adds the afterglow of a real tube: a cell the body
//!   has moved on from (or stopped answering) fades from `body_trail` of what
//!   it showed, over the water's glow lifetime.
//! * **Amber** (ghost contours, P2-10) shares the green glow's arming: a
//!   contour cell lights only on a rising strike of a ping's first arrival
//!   (the same `ret > arm_peak` test, before the cell locks) whose envelope
//!   reaches `ghost_threshold`. It shows a fixed `amber_intensity` and fades
//!   linearly over `amber_lifetime_s` (one lifetime for every material; the
//!   contour belongs to another slice), and it is never delayed. See
//!   [`crate::ghost`].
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
//! [`PhosphorGrid::is_idle`] says when an update with a zero envelope
//! would change nothing a viewer can see: no glow, no waiting
//! strike, no amber, and no unlocked cell that a quiet frame could lock. The
//! only state such an update could still change is the arming (a front
//! passing a dark cell), and re-arming is recomputed from the ping record on
//! every update, so skipping it is exact as long as the arming ping is still
//! in the record when updates resume.

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, UVec2, Vec2};
use pinger_core::units::CELL_SIZE_M;
use pinger_core::{Cell, CellCoord, MaterialId, MaterialPalette};
use serde::{Deserialize, Serialize};

use crate::fdtd::WaveGrid;
use crate::ghost::{GhostContourParams, GhostInput, GhostTuning, GhostWindow, ghost_contour};
use crate::gpu::{PALETTE_SLOTS, palette_slot, solid_density_min};
use crate::timing::WaveTiming;

/// Pings the phosphor tracks (the newest; [`PhosphorParams::pings`]).
pub const PHOSPHOR_PINGS: usize = 8;

/// Returns below this are treated as 0: far below anything visible, and above
/// the subnormal range, so CPU and GPU (which may flush subnormals) agree.
pub const MIN_RETURN: f32 = 1.0e-20;

/// Strongest echo a live body cell can carry (Q334): density bytes `1..=127`
/// hold the echoes `0..=126`, all below the solid threshold.
pub const BODY_ECHO_MAX: u8 = 126;

/// The density byte of a live body cell that answers with echo `e`
/// (`0..=BODY_ECHO_MAX`, clamped).
pub fn body_echo_density(e: u8) -> u8 {
    1 + e.min(BODY_ECHO_MAX)
}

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
    /// What a swimming body's strongest echo shows (Q334; a wall near the sub
    /// is around 0.5-3).
    pub body_echo_gain: f32,
    /// The afterglow such a body leaves where it was, as a share of what it
    /// showed there (`0..=1`; 0: none).
    pub body_trail: f32,
    /// The ghost contours (amber channel, P2-10).
    pub ghost: GhostTuning,
    /// Experiment: show a wall's glow only once its echo could have reached the
    /// listener (`dist / c` after the strike). See the [module docs](self).
    pub echo_delayed_reveal: bool,
}

impl Default for PhosphorTuning {
    fn default() -> Self {
        // P1-16 (after the M1 playtest, P1-11): a short, fixed glow per ping;
        // darkness between pings is the point. Edge gain makes a rock wall
        // (R 0.92) ~8x brighter than the water it borders.
        Self {
            water_gain: 0.35,
            edge_gain: 3.0,
            glow_lifetime_s: 1.5,
            arm_lead_m: 8.0,
            lock_fraction: 0.5,
            lock_after_m: 6.0,
            lock_min_peak: 0.02,
            body_echo_gain: 1.8,
            body_trail: 0.04,
            ghost: GhostTuning::default(),
            echo_delayed_reveal: false,
        }
    }
}

impl PhosphorTuning {
    /// Reject values the display cannot run with: gains, the lifetime and the
    /// distances must be finite and non-negative, `lock_fraction` in `[0, 1]`,
    /// and the ghost tunables valid ([`GhostTuning::validate`]).
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("water_gain", self.water_gain),
            ("edge_gain", self.edge_gain),
            ("glow_lifetime_s", self.glow_lifetime_s),
            ("arm_lead_m", self.arm_lead_m),
            ("lock_after_m", self.lock_after_m),
            ("lock_min_peak", self.lock_min_peak),
            ("body_echo_gain", self.body_echo_gain),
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
        if !(0.0..=1.0).contains(&self.body_trail) {
            return Err(format!("body_trail {} must be in [0, 1]", self.body_trail));
        }
        self.ghost.validate()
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
///     body: u32,          // offset 12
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
    /// 1 for a body material (`MaterialId::is_body`): opaque to the scope
    /// although the solver does not treat it as a wall. Else 0.
    pub body: u32,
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
    /// Where the ghost slices are (`None`: no ghost contours this frame).
    pub ghost: Option<GhostWindow>,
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
///     amber_intensity: f32,           // offset 288
///     dt: f32,                        // offset 292
///     sound_speed_mps: f32,           // offset 296
///     echo_delayed_reveal: u32,       // offset 300
///     ping_count: u32,                // offset 304
///     lock_fraction: f32,             // offset 308
///     lock_after_m: f32,              // offset 312
///     lock_min_peak: f32,             // offset 316
///     frame_travel_m: f32,            // offset 320
///     ghost_size: u32,                // offset 324, 0: no ghost slices
///     ghost_origin: vec2<i32>,        // offset 328, lowest ghost cell
///     ghost_threshold: f32,           // offset 336
///     amber_step: f32,                // offset 340
///     dash_above: vec2<u32>,          // offset 344, (on, period) cells
///     dash_below: vec2<u32>,          // offset 352
///     body_echo: f32,                 // offset 360, shown per step of a live body cell
///     body_trail: f32,                // offset 364
/// }                                   // size 368
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct PhosphorParams {
    /// Slot `i` holds `MaterialId` `i`; the padding slots are zero (dark at once).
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
    /// Amber a lit ghost contour cell shows ([`GhostTuning::amber_intensity`]).
    pub amber_intensity: f32,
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
    /// Side of the ghost slices in ghost cells (0: none this frame).
    pub ghost_size: u32,
    /// Lowest ghost cell of the ghost slices.
    pub ghost_origin: IVec2,
    /// Envelope at or above which a front lights a ghost contour cell.
    pub ghost_threshold: f32,
    /// Amber lost per frame: `amber_intensity * dt / amber_lifetime_s`.
    pub amber_step: f32,
    /// `(on, period)` of the upper slice's dashes, world cells.
    pub dash_above: UVec2,
    /// `(on, period)` of the lower slice's dashes, world cells.
    pub dash_below: UVec2,
    /// What one step of a live body cell's echo shows:
    /// `body_echo_gain / BODY_ECHO_MAX` (Q334).
    pub body_echo: f32,
    /// See [`PhosphorTuning::body_trail`].
    pub body_trail: f32,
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
        for ((slot, m), id) in slots
            .iter_mut()
            .zip(palette.entries.iter())
            .zip(MaterialId::ALL)
        {
            let lifetime = if m.phosphor_hold.is_finite() && m.phosphor_hold > 0.0 {
                tuning.glow_lifetime_s * m.phosphor_hold
            } else {
                0.0
            };
            *slot = PhosphorSlot {
                reflection: m.reflection,
                lifetime,
                inv_lifetime: if lifetime > 0.0 { 1.0 / lifetime } else { 0.0 },
                body: u32::from(id.is_body()),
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
            amber_intensity: tuning.ghost.amber_intensity,
            dt: frame.dt,
            sound_speed_mps: timing.sound_speed_mps,
            echo_delayed_reveal: u32::from(tuning.echo_delayed_reveal),
            ping_count: count as u32,
            lock_fraction: tuning.lock_fraction,
            lock_after_m: tuning.lock_after_m,
            lock_min_peak: tuning.lock_min_peak,
            frame_travel_m: frame.substeps as f32 * timing.courant * CELL_SIZE_M,
            ghost_size: frame.ghost.map_or(0, |g| g.size),
            ghost_origin: frame.ghost.map_or(IVec2::ZERO, |g| g.origin.0),
            ghost_threshold: tuning.ghost.threshold,
            amber_step: tuning.ghost.amber_step(frame.dt),
            dash_above: tuning.ghost.dash_above.gpu(),
            dash_below: tuning.ghost.dash_below.gpu(),
            body_echo: tuning.body_echo_gain / f32::from(BODY_ECHO_MAX),
            body_trail: tuning.body_trail,
        }
    }

    /// The part of these parameters the ghost contour test reads.
    pub fn ghost_contour_params(&self) -> GhostContourParams {
        GhostContourParams {
            origin: self.ghost_origin,
            size: self.ghost_size,
            solid_density_min: self.solid_density_min,
            dash: [self.dash_above, self.dash_below],
        }
    }
}

/// One cell's phosphor state; the WGSL struct `PhosphorTexel` (9 words, in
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
    /// `1` while the green glow is a creature's outline (Q303): its strike
    /// lit a water cell beside a body cell. The display shows that glow in
    /// the contact colour, not the walls'.
    pub body: u32,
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
        body: 0,
    };

    /// The same texel with no glow (green, amber, strike) but its arming kept.
    pub fn without_glow(self) -> Self {
        Self {
            green: 0.0,
            amber: 0.0,
            peak: 0.0,
            age: 0.0,
            body: 0,
            ..self
        }
    }

    /// The green glow of a wall or of open water (0 for a creature's
    /// outline): the display texture's `r`.
    pub fn wall_green(&self) -> f32 {
        if self.body != 0 { 0.0 } else { self.green }
    }

    /// The green glow of a creature's outline (Q303; 0 for anything else):
    /// the display texture's `b`.
    pub fn contact(&self) -> f32 {
        if self.body != 0 { self.green } else { 0.0 }
    }

    /// What the display texture holds for this texel: `[r, g, b]` =
    /// [`Self::wall_green`], `amber`, [`Self::contact`].
    pub fn display(&self) -> [f32; 3] {
        [self.wall_green(), self.amber, self.contact()]
    }

    /// Whether a quiet frame (zero return) could still lock this cell.
    pub fn may_lock(&self, lock_min_peak: f32) -> bool {
        self.ping != 0 && self.locked == 0 && self.arm_peak > lock_min_peak
    }
}

/// Strongest solid reflector among the 4-neighbours `[W, E, S, N]`: its palette
/// slot, or `None` if no neighbour is solid. Ties go to the first in that order.
#[inline]
pub fn edge_slot(params: &PhosphorParams, neighbours: [Cell; 4]) -> Option<usize> {
    let mut edge = None;
    let mut best_r = -1.0f32;
    for c in neighbours {
        let s = palette_slot(c.material);
        if u32::from(c.density) >= params.solid_density_min
            || (params.slots[s].body != 0 && c.density == 0)
        {
            let r = params.slots[s].reflection;
            if r > best_r {
                edge = Some(s);
                best_r = r;
            }
        }
    }
    edge
}

/// Whether one of the 4-neighbours is a creature's body cell (Q303) that
/// does not draw itself (Q334).
#[inline]
pub fn beside_body(params: &PhosphorParams, neighbours: [Cell; 4]) -> bool {
    neighbours
        .iter()
        .any(|c| params.slots[palette_slot(c.material)].body != 0 && c.density == 0)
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
/// coordinate, `env` its envelope this frame, `ghost` the frame's ghost
/// slices (only read when `params.ghost_size` is not 0).
#[inline]
pub fn phosphor_cell(
    params: &PhosphorParams,
    cell: Cell,
    neighbours: [Cell; 4],
    at: CellCoord,
    env: f32,
    ghost: Option<&GhostInput<'_>>,
    prev: PhosphorTexel,
) -> PhosphorTexel {
    if u32::from(cell.density) >= params.solid_density_min {
        return PhosphorTexel::DARK;
    }
    if params.slots[palette_slot(cell.material)].body != 0 {
        // A creature's body: dark, and locked for the newest ping that
        // reached it, so the water it uncovers waits for the next ping.
        let mut ping = prev.ping;
        if let Some(id) = arming_ping(params, at)
            && id != 0
        {
            ping = id;
        }
        let still = PhosphorTexel {
            ping,
            locked: 1,
            ..PhosphorTexel::DARK
        };
        if cell.density == 0 {
            return still;
        }
        // A swimming body (Q334): it shows its echo of the moment over the
        // afterglow of where it was.
        let water = &params.slots[0];
        let mut peak = prev.peak;
        let mut age = (prev.age + params.dt).max(0.0);
        // `!(peak > 0.0) || ...` in the WGSL (NaN included).
        if prev.body == 0 || peak.is_nan() || peak <= 0.0 || age >= water.lifetime {
            peak = 0.0;
            age = 0.0;
        }
        let lit = f32::from(cell.density - 1) * params.body_echo;
        let mut shown = glow(peak, age, water);
        let trail = lit * params.body_trail;
        if trail > shown {
            peak = trail;
            age = 0.0;
            shown = trail;
        }
        let green = lit.max(shown);
        return PhosphorTexel {
            green,
            peak,
            age,
            body: u32::from(green > 0.0),
            ..still
        };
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
    let slot = &params.slots[d];
    let mut amber = (prev.amber - params.amber_step).max(0.0);
    let delayed = params.echo_delayed_reveal != 0 && edge.is_some();

    // 1. Age the glow.
    let mut peak = prev.peak;
    let mut age = prev.age + params.dt;
    let mut body = prev.body;
    if !delayed {
        age = age.max(0.0);
    }
    // `!(peak > 0.0) || ...` in the WGSL (NaN included).
    if peak.is_nan() || peak <= 0.0 || age >= slot.lifetime {
        peak = 0.0;
        age = 0.0;
        body = 0;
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

    // 2b. Ghost contours: lit by a rising first arrival of a ping.
    if ping != 0
        && locked == 0
        && ret > arm_peak
        && env >= params.ghost_threshold
        && params.ghost_size > 0
        && let Some(g) = ghost
        && ghost_contour(&params.ghost_contour_params(), g, at) != 0
    {
        amber = params.amber_intensity;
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
                body = u32::from(beside_body(params, neighbours));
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
        body,
    }
}

/// [`phosphor_cell`] for a cell with nothing to do, or `None`: a wall, or
/// water with no glow that is locked or was never armed, and that no new ping
/// reaches this frame. Such a cell reads neither its envelope nor its
/// neighbours. Most of the window is like that most of the time, and the full
/// update of a cell costs several times more (Q329). The result is
/// bit-identical (tested), so the GPU port does not need it.
#[inline]
fn resting_cell(
    params: &PhosphorParams,
    cell: Cell,
    at: CellCoord,
    prev: &PhosphorTexel,
) -> Option<PhosphorTexel> {
    if u32::from(cell.density) >= params.solid_density_min {
        return Some(PhosphorTexel::DARK);
    }
    if prev.peak > 0.0
        || prev.amber > 0.0
        || (prev.ping != 0 && prev.locked == 0)
        || params.slots[palette_slot(cell.material)].body != 0
        || arming_ping(params, at).is_some_and(|id| id != 0 && id != prev.ping)
    {
        return None;
    }
    Some(PhosphorTexel {
        arm_peak: prev.arm_peak,
        ping: prev.ping,
        quiet_m: prev.quiet_m,
        locked: prev.locked,
        ..PhosphorTexel::DARK
    })
}

/// One frame of input to [`PhosphorGrid::update`]: slices in toroidal storage
/// order, each `n * n` long.
#[derive(Debug, Clone, Copy)]
pub struct PhosphorInput<'a> {
    /// The frame's envelope ([`WaveGrid::envelope`]).
    pub envelope: &'a [f32],
    /// The material window ([`WaveGrid::material`]).
    pub material: &'a [Cell],
    /// The ghost slices for the amber channel (P2-10, [`crate::ghost`]),
    /// `ghost_size²` cells each; required when `ghost_size` is not 0, ignored
    /// otherwise.
    pub ghost: Option<GhostInput<'a>>,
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

    /// Whether an update with a zero envelope would change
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

    /// Displayed glow of a creature's outline at world cell `at` (Q303;
    /// 0 outside the window).
    pub fn contact_at(&self, at: CellCoord) -> f32 {
        self.texel_at(at).map_or(0.0, |t| t.contact())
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
        let m = params.ghost_size as usize;
        if m > 0 {
            let g = input
                .ghost
                .expect("params name ghost slices but the input has none");
            assert_eq!(g.above.len(), m * m, "ghost slice above size");
            assert_eq!(g.below.len(), m * m, "ghost slice below size");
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
        ghost: Option<GhostInput<'_>>,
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
        ghost: Option<GhostInput<'_>>,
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
    let ghost = input.ghost.as_ref();
    // The world column of storage column `x`: the window's origin is stored at
    // column `seam`, the columns before it wrapped round from the far side.
    let seam = o.x.rem_euclid(ni) as usize;
    let left = o.x - seam as i32;
    let right = left + ni;
    let mut sum = RowSummary::default();
    for (x, texel) in row.iter_mut().enumerate() {
        let i = y * n + x;
        let at = CellCoord::new(
            if x < seam {
                x as i32 + right
            } else {
                x as i32 + left
            },
            wy,
        );
        if let Some(t) = resting_cell(params, mat[i], at, texel) {
            sum.may_lock |= t.may_lock(params.lock_min_peak);
            *texel = t;
            continue;
        }
        let xw = if x == 0 { n - 1 } else { x - 1 };
        let xe = if x + 1 == n { 0 } else { x + 1 };
        let neighbours = [
            mat[y * n + xw],
            mat[y * n + xe],
            mat[ys * n + x],
            mat[yn * n + x],
        ];
        let t = phosphor_cell(
            params,
            mat[i],
            neighbours,
            at,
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

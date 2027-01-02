//! The Listener's body effects (P3-06a): how the one large creature shows up
//! in what the sub perceives, kept apart from its brain.
//!
//! The Listener is never drawn as a marker. It is perceived **only** through
//! what it does to sound (ADR 0008: fair observations never carry its
//! position). Since Q253 a ping also outlines it, and the small creatures
//! show the same way (see "Echoes" below):
//!
//! | Where the body is, relative to the active slice | Effect |
//! |---|---|
//! | within ±[`absence_band_m`](ListenerBodyTuning::absence_band_m) (5 m) | **acoustic absence**: its [`Silhouette`] is written into the wave window as [`MaterialId::Absorber`], so pings vanish into it and the walls behind it stay dark; for a few seconds after a ping's front reached it, its skin glints as it swims (Q334), in the contact colour (Q303) |
//! | further, [`ghost_min_m`](ListenerBodyTuning::ghost_min_m)–[`ghost_max_m`](ListenerBodyTuning::ghost_max_m) (5–40 m) above or below | **ghost presence**: its projected silhouette is written into the ghost slice on its side, so a ping's front draws its outline in amber dashes (P2-10); and an own ping whose sounder beam catches it gets a fathometer echo blip (P2-11) |
//! | anywhere else | nothing |
//!
//! Since Q303 the two bands meet (`ghost_min_m` = `absence_band_m`): a body
//! 8 m above the sub, which used to draw nothing at all, is an amber outline.
//! What is drawn is the [`Silhouette`], a swimming eel
//! ([`silhouette`](self::silhouette)); the rules below (contact, the sounder's
//! beam) still read the plain [`Footprint`] ellipse.
//!
//! And within the absence band, a hull that overlaps the footprint takes one
//! heavy hit ([`ListenerContact`]).
//!
//! # The body
//!
//! A [`ListenerBody`] component: a stable id, a position (`x`, `y` metres,
//! depth `z` positive down), a compass heading (radians, clockwise from
//! north, like the sub's) and an elliptical [`Footprint`] (30 × 12 m by
//! default, the long axis along the heading) with a height (6 m). Tests move
//! it by script; in a dive it rides on the Listener creature's entity (same
//! id), which moves it in `AiSystems::Move` (`ai::sync_listener_bodies`,
//! P3-06), before [`ListenerBodySystems::Contact`] and
//! [`ListenerBodySystems::Overlay`]. Several bodies may exist; every system
//! visits them in id order.
//!
//! # Per fixed tick
//!
//! | Set (`FixedUpdate`) | System | Does |
//! |---|---|---|
//! | [`ListenerBodySystems::Contact`] (after [`VesselSystems::Step`], before the impact, HUD and fathometer perception and [`AcousticsSystems::Record`]) | `listener_contact` | hull overlap → [`ListenerContact`], a [`HullImpact`] (the existing jolt, rumble and [`ImpactObservation`](crate::perception::ImpactObservation) path), the hull loss and an impact thud |
//! | same | `listener_sounder_echoes` | this tick's own pings → [`Fathometer::add_echo`] for bodies in the beam |
//! | [`ListenerBodySystems::Overlay`] (after [`TrenchSystems::Stream`], before [`WaveSystems::Emit`]) | `swim_bodies`, `apply_overlay` | the bodies swim on ([`Swim::advance`]); writes their silhouettes into this tick's [`StreamedMaterial`] ([`ListenerOverlay::apply`]) |
//! | `FixedLast`, [`DeterminismSystems::Contribute`] | `hash_listener_bodies` | every body, and the overlay's rasters |
//!
//! # Acoustic absence: the overlay ([`ListenerOverlay`])
//!
//! The footprint is rasterised (cells whose centre lies inside the ellipse)
//! and written over the **water** cells of the tick's material snapshot as
//! [`MaterialId::Absorber`] (density 0: never solid). Solid cells are left
//! alone, so a footprint brushing a wall never erases rock. The trench
//! volume and the [`SliceStream`] are never touched: the snapshot is a copy
//! of the stream's active window with the overlay on top, rebuilt from the
//! stream whenever the stream or the raster changed, so cells the body leaves
//! get the true streamed material back. Where the raster changed, the union
//! of the old and new bounding boxes goes into [`StreamedMaterial::patched`]
//! and both backends rewrite that material in place, keeping the field
//! (`WaveGrid::set_cell` on the CPU, material copies on the GPU; no new
//! shader path). Scrolls refill their strips from the overlaid snapshot, a
//! depth resample replaces the whole window from it, and since overlay cells
//! are never solid the `zero_solid` pass never sees them. The absorber has
//! `phosphor_hold` 0, so it never glows; the solver's damping only removes
//! energy (`sigma >= 0`) and the material change adds no source, so the
//! sources stay zero-mean and nothing is injected.
//!
//! **Absorber numbers** (`fdtd::tests::absorber_*`, a plane Ricker pulse on a
//! 12-cell slab at Courant 0.8, absorption 0.2): amplitude reflected from
//! its edge 0.16 / 0.18 / 0.23 / 0.32 at wavelengths 6 / 8 / 12 / 20 cells
//! (rock 0.92: energy −14 to −10 dB, against −0.7 dB), and a rock wall
//! behind it returns 0.004–0.02 of the incident amplitude through it (open
//! water: 0.92), i.e. −34 to −48 dB. In the scope the weak edge return
//! never beats the first arrival that armed the water cells in front, so the
//! echo itself draws nothing, and the walls behind stay dark (open question
//! Q45).
//!
//! # Echoes (Q253)
//!
//! The absorber is a *body material* (`MaterialId::is_body`): the phosphor
//! treats a body cell like a wall although the solver does not. The cell is
//! dark, and the water cells around it light on a ping's first arrival with
//! the material's reflection and hold (`pinger_acoustics::phosphor`).
//!
//! That is a still picture, where the body was when the front passed, and it
//! made the Listener look like something adrift. Since Q334 its own cells
//! carry how strongly they answer the last ping at this moment
//! ([`listener_cell`], [`echo`](self::echo)): lit where the skin faces the
//! ping, moving with the body, and dead after `glints.ring_s`. Between pings
//! nothing shows.
//!
//! The small creatures are painted as still outlines, through
//! [`OverlayInput::marks`] ([`EchoTuning`]): a Latcher within `band_m` of the
//! slice is a small disc of flesh ([`latcher_cells`]; not while it holds the
//! hull), and a Chatterer shoal is a cloud of single
//! [`MaterialId::Shoal`] cells ([`shoal_cells`]) that rearranges every
//! `shoal_shimmer_s` and shrinks as the shoal is eaten. Marks never replace
//! rock or a Listener's cells. A Siltback (Q356, [`siltback::marks`]) is the one
//! creature that can be **solid**: lying on its bed it is a lump of silt cells,
//! a wall to the wave. When solid marks come or go the snapshot is marked
//! [`StreamedMaterial::resampled`] instead of patched, so both backends take the
//! whole window and drop the field in cells that turned solid, exactly as
//! when the trench's own rock changes. Marks change nothing but the wave window: no
//! rule reads them, and the passive sweep (which reads the trench's own
//! slice) never shows them. They are hashed with the overlay.
//!
//! # Ghost presence
//!
//! The footprint, projected straight up or down, is rasterised at ghost
//! resolution (2 × 2 world cells, ghost cells whose centre lies inside the
//! ellipse) and written as solid cells into the tick's copy of the ghost
//! slice on its side ([`GhostSlices`](crate::trench::GhostSlices) in the snapshot; `changed` gets the
//! rectangles that moved, for the GPU). The P2-10 contour rule then outlines
//! it, and the phosphor lights the outline in amber dashes only where a
//! ping's first arrival crosses it, as for terrain. The overlay is in place
//! the whole time the body is in the band; the ping fronts decide what
//! shows.
//!
//! The fathometer echo: an own ping (any kind) whose position lies within the
//! sounder's beam of the body (horizontal distance to the footprint at most
//! `tan(sounder_beam_half_angle_deg)` times the vertical distance to the
//! body's near face), with no rock nearer in that direction and within the
//! sounder's range, queues a return from the near face (top when below,
//! bottom when above), heard `2 · d / c` later like a rock return. Only while
//! the body is in the ghost band.
//!
//! # Contact
//!
//! The hull is the segment from bow to stern (`hull_length_m`) inflated by
//! half the beam. It touches the body when one of 5 points along it lies in
//! the footprint grown by that radius (each semi-axis plus the radius: a
//! slight overestimate at the ellipse's flanks) and the depths are within
//! `absence_band_m`. A body on a creature's entity hits only while its
//! brain investigates or hunts (a resting, striking or recoiling Listener
//! does not; open question Q51); a scripted body always can. A touch at or
//! after the body's `contact_ready_tick` costs `contact_damage_pct` of a full hull (capped at what is left), sends
//! a [`HullImpact`] felt as a `contact_feel_speed_mps` ram (from the body's
//! side, at the nearest hull point), emits the impact thud of that speed
//! (`NoiseTuning`), writes [`ListenerContact`], and arms the cooldown
//! (`contact_cooldown_s`). The hull loss is applied directly to
//! `ResourceState::hull_pct`; the resources model raises its alarms on the
//! next step, and a hull at 0 % ends the dive there
//! ([`DiveEnded`](crate::vessel::DiveEnded), B3, open question Q52). This
//! is the Listener's only way to hurt the hull: its brain's strike is the
//! notification that follows the hit (Q51).
//!
//! # Determinism
//! Everything runs in `FixedUpdate` from the bodies and the stream, so both
//! backends see the same material every tick. The bodies (with their
//! cooldowns) and the overlay's rasters and stream key are hashed; the
//! fathometer's returns in flight are hashed by the fathometer.

use std::sync::Arc;

use bevy::prelude::*;
use pinger_acoustics::gpu::{is_solid, pack_cell, solid_density_min};
use pinger_acoustics::phosphor::body_echo_density;
use pinger_acoustics::timing::WaveTiming;
use pinger_core::units::{CELL_SIZE_M, FIXED_TICK_HZ};
use pinger_core::{
    Cell, CellCoord, DensityField, Emission, EmissionKind, MaterialId, StableHasher, TrenchPos,
};
use pinger_trench::column;
use pinger_trench::window::{CellRect, GhostLayer};
use pinger_vessel::{MotionTuning, NoiseTuning};
use serde::{Deserialize, Serialize};

use crate::acoustics::AcousticsSystems;
use crate::ai::brain_tuning;
use crate::ai::creature::{Creature, LINE_OF_WATER_STEP_M, Species};
use crate::ai::prey::Prey;
use crate::ai::siltback;
use crate::determinism::{DeterminismSystems, StateHash};
use crate::emission::SoundEmitted;
use crate::perception::{EchoSurface, Fathometer, FathometerTuning, PerceptionSystems};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::SectorLayout;
use crate::trench::{CurrentSector, SliceStream, TrenchSystems};
use crate::tuning::Tuned;
use crate::vessel::{HullImpact, Vessel, VesselSystems};
use crate::wave::cpu::digest;
use crate::wave::{
    PendingEmissions, StreamedMaterial, WaveClock, WaveFocus, WaveSimSettings, WaveSystems,
    WaveWindow,
};
use pinger_fauna::FaunaTuning;

mod echo;
mod silhouette;

pub use echo::{EchoGlintTuning, EchoPing, echo_pings, skin_echo};
pub use silhouette::{Pose, Silhouette, SilhouetteTuning, Swim};

/// Flesh that a ping outlines (a Latcher's): water-density absorber.
pub const ABSORBER_CELL: Cell = Cell {
    material: MaterialId::Absorber as u8,
    density: 0,
};

/// A cell of the Listener's body that answers with `echo` (0 dark, to
/// `BODY_ECHO_MAX`; Q334): the same absorber to the wave, but the scope shows
/// the cell's own echo instead of outlining it.
pub fn listener_cell(echo: u8) -> Cell {
    Cell {
        material: MaterialId::Absorber as u8,
        density: body_echo_density(echo),
    }
}

/// A projected footprint cell in a ghost slice: solid, so the ghost contour
/// rule outlines it (its material is never read).
pub const GHOST_BODY_CELL: Cell = Cell {
    material: MaterialId::Absorber as u8,
    density: 255,
};

/// The Listener's body tunables (`assets/tuning/listener_body.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListenerBodyTuning {
    /// Footprint length along the heading, metres (the ellipse's major axis).
    pub length_m: f32,
    /// Footprint width across the heading, metres (the minor axis).
    pub width_m: f32,
    /// Height of the body, metres (its top and bottom faces are half this
    /// above and below its depth).
    pub height_m: f32,
    /// Acoustic absence (and contact) while the body's depth is within this
    /// many metres of the active slice (the sub's, for contact).
    pub absence_band_m: f32,
    /// Ghost presence from this many metres above or below the slice ...
    pub ghost_min_m: f32,
    /// ... up to this many.
    pub ghost_max_m: f32,
    /// Half-angle of the fathometer's sounder beam, degrees: how far off the
    /// vertical the body may be and still return a ping.
    pub sounder_beam_half_angle_deg: f32,
    /// Hull lost to one contact, percent of a full hull (B3: 40–60).
    pub contact_damage_pct: f32,
    /// Seconds after a contact before the same body can hit again.
    pub contact_cooldown_s: f32,
    /// A contact is felt (jolt, `ImpactObservation`) and heard (the
    /// impact thud) like a ram at this speed, m/s.
    pub contact_feel_speed_mps: f32,
    /// How the small creatures show on the scope (Q253).
    pub echoes: EchoTuning,
    /// What a ping draws of the body (Q303, Q334): the swimming eel.
    pub silhouette: SilhouetteTuning,
    /// How its skin answers a ping (Q334).
    pub glints: EchoGlintTuning,
}

/// How the Latcher, the Siltback and the Chatterer shoals show on the scope (Q253): body
/// cells written into the wave window, which a ping's front outlines.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EchoTuning {
    /// A creature is in the picture while its depth is within this many
    /// metres of the active slice.
    pub band_m: f32,
    /// Radius of a Latcher's mark, metres (0: Latchers never show).
    pub latcher_radius_m: f32,
    /// Radius of a full shoal's cloud of fish, metres (0: shoals never show).
    pub shoal_radius_m: f32,
    /// Share of the cloud's cells that hold a fish, for a full shoal
    /// (`0..=1`); it thins out towards the rim and with the members eaten.
    pub shoal_fill: f32,
    /// Seconds between rearrangements of the fish inside the cloud (> 0).
    pub shoal_shimmer_s: f32,
    /// Length of a Siltback's outline along its heading, metres (0: Siltbacks
    /// never show; Q356).
    pub siltback_length_m: f32,
    /// Width of it, metres.
    pub siltback_width_m: f32,
    /// No cell of a Siltback within this of the sub's centre, metres.
    pub siltback_hull_clear_m: f32,
    /// A Siltback lies, and shows as silt, with a floor within this under
    /// its belly, metres.
    pub siltback_floor_gap_m: f32,
}

impl Default for EchoTuning {
    fn default() -> Self {
        Self {
            band_m: 5.0,
            latcher_radius_m: 1.2,
            shoal_radius_m: 8.0,
            shoal_fill: 0.35,
            shoal_shimmer_s: 0.5,
            siltback_length_m: 5.0,
            siltback_width_m: 4.0,
            siltback_hull_clear_m: 3.0,
            siltback_floor_gap_m: 1.5,
        }
    }
}

impl EchoTuning {
    fn validate(&self) -> Result<(), String> {
        let non_negative = [
            ("echoes.band_m", self.band_m),
            ("echoes.latcher_radius_m", self.latcher_radius_m),
            ("echoes.shoal_radius_m", self.shoal_radius_m),
            ("echoes.siltback_length_m", self.siltback_length_m),
            ("echoes.siltback_width_m", self.siltback_width_m),
            ("echoes.siltback_hull_clear_m", self.siltback_hull_clear_m),
            ("echoes.siltback_floor_gap_m", self.siltback_floor_gap_m),
        ];
        for (name, v) in non_negative {
            if !(v.is_finite() && (0.0..=64.0).contains(&v)) {
                return Err(format!("{name} {v} outside 0..=64"));
            }
        }
        if !(0.0..=1.0).contains(&self.shoal_fill) {
            return Err(format!(
                "echoes.shoal_fill {} outside 0..=1",
                self.shoal_fill
            ));
        }
        if !(self.shoal_shimmer_s.is_finite() && self.shoal_shimmer_s > 0.0) {
            return Err(format!(
                "echoes.shoal_shimmer_s {} must be > 0",
                self.shoal_shimmer_s
            ));
        }
        Ok(())
    }

    /// The shoals' arrangement number at `tick`: it changes every
    /// `shoal_shimmer_s`.
    pub fn shimmer_phase(&self, tick: u64) -> u64 {
        let period = (f64::from(self.shoal_shimmer_s) * FIXED_TICK_HZ)
            .round()
            .max(1.0) as u64;
        tick / period
    }
}

/// A body cell of a Latcher: flesh, like the Listener's.
pub const LATCHER_CELL: Cell = ABSORBER_CELL;

/// A body cell of a shoal: one fish.
pub const SHOAL_CELL: Cell = Cell {
    material: MaterialId::Shoal as u8,
    density: 0,
};

/// The cells of a Latcher's mark at `pos`: those whose centre lies within
/// `radius_m`, and always the cell it is in (row-major).
pub fn latcher_cells(pos: TrenchPos, radius_m: f32) -> Vec<CellCoord> {
    if radius_m <= 0.0 {
        return Vec::new();
    }
    let centre = Vec2::new(pos.x, pos.y);
    let home = CellCoord::from_world(centre);
    let r = (radius_m / CELL_SIZE_M).ceil() as i32;
    let mut out = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            let c = CellCoord::new(home.0.x + dx, home.0.y + dy);
            if c == home || c.center().distance(centre) <= radius_m {
                out.push(c);
            }
        }
    }
    out
}

/// The fish of shoal `id` at `pos` (row-major): a cloud of single cells
/// within `radius_m * sqrt(share)` of the shoal's cell, `share` being the
/// members left (`0..=1`). A cell holds a fish with probability
/// `fill * (1 - (d / radius)^2)`, decided by a hash of the shoal, the cell's
/// offset and `phase` (no RNG state: the same inputs give the same cloud).
pub fn shoal_cells(
    id: u32,
    pos: TrenchPos,
    share: f32,
    phase: u64,
    tuning: &EchoTuning,
) -> Vec<CellCoord> {
    let radius = tuning.shoal_radius_m * share.clamp(0.0, 1.0).sqrt();
    if !(radius > 0.0 && tuning.shoal_fill > 0.0) {
        return Vec::new();
    }
    let home = CellCoord::from_world(Vec2::new(pos.x, pos.y));
    let r = (radius / CELL_SIZE_M).ceil() as i32;
    let mut out = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = (dx * dx + dy * dy) as f32 * (CELL_SIZE_M * CELL_SIZE_M);
            let rim = 1.0 - d2 / (radius * radius);
            if rim <= 0.0 {
                continue;
            }
            let mut h = StableHasher::new();
            h.write_u64(u64::from(id))
                .write_u64(phase)
                .write_u64(dx as i64 as u64)
                .write_u64(dy as i64 as u64);
            // 24 bits of the hash as a number in 0..1.
            let roll = (h.finish() >> 40) as f32 / (1u64 << 24) as f32;
            if roll < tuning.shoal_fill * rim {
                out.push(CellCoord::new(home.0.x + dx, home.0.y + dy));
            }
        }
    }
    out
}

impl Default for ListenerBodyTuning {
    fn default() -> Self {
        Self {
            length_m: 30.0,
            width_m: 12.0,
            height_m: 6.0,
            absence_band_m: 5.0,
            ghost_min_m: 5.0,
            ghost_max_m: 40.0,
            sounder_beam_half_angle_deg: 30.0,
            contact_damage_pct: 40.0,
            contact_cooldown_s: 8.0,
            contact_feel_speed_mps: 4.0,
            echoes: EchoTuning::default(),
            silhouette: SilhouetteTuning::default(),
            glints: EchoGlintTuning::default(),
        }
    }
}

impl ListenerBodyTuning {
    /// Reject values the body effects cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("length_m", self.length_m),
            ("width_m", self.width_m),
            ("height_m", self.height_m),
            ("ghost_max_m", self.ghost_max_m),
        ];
        for (name, v) in positive {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{name} {v} must be > 0"));
            }
        }
        let non_negative = [
            ("absence_band_m", self.absence_band_m),
            ("ghost_min_m", self.ghost_min_m),
            ("contact_cooldown_s", self.contact_cooldown_s),
            ("contact_feel_speed_mps", self.contact_feel_speed_mps),
        ];
        for (name, v) in non_negative {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if self.width_m > self.length_m {
            return Err(format!(
                "width_m {} must not exceed length_m {}",
                self.width_m, self.length_m
            ));
        }
        if !(self.absence_band_m <= self.ghost_min_m && self.ghost_min_m <= self.ghost_max_m) {
            return Err(format!(
                "bands must not overlap: absence_band_m {} <= ghost_min_m {} <= ghost_max_m {}",
                self.absence_band_m, self.ghost_min_m, self.ghost_max_m
            ));
        }
        if !(0.0..90.0).contains(&self.sounder_beam_half_angle_deg) {
            return Err(format!(
                "sounder_beam_half_angle_deg {} outside [0, 90)",
                self.sounder_beam_half_angle_deg
            ));
        }
        if !(0.0..=100.0).contains(&self.contact_damage_pct) {
            return Err(format!(
                "contact_damage_pct {} outside 0..=100",
                self.contact_damage_pct
            ));
        }
        self.silhouette.validate()?;
        self.glints.validate()?;
        self.echoes.validate()
    }

    /// The cooldown as whole fixed ticks.
    pub fn cooldown_ticks(&self) -> u64 {
        (f64::from(self.contact_cooldown_s) * FIXED_TICK_HZ).round() as u64
    }
}

/// An ellipse on the horizontal plane: the body's footprint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Footprint {
    /// Centre, world metres.
    pub centre: Vec2,
    /// Unit vector along the major axis (the heading).
    pub axis: Vec2,
    /// Half the length, metres.
    pub semi_major: f32,
    /// Half the width, metres.
    pub semi_minor: f32,
}

impl Footprint {
    /// `(u / a)^2 + (v / b)^2` of `p`, with `u` along the axis and `v`
    /// across it: at most 1 inside.
    pub fn norm_sq(&self, p: Vec2) -> f32 {
        let d = p - self.centre;
        let u = d.dot(self.axis) / self.semi_major;
        let v = self.axis.perp_dot(d) / self.semi_minor;
        u * u + v * v
    }

    /// Whether `p` lies inside (boundary included).
    pub fn contains(&self, p: Vec2) -> bool {
        self.norm_sq(p) <= 1.0
    }

    /// This footprint with both semi-axes grown by `r` metres.
    pub fn grown(&self, r: f32) -> Self {
        Self {
            semi_major: self.semi_major + r,
            semi_minor: self.semi_minor + r,
            ..*self
        }
    }

    /// Horizontal distance from `p` to the footprint, metres (0 inside),
    /// measured along the ray from the centre: the distance to a point of
    /// the ellipse, so never less than the true distance (exact for a
    /// circle and along the axes).
    pub fn distance(&self, p: Vec2) -> f32 {
        let rho = self.norm_sq(p).sqrt();
        if rho <= 1.0 {
            0.0
        } else {
            (p - self.centre).length() * (1.0 - 1.0 / rho)
        }
    }

    /// Half extents of the axis-aligned bounding box, metres.
    pub fn half_extents(&self) -> Vec2 {
        let (a, b) = (self.semi_major, self.semi_minor);
        let (ax, ay) = (self.axis.x, self.axis.y);
        Vec2::new(
            ((a * ax) * (a * ax) + (b * ay) * (b * ay)).sqrt(),
            ((a * ay) * (a * ay) + (b * ax) * (b * ax)).sqrt(),
        )
    }

    /// World cells whose centre lies inside, in row-major order (`y`, then
    /// `x`), restricted to `clip`.
    pub fn cells(&self, clip: CellRect) -> Vec<CellCoord> {
        let e = self.half_extents();
        let lo = ((self.centre - e) / CELL_SIZE_M).floor().as_ivec2();
        let hi = ((self.centre + e) / CELL_SIZE_M).ceil().as_ivec2();
        let mut out = Vec::new();
        for y in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                let c = CellCoord::new(x, y);
                if clip.contains(c) && self.contains(c.center()) {
                    out.push(c);
                }
            }
        }
        out
    }

    /// Ghost cells (2 × 2 world-cell blocks, ghost coordinates) whose centre
    /// lies inside, in row-major order, restricted to `clip` (ghost
    /// coordinates).
    pub fn ghost_cells(&self, clip: CellRect) -> Vec<CellCoord> {
        let scale = 2.0 * CELL_SIZE_M;
        let e = self.half_extents();
        let lo = ((self.centre - e) / scale).floor().as_ivec2();
        let hi = ((self.centre + e) / scale).ceil().as_ivec2();
        let mut out = Vec::new();
        for y in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                let g = CellCoord::new(x, y);
                let centre = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * scale;
                if clip.contains(g) && self.contains(centre) {
                    out.push(g);
                }
            }
        }
        out
    }
}

/// The Listener's body (see the [module docs](self)). Authoritative
/// gameplay state: moved in `FixedUpdate`, hashed.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ListenerBody {
    /// Stable id: systems visit bodies in this order.
    pub id: u32,
    /// Position: `x`, `y` metres, `z` depth (positive down).
    pub pos: TrenchPos,
    /// Compass heading, radians (0 north, clockwise): the long axis.
    pub heading: f32,
    /// Footprint length along the heading, metres.
    pub length_m: f32,
    /// Footprint width, metres.
    pub width_m: f32,
    /// Height, metres.
    pub height_m: f32,
    /// First fixed tick at which a contact can hit again (0: any time).
    pub contact_ready_tick: u64,
    /// How it is swimming (Q334): only what is drawn of it reads this.
    pub swim: Swim,
}

impl ListenerBody {
    /// A body at `pos` on compass `heading` (radians), sized by `tuning`.
    pub fn new(id: u32, pos: TrenchPos, heading: f32, tuning: &ListenerBodyTuning) -> Self {
        Self {
            id,
            pos,
            heading,
            length_m: tuning.length_m,
            width_m: tuning.width_m,
            height_m: tuning.height_m,
            contact_ready_tick: 0,
            swim: Swim::new(id),
        }
    }

    /// Unit vector along the heading, `(x east, y north)`.
    pub fn forward(&self) -> Vec2 {
        let (s, c) = self.heading.sin_cos();
        Vec2::new(s, c)
    }

    /// The horizontal footprint.
    pub fn footprint(&self) -> Footprint {
        Footprint {
            centre: Vec2::new(self.pos.x, self.pos.y),
            axis: self.forward(),
            semi_major: 0.5 * self.length_m,
            semi_minor: 0.5 * self.width_m,
        }
    }

    /// What a ping draws of the body now (Q303): the swimming creature, or
    /// the plain footprint when [`SilhouetteTuning::creature`] is off.
    pub fn silhouette(&self, tuning: &SilhouetteTuning) -> Silhouette {
        Silhouette {
            footprint: self.footprint(),
            pose: tuning
                .creature
                .then(|| Pose::of(&self.swim, 0.5 * self.length_m, tuning)),
        }
    }

    /// Depth of the top face, metres.
    pub fn top_m(&self) -> f32 {
        self.pos.z - 0.5 * self.height_m
    }

    /// Depth of the bottom face, metres.
    pub fn bottom_m(&self) -> f32 {
        self.pos.z + 0.5 * self.height_m
    }

    /// What the body does to a slice at depth `slice_m`.
    pub fn presence(&self, slice_m: f32, tuning: &ListenerBodyTuning) -> BodyPresence {
        let dz = self.pos.z - slice_m;
        let d = dz.abs();
        // The absence band wins where the two meet.
        if d <= tuning.absence_band_m {
            BodyPresence::Absence
        } else if (tuning.ghost_min_m..=tuning.ghost_max_m).contains(&d) {
            BodyPresence::Ghost(if dz < 0.0 {
                GhostLayer::Above
            } else {
                GhostLayer::Below
            })
        } else {
            BodyPresence::Away
        }
    }

    /// Feed every field into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(u64::from(self.id))
            .write_f32s(&[
                self.pos.x,
                self.pos.y,
                self.pos.z,
                self.heading,
                self.length_m,
                self.width_m,
                self.height_m,
            ])
            .write_u64(self.contact_ready_tick)
            .write_f32s(&[self.swim.phase, self.swim.curvature]);
        let (from, heading) = self.swim.from.unwrap_or_default();
        h.write_bool(self.swim.from.is_some())
            .write_f32s(&[from.x, from.y, heading]);
    }
}

/// How a body shows in a slice ([`ListenerBody::presence`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyPresence {
    /// In the slice: an absorbing hole in the wave window.
    Absence,
    /// In the ghost band, on this side: an amber outline.
    Ghost(GhostLayer),
    /// Too far above or below to show.
    Away,
}

/// The Listener's body hit the hull (game-internal: the brain may react).
/// The hull loss went out as a [`HullImpact`] on the same tick.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct ListenerContact {
    /// The fixed tick of the hit.
    pub tick: u64,
    /// The body's [`ListenerBody::id`].
    pub body: u32,
    /// Hull lost, percent of a full hull.
    pub damage_pct: f32,
}

/// Body-effect systems in `FixedUpdate` (see the [module docs](self)).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum ListenerBodySystems {
    /// Contact and fathometer echoes: after the vessel step, before the
    /// perception that reads impacts and the fathometer. Move bodies before
    /// this.
    Contact,
    /// The overlay: after the trench streamed this tick's window, before the
    /// wave tick is built.
    Overlay,
}

/// Counters of what the overlay did (diagnostics and perf; not hashed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OverlayStats {
    /// Ticks with any overlay (or a restore) in the active window.
    pub active_ticks: u64,
    /// Active-window snapshots rebuilt (stream or raster changed).
    pub rebuilds: u64,
    /// Absorber cells written by those rebuilds.
    pub cells_written: u64,
    /// Patch rectangles handed to the backends.
    pub patches: u64,
    /// Cells inside those rectangles.
    pub patch_cells: u64,
    /// Ghost layers rebuilt.
    pub ghost_rebuilds: u64,
}

/// What identifies the stream's sampled windows: any fill, resample or
/// scroll changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StreamKey {
    fills: u64,
    resamples: u64,
    scrolls: u64,
}

impl StreamKey {
    fn of(stream: &SliceStream) -> Self {
        let s = stream.stats();
        Self {
            fills: s.fills,
            resamples: s.resamples,
            scrolls: s.scrolls,
        }
    }
}

/// The overlay's state between ticks: what it last wrote and the overlaid
/// snapshots it can reuse while nothing changes (see the [module docs](self)).
#[derive(Resource, Debug, Default)]
pub struct ListenerOverlay {
    key: Option<StreamKey>,
    /// Absorber cells in the active window (row-major, deduplicated).
    absence: Vec<CellCoord>,
    /// How strongly each cell of `absence` answers a ping now (Q334).
    echoes: Vec<u8>,
    /// The small creatures' body cells in the active window (row-major, one
    /// entry per cell, never a cell of `absence`; Q253).
    marks: Vec<(CellCoord, Cell)>,
    /// The active window with both written, while there are any.
    window: Option<Arc<Vec<Cell>>>,
    /// Footprint ghost cells per layer (above, below).
    ghost: [Vec<CellCoord>; 2],
    /// The ghost layers with them written, while there are any.
    ghost_layers: [Option<Arc<Vec<Cell>>>; 2],
    stats: OverlayStats,
}

/// What [`ListenerOverlay::apply`] reads in one tick.
#[derive(Debug, Clone, Copy)]
pub struct OverlayInput<'a> {
    /// The slice stream after this tick's advance.
    pub stream: &'a SliceStream,
    /// Window side `n`.
    pub n: u32,
    /// The whole window was refilled this tick.
    pub refill: bool,
    /// The bodies, in id order.
    pub bodies: &'a [ListenerBody],
    /// The tunables in force.
    pub tuning: &'a ListenerBodyTuning,
    /// The recent pings that can still light a body (Q334; [`echo_pings`]).
    pub pings: &'a [EchoPing],
    /// Body cells of the small creatures in the slice (a Latcher's flesh, a
    /// shoal's fish, a Siltback's silt; Q253), in any order. Cells outside the window, on rock
    /// or under a Listener are dropped; the first entry for a cell wins.
    pub marks: &'a [(CellCoord, Cell)],
}

/// Index of a ghost layer in the two-element arrays.
fn layer_index(layer: GhostLayer) -> usize {
    match layer {
        GhostLayer::Above => 0,
        GhostLayer::Below => 1,
    }
}

/// The bounding rectangle of `a` and `b` together (`None` if both are empty).
fn bbox(a: &[CellCoord], b: &[CellCoord]) -> Option<CellRect> {
    let mut it = a.iter().chain(b);
    let first = it.next()?.0;
    let (lo, hi) = it.fold((first, first), |(lo, hi), c| (lo.min(c.0), hi.max(c.0)));
    let size = hi - lo + IVec2::ONE;
    Some(CellRect::new(CellCoord(lo), size.x as u32, size.y as u32))
}

/// `r` clipped to `clip` (`None` if they do not meet).
fn intersect(r: CellRect, clip: CellRect) -> Option<CellRect> {
    let lo = r.min.0.max(clip.min.0);
    let hi = (r.min.0 + IVec2::new(r.width as i32, r.height as i32))
        .min(clip.min.0 + IVec2::new(clip.width as i32, clip.height as i32));
    (hi.x > lo.x && hi.y > lo.y)
        .then(|| CellRect::new(CellCoord(lo), (hi.x - lo.x) as u32, (hi.y - lo.y) as u32))
}

/// Sort row-major and drop repeats (bodies may overlap).
fn normalise(cells: &mut Vec<CellCoord>) {
    cells.sort_unstable_by_key(|c| (c.0.y, c.0.x));
    cells.dedup();
}

impl ListenerOverlay {
    /// What the overlay has done so far.
    pub fn stats(&self) -> OverlayStats {
        self.stats
    }

    /// The absorber cells written into the active window this tick.
    pub fn absence_cells(&self) -> &[CellCoord] {
        &self.absence
    }

    /// How strongly each of [`Self::absence_cells`] answers a ping this tick
    /// (0 to `BODY_ECHO_MAX`; Q334).
    pub fn echoes(&self) -> &[u8] {
        &self.echoes
    }

    /// The footprint ghost cells written into `layer` this tick.
    pub fn ghost_cells(&self, layer: GhostLayer) -> &[CellCoord] {
        &self.ghost[layer_index(layer)]
    }

    /// The small creatures' body cells written into the active window this
    /// tick.
    pub fn mark_cells(&self) -> &[(CellCoord, Cell)] {
        &self.marks
    }

    /// Nothing is overlaid (no body or ghost cells).
    pub fn is_idle(&self) -> bool {
        self.absence.is_empty() && self.marks.is_empty() && self.ghost.iter().all(Vec::is_empty)
    }

    /// Forget everything (a dive ended).
    pub fn reset(&mut self) {
        *self = Self {
            stats: self.stats,
            ..Self::default()
        };
    }

    /// Write this tick's footprints into `material` (the stream's snapshot
    /// for this tick, as `stream_slices` published it) and record the
    /// patches the backends need. See the [module docs](self).
    pub fn apply(&mut self, input: &OverlayInput, material: &mut StreamedMaterial) {
        let OverlayInput {
            stream,
            n,
            refill,
            bodies,
            tuning,
            pings,
            marks: wanted,
        } = *input;
        let Some(active) = stream.active() else {
            return;
        };
        let key = StreamKey::of(stream);
        let fresh = refill || self.key != Some(key);
        // The backends replace the whole window anyway: no patch needed.
        let whole = refill || material.resampled;
        let depth = stream.depth();
        let solid_min = solid_density_min();

        // Acoustic absence in the active window.
        let window_rect = CellRect::window(stream.origin(), n);
        let key_of = |c: &CellCoord| (c.0.y, c.0.x);
        let rock = |p: Vec2| {
            let c = CellCoord::from_world(p);
            window_rect.contains(c) && is_solid(active[c.toroidal_index(n)], solid_min)
        };
        let mut lit: Vec<(CellCoord, u8)> = Vec::new();
        for body in bodies {
            if body.presence(depth, tuning) == BodyPresence::Absence {
                let shape = body.silhouette(&tuning.silhouette);
                let cells = shape.cells(window_rect);
                // Only its skin answers a ping: cells with water beside them.
                let skin = |c: &CellCoord| {
                    [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|(dx, dy)| {
                        let beside = CellCoord::new(c.0.x + dx, c.0.y + dy);
                        cells
                            .binary_search_by_key(&key_of(&beside), key_of)
                            .is_err()
                    })
                };
                lit.extend(
                    cells
                        .iter()
                        .filter(|c| !is_solid(active[c.toroidal_index(n)], solid_min))
                        .map(|c| {
                            let echo = if !pings.is_empty() && skin(c) {
                                skin_echo(&shape, c.center(), pings, &tuning.glints, rock)
                            } else {
                                0
                            };
                            (*c, echo)
                        }),
                );
            }
        }
        // Bodies may overlap: the brighter cell wins.
        lit.sort_unstable_by_key(|(c, echo)| (key_of(c), std::cmp::Reverse(*echo)));
        lit.dedup_by_key(|(c, _)| *c);
        let (absence, echoes): (Vec<CellCoord>, Vec<u8>) = lit.into_iter().unzip();
        let mut marks: Vec<(CellCoord, Cell)> = wanted
            .iter()
            .copied()
            .filter(|(c, _)| {
                window_rect.contains(*c)
                    && !is_solid(active[c.toroidal_index(n)], solid_min)
                    && absence.binary_search_by_key(&key_of(c), key_of).is_err()
            })
            .collect();
        // Stable, so the first entry for a cell stays first.
        marks.sort_by_key(|(c, _)| key_of(c));
        marks.dedup_by_key(|(c, _)| *c);
        let none = absence.is_empty() && marks.is_empty();
        if !(none && self.absence.is_empty() && self.marks.is_empty()) {
            self.stats.active_ticks += 1;
            let changed = absence != self.absence || echoes != self.echoes || marks != self.marks;
            if fresh || changed {
                self.window = (!none).then(|| {
                    let mut w = Vec::clone(active);
                    for (c, echo) in absence.iter().zip(&echoes) {
                        w[c.toroidal_index(n)] = listener_cell(*echo);
                    }
                    for (c, cell) in &marks {
                        w[c.toroidal_index(n)] = *cell;
                    }
                    self.stats.rebuilds += 1;
                    self.stats.cells_written += (absence.len() + marks.len()) as u64;
                    Arc::new(w)
                });
            }
            // Solid marks came or went (a Siltback lay down or rose): the
            // backends take the whole window, as when the trench's rock changes.
            let solids = |m: &[(CellCoord, Cell)]| -> Vec<CellCoord> {
                m.iter()
                    .filter(|(_, cell)| is_solid(*cell, solid_min))
                    .map(|(c, _)| *c)
                    .collect()
            };
            let solid_changed = changed && solids(&marks) != solids(&self.marks);
            if solid_changed {
                material.resampled = true;
            }
            if changed && !whole && !solid_changed {
                let coords = |m: &[(CellCoord, Cell)]| -> Vec<CellCoord> {
                    m.iter().map(|(c, _)| *c).collect()
                };
                let old = [self.absence.as_slice(), &coords(&self.marks)].concat();
                let new = [absence.as_slice(), &coords(&marks)].concat();
                if let Some(r) = bbox(&old, &new).and_then(|r| intersect(r, window_rect)) {
                    self.stats.patches += 1;
                    self.stats.patch_cells += r.area() as u64;
                    material.patched.push(r);
                }
            }
            if let Some(w) = &self.window {
                material.window = w.clone();
            }
            self.absence = absence;
            self.echoes = echoes;
            self.marks = marks;
        }

        // Ghost presence in the ghost slices.
        if let (Some(src), Some(ghosts)) = (stream.ghosts(), material.ghosts.as_mut()) {
            let ghost_rect = CellRect::window(src.origin, src.size);
            let mut cells: [Vec<CellCoord>; 2] = Default::default();
            for body in bodies {
                if let BodyPresence::Ghost(layer) = body.presence(depth, tuning) {
                    cells[layer_index(layer)]
                        .extend(body.silhouette(&tuning.silhouette).ghost_cells(ghost_rect));
                }
            }
            for layer in GhostLayer::BOTH {
                let i = layer_index(layer);
                let mut new = std::mem::take(&mut cells[i]);
                normalise(&mut new);
                if new.is_empty() && self.ghost[i].is_empty() {
                    continue;
                }
                let changed = new != self.ghost[i];
                if fresh || changed {
                    self.ghost_layers[i] = (!new.is_empty()).then(|| {
                        let mut l = src.layer(layer).to_vec();
                        for g in &new {
                            l[g.toroidal_index(src.size)] = GHOST_BODY_CELL;
                        }
                        self.stats.ghost_rebuilds += 1;
                        Arc::new(l)
                    });
                }
                if changed
                    && !whole
                    && let Some(r) =
                        bbox(&self.ghost[i], &new).and_then(|r| intersect(r, ghost_rect))
                {
                    ghosts.changed.push(r);
                }
                if let Some(l) = &self.ghost_layers[i] {
                    match layer {
                        GhostLayer::Above => ghosts.above = l.clone(),
                        GhostLayer::Below => ghosts.below = l.clone(),
                    }
                }
                self.ghost[i] = new;
            }
        }
        self.key = Some(key);
    }

    /// Feed the overlay's state into a checksum: the stream key it was built
    /// for and its rasters.
    pub fn hash_into(&self, h: &mut StableHasher) {
        let words = |cells: &[CellCoord]| -> Vec<u32> {
            cells
                .iter()
                .flat_map(|c| [c.0.x as u32, c.0.y as u32])
                .collect()
        };
        match self.key {
            Some(k) => h
                .write_bool(true)
                .write_u64(k.fills)
                .write_u64(k.resamples)
                .write_u64(k.scrolls),
            None => h.write_bool(false),
        };
        h.write_u64(digest(&words(&self.absence)));
        if self.echoes.iter().any(|e| *e > 0) {
            let echoes: Vec<u32> = self.echoes.iter().map(|e| u32::from(*e)).collect();
            h.write_u64(digest(&echoes));
        }
        // Only when there are any, so dives without them keep their checksums.
        if !self.marks.is_empty() {
            let marks: Vec<u32> = self
                .marks
                .iter()
                .flat_map(|(c, cell)| [c.0.x as u32, c.0.y as u32, pack_cell(*cell)])
                .collect();
            h.write_u64(digest(&marks));
        }
        for g in &self.ghost {
            h.write_u64(digest(&words(g)));
        }
    }
}

/// Where the hull touches `body`'s footprint, if it does: the hull point
/// nearest the body's centre among those inside, and the unit horizontal
/// direction from the body toward it (the "wall normal" of the hit).
///
/// The footprint is 30 m long and the body is only kept out of the rock round
/// its centre, so a hull point counts only with open water to it from that
/// centre: nothing is bitten through a wall, and a sub far enough inside a
/// cleft is out of reach (Q353).
pub fn hull_contact(
    body: &ListenerBody,
    sub: &pinger_vessel::VesselState,
    motion: &MotionTuning,
    tuning: &ListenerBodyTuning,
    rock: &dyn DensityField,
) -> Option<(TrenchPos, Vec2)> {
    if (sub.pos.z - body.pos.z).abs() > tuning.absence_band_m {
        return None;
    }
    let r = 0.5 * motion.hull_beam_m;
    let half = (0.5 * motion.hull_length_m - r).max(0.0);
    let fp = body.footprint();
    let grown = fp.grown(r);
    let centre = Vec2::new(sub.pos.x, sub.pos.y);
    let fwd = sub.forward();
    let mut best: Option<(f32, Vec2)> = None;
    for k in -2..=2 {
        let p = centre + fwd * (half * k as f32 / 2.0);
        let q = grown.norm_sq(p);
        if q <= 1.0
            && best.is_none_or(|(bq, _)| q < bq)
            && open_water(rock, body.pos, TrenchPos::new(p.x, p.y, sub.pos.z))
        {
            best = Some((q, p));
        }
    }
    let (_, p) = best?;
    let away = p - fp.centre;
    let normal = if away.length_squared() > 0.0 {
        away.normalize()
    } else {
        -fwd
    };
    Some((TrenchPos::new(p.x, p.y, sub.pos.z), normal))
}

/// No rock on the straight line from `a` to `b`, looked at every metre.
fn open_water(rock: &dyn DensityField, a: TrenchPos, b: TrenchPos) -> bool {
    let d = Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z);
    let n = (d.length() / LINE_OF_WATER_STEP_M).ceil().max(1.0) as u32;
    (0..=n).all(|i| {
        let t = i as f32 / n as f32;
        !rock.is_solid(TrenchPos::new(a.x + d.x * t, a.y + d.y * t, a.z + d.z * t))
    })
}

/// The Listener's body effects. Part of [`PingerCorePlugin`](crate::PingerCorePlugin);
/// headless-safe. Its tunables ([`ListenerBodyTuning`]) are registered by
/// [`GameTunablesPlugin`](crate::tuning::GameTunablesPlugin).
pub struct ListenerBodyPlugin;

impl Plugin for ListenerBodyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ListenerOverlay>()
            .add_message::<ListenerContact>()
            .configure_sets(
                FixedUpdate,
                (
                    ListenerBodySystems::Contact
                        .after(VesselSystems::Step)
                        .before(PerceptionSystems::Impact)
                        .before(PerceptionSystems::Hud)
                        .before(PerceptionSystems::Fathometer)
                        .before(PerceptionSystems::Passive)
                        .before(AcousticsSystems::Record),
                    ListenerBodySystems::Overlay
                        .after(TrenchSystems::Stream)
                        .after(WaveSystems::Clock)
                        .before(WaveSystems::Emit),
                ),
            )
            .add_systems(
                FixedUpdate,
                (
                    listener_contact
                        .in_set(ListenerBodySystems::Contact)
                        .before(listener_sounder_echoes)
                        .run_if(in_state(AppState::Dive))
                        .run_if(resource_exists::<CurrentSector>),
                    listener_sounder_echoes
                        .in_set(ListenerBodySystems::Contact)
                        .run_if(in_state(AppState::Dive))
                        .run_if(resource_exists::<Fathometer>)
                        .run_if(resource_exists::<CurrentSector>),
                    (swim_bodies, apply_overlay)
                        .chain()
                        .in_set(ListenerBodySystems::Overlay)
                        .run_if(resource_exists::<StreamedMaterial>)
                        .run_if(resource_exists::<SliceStream>),
                ),
            )
            .add_systems(OnExit(AppState::Dive), reset_overlay)
            .add_systems(
                FixedLast,
                hash_listener_bodies.in_set(DeterminismSystems::Contribute),
            );
    }
}

/// The bodies in id order.
fn sorted(bodies: &Query<&ListenerBody>) -> Vec<ListenerBody> {
    let mut all: Vec<ListenerBody> = bodies.iter().copied().collect();
    all.sort_by_key(|b| b.id);
    all
}

/// `FixedUpdate` ([`ListenerBodySystems::Overlay`], before the overlay): every
/// body swims on, by how far it moved and turned (Q334).
fn swim_bodies(
    tick: Res<SimTick>,
    tuning: Res<Tuned<ListenerBodyTuning>>,
    mut bodies: Query<&mut ListenerBody>,
) {
    for mut b in &mut bodies {
        let (pos, heading) = (Vec2::new(b.pos.x, b.pos.y), b.heading);
        b.swim.advance(tick.0, pos, heading, &tuning.silhouette);
    }
}

/// `FixedUpdate` ([`ListenerBodySystems::Overlay`]): write the footprints
/// into this tick's [`StreamedMaterial`].
#[allow(clippy::too_many_arguments)]
fn apply_overlay(
    (settings, window, focus): (Res<WaveSimSettings>, Res<WaveWindow>, Query<&WaveFocus>),
    (clock, timing, emissions): (
        Res<WaveClock>,
        Res<Tuned<WaveTiming>>,
        Res<PendingEmissions>,
    ),
    (stream, sector): (Res<SliceStream>, Option<Res<CurrentSector>>),
    tuning: Res<Tuned<ListenerBodyTuning>>,
    fauna: Option<Res<Tuned<crate::ai::CreatureTuning>>>,
    tick: Res<SimTick>,
    bodies: Query<&ListenerBody>,
    creatures: Query<&Creature>,
    prey: Query<&Prey>,
    mut material: ResMut<StreamedMaterial>,
    mut overlay: ResMut<ListenerOverlay>,
) {
    let n = settings.grid_size;
    let whole = UVec2::splat(n);
    let bodies = sorted(&bodies);
    let mut marks = small_creature_marks(
        stream.depth(),
        tick.0,
        &tuning.echoes,
        fauna.as_deref().map(|f| f.chatterer.members),
        &creatures,
        &prey,
    );
    if let (Some(t), Some(sector)) = (fauna.as_deref(), sector.as_deref()) {
        marks.extend(siltback::marks(
            stream.depth(),
            focus.single().ok().map(|f| f.pos),
            &*sector.volume,
            &tuning.echoes,
            &t.siltback,
            creatures.iter(),
        ));
    }
    let pings = if bodies.is_empty() {
        Vec::new()
    } else {
        echo_pings(&emissions.recent, clock.substep, &timing, &tuning.glints)
    };
    overlay.apply(
        &OverlayInput {
            stream: &stream,
            n,
            refill: window.entered.iter().any(|r| r.size == whole),
            bodies: &bodies,
            tuning: &tuning,
            pings: &pings,
            marks: &marks,
        },
        &mut material,
    );
}

/// The body cells of the Latchers and shoals within the echo band of the
/// slice at `depth` (Q253), in id order: Latchers first, then shoals. A
/// Latcher holding the hull is left out (it is on the sub, where the pings
/// start).
fn small_creature_marks(
    depth: f32,
    tick: u64,
    tuning: &EchoTuning,
    full_shoal: Option<u32>,
    creatures: &Query<&Creature>,
    prey: &Query<&Prey>,
) -> Vec<(CellCoord, Cell)> {
    let in_band = |z: f32| (z - depth).abs() <= tuning.band_m;
    let mut latchers: Vec<&Creature> = creatures
        .iter()
        .filter(|c| c.species == Species::Latcher && c.attached.is_none() && in_band(c.body.pos.z))
        .collect();
    latchers.sort_by_key(|c| c.id);
    let mut out: Vec<(CellCoord, Cell)> = latchers
        .iter()
        .flat_map(|c| latcher_cells(c.body.pos, tuning.latcher_radius_m))
        .map(|c| (c, LATCHER_CELL))
        .collect();
    let mut shoals: Vec<&Prey> = prey
        .iter()
        .filter(|p| p.alive() && in_band(p.body.pos.z))
        .collect();
    shoals.sort_by_key(|p| p.id);
    let phase = tuning.shimmer_phase(tick);
    for p in shoals {
        let share = full_shoal.map_or(1.0, |full| p.members as f32 / full.max(1) as f32);
        out.extend(
            shoal_cells(p.id.0, p.body.pos, share, phase, tuning)
                .into_iter()
                .map(|c| (c, SHOAL_CELL)),
        );
    }
    out
}

/// `OnExit(Dive)`: the overlay starts over with the next dive.
fn reset_overlay(mut overlay: ResMut<ListenerOverlay>) {
    overlay.reset();
}

/// `FixedUpdate` ([`ListenerBodySystems::Contact`], in a dive): a body
/// overlapping the hull hits it once per cooldown.
#[allow(clippy::too_many_arguments)]
fn listener_contact(
    tick: Res<SimTick>,
    tuning: Res<Tuned<ListenerBodyTuning>>,
    motion: Res<Tuned<MotionTuning>>,
    noise: Res<Tuned<NoiseTuning>>,
    fauna: Res<Tuned<FaunaTuning>>,
    layout: Option<Res<SectorLayout>>,
    sector: Res<CurrentSector>,
    mut subs: Query<&mut Vessel>,
    mut bodies: Query<(&mut ListenerBody, Option<&mut Creature>)>,
    mut impacts: MessageWriter<HullImpact>,
    mut sounds: MessageWriter<SoundEmitted>,
    mut contacts: MessageWriter<ListenerContact>,
) {
    let Ok(mut sub) = subs.single_mut() else {
        return;
    };
    let mut all: Vec<(Mut<ListenerBody>, Option<Mut<Creature>>)> = bodies.iter_mut().collect();
    all.sort_by_key(|(b, _)| b.id);
    for (mut body, mut creature) in all {
        if tick.0 < body.contact_ready_tick {
            continue;
        }
        // A body with a brain hits only while it is homing on a sound
        // (investigating or hunting): resting, patrolling, striking or
        // recoiling, a hull that drifts into it is not struck (open
        // question Q51; the Latcher's rule, Q40). Nor while it is wary of
        // the sub (Q238), whatever else it is chasing, nor while it owes
        // the sub a warning (Q316). Nor a hull that has been silent long
        // enough to be rock to it (Q244).
        if creature.as_ref().is_some_and(|c| {
            !c.brain
                .will_strike(&brain_tuning(&fauna, c.species, layout.as_deref()))
        }) {
            continue;
        }
        let Some((point, normal)) =
            hull_contact(&body, &sub.state, &motion, &tuning, &*sector.volume)
        else {
            continue;
        };
        let hull = sub.resources.hull_pct;
        let damage = f64::from(tuning.contact_damage_pct).min(hull.max(0.0));
        sub.resources.hull_pct = (hull - damage).clamp(0.0, 100.0);
        let speed = tuning.contact_feel_speed_mps;
        impacts.write(HullImpact {
            tick: tick.0,
            speed,
            damage_pct: damage as f32,
            point,
            normal: normal.extend(0.0),
        });
        let thud = &noise.impact;
        let emission = Emission {
            kind: EmissionKind::Impact,
            pos: point,
            t: tick.0.saturating_sub(1) as f64 / FIXED_TICK_HZ,
            source_level_db: noise.impact_level_db(speed),
            band: thud.band,
            duration_s: thud.duration_s,
            directivity: None,
        };
        sounds.write(SoundEmitted(emission));
        // The thud still reaches the sub and other creatures, but the
        // striking Listener must not count it (Q224): it is its own sound,
        // so its ear skips it (`perception::mark_own_sounds`). A scripted
        // body without a creature has no ears and no own-sounds to mark.
        if let Some(c) = &mut creature {
            c.own_sounds.push(emission);
        }
        contacts.write(ListenerContact {
            tick: tick.0,
            body: body.id,
            damage_pct: damage as f32,
        });
        body.contact_ready_tick = tick.0 + tuning.cooldown_ticks().max(1);
    }
}

/// `FixedUpdate` ([`ListenerBodySystems::Contact`], in a dive): this tick's
/// own pings echo off bodies in the sounder's beam.
fn listener_sounder_echoes(
    tick: Res<SimTick>,
    sector: Res<CurrentSector>,
    tuning: Res<Tuned<ListenerBodyTuning>>,
    sounder: Res<Tuned<FathometerTuning>>,
    bodies: Query<&ListenerBody>,
    mut sounds: MessageReader<SoundEmitted>,
    mut fathometer: ResMut<Fathometer>,
) {
    // Only this tick's sounds (a message can outlive one update).
    let tick_start = tick.0.saturating_sub(1) as f64 / FIXED_TICK_HZ;
    let pings: Vec<Emission> = sounds
        .read()
        .map(|s| s.0)
        .filter(|e| matches!(e.kind, EmissionKind::Ping(_)) && e.t >= tick_start)
        .collect();
    if pings.is_empty() {
        return;
    }
    let bodies = sorted(&bodies);
    for ping in &pings {
        let col = column(&sector.volume, ping.pos.cell());
        for body in &bodies {
            if let Some((surface, depth_m, d)) = sounder_echo(body, ping.pos, &tuning)
                && d <= sounder.sounder_range_m
            {
                let rock = match surface {
                    EchoSurface::Ceiling => col.distance_to_ceiling(ping.pos.z),
                    EchoSurface::Floor => col.distance_to_floor(ping.pos.z),
                };
                if rock.is_none_or(|r| r >= d) {
                    fathometer.add_echo(surface, depth_m, ping.t, 2.0 * d);
                }
            }
        }
    }
}

/// The sounder return a ping at `at` gets from `body`, if the body is in the
/// ghost band and in the beam: the surface (up or down), the depth of the
/// body's near face, and the vertical distance to it. Rock and range are the
/// caller's.
pub fn sounder_echo(
    body: &ListenerBody,
    at: TrenchPos,
    tuning: &ListenerBodyTuning,
) -> Option<(EchoSurface, f32, f32)> {
    let BodyPresence::Ghost(layer) = body.presence(at.z, tuning) else {
        return None;
    };
    let (surface, face) = match layer {
        GhostLayer::Above => (EchoSurface::Ceiling, body.bottom_m()),
        GhostLayer::Below => (EchoSurface::Floor, body.top_m()),
    };
    let d = (face - at.z).abs();
    let off = body.footprint().distance(Vec2::new(at.x, at.y));
    let reach = d * tuning.sounder_beam_half_angle_deg.to_radians().tan();
    (off <= reach).then_some((surface, face, d))
}

/// Checksum contribution: every body in id order, and the overlay.
fn hash_listener_bodies(
    bodies: Query<&ListenerBody>,
    overlay: Res<ListenerOverlay>,
    mut hash: ResMut<StateHash>,
) {
    let bodies = sorted(&bodies);
    // Nothing to add while no body exists and nothing is overlaid, so dives
    // without a Listener keep their checksums.
    if bodies.is_empty() && overlay.is_idle() {
        return;
    }
    hash.add("ai.listener_body", |h| {
        h.write_u64(bodies.len() as u64);
        for b in &bodies {
            b.hash_into(h);
        }
        overlay.hash_into(h);
    });
}

#[cfg(test)]
mod tests;

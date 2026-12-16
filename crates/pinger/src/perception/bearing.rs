//! Where heard sounds came from, as the scope shows it (P5-06, and the
//! P2-18 note of P3-10): two views of the hydrophone's [`HeardCue`]s, never
//! of true positions (ADR 0008 R3).
//!
//! * [`BearingRing`]: the **accessibility bearing ring**, an optional ring
//!   just inside the PPI rim (the scope is centred on the sub, so it rings the
//!   sub) on which every heard contact lights the arc of its bearing sector,
//!   quantised to `sector_deg` (30° by default: 12 arcs, each centred on a
//!   multiple of 30°, north the arc from 345° to 15°). Off by default; the
//!   [`BEARING_RING_KEY`](crate::settings::BEARING_RING_KEY) setting turns it
//!   on (open question Q93).
//! * [`SweepSmear`]: heard contacts **smear their bearing on the passive
//!   ambient sweep**: a faint streak from the sub along the cue's (jittered,
//!   5°-rounded) bearing out to the sweep's range, so a listening pilot sees
//!   where a sound came from without seeing what made it. The sweep's range
//!   is masked by the sub's own noise ([`AmbientSweep`]), so is the smear:
//!   full length running dark, a stub at full throttle (Q95). Always on
//!   (`smear_brightness` 0 switches it off).
//!
//! # What lights them
//! Only **non-self** cues with a bearing: the sub's own sounds (`is_self`)
//! have no bearing and never light anything (Q94). A cue lights its slot
//! (ring sector, or whole-degree bearing for the smear) with an intensity
//! from its **received level** ([`BearingRingTuning::intensity`]: a floor
//! `min_intensity` at `level_dim_db`, rising linearly to 1 at
//! `level_full_db`) on every tick it is active, and each slot then **fades**
//! like phosphor, linearly to dark over `fade_s` (ring) or `smear_fade_s`
//! (smear) after it was last lit. A continuous contact's bearing is
//! re-jittered each tick, so the slots it touches all stay lit: the ring may
//! show two neighbouring arcs for a contact near a sector edge, and the smear
//! is a narrow fan rather than one line.
//!
//! A slot is lit only by a cue the hydrophone hears (`HearingState`):
//! nothing inaudible or masked, nothing before its travel time, nothing a
//! hearing player would not hear. The ring holds no more than the cue
//! readout agents already get (`Observation.heard`).
//!
//! # State
//! [`BearingGlow`] keeps one glow per slot and is stepped once per fixed tick
//! ([`derive_bearings`], [`PerceptionSystems::Bearings`](super::PerceptionSystems::Bearings),
//! after the hearing and the sweep), so the ring and smear are headless data
//! like every other percept; the CRT composite only draws them
//! (`crt/bearing.rs`). Both are presentation derived from hashed state (the
//! cues, the sweep) and the settings, and add nothing to the checksum.

use bevy::prelude::*;
use pinger_core::units::FIXED_TICK_HZ;
use serde::{Deserialize, Serialize};

use super::hearing::{HeardCue, HearingState};
use super::passive::AmbientSweep;
use crate::crt::mapping::tone;
use crate::settings::Settings;
use crate::sim::SimTick;
use crate::tuning::Tuned;

/// Most ring sectors (`sector_deg` >= 5°). The composite's uniform holds this many.
pub const MAX_RING_SECTORS: usize = 72;

/// Most smear streaks drawn at once (the brightest win). The composite's
/// uniform holds this many.
pub const MAX_SMEAR_STREAKS: usize = 16;

/// The bearing ring's and the sweep smear's numbers
/// (`assets/tuning/bearing_ring.ron`). See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BearingRingTuning {
    /// Width of a ring sector, degrees; 360 must be a whole multiple of it,
    /// `[5, 90]`.
    pub sector_deg: f32,
    /// A ring sector fades to dark this long after its last cue, seconds (>= 0).
    pub fade_s: f32,
    /// Received level that lights at `min_intensity`, dB.
    pub level_dim_db: f32,
    /// Received level that lights at full intensity, dB (> `level_dim_db`).
    pub level_full_db: f32,
    /// Intensity of the quietest heard cue, `[0, 1]`.
    pub min_intensity: f32,
    /// A fully lit arc, phosphor persistence units (the CRT shows
    /// `1 − exp(−green_gain · x)`), >= 0.
    pub arc_brightness: f32,
    /// Share of a sector its arc covers (the rest is a gap), `(0, 1]`.
    pub arc_fill: f32,
    /// The ring's radius, fraction of the PPI radius, `(0, 1]`.
    pub radius: f32,
    /// The ring's thickness, pixels (> 0).
    pub width_px: f32,
    /// The whole ring, faintly, while the setting is on, persistence units
    /// (0: only lit arcs show).
    pub track_brightness: f32,
    /// A smear streak at the sub, persistence units; it tapers to dark at the
    /// sweep's range (0: no smear).
    pub smear_brightness: f32,
    /// A smear bearing fades to dark this long after its last cue, seconds (>= 0).
    pub smear_fade_s: f32,
    /// The streak's thickness, pixels (> 0).
    pub smear_width_px: f32,
}

impl Default for BearingRingTuning {
    fn default() -> Self {
        Self {
            sector_deg: 30.0,
            fade_s: 3.0,
            level_dim_db: 60.0,
            level_full_db: 100.0,
            min_intensity: 0.35,
            arc_brightness: 0.2,
            arc_fill: 0.8,
            radius: 0.93,
            width_px: 3.0,
            track_brightness: 0.006,
            smear_brightness: 0.04,
            smear_fade_s: 2.0,
            smear_width_px: 2.0,
        }
    }
}

impl BearingRingTuning {
    /// Reject values the ring cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("sector_deg", self.sector_deg),
            ("fade_s", self.fade_s),
            ("level_dim_db", self.level_dim_db),
            ("level_full_db", self.level_full_db),
            ("min_intensity", self.min_intensity),
            ("arc_brightness", self.arc_brightness),
            ("arc_fill", self.arc_fill),
            ("radius", self.radius),
            ("width_px", self.width_px),
            ("track_brightness", self.track_brightness),
            ("smear_brightness", self.smear_brightness),
            ("smear_fade_s", self.smear_fade_s),
            ("smear_width_px", self.smear_width_px),
        ] {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        if !(5.0..=90.0).contains(&self.sector_deg) {
            return Err(format!("sector_deg {} outside [5, 90]", self.sector_deg));
        }
        let n = 360.0 / self.sector_deg;
        if (n - n.round()).abs() > 1e-3 {
            return Err(format!(
                "sector_deg {} does not divide 360 into whole sectors",
                self.sector_deg
            ));
        }
        if self.fade_s < 0.0 || self.smear_fade_s < 0.0 {
            return Err("fade_s and smear_fade_s must be >= 0".into());
        }
        if self.level_full_db <= self.level_dim_db {
            return Err(format!(
                "level_full_db {} must be above level_dim_db {}",
                self.level_full_db, self.level_dim_db
            ));
        }
        if !(0.0..=1.0).contains(&self.min_intensity) {
            return Err(format!(
                "min_intensity {} outside [0, 1]",
                self.min_intensity
            ));
        }
        if self.arc_brightness < 0.0 || self.track_brightness < 0.0 || self.smear_brightness < 0.0 {
            return Err("brightnesses must be >= 0".into());
        }
        if !(self.arc_fill > 0.0 && self.arc_fill <= 1.0) {
            return Err(format!("arc_fill {} outside (0, 1]", self.arc_fill));
        }
        if !(self.radius > 0.0 && self.radius <= 1.0) {
            return Err(format!("radius {} outside (0, 1]", self.radius));
        }
        if self.width_px <= 0.0 || self.smear_width_px <= 0.0 {
            return Err("width_px and smear_width_px must be > 0".into());
        }
        Ok(())
    }

    /// Ring sectors in a turn.
    pub fn sectors(&self) -> usize {
        ((360.0 / self.sector_deg).round() as usize).clamp(1, MAX_RING_SECTORS)
    }

    /// The ring sector of compass bearing `deg`: sector `k` is centred on
    /// `k · sector_deg`.
    pub fn sector_of(&self, deg: u16) -> usize {
        let n = self.sectors();
        let k = (f32::from(deg) / self.sector_deg).round() as usize;
        k % n
    }

    /// How brightly a cue at received level `level_db` lights its slot, `[0, 1]`.
    pub fn intensity(&self, level_db: i16) -> f32 {
        let span = self.level_full_db - self.level_dim_db;
        let w = ((f32::from(level_db) - self.level_dim_db) / span).clamp(0.0, 1.0);
        self.min_intensity + (1.0 - self.min_intensity) * w
    }
}

/// Seconds → whole ticks.
fn ticks(s: f32) -> u64 {
    (f64::from(s.max(0.0)) * FIXED_TICK_HZ).round() as u64
}

/// One glow per slot that fades linearly to dark over `fade_ticks` after it
/// was last lit (phosphor-like). See the [module docs](self#state).
#[derive(Clone, PartialEq, Default)]
pub struct BearingGlow {
    /// Per slot: the intensity it was last lit with, the tick it was, and
    /// whether the cue that lit it came across a thermocline.
    slots: Vec<(f32, u64, bool)>,
}

impl std::fmt::Debug for BearingGlow {
    /// Only the slots ever lit (360 mostly dark slots are noise in test output).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.slots.iter().enumerate().filter(|(_, s)| s.0 > 0.0))
            .finish()
    }
}

impl BearingGlow {
    /// A dark glow of `n` slots.
    pub fn new(n: usize) -> Self {
        Self {
            slots: vec![(0.0, 0, false); n],
        }
    }

    /// Slots.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// No slots.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Everything dark, `n` slots.
    pub fn reset(&mut self, n: usize) {
        self.slots.clear();
        self.slots.resize(n, (0.0, 0, false));
    }

    /// Light slot `slot` with `intensity` on `tick` (the brighter of what
    /// it shows now and `intensity` wins, and with it whether it came
    /// `across` a thermocline).
    pub fn light(&mut self, slot: usize, intensity: f32, tick: u64, fade_ticks: u64, across: bool) {
        let now = self.at(slot, tick, fade_ticks);
        if let Some(s) = self.slots.get_mut(slot)
            && intensity >= now
            && intensity > 0.0
        {
            *s = (intensity, tick, across);
        }
    }

    /// Whether the cue that last lit `slot` came across a thermocline.
    pub fn across(&self, slot: usize) -> bool {
        self.slots.get(slot).is_some_and(|s| s.2)
    }

    /// Slot `slot`'s intensity on `tick`: as lit, fading linearly to 0
    /// `fade_ticks` after it was lit (at once with 0).
    pub fn at(&self, slot: usize, tick: u64, fade_ticks: u64) -> f32 {
        let Some(&(i, lit, _)) = self.slots.get(slot) else {
            return 0.0;
        };
        let age = tick.saturating_sub(lit);
        if i <= 0.0 || age >= fade_ticks.max(1) {
            return 0.0;
        }
        i * (1.0 - age as f32 / fade_ticks.max(1) as f32)
    }
}

/// Non-self cues with a bearing that are being heard now: bearing, level,
/// and whether it came across a thermocline.
fn contacts<'a>(
    cues: impl IntoIterator<Item = &'a HeardCue>,
) -> impl Iterator<Item = (u16, i16, bool)> {
    cues.into_iter()
        .filter(|c| !c.is_self)
        .filter_map(|c| c.bearing_deg.map(|b| (b % 360, c.level_db, c.across_layer)))
}

/// One lit arc of the ring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RingArc {
    /// Sector index, `0..sectors` (0 is north).
    pub sector: u16,
    /// Compass bearing of the sector centre, degrees.
    pub centre_deg: f32,
    /// Sector width, degrees.
    pub width_deg: f32,
    /// How lit, `(0, 1]` (level and fade).
    pub intensity: f32,
    /// The sound came across a thermocline: drawn in a layer's tint with a gap in the
    /// middle, not green.
    pub across: bool,
}

/// The accessibility bearing ring this tick: the lit arcs, by sector, and
/// whether the ring is on at all. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct BearingRing {
    /// The setting is on (the ring and its faint track are drawn).
    pub on: bool,
    /// Sector width, degrees.
    pub sector_deg: f32,
    /// Lit arcs, by sector.
    pub arcs: Vec<RingArc>,
    glow: BearingGlow,
}

impl BearingRing {
    /// One fixed tick: light the sectors of the cues `active` now (the
    /// hydrophone's active cues), fade the rest. Off (`on` false): dark and
    /// empty.
    pub fn step<'a>(
        &mut self,
        on: bool,
        active: impl IntoIterator<Item = &'a HeardCue>,
        tick: u64,
        tuning: &BearingRingTuning,
    ) {
        let n = tuning.sectors();
        let changed = self.sector_deg != tuning.sector_deg || self.glow.len() != n;
        if !on || changed {
            self.glow.reset(n);
            self.sector_deg = tuning.sector_deg;
        }
        self.on = on;
        self.arcs.clear();
        if !on {
            return;
        }
        let fade = ticks(tuning.fade_s);
        for (bearing, level, across) in contacts(active) {
            let s = tuning.sector_of(bearing);
            self.glow
                .light(s, tuning.intensity(level), tick, fade, across);
        }
        for s in 0..n {
            let intensity = self.glow.at(s, tick, fade);
            if intensity > 0.0 {
                self.arcs.push(RingArc {
                    sector: s as u16,
                    centre_deg: s as f32 * tuning.sector_deg,
                    width_deg: tuning.sector_deg,
                    intensity,
                    across: self.glow.across(s),
                });
            }
        }
    }

    /// Per sector, `0..sectors`, its intensity (0 dark) and whether it is
    /// lit by a sound from across a thermocline.
    pub fn sector_intensities(&self, sectors: usize) -> Vec<(f32, bool)> {
        let mut out = vec![(0.0, false); sectors];
        for a in &self.arcs {
            if let Some(v) = out.get_mut(usize::from(a.sector)) {
                *v = (a.intensity, a.across);
            }
        }
        out
    }
}

/// One smear streak: from the sub along `bearing_deg` out to `length_m`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Streak {
    /// Compass bearing (a cue's), whole degrees.
    pub bearing_deg: u16,
    /// Length: the sweep's range now, metres.
    pub length_m: f32,
    /// How lit at the sub, `(0, 1]` (level and fade); it tapers linearly to
    /// 0 at `length_m`.
    pub intensity: f32,
    /// The sound came across a thermocline: drawn dashed, in the
    /// fathometer's tint of the water layer beyond it, not green.
    pub across: bool,
}

impl Streak {
    /// Persistence (before the tone curve) at `rel` metres from the sub for
    /// a streak `half_width_m` wide on each side (hard-edged, like the CPU
    /// raster's sweep line), at `brightness` persistence for intensity 1.
    pub fn at(&self, rel: Vec2, half_width_m: f32, brightness: f32) -> f32 {
        let b = f32::from(self.bearing_deg).to_radians();
        let dir = Vec2::new(b.sin(), b.cos());
        let along = rel.dot(dir);
        let across = rel.x * dir.y - rel.y * dir.x;
        if self.length_m > 0.0
            && along >= 0.0
            && along <= self.length_m
            && across.abs() <= half_width_m
        {
            brightness * self.intensity * (1.0 - along / self.length_m)
        } else {
            0.0
        }
    }
}

/// Heard bearings smeared on the passive sweep this tick. See the
/// [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct SweepSmear {
    /// The brightest streaks (at most [`MAX_SMEAR_STREAKS`]), by bearing.
    pub streaks: Vec<Streak>,
    glow: BearingGlow,
}

impl SweepSmear {
    /// One fixed tick: light the bearings of the cues `active` now, fade the
    /// rest, and draw each lit bearing out to `range_m` (the sweep's masked
    /// range; `None` without a sweep: no streaks).
    pub fn step<'a>(
        &mut self,
        active: impl IntoIterator<Item = &'a HeardCue>,
        range_m: Option<f32>,
        tick: u64,
        tuning: &BearingRingTuning,
    ) {
        if self.glow.len() != 360 {
            self.glow.reset(360);
        }
        self.streaks.clear();
        let fade = ticks(tuning.smear_fade_s);
        for (bearing, level, across) in contacts(active) {
            self.glow.light(
                usize::from(bearing),
                tuning.intensity(level),
                tick,
                fade,
                across,
            );
        }
        let Some(range) = range_m.filter(|r| *r > 0.0) else {
            return;
        };
        if tuning.smear_brightness <= 0.0 {
            return;
        }
        for deg in 0..360u16 {
            let intensity = self.glow.at(usize::from(deg), tick, fade);
            if intensity > 0.0 {
                self.streaks.push(Streak {
                    bearing_deg: deg,
                    length_m: range,
                    intensity,
                    across: self.glow.across(usize::from(deg)),
                });
            }
        }
        if self.streaks.len() > MAX_SMEAR_STREAKS {
            // Brightest first (ties: lower bearing), then back in bearing order.
            self.streaks.sort_by(|a, b| {
                b.intensity
                    .total_cmp(&a.intensity)
                    .then(a.bearing_deg.cmp(&b.bearing_deg))
            });
            self.streaks.truncate(MAX_SMEAR_STREAKS);
            self.streaks.sort_by_key(|s| s.bearing_deg);
        }
    }

    /// Displayed brightness `[0, 1]` (after the tone curve) at `rel` metres
    /// from the sub: the brightest streak there, `half_width_m` on each side.
    pub fn brightness(
        &self,
        rel: Vec2,
        half_width_m: f32,
        tuning: &BearingRingTuning,
        green_gain: f32,
    ) -> f32 {
        let p = self
            .streaks
            .iter()
            .map(|s| s.at(rel, half_width_m, tuning.smear_brightness))
            .fold(0.0f32, f32::max);
        if p > 0.0 { tone(p, green_gain) } else { 0.0 }
    }
}

/// `FixedUpdate` ([`PerceptionSystems::Bearings`](super::PerceptionSystems::Bearings),
/// in a dive): step the [`BearingRing`] and the [`SweepSmear`] from the
/// hydrophone's active cues.
pub(super) fn derive_bearings(
    tick: Res<SimTick>,
    settings: Res<Settings>,
    tuning: Res<Tuned<BearingRingTuning>>,
    hearing: Option<Res<HearingState>>,
    sweep: Option<Res<AmbientSweep>>,
    mut ring: ResMut<BearingRing>,
    mut smear: ResMut<SweepSmear>,
) {
    let active: Vec<HeardCue> = hearing
        .as_deref()
        .map(|h| h.active().copied().collect())
        .unwrap_or_default();
    ring.step(settings.bearing_ring, &active, tick.0, &tuning);
    smear.step(&active, sweep.map(|s| s.range_m()), tick.0, &tuning);
}

/// `OnExit(Dive)`: nothing heard any more.
pub(super) fn clear_bearings(mut ring: ResMut<BearingRing>, mut smear: ResMut<SweepSmear>) {
    *ring = BearingRing::default();
    *smear = SweepSmear::default();
}

#[cfg(test)]
mod tests {
    use pinger_core::Band;

    use super::super::hearing::Elevation;
    use super::*;

    fn cue(id: u64, bearing: Option<u16>, level_db: i16, is_self: bool) -> HeardCue {
        HeardCue {
            id,
            signature_id: "impact",
            band: Band::Mid,
            level_db,
            snr_db: 10,
            bearing_deg: bearing,
            elevation: Elevation::Level,
            muffle_db: 0,
            across_layer: false,
            onset_tick: 1,
            duration_ticks: 1,
            is_self,
        }
    }

    #[test]
    fn shipped_bearing_ring_ron_parses_as_default() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/tuning/bearing_ring.ron"
        );
        let text = std::fs::read_to_string(path).expect("shipped bearing_ring.ron");
        let shipped: BearingRingTuning = ron::from_str(&text).expect("parse bearing_ring.ron");
        assert_eq!(shipped, BearingRingTuning::default());
        assert_eq!(shipped.validate(), Ok(()));
    }

    #[test]
    fn validation_rejects_sectors_that_do_not_tile_the_turn() {
        let ok = BearingRingTuning::default();
        for bad in [
            BearingRingTuning {
                sector_deg: 25.0,
                ..ok.clone()
            },
            BearingRingTuning {
                sector_deg: 4.0,
                ..ok.clone()
            },
            BearingRingTuning {
                level_full_db: 50.0,
                ..ok.clone()
            },
            BearingRingTuning {
                radius: 1.2,
                ..ok.clone()
            },
            BearingRingTuning {
                fade_s: f32::NAN,
                ..ok.clone()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        for deg in [5.0, 10.0, 15.0, 30.0, 45.0, 90.0] {
            let t = BearingRingTuning {
                sector_deg: deg,
                ..ok.clone()
            };
            assert_eq!(t.validate(), Ok(()), "{deg}");
            assert!(t.sectors() <= MAX_RING_SECTORS);
        }
    }

    #[test]
    fn bearings_quantise_to_30_degree_sectors_centred_on_north() {
        let t = BearingRingTuning::default();
        assert_eq!(t.sectors(), 12);
        for (deg, sector) in [
            (0, 0),
            (14, 0),
            (15, 1), // half-way rounds away from zero
            (16, 1),
            (44, 1),
            (46, 2),
            (90, 3),
            (180, 6),
            (344, 11),
            (346, 0),
            (359, 0),
        ] {
            assert_eq!(t.sector_of(deg), sector, "{deg} deg");
        }
        let fine = BearingRingTuning {
            sector_deg: 10.0,
            ..t
        };
        assert_eq!(fine.sectors(), 36);
        assert_eq!(fine.sector_of(44), 4);
    }

    #[test]
    fn louder_cues_light_brighter_with_a_floor() {
        let t = BearingRingTuning::default();
        assert_eq!(t.intensity(40), t.min_intensity);
        assert_eq!(t.intensity(60), t.min_intensity);
        assert!(t.intensity(80) > t.intensity(70));
        assert_eq!(t.intensity(100), 1.0);
        assert_eq!(t.intensity(130), 1.0);
    }

    #[test]
    fn the_ring_shows_exactly_the_heard_non_self_cues() {
        let t = BearingRingTuning::default();
        let mut ring = BearingRing::default();
        let cues = [
            cue(1, Some(92), 100, false), // east
            cue(2, None, 120, true),      // the sub's own scrubber
            cue(3, Some(181), 60, false), // south, quiet
        ];
        ring.step(true, &cues, 10, &t);
        let lit: Vec<(u16, f32)> = ring.arcs.iter().map(|a| (a.sector, a.intensity)).collect();
        assert_eq!(lit, vec![(3, 1.0), (6, t.min_intensity)]);
        assert_eq!(ring.arcs[0].centre_deg, 90.0);
        assert_eq!(ring.arcs[0].width_deg, 30.0);
        assert!(ring.on);

        // Nothing heard: nothing lit.
        let mut quiet = BearingRing::default();
        quiet.step(true, &[], 10, &t);
        assert!(quiet.arcs.is_empty() && quiet.on);
        // Only self cues: nothing lit.
        quiet.step(true, &[cues[1]], 11, &t);
        assert!(quiet.arcs.is_empty());

        // The setting off: no arcs at all, and switching it on later starts dark.
        let mut off = BearingRing::default();
        off.step(false, &cues, 10, &t);
        assert!(off.arcs.is_empty() && !off.on);
        off.step(true, &[], 11, &t);
        assert!(off.arcs.is_empty());
    }

    #[test]
    fn arcs_fade_linearly_over_fade_s_after_the_cue_ends() {
        let t = BearingRingTuning::default();
        let fade = ticks(t.fade_s);
        assert_eq!(fade, 180);
        let mut ring = BearingRing::default();
        let c = [cue(1, Some(270), 100, false)];
        for tick in 1..=30 {
            ring.step(true, &c, tick, &t);
        }
        assert_eq!(ring.arcs.len(), 1);
        assert_eq!((ring.arcs[0].sector, ring.arcs[0].intensity), (9, 1.0));
        // The cue ends after tick 30.
        let at = |ring: &mut BearingRing, tick: u64| {
            ring.step(true, &[], tick, &t);
            ring.arcs.first().map_or(0.0, |a| a.intensity)
        };
        let mut prev = 1.0;
        for tick in 31..30 + fade {
            let i = at(&mut ring, tick);
            let want = 1.0 - (tick - 30) as f32 / fade as f32;
            assert!((i - want).abs() < 1e-6, "tick {tick}: {i} vs {want}");
            assert!(i < prev);
            prev = i;
        }
        assert_eq!(at(&mut ring, 30 + fade), 0.0);
        assert!(ring.arcs.is_empty());

        // A louder cue relights a fading sector; a quieter one does not dim it.
        let mut ring = BearingRing::default();
        ring.step(true, &[cue(1, Some(0), 100, false)], 1, &t);
        ring.step(true, &[], 91, &t);
        assert!((ring.arcs[0].intensity - 0.5).abs() < 1e-6);
        ring.step(true, &[cue(2, Some(5), 60, false)], 92, &t);
        assert!(ring.arcs[0].intensity > t.min_intensity);
        ring.step(true, &[cue(2, Some(5), 100, false)], 93, &t);
        assert_eq!(ring.arcs[0].intensity, 1.0);
    }

    #[test]
    fn a_sound_from_across_a_thermocline_is_marked_across() {
        let t = BearingRingTuning::default();
        let mut across = cue(1, Some(90), 100, false);
        across.across_layer = true;
        let same = cue(2, Some(270), 100, false);
        let mut ring = BearingRing::default();
        ring.step(true, &[across, same], 1, &t);
        assert_eq!(
            ring.arcs
                .iter()
                .map(|a| (a.sector, a.across))
                .collect::<Vec<_>>(),
            [(3, true), (9, false)]
        );
        let mut smear = SweepSmear::default();
        smear.step(&[across, same], Some(30.0), 1, &t);
        assert_eq!(
            smear
                .streaks
                .iter()
                .map(|s| (s.bearing_deg, s.across))
                .collect::<Vec<_>>(),
            [(90, true), (270, false)]
        );
        // It stays marked while it fades; a louder same-water sound on the
        // bearing takes the slot over.
        smear.step(&[], Some(30.0), 2, &t);
        assert!(smear.streaks[0].across);
        let mut louder = cue(3, Some(90), 120, false);
        louder.across_layer = false;
        smear.step(&[louder], Some(30.0), 3, &t);
        assert!(!smear.streaks[0].across);
    }

    #[test]
    fn the_smear_streaks_heard_bearings_out_to_the_sweep_range() {
        let t = BearingRingTuning::default();
        let mut smear = SweepSmear::default();
        let cues = [cue(1, Some(90), 100, false), cue(2, None, 120, true)];
        smear.step(&cues, Some(30.0), 5, &t);
        assert_eq!(
            smear.streaks,
            vec![Streak {
                bearing_deg: 90,
                length_m: 30.0,
                intensity: 1.0,
                across: false,
            }]
        );
        // East of the sub, on the streak, tapering out to the range.
        let near = smear.brightness(Vec2::new(5.0, 0.0), 0.5, &t, 1.5);
        let far = smear.brightness(Vec2::new(25.0, 0.0), 0.5, &t, 1.5);
        assert!(near > far && far > 0.0);
        assert!(near < 0.06, "faint: {near}");
        assert_eq!(smear.brightness(Vec2::new(31.0, 0.0), 0.5, &t, 1.5), 0.0);
        assert_eq!(smear.brightness(Vec2::new(-5.0, 0.0), 0.5, &t, 1.5), 0.0);
        assert_eq!(smear.brightness(Vec2::new(5.0, 2.0), 0.5, &t, 1.5), 0.0);

        // Masked like the sweep: a deafened sweep's short range, a short streak.
        smear.step(&cues, Some(4.0), 6, &t);
        assert_eq!(smear.streaks[0].length_m, 4.0);
        assert_eq!(smear.brightness(Vec2::new(5.0, 0.0), 0.5, &t, 1.5), 0.0);
        // No sweep, or the smear dialled off: no streaks.
        smear.step(&cues, None, 7, &t);
        assert!(smear.streaks.is_empty());
        let off = BearingRingTuning {
            smear_brightness: 0.0,
            ..t.clone()
        };
        smear.step(&cues, Some(30.0), 8, &off);
        assert!(smear.streaks.is_empty());

        // At most MAX_SMEAR_STREAKS, the brightest.
        let many: Vec<HeardCue> = (0..40u16)
            .map(|k| cue(u64::from(k), Some(k * 9), 60 + k as i16, false))
            .collect();
        let mut smear = SweepSmear::default();
        smear.step(&many, Some(30.0), 1, &t);
        assert_eq!(smear.streaks.len(), MAX_SMEAR_STREAKS);
        assert!(smear.streaks.iter().all(|s| s.bearing_deg >= 24 * 9));
        assert!(
            smear
                .streaks
                .windows(2)
                .all(|w| w[0].bearing_deg < w[1].bearing_deg)
        );
    }
}

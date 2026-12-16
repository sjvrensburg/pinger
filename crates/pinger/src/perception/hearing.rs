//! What the sub's hydrophone hears (P3-10, ADR 0008 R3): every sound a human
//! in the sub would hear, as [`HeardCue`]s. The audio (P5-03) and the
//! bearing ring (P5-06) render these cues and nothing else; agents get them
//! in their observation.
//!
//! # Listening
//! The hydrophone is an ordinary listener of the shared sounds-in-flight
//! store ([`crate::acoustics`]): at the sub's position (the hull centre,
//! **at evaluation time**), with its own [`Ear`], it is handed each sound on
//! the tick the sound's front reaches it (`t + r / c`, see the
//! [arrival rule](crate::acoustics#arrival-rule)), and the acoustic ledger
//! decides whether it is audible over the noise:
//!
//! ```text
//! noise(band)   = ambient(band) ⊕ self(band)                      (power sum, PerBand::power_add)
//! self(band)    = own(band) − self_noise_isolation_db(band)
//! own(band)     = power sum of the sub's own sounds in force in that band, at 1 m
//! audible       ⇔ RL > max(threshold_db, noise(band) + snr_min_db)
//! ```
//!
//! `ambient` is the environment's (`acoustics.ron`, `default_listener.ambient_db`).
//! `own` follows the P2-18 own-noise rule
//! ([`OwnNoise`](pinger_acoustics::passive::OwnNoise)) per band: this
//! tick's continuous sources, plus own impulses (blows, floods, impacts,
//! creaks, own pings) within their `duration_s`. Unlike `OwnNoise` it keeps
//! each source's power, so a self cue's SNR can leave the cue's own source
//! out exactly. The isolation (50 dB in Low, 40 above, by default; Q244) is how much quieter the
//! sub's own machinery is at its hydrophone than at 1 m. So running loud
//! raises the noise floor and masks quiet contacts; running dark (scrubber,
//! heater, thrusters off) leaves only the ambient. With the defaults a sound
//! must exceed 68 / 62 / 60 dB (Low / Mid / High) running dark, ≈ 68.3 dB in
//! Low idling with everything on, ≈ 71 dB at half throttle and ≈ 81 dB at
//! full throttle (whose cavitation also lifts High to ≈ 111 dB).
//!
//! # Own sounds: `self` cues
//! A sound counts as the sub's own when it starts within a hull length
//! ([`MotionTuning::hull_length_m`]) of the sub (the P2-18 rule: emissions
//! carry no source id) and is not foreign
//! ([`EmissionKind::is_foreign`]: a creature's, or a clatter charge's
//! click): an attached Latcher's scrape (`latcher.scrape`, P3-05) starts
//! on the hull but is a contact, heard as a world cue with a bearing (open
//! question Q41), and so is a charge's click however near it lies (P3-07,
//! Q68). Own sounds are never run through the ledger (the
//! ear marks them delivered at once); they become **self cues**, heard at
//! once, never masked, the way a pilot hears their own scrubber:
//!
//! * each **running continuous source** (scrubber, heater, thrusters,
//!   cavitation, pumps) is **one ongoing cue** while it runs (onset = the
//!   first tick, duration growing), ending on the first tick it is not
//!   emitted;
//! * each **own impulse** (a blow, flood, manipulator, creak, impact, own
//!   ping) is one cue lasting its `duration_s` (at least a tick).
//!
//! Their level is the level at the hydrophone (`SL − isolation`) and their
//! SNR is against the ambient plus the sub's other noise. They have no
//! bearing and are `level`.
//!
//! # Cues
//! An audible world sound becomes a [`HeardCue`]:
//!
//! * `signature_id`: a stable string per [`EmissionKind`] ([`signature_id`]),
//!   the band in its own field. What each one sounds like (band, cadence,
//!   rhythm) is on the signature sheet, `docs/design/signatures.md` (P5-05):
//!
//!   | Kind | `signature_id` | Kind | `signature_id` |
//!   |---|---|---|---|
//!   | `Scrubber` | `scrubber` | `Manipulator` | `manipulator` |
//!   | `HeaterTick` | `heater` | `HullCreak` | `hull_creak` |
//!   | `Thrusters` | `thrusters` | `Impact` | `impact` |
//!   | `Cavitation` | `cavitation` | `Ping(Tick)` | `ping.tick` |
//!   | `Pump` | `pump` | `Ping(Sweep)` | `ping.sweep` |
//!   | `VentHiss` | `vent_hiss` | `Ping(Pulse)` | `ping.pulse` |
//!   | `Flood` | `flood` | `LatcherScrape` | `latcher.scrape` |
//!   | `ClatterClick` | `clatter.click` | `ListenerPresence` | `listener.presence` |
//!   | `ClatterLaunch` | `clatter.launch` | `ManipulatorWhine` | `manipulator.whine` |
//!   | `RecorderBeacon` | `recorder.beacon` | `BuoyBeacon` | `buoy.beacon` |
//!   | `ChattererClick` | `chatterer.click` | `ListenerKill` | `listener.kill` |
//!   | `ListenerWarning` | `listener.warning` | | |
//!
//! * `level_db`, `snr_db`: received level and its margin over the noise,
//!   whole dB.
//! * `muffle_db`: how much of the loss was rock and thermoclines (the
//!   ledger's occlusion plus thermocline terms), whole dB: how dull the
//!   sound is, which an ear hears (P5-03's low-pass, open question Q113).
//! * `bearing_deg`: compass bearing from the sub to the true origin, plus a
//!   uniform jitter of `± bearing_jitter_deg`, rounded to `bearing_step_deg`
//!   and then to whole degrees, `0..=359` (defaults ± 7.5°, 5° steps: about
//!   what a human gets from HRTF; better with the phase-11 upgrade). The
//!   jitter is drawn from the run seed's [`HEARING_STREAM`] sub-stream,
//!   seeded per cue and tick (`derive(HEARING_STREAM).derive_index(id).derive_index(tick)`),
//!   so it never depends on what else was heard.
//! * `elevation`: `above` / `level` / `below`, from the elevation angle of
//!   the true origin seen from the sub: beyond `± elevation_level_deg`
//!   (10°) above or below the horizontal, else `level`.
//! * `onset_tick` (the tick it was first heard: the arrival) and
//!   `duration_ticks`.
//!
//! **Continuous** world sources (one emission per tick) coalesce into one
//! ongoing cue per (signature, band) while they stay audible: each tick it
//! is heard its level, SNR, bearing and elevation follow the loudest of that
//! tick's arrivals; it ends when nothing audible of it arrived for more than
//! `continuous_hold_s` (a moving sub can miss a tick of arrivals). Two
//! identical continuous sources heard at once share a cue. **Impulses** are
//! one cue each, lasting their `duration_s`. **Periodic** impulses (the
//! beacons of P6-02, [`EmissionKind::is_periodic`]) coalesce like continuous
//! sources, each pulse refreshing the cue's level and bearing, and end
//! after `periodic_hold_s` without an audible pulse (longer than the
//! slowest beacon's period): a beacon is one steady cue while it is heard,
//! not a new cue (and a new `heard` event) every few seconds (open question
//! Q122).
//!
//! A cue never carries the true origin, the range, the emitter's identity
//! beyond the signature, or anything inaudible.
//!
//! Defaults and their reasons: open questions Q36 (masking), Q37 (self
//! cues), Q38 (precision, coalescing, signatures), Q39 (arrival, retention).
//!
//! # State
//! [`HearingState`] is inserted on entering a dive and removed on leaving
//! it. It holds the active cues (in onset order) and the cues that ended in
//! the last `recent_s` (at most `max_recent`, oldest first), the ear, the
//! own impulses in force and the next cue id, and is hashed.
//!
//! # Cost
//! Measured (release, `perf_hearing` in the tests, `test_sector`, the sub at
//! the spawn with everything on, 50 world impulses in flight from all four
//! chambers, each marched once on arrival): record + prune + hear costs
//! **2.6 µs per tick** on average (max 12 µs) idling, with 246 own sounds
//! in flight, and **6.0 µs** (max 11 µs) at full throttle, with 863.

use std::collections::VecDeque;

use bevy::prelude::*;
use pinger_acoustics::ledger::{AcousticEnv, Ledger, LedgerTuning, Listener, PerBand};
use pinger_acoustics::timing::WaveTiming;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, EmissionKind, PingKind, Seed, StableHasher, TrenchPos};
use pinger_vessel::MotionTuning;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use crate::acoustics::{
    Arrival, Ear, SoundId, SoundInFlight, SoundsInFlight, TICK_SLACK, acoustic_env,
};
use crate::determinism::StateHash;
use crate::runtime::RunSeed;
use crate::sim::SimTick;
use crate::trench::CurrentSector;
use crate::tuning::Tuned;
use crate::vessel::Vessel;

/// The labelled sub-stream of the run seed the bearing jitter draws from.
pub const HEARING_STREAM: &str = "perception/hearing";

/// Largest [`HydrophoneTuning::max_recent`].
pub const MAX_RECENT_LIMIT: u32 = 1024;

/// The hydrophone's constants (`assets/tuning/hearing.ron`). See the
/// [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HydrophoneTuning {
    /// Quietest level it hears at all, dB.
    pub threshold_db: f32,
    /// How far above the noise a sound must be to stand out, dB.
    pub snr_min_db: f32,
    /// How much quieter the sub's own sounds are at its hydrophone than at
    /// 1 m, per band, dB (>= 0).
    pub self_noise_isolation_db: PerBand,
    /// Half-width of the uniform bearing jitter, degrees (`[0, 180]`).
    pub bearing_jitter_deg: f32,
    /// Bearings are rounded to this, degrees (`(0, 90]`).
    pub bearing_step_deg: f32,
    /// Within this angle above or below the horizontal a sound is `level`,
    /// degrees (`[0, 90]`).
    pub elevation_level_deg: f32,
    /// A continuous world cue ends after this long without an audible
    /// arrival, seconds (>= 0).
    pub continuous_hold_s: f32,
    /// A periodic world cue (a beacon) ends after this long without an
    /// audible pulse, seconds (>= 0; keep it above the slowest beacon's
    /// period, `recorders.ron`).
    pub periodic_hold_s: f32,
    /// Ended cues are kept this long, seconds (>= 0).
    pub recent_s: f32,
    /// ... and at most this many (`<= 1024`).
    pub max_recent: u32,
}

impl Default for HydrophoneTuning {
    fn default() -> Self {
        Self {
            threshold_db: 55.0,
            snr_min_db: 6.0,
            // Low: Q244, the Listener is heard in time at cruise.
            self_noise_isolation_db: PerBand {
                low: 50.0,
                mid: 40.0,
                high: 40.0,
            },
            bearing_jitter_deg: 7.5,
            bearing_step_deg: 5.0,
            elevation_level_deg: 10.0,
            continuous_hold_s: 0.25,
            periodic_hold_s: 4.0,
            recent_s: 10.0,
            max_recent: 32,
        }
    }
}

impl HydrophoneTuning {
    /// Reject values the hydrophone cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let iso = self.self_noise_isolation_db;
        for (name, v) in [
            ("threshold_db", self.threshold_db),
            ("snr_min_db", self.snr_min_db),
            ("self_noise_isolation_db.low", iso.low),
            ("self_noise_isolation_db.mid", iso.mid),
            ("self_noise_isolation_db.high", iso.high),
            ("bearing_jitter_deg", self.bearing_jitter_deg),
            ("bearing_step_deg", self.bearing_step_deg),
            ("elevation_level_deg", self.elevation_level_deg),
            ("continuous_hold_s", self.continuous_hold_s),
            ("periodic_hold_s", self.periodic_hold_s),
            ("recent_s", self.recent_s),
        ] {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        if iso.low < 0.0 || iso.mid < 0.0 || iso.high < 0.0 {
            return Err(format!("self_noise_isolation_db {iso:?} must be >= 0"));
        }
        if !(0.0..=180.0).contains(&self.bearing_jitter_deg) {
            return Err(format!(
                "bearing_jitter_deg {} outside [0, 180]",
                self.bearing_jitter_deg
            ));
        }
        if !(self.bearing_step_deg > 0.0 && self.bearing_step_deg <= 90.0) {
            return Err(format!(
                "bearing_step_deg {} outside (0, 90]",
                self.bearing_step_deg
            ));
        }
        if !(0.0..=90.0).contains(&self.elevation_level_deg) {
            return Err(format!(
                "elevation_level_deg {} outside [0, 90]",
                self.elevation_level_deg
            ));
        }
        if self.continuous_hold_s < 0.0 || self.periodic_hold_s < 0.0 || self.recent_s < 0.0 {
            return Err("continuous_hold_s, periodic_hold_s and recent_s must be >= 0".into());
        }
        if self.max_recent > MAX_RECENT_LIMIT {
            return Err(format!(
                "max_recent {} above {MAX_RECENT_LIMIT}",
                self.max_recent
            ));
        }
        Ok(())
    }

    /// `continuous_hold_s` in whole ticks.
    fn hold_ticks(&self) -> u64 {
        (f64::from(self.continuous_hold_s) * FIXED_TICK_HZ).round() as u64
    }

    /// `periodic_hold_s` in whole ticks.
    fn periodic_hold_ticks(&self) -> u64 {
        (f64::from(self.periodic_hold_s) * FIXED_TICK_HZ).round() as u64
    }

    /// `recent_s` in whole ticks.
    fn recent_ticks(&self) -> u64 {
        (f64::from(self.recent_s) * FIXED_TICK_HZ).round() as u64
    }

    /// The bearing shown for a true compass bearing `true_deg` with a
    /// uniform draw `u` in `[0, 1)`: jittered, rounded to the step, whole
    /// degrees `0..=359`.
    pub fn quantise_bearing(&self, true_deg: f32, u: f32) -> u16 {
        let b = true_deg + (2.0 * u - 1.0) * self.bearing_jitter_deg;
        let step = self.bearing_step_deg;
        let q = (b / step).round() * step;
        (q.round() as i64).rem_euclid(360) as u16
    }

    /// Where a sound from `origin` seems to come from, vertically, for a
    /// listener at `at`.
    pub fn elevation(&self, at: TrenchPos, origin: TrenchPos) -> Elevation {
        let h = (origin.x - at.x).hypot(origin.y - at.y);
        // z is depth: a shallower origin is above.
        let up = at.z - origin.z;
        let deg = up.atan2(h).to_degrees();
        if deg > self.elevation_level_deg {
            Elevation::Above
        } else if deg < -self.elevation_level_deg {
            Elevation::Below
        } else {
            Elevation::Level
        }
    }
}

/// Compass bearing from `at` to `origin`, degrees (0 north, clockwise).
pub fn true_bearing_deg(at: TrenchPos, origin: TrenchPos) -> f32 {
    (origin.x - at.x).atan2(origin.y - at.y).to_degrees()
}

/// Vertical direction of a cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Elevation {
    /// More than `elevation_level_deg` above the horizontal.
    Above,
    /// Within it.
    Level,
    /// More than it below.
    Below,
}

impl Elevation {
    fn code(self) -> u8 {
        self as u8
    }
}

/// The stable signature string of a kind of sound (see the
/// [module docs](self#cues) and the signature sheet,
/// `docs/design/signatures.md`).
pub fn signature_id(kind: EmissionKind) -> &'static str {
    match kind {
        EmissionKind::Scrubber => "scrubber",
        EmissionKind::HeaterTick => "heater",
        EmissionKind::Thrusters => "thrusters",
        EmissionKind::Cavitation => "cavitation",
        EmissionKind::Pump => "pump",
        EmissionKind::VentHiss => "vent_hiss",
        EmissionKind::Flood => "flood",
        EmissionKind::Manipulator => "manipulator",
        EmissionKind::HullCreak => "hull_creak",
        EmissionKind::Impact => "impact",
        EmissionKind::Ping(PingKind::Tick) => "ping.tick",
        EmissionKind::Ping(PingKind::Sweep) => "ping.sweep",
        EmissionKind::Ping(PingKind::Pulse) => "ping.pulse",
        EmissionKind::LatcherScrape => "latcher.scrape",
        EmissionKind::ListenerPresence => "listener.presence",
        EmissionKind::ClatterClick => "clatter.click",
        EmissionKind::ClatterLaunch => "clatter.launch",
        EmissionKind::RecorderBeacon => "recorder.beacon",
        EmissionKind::BuoyBeacon => "buoy.beacon",
        EmissionKind::ManipulatorWhine => "manipulator.whine",
        EmissionKind::ChattererClick => "chatterer.click",
        EmissionKind::ListenerKill => "listener.kill",
        EmissionKind::ListenerWarning => "listener.warning",
    }
}

/// Every kind of sound, in [`signature_id`]'s table order.
pub const SIGNATURE_KINDS: [EmissionKind; 23] = [
    EmissionKind::Scrubber,
    EmissionKind::HeaterTick,
    EmissionKind::Thrusters,
    EmissionKind::Cavitation,
    EmissionKind::Pump,
    EmissionKind::VentHiss,
    EmissionKind::Flood,
    EmissionKind::Manipulator,
    EmissionKind::HullCreak,
    EmissionKind::Impact,
    EmissionKind::Ping(PingKind::Tick),
    EmissionKind::Ping(PingKind::Sweep),
    EmissionKind::Ping(PingKind::Pulse),
    EmissionKind::LatcherScrape,
    EmissionKind::ListenerPresence,
    EmissionKind::ClatterClick,
    EmissionKind::ClatterLaunch,
    EmissionKind::RecorderBeacon,
    EmissionKind::BuoyBeacon,
    EmissionKind::ManipulatorWhine,
    EmissionKind::ChattererClick,
    EmissionKind::ListenerKill,
    EmissionKind::ListenerWarning,
];

/// The kind of sound a signature names ([`signature_id`] backwards), if
/// any: what a listener knows from the sound itself (e.g. whether it goes
/// on, [`EmissionKind::is_continuous`]).
pub fn signature_kind(signature_id: &str) -> Option<EmissionKind> {
    SIGNATURE_KINDS
        .into_iter()
        .find(|k| self::signature_id(*k) == signature_id)
}

/// One thing the hydrophone hears. See the [module docs](self#cues).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeardCue {
    /// Unique within the dive, increasing with onset.
    pub id: u64,
    /// What it sounds like ([`signature_id`]).
    pub signature_id: &'static str,
    /// Its band.
    pub band: Band,
    /// Received level at the hydrophone, whole dB.
    pub level_db: i16,
    /// Level over the noise in its band, whole dB.
    pub snr_db: i16,
    /// Compass bearing, quantised and jittered, `0..=359`; `None` for a
    /// self cue (it comes from the sub).
    pub bearing_deg: Option<u16>,
    /// Above, level or below.
    pub elevation: Elevation,
    /// How muffled it sounds: the part of its transmission loss spent in
    /// rock and thermoclines (the ledger's `occlusion + thermocline`), whole
    /// dB, `>= 0`; 0 for a self cue and in open water. What an ear hears as
    /// a duller, darker sound (P5-03 lowers the cutoff of its low-pass by
    /// it, open question Q113); never which of the two it was, or where.
    pub muffle_db: i16,
    /// It came through at least one thermocline (the ledger charged a
    /// thermocline loss); never for a self cue. The scope draws its bearing
    /// in the thermocline band's amber (open question Q237).
    pub across_layer: bool,
    /// The tick it was first heard.
    pub onset_tick: u64,
    /// Ticks it has lasted so far (ongoing) or lasted (ended); at least 1.
    pub duration_ticks: u32,
    /// One of the sub's own sounds.
    pub is_self: bool,
}

impl HeardCue {
    /// The last tick it was heard on (`onset + duration − 1`).
    pub fn last_tick(&self) -> u64 {
        self.onset_tick + u64::from(self.duration_ticks.max(1)) - 1
    }

    fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.id)
            .write_str(self.signature_id)
            .write(&[
                self.band as u8,
                self.elevation.code(),
                u8::from(self.is_self),
                u8::from(self.across_layer),
            ])
            .write_i64(i64::from(self.level_db))
            .write_i64(i64::from(self.snr_db))
            .write_i64(i64::from(self.muffle_db))
            .write_u64(self.bearing_deg.map_or(u64::MAX, u64::from))
            .write_u64(self.onset_tick)
            .write_u64(u64::from(self.duration_ticks));
    }
}

/// An active cue and how it ends.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Track {
    cue: HeardCue,
    kind: EmissionKind,
    /// A continuous or periodic source (else an impulse of fixed duration):
    /// one cue while it keeps arriving.
    continuous: bool,
    /// The last tick it was heard (continuous, periodic).
    last_tick: u64,
}

/// What the hydrophone needs from the world this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HydrophoneInput {
    /// This fixed tick (1-based).
    pub tick: u64,
    /// The run seed.
    pub seed: Seed,
    /// The sub's position now (the hydrophone).
    pub pos: TrenchPos,
    /// Sounds starting within this of the sub are its own, metres.
    pub hull_length_m: f32,
    /// Ambient noise per band, dB.
    pub ambient_db: PerBand,
}

/// The hydrophone during a dive: active and recent cues, and what it needs
/// to hear the next tick. See the [module docs](self).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct HearingState {
    ear: Ear,
    impulses: Vec<OwnSound>,
    noise_db: Option<PerBand>,
    next_id: u64,
    active: Vec<Track>,
    recent: VecDeque<HeardCue>,
    arrivals: Vec<Arrival>,
}

fn lin(db: f32) -> f64 {
    10f64.powf(f64::from(db) / 10.0)
}

fn db(lin: f64) -> f32 {
    if lin > 0.0 {
        (10.0 * lin.log10()) as f32
    } else {
        f32::NEG_INFINITY
    }
}

fn whole_db(v: f32) -> i16 {
    v.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

impl HearingState {
    /// A fresh hydrophone (a new dive).
    pub fn new() -> Self {
        Self::default()
    }

    /// The cues being heard now, oldest onset first.
    pub fn active(&self) -> impl Iterator<Item = &HeardCue> {
        self.active.iter().map(|t| &t.cue)
    }

    /// Cues that ended recently, oldest end first.
    pub fn recent(&self) -> impl Iterator<Item = &HeardCue> {
        self.recent.iter()
    }

    /// The cues that started on `tick` (they are still active at its end).
    pub fn started_on(&self, tick: u64) -> impl Iterator<Item = &HeardCue> {
        self.active().filter(move |c| c.onset_tick == tick)
    }

    /// The noise per band at the hydrophone on the last tick (ambient plus
    /// self-noise), dB; `None` before the first tick.
    pub fn noise_db(&self) -> Option<PerBand> {
        self.noise_db
    }

    /// The ear (delivery state).
    pub fn ear(&self) -> &Ear {
        &self.ear
    }

    /// Hear one fixed tick: the own sounds recorded this tick become self
    /// cues, the world sounds arriving this tick go through the ledger
    /// against the noise, and cues that stopped end. See the
    /// [module docs](self).
    pub fn step(
        &mut self,
        input: &HydrophoneInput,
        sounds: &SoundsInFlight,
        env: &AcousticEnv,
        ledger: &Ledger,
        tuning: &HydrophoneTuning,
    ) {
        let tick = input.tick;
        let now_s = tick.saturating_sub(1) as f64 / FIXED_TICK_HZ;
        let iso = tuning.self_noise_isolation_db;

        // Own sounds: heard as self cues, never through the ledger.
        let own: Vec<SoundInFlight> = sounds
            .emitted_on(tick)
            .filter(|s| {
                !s.emission.kind.is_foreign()
                    && distance(s.emission.pos, input.pos) <= input.hull_length_m
            })
            .copied()
            .collect();
        for s in &own {
            self.ear.mark(s.id);
        }
        // Own noise in force: this tick's continuous sources, and own
        // impulses until `t + duration_s` (the P2-18 `OwnNoise` rule), each
        // at the hydrophone, kept per source so a self cue's SNR can leave
        // itself out exactly.
        self.impulses.retain(|i| i.end_s > now_s);
        let mut in_force: Vec<OwnSound> = Vec::new();
        for s in own
            .iter()
            .filter(|s| s.emission.source_level_db.is_finite())
        {
            let e = s.emission;
            let at_hydrophone = OwnSound {
                id: s.id,
                band: e.band,
                level_db: e.source_level_db - iso.get(e.band),
                end_s: e.t + f64::from(e.duration_s.max(0.0)),
            };
            if e.kind.is_continuous() {
                in_force.push(at_hydrophone);
            } else if at_hydrophone.end_s > now_s {
                self.impulses.push(at_hydrophone);
            }
        }
        in_force.extend_from_slice(&self.impulses);
        let noise_without = |band: Band, skip: Option<SoundId>| -> f32 {
            let mut sum = lin(input.ambient_db.get(band));
            for o in in_force
                .iter()
                .filter(|o| o.band == band && Some(o.id) != skip)
            {
                sum += lin(o.level_db);
            }
            db(sum)
        };
        let noise = PerBand {
            low: noise_without(Band::Low, None),
            mid: noise_without(Band::Mid, None),
            high: noise_without(Band::High, None),
        };
        self.noise_db = Some(noise);

        for s in &own {
            let e = s.emission;
            let level = e.source_level_db - iso.get(e.band);
            let heard = Heard {
                kind: e.kind,
                band: e.band,
                level_db: level,
                snr_db: level - noise_without(e.band, Some(s.id)),
                muffle_db: 0.0,
                across_layer: false,
                origin: None,
                duration_s: e.duration_s,
            };
            self.hear(heard, true, input, tuning);
        }

        // World sounds arriving now.
        let listener = Listener {
            pos: input.pos,
            threshold_db: tuning.threshold_db,
            snr_min_db: tuning.snr_min_db,
            noise_db: noise,
        };
        let mut arrivals = std::mem::take(&mut self.arrivals);
        sounds.hear(&mut self.ear, &listener, tick, env, ledger, &mut arrivals);
        // Continuous sources: the loudest arrival of each (kind, band) this tick.
        let mut loudest: Vec<&Arrival> = Vec::new();
        for a in arrivals.iter().filter(|a| a.reception.audible) {
            let e = &a.sound.emission;
            if !e.kind.is_continuous() {
                continue;
            }
            match loudest
                .iter_mut()
                .find(|l| l.sound.emission.kind == e.kind && l.sound.emission.band == e.band)
            {
                Some(l) if a.reception.received_level_db > l.reception.received_level_db => *l = a,
                Some(_) => {}
                None => loudest.push(a),
            }
        }
        let heard: Vec<Heard> = arrivals
            .iter()
            .filter(|a| a.reception.audible && !a.sound.emission.kind.is_continuous())
            .chain(loudest)
            .map(|a| Heard {
                kind: a.sound.emission.kind,
                band: a.sound.emission.band,
                level_db: a.reception.received_level_db,
                snr_db: a.reception.snr_db,
                muffle_db: a.reception.loss.occlusion_db + a.reception.loss.thermocline_db,
                across_layer: a.reception.loss.thermocline_db > 0.0,
                origin: Some(a.sound.emission.pos),
                duration_s: a.sound.emission.duration_s,
            })
            .collect();
        for h in heard {
            self.hear(h, false, input, tuning);
        }
        self.arrivals = arrivals;

        self.end_cues(tick, tuning);
    }

    /// Start or refresh the cue for `h`.
    fn hear(
        &mut self,
        h: Heard,
        is_self: bool,
        input: &HydrophoneInput,
        tuning: &HydrophoneTuning,
    ) {
        let tick = input.tick;
        let continuous = h.kind.is_continuous() || h.kind.is_periodic();
        let existing = continuous
            .then(|| {
                self.active.iter().position(|t| {
                    t.continuous
                        && t.kind == h.kind
                        && t.cue.band == h.band
                        && t.cue.is_self == is_self
                })
            })
            .flatten();
        let id = match existing {
            Some(i) => self.active[i].cue.id,
            None => {
                self.next_id += 1;
                self.next_id
            }
        };
        let (bearing_deg, elevation) = match h.origin {
            Some(origin) => {
                let mut rng = ChaCha8Rng::seed_from_u64(
                    input
                        .seed
                        .derive(HEARING_STREAM)
                        .derive_index(id)
                        .derive_index(tick)
                        .0,
                );
                let u = (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
                (
                    Some(tuning.quantise_bearing(true_bearing_deg(input.pos, origin), u)),
                    tuning.elevation(input.pos, origin),
                )
            }
            None => (None, Elevation::Level),
        };
        let fresh = |onset_tick: u64, duration_ticks: u32| HeardCue {
            id,
            signature_id: signature_id(h.kind),
            band: h.band,
            level_db: whole_db(h.level_db),
            snr_db: whole_db(h.snr_db),
            muffle_db: whole_db(h.muffle_db.max(0.0)),
            across_layer: h.across_layer,
            bearing_deg,
            elevation,
            onset_tick,
            duration_ticks,
            is_self,
        };
        match existing {
            Some(i) => {
                let t = &mut self.active[i];
                let duration = (tick - t.cue.onset_tick + 1).min(u64::from(u32::MAX)) as u32;
                t.cue = fresh(t.cue.onset_tick, duration);
                t.last_tick = tick;
            }
            None => {
                let duration = if continuous {
                    1
                } else {
                    (f64::from(h.duration_s.max(0.0)) * FIXED_TICK_HZ - TICK_SLACK)
                        .ceil()
                        .clamp(1.0, f64::from(u32::MAX)) as u32
                };
                self.active.push(Track {
                    cue: fresh(tick, duration),
                    kind: h.kind,
                    continuous,
                    last_tick: tick,
                });
            }
        }
    }

    /// Move the cues that stopped by the end of `tick` to the recent list,
    /// and forget the old ones.
    fn end_cues(&mut self, tick: u64, tuning: &HydrophoneTuning) {
        let hold = tuning.hold_ticks();
        let periodic_hold = tuning.periodic_hold_ticks();
        let mut i = 0;
        while i < self.active.len() {
            let t = self.active[i];
            let ended = if !t.continuous {
                t.cue.last_tick() < tick
            } else if t.cue.is_self {
                t.last_tick < tick
            } else if t.kind.is_periodic() {
                tick - t.last_tick > periodic_hold
            } else {
                tick - t.last_tick > hold
            };
            if ended {
                self.recent.push_back(self.active.remove(i).cue);
            } else {
                i += 1;
            }
        }
        let window = tuning.recent_ticks();
        while self
            .recent
            .front()
            .is_some_and(|c| c.last_tick() + window < tick)
        {
            self.recent.pop_front();
        }
        while self.recent.len() > tuning.max_recent as usize {
            self.recent.pop_front();
        }
    }

    /// Feed the whole state into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        self.ear.hash_into(h);
        h.write_u64(self.impulses.len() as u64);
        for i in &self.impulses {
            h.write_u64(i.id.0)
                .write(&[i.band as u8])
                .write_f32(i.level_db)
                .write_u64(i.end_s.to_bits());
        }
        match self.noise_db {
            Some(n) => h.write_bool(true).write_f32s(&[n.low, n.mid, n.high]),
            None => h.write_bool(false),
        };
        h.write_u64(self.next_id)
            .write_u64(self.active.len() as u64);
        for t in &self.active {
            t.cue.hash_into(h);
            h.write_bool(t.continuous).write_u64(t.last_tick);
        }
        h.write_u64(self.recent.len() as u64);
        for c in &self.recent {
            c.hash_into(h);
        }
    }
}

/// One of the sub's own sounds in force, at the hydrophone.
#[derive(Debug, Clone, Copy, PartialEq)]
struct OwnSound {
    id: SoundId,
    band: Band,
    /// Level at the hydrophone (`SL − isolation`), dB.
    level_db: f32,
    /// When it stops (impulses), seconds.
    end_s: f64,
}

/// One audible sound this tick, before it becomes a cue.
#[derive(Debug, Clone, Copy)]
struct Heard {
    kind: EmissionKind,
    band: Band,
    level_db: f32,
    snr_db: f32,
    /// Occlusion plus thermocline loss, dB (0 for own sounds).
    muffle_db: f32,
    /// Some of it was thermocline loss.
    across_layer: bool,
    /// The true origin (world sounds; quantised away before it is stored).
    origin: Option<TrenchPos>,
    duration_s: f32,
}

fn distance(a: TrenchPos, b: TrenchPos) -> f32 {
    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// `OnEnter(Dive)`: a fresh hydrophone.
pub(super) fn start_hearing(mut commands: Commands) {
    commands.insert_resource(HearingState::new());
}

/// `OnExit(Dive)`: the hydrophone goes with the dive.
pub(super) fn stop_hearing(mut commands: Commands) {
    commands.remove_resource::<HearingState>();
}

/// `FixedUpdate` ([`PerceptionSystems::Hearing`](super::PerceptionSystems::Hearing),
/// in a dive): one [`HearingState::step`] for the sub.
#[allow(clippy::too_many_arguments)]
pub(super) fn hear_hydrophone(
    tick: Res<SimTick>,
    seed: Option<Res<RunSeed>>,
    tuning: Res<Tuned<HydrophoneTuning>>,
    ledger: Res<Tuned<LedgerTuning>>,
    timing: Res<Tuned<WaveTiming>>,
    motion: Res<Tuned<MotionTuning>>,
    sector: Option<Res<CurrentSector>>,
    sounds: Res<SoundsInFlight>,
    subs: Query<&Vessel>,
    mut state: ResMut<HearingState>,
) {
    let Ok(sub) = subs.single() else {
        return;
    };
    let env = acoustic_env(sector.as_deref(), timing.0);
    let input = HydrophoneInput {
        tick: tick.0,
        seed: seed.map_or(Seed(0), |s| s.0),
        pos: sub.state.pos,
        hull_length_m: motion.hull_length_m,
        ambient_db: ledger.default_listener.ambient_db,
    };
    state.step(&input, &sounds, &env, &Ledger::new(&ledger), &tuning);
}

/// Checksum contribution: the hydrophone, in a dive.
pub(super) fn hash_hearing(state: Option<Res<HearingState>>, mut hash: ResMut<StateHash>) {
    if let Some(s) = state {
        hash.add("hearing", |h| s.hash_into(h));
    }
}

#[cfg(test)]
mod tests;

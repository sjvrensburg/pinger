//! Hull foley (P5-02): the sub's own sounds, heard dry inside the hull.
//!
//! # What plays, and what drives it
//! The foley **voices the `self` [`HeardCue`]s** (P3-10, Q37) and nothing
//! else: one sampler per self cue on the [`HullBus`](super::HullBus), so a
//! sound starts on the tick its system starts and stops on the tick it
//! stops. Self cues come from the vessel's own emissions (the powered
//! switches, the pumps, the step's events, the accepted pings), so they *are*
//! the vessel state as the pilot hears it. Parameters (pitch, level) follow
//! what the pilot perceives of the vessel every frame ([`HullFeel`], from the
//! cockpit gauges, [`HudState`]): throttle for the thrusters, depth past the
//! rating for the creaks.
//!
//! | Self cue (`signature_id`) | Sound | Kind | Parameters |
//! |---|---|---|---|
//! | `scrubber` | [`Sound::ScrubberHum`] | loop while it runs | fixed level |
//! | `heater` | [`Sound::HeaterTick`] | loop while it runs | fixed level |
//! | `thrusters` | [`Sound::ThrusterHum`] | loop while powered | pitch and level rise with \|throttle\| |
//! | `cavitation` | [`Sound::Cavitation`] | loop while cavitating | fixed level |
//! | `pump` | [`Sound::PumpLoop`] | loop while the pumps move water | fixed level |
//! | `vent_hiss` | [`Sound::VentHiss`] | one-shot per blow | fixed level |
//! | `flood` | [`Sound::FloodRush`] | one-shot per flood | fixed level |
//! | `manipulator` | [`Sound::ManipulatorWhine`] | one-shot per use | fixed level |
//! | `hull_creak` | [`Sound::HullCreak`] | one-shot per creak | pitch and level rise with depth stress |
//! | `impact` | [`Sound::ImpactThud`] | one-shot per impact | fixed level |
//! | `ping.tick` / `ping.sweep` | [`Sound::PingTick`] … | one-shot per accepted ping | fixed level |
//! | `clatter.launch` | [`Sound::ClatterLaunch`] | one-shot per launch | fixed level |
//! | (none yet: leaks) | [`Sound::LeakHiss`] | loop while [`HullFeel::leak`] is `Some` | pitch and level rise with the leak |
//! | (none: hull feel) | [`Sound::CondensationDrip`] | one-shot drops at irregular gaps | faster as the cabin cools, and with a leak |
//! | (none: the cargo lamp) | [`Sound::ReachTone`] | one-shot, when `hud.cargo.in_reach` comes on (Q290) | no |
//!
//! **Creaks** come as fast as the noise model makes them (one every 8 s just
//! past the rating, down to every 1.5 s at 25 % over: `noise.ron`, Q16): each
//! one plays here, at a pitch and level that rise with the over-depth
//! fraction `(depth − rating) / rating` from the gauges, saturating where the
//! noise model's rate does (`creak_full_over_depth`). Within the rating there
//! are none.
//!
//! **Hooks, not fake triggers** (Q120): there is no leak model yet, so
//! [`HullFeel::leak`] is always `None` and the leak hiss never plays; a leak
//! model sets it from what the pilot perceives (a lamp or a `leak` self
//! cue). The manipulator's whine plays on its real self cue
//! (`PilotAction::Manipulator` already makes a 1.5 s emission); P6-02's arm
//! keeps the same cue.
//!
//! **Condensation drips** (P5-11, open question Q140) are hull feel, not a
//! cue: below a comfort temperature on the cabin thermometer
//! ([`HullFeel::cabin_temp_c`]) drops start to fall, now and then just below
//! it and every few seconds when the cabin is cold; a leak
//! ([`HullFeel::leak`]) adds its own. Each gap is the mean gap at the current
//! rate times a random factor, and each drop has its own pitch and level
//! ([`DripClock`]). The randomness is presentation-only, seeded from the run
//! seed ([`DRIP_SEED_LABEL`]) and advanced by sim ticks, so a dive drips the
//! same way each time it is replayed with audio; it never reaches the
//! simulation (no emission: creatures and the hydrophone cannot hear it).
//! Tunables: `drip` in `assets/audio/foley.ron`.
//!
//! # Ownership: no sound plays twice (Q118)
//! Every `self` cue is the foley's ([`owns_cue`]); every other cue belongs to
//! the hydrophone emitters (P5-03). So a sound the sub makes is heard once,
//! in the hull, never again through the hydrophone. The audio/perception
//! parity test (P5-10) pairs each [`FoleyVoice`] with the self cue in its
//! `cue_id`; the hull-feel voices without a cue (leak hiss, drips) carry
//! `cue_id: None`.
//!
//! # Agent parity and determinism (ADR 0008)
//! Reads perception only ([`HearingState`], [`HudState`]) and the public
//! noise tunable; writes only audio entities. Never runs headless (the audio
//! plugin is windowed-only), and nothing here reaches the `StateHash`. The
//! levels and curves in [`FoleyTuning`] (`assets/audio/foley.ron`) are
//! presentation, not gameplay tunables: they are not in
//! `TunablesInForce`, replays or checksums.

use std::path::{Path, PathBuf};

use bevy::asset::io::file::FileAssetReader;
use bevy::prelude::*;
use bevy_seedling::prelude::{
    EffectsQuery, PlaybackSettings, SampleEffects, SamplePlayer, Volume, VolumeNode, sample_effects,
};
use pinger_core::Seed;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_vessel::NoiseTuning;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use super::bank::SoundBank;
use super::buses::{sample_volume, spawn_on_bus};
use super::synth::{BusKind, Sound};
use crate::perception::{HeardCue, HearingState, HudState};
use crate::runtime::RunSeed;
use crate::sim::SimTick;
use crate::tuning::Tuned;

/// A level and a playback speed (pitch) at the two ends of a range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ramp {
    /// Level at the low end, dB (on the −6 dBFS buffer).
    pub level_db: f32,
    /// Level at the high end, dB.
    pub full_db: f32,
    /// Playback speed at the low end (1 = as synthesised).
    pub speed: f32,
    /// Playback speed at the high end.
    pub full_speed: f32,
}

impl Ramp {
    /// The level and speed at `x` in `[0, 1]` (clamped).
    pub fn at(&self, x: f32) -> VoiceParams {
        let x = if x.is_finite() {
            x.clamp(0.0, 1.0)
        } else {
            0.0
        };
        VoiceParams {
            level_db: self.level_db + (self.full_db - self.level_db) * x,
            speed: self.speed + (self.full_speed - self.speed) * x,
        }
    }

    fn validate(&self, name: &str) -> Result<(), String> {
        for v in [self.level_db, self.full_db, self.speed, self.full_speed] {
            if !v.is_finite() {
                return Err(format!("{name}: {v} is not finite"));
            }
        }
        if self.speed <= 0.0 || self.full_speed <= 0.0 {
            return Err(format!("{name}: speeds must be > 0"));
        }
        if self.full_db < self.level_db || self.full_speed < self.speed {
            return Err(format!("{name}: the high end must not be quieter or lower"));
        }
        Ok(())
    }
}

/// Condensation drips (P5-11, Q140): when they fall, how often, how loud.
/// Driven by what the pilot perceives only: the cabin thermometer and a leak.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DripTuning {
    /// Cabin temperature, °C, from which drops start to fall (at and above
    /// it the hull is warm and dry).
    pub start_temp_c: f32,
    /// At and below this cabin temperature, °C, they fall fastest.
    pub full_temp_c: f32,
    /// Mean gap between drops just below `start_temp_c`, seconds.
    pub slow_interval_s: f32,
    /// Mean gap at `full_temp_c` and colder, seconds.
    pub fast_interval_s: f32,
    /// A leak's own drops: mean gap at a trickle (severity 0), seconds.
    /// Added to the cold drops as a rate.
    pub leak_slow_interval_s: f32,
    /// ... and at a burst seam (severity 1).
    pub leak_fast_interval_s: f32,
    /// Each gap is the mean gap times a uniform factor in
    /// `[1 − jitter, 1 + jitter]`, `[0, 1)`.
    pub jitter: f32,
    /// Level of a drop, dB.
    pub level_db: f32,
    /// Each drop's level varies by up to ± this, dB.
    pub level_jitter_db: f32,
    /// Each drop's playback speed varies by up to ± this (drops differ in
    /// size, so in pitch), `[0, 0.5)`.
    pub speed_jitter: f32,
}

impl Default for DripTuning {
    fn default() -> Self {
        Self {
            start_temp_c: 12.0,
            full_temp_c: 4.0,
            slow_interval_s: 25.0,
            fast_interval_s: 3.0,
            leak_slow_interval_s: 6.0,
            leak_fast_interval_s: 1.0,
            jitter: 0.6,
            level_db: -18.0,
            level_jitter_db: 4.0,
            speed_jitter: 0.12,
        }
    }
}

impl DripTuning {
    /// Mean drops per second for the hull as felt: none while the cabin is
    /// at or above `start_temp_c` (or the thermometer is unknown) and no
    /// leak; more the colder it is; a leak adds its own.
    pub fn rate_hz(&self, feel: &HullFeel) -> f32 {
        let cold = match feel.cabin_temp_c {
            Some(t) if t.is_finite() && t < self.start_temp_c => {
                let x = ((self.start_temp_c - t) / (self.start_temp_c - self.full_temp_c))
                    .clamp(0.0, 1.0);
                1.0 / geometric(self.slow_interval_s, self.fast_interval_s, x)
            }
            _ => 0.0,
        };
        let leak = match feel.leak {
            Some(s) => {
                let x = if s.is_finite() {
                    s.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                1.0 / geometric(self.leak_slow_interval_s, self.leak_fast_interval_s, x)
            }
            None => 0.0,
        };
        cold + leak
    }

    fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("start_temp_c", self.start_temp_c),
            ("full_temp_c", self.full_temp_c),
            ("slow_interval_s", self.slow_interval_s),
            ("fast_interval_s", self.fast_interval_s),
            ("leak_slow_interval_s", self.leak_slow_interval_s),
            ("leak_fast_interval_s", self.leak_fast_interval_s),
            ("jitter", self.jitter),
            ("level_db", self.level_db),
            ("level_jitter_db", self.level_jitter_db),
            ("speed_jitter", self.speed_jitter),
        ] {
            if !v.is_finite() {
                return Err(format!("drip.{name}: {v} is not finite"));
            }
        }
        if self.full_temp_c >= self.start_temp_c {
            return Err("drip: full_temp_c must be below start_temp_c".into());
        }
        if !(self.fast_interval_s > 0.0 && self.slow_interval_s >= self.fast_interval_s) {
            return Err("drip: need 0 < fast_interval_s <= slow_interval_s".into());
        }
        if !(self.leak_fast_interval_s > 0.0
            && self.leak_slow_interval_s >= self.leak_fast_interval_s)
        {
            return Err("drip: need 0 < leak_fast_interval_s <= leak_slow_interval_s".into());
        }
        if !(0.0..1.0).contains(&self.jitter) {
            return Err(format!("drip.jitter {} outside [0, 1)", self.jitter));
        }
        if !(0.0..0.5).contains(&self.speed_jitter) {
            return Err(format!(
                "drip.speed_jitter {} outside [0, 0.5)",
                self.speed_jitter
            ));
        }
        if self.level_jitter_db < 0.0 {
            return Err("drip.level_jitter_db must be >= 0".into());
        }
        Ok(())
    }
}

/// `a · (b / a)^x`: from `a` at `x = 0` to `b` at `x = 1`, evenly in ratio.
fn geometric(a: f32, b: f32, x: f32) -> f32 {
    a * (b / a).powf(x)
}

/// Levels and curves of the hull foley (`assets/audio/foley.ron`). Sound
/// design, read once at startup; not a gameplay tunable (module docs).
/// Levels are dB on the bank's −6 dBFS buffers, before the hull bus volume.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoleyTuning {
    /// CO₂ scrubber hum.
    pub scrubber_db: f32,
    /// Heater ticks.
    pub heater_db: f32,
    /// Thrusters, from idle (throttle 0) to full (|throttle| 1).
    pub thrusters: Ramp,
    /// Cavitation crackle.
    pub cavitation_db: f32,
    /// Ballast pumps.
    pub pump_db: f32,
    /// Blow (vent hiss).
    pub vent_hiss_db: f32,
    /// Flood.
    pub flood_db: f32,
    /// Manipulator whine.
    pub manipulator_db: f32,
    /// Hull creaks, from just past the rating to the noise model's
    /// `creak_full_over_depth`.
    pub creak: Ramp,
    /// Hull impact thud.
    pub impact_db: f32,
    /// Own pings: Tick, Sweep.
    pub ping_tick_db: f32,
    /// Own Sweep.
    pub ping_sweep_db: f32,
    /// Clatter charge launch.
    pub clatter_launch_db: f32,
    /// The "in reach" tone (Q290), when a recorder comes within the arm's
    /// reach.
    pub reach_tone_db: f32,
    /// The least time between two "in reach" tones, seconds: a sub that
    /// drifts across the edge of the reach does not chime each time.
    pub reach_tone_gap_s: f32,
    /// Leak hiss, from a trickle (severity 0) to a burst seam (1). A hook:
    /// no leak model yet.
    pub leak: Ramp,
    /// Condensation drips (P5-11).
    pub drip: DripTuning,
    /// Pilot's own breath (Q288): three recorded loops crossfaded as CO2
    /// rises.
    pub breath: BreathTuning,
    /// Anticipation from audible creature cues, never creature positions.
    pub encounter_breath: EncounterBreathTuning,
}

impl Default for FoleyTuning {
    fn default() -> Self {
        Self {
            scrubber_db: -20.0,
            heater_db: -24.0,
            thrusters: Ramp {
                level_db: -20.0,
                full_db: -10.0,
                speed: 0.8,
                full_speed: 1.3,
            },
            cavitation_db: -14.0,
            pump_db: -14.0,
            vent_hiss_db: -10.0,
            flood_db: -10.0,
            manipulator_db: -16.0,
            creak: Ramp {
                level_db: -14.0,
                full_db: -3.0,
                speed: 0.85,
                full_speed: 1.5,
            },
            impact_db: -4.0,
            ping_tick_db: -20.0,
            ping_sweep_db: -12.0,
            clatter_launch_db: -10.0,
            reach_tone_db: -14.0,
            reach_tone_gap_s: 6.0,
            leak: Ramp {
                level_db: -22.0,
                full_db: -8.0,
                speed: 0.9,
                full_speed: 1.2,
            },
            drip: DripTuning::default(),
            breath: BreathTuning::default(),
            encounter_breath: EncounterBreathTuning::default(),
        }
    }
}

impl FoleyTuning {
    /// `<asset root>/assets/audio/foley.ron`.
    pub fn default_path() -> PathBuf {
        FileAssetReader::get_base_path()
            .join("assets")
            .join("audio")
            .join("foley.ron")
    }

    /// Parse RON text and validate it.
    pub fn parse(text: &str) -> Result<Self, String> {
        let t: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        t.validate()?;
        Ok(t)
    }

    /// Read `path`; a missing or bad file gives the defaults (logged).
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|err| {
                warn!(
                    "audio: {}: {err}; using default foley levels",
                    path.display()
                );
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Reject values the foley cannot use.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("scrubber_db", self.scrubber_db),
            ("heater_db", self.heater_db),
            ("cavitation_db", self.cavitation_db),
            ("pump_db", self.pump_db),
            ("vent_hiss_db", self.vent_hiss_db),
            ("flood_db", self.flood_db),
            ("manipulator_db", self.manipulator_db),
            ("impact_db", self.impact_db),
            ("ping_tick_db", self.ping_tick_db),
            ("ping_sweep_db", self.ping_sweep_db),
            ("clatter_launch_db", self.clatter_launch_db),
            ("reach_tone_db", self.reach_tone_db),
            ("reach_tone_gap_s", self.reach_tone_gap_s),
        ] {
            if !v.is_finite() {
                return Err(format!("{name}: {v} is not finite"));
            }
        }
        if self.reach_tone_gap_s < 0.0 {
            return Err("reach_tone_gap_s must be >= 0".into());
        }
        self.thrusters.validate("thrusters")?;
        self.creak.validate("creak")?;
        self.leak.validate("leak")?;
        self.breath.validate()?;
        self.encounter_breath.validate()?;
        self.drip.validate()
    }
}

/// The pilot's breath (Q288): three recorded loops, calm, heavy and
/// laboured, played at their own speed (a breath sped up stops sounding
/// like one) and crossfaded with equal power as the stress `x` (the squeeze
/// module's breathing factor: 0 calm to 1 at CO2 or oxygen failure, Q289) rises. Each pair of
/// `(from, to)` points is where one fade starts and ends.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BreathTuning {
    /// The calm loop fades in over this (silence below it).
    pub fade_in: (f32, f32),
    /// Calm hands over to heavy over this.
    pub calm_to_heavy: (f32, f32),
    /// Heavy hands over to laboured over this.
    pub heavy_to_laboured: (f32, f32),
    /// The calm loop's level, dB, at full weight.
    pub calm_db: f32,
    /// The heavy loop's level, dB, at full weight.
    pub heavy_db: f32,
    /// The laboured loop's level, dB, at full weight.
    pub laboured_db: f32,
}

impl Default for BreathTuning {
    fn default() -> Self {
        Self {
            fade_in: (0.05, 0.15),
            calm_to_heavy: (0.35, 0.5),
            heavy_to_laboured: (0.7, 0.85),
            calm_db: -15.0,
            heavy_db: -6.0,
            laboured_db: -4.0,
        }
    }
}

/// A restrained breath response to a creature the pilot can actually hear.
/// Uses cue timestamps, so pausing freezes it and render cadence cannot speed
/// it up. It never changes the gauges or makes an emission creatures can hear.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncounterBreathTuning {
    /// Greatest stress from an encounter (CO2 may still push it higher).
    pub max_stress: f32,
    /// Seconds to draw the breath in, and to settle after the cue ends.
    pub attack_s: f32,
    /// Settling time; at most the hydrophone's retained cue history.
    pub release_s: f32,
    /// Signal above background that starts the response, dB.
    pub start_snr_db: f32,
    /// Signal above background that reaches full intensity, dB.
    pub full_snr_db: f32,
}

impl Default for EncounterBreathTuning {
    fn default() -> Self {
        Self {
            max_stress: 0.42,
            attack_s: 1.5,
            release_s: 8.0,
            start_snr_db: 6.0,
            full_snr_db: 24.0,
        }
    }
}

impl EncounterBreathTuning {
    fn validate(&self) -> Result<(), String> {
        if ![
            self.max_stress,
            self.attack_s,
            self.release_s,
            self.start_snr_db,
            self.full_snr_db,
        ]
        .into_iter()
        .all(f32::is_finite)
            || !(0.0..=1.0).contains(&self.max_stress)
            || self.attack_s <= 0.0
            || self.release_s <= 0.0
            || self.full_snr_db <= self.start_snr_db
        {
            return Err("invalid encounter_breath envelope".into());
        }
        Ok(())
    }

    /// Stress due to this fair cue, zero for machinery, prey and beacons.
    pub fn for_cue(&self, cue: &HeardCue, tick: u64, active: bool) -> f32 {
        if cue.is_self
            || !matches!(
                cue.signature_id,
                "listener.presence" | "listener.warning" | "latcher.scrape"
            )
        {
            return 0.0;
        }
        let heard_until = if active { tick } else { cue.last_tick() };
        let age = heard_until.saturating_sub(cue.onset_tick) as f32 / FIXED_TICK_HZ as f32;
        let since = tick.saturating_sub(heard_until) as f32 / FIXED_TICK_HZ as f32;
        let attack = (age / self.attack_s).clamp(0.0, 1.0);
        let release = (1.0 - since / self.release_s).clamp(0.0, 1.0);
        let strength = ((f32::from(cue.snr_db) - self.start_snr_db)
            / (self.full_snr_db - self.start_snr_db))
            .clamp(0.0, 1.0);
        self.max_stress * strength * attack * release
    }
}

/// Below this weight a breath loop is not played.
const BREATH_MIN_WEIGHT: f32 = 0.01;

impl BreathTuning {
    /// The three loops' sounds, in the order of [`Self::weights`].
    pub const LAYERS: [Sound; 3] = [Sound::BreathCalm, Sound::BreathHeavy, Sound::BreathLaboured];

    /// Linear gains of calm, heavy and laboured at stress `x` (clamped to
    /// `[0, 1]`; not finite counts as 0). Equal power through each fade.
    pub fn weights(&self, x: f32) -> [f32; 3] {
        let x = if x.is_finite() {
            x.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // 0 before `from`, 1 after `to`, a quarter sine between.
        let p = |(from, to): (f32, f32)| {
            if x <= from {
                0.0
            } else if x >= to {
                1.0
            } else {
                ((x - from) / (to - from) * std::f32::consts::FRAC_PI_2).sin()
            }
        };
        let cos = |s: f32| (1.0 - s * s).max(0.0).sqrt();
        let fade_in = p(self.fade_in);
        let to_heavy = p(self.calm_to_heavy);
        let to_laboured = p(self.heavy_to_laboured);
        [
            fade_in * cos(to_heavy),
            to_heavy * cos(to_laboured),
            to_laboured,
        ]
    }

    /// The level of `layer` (0 calm, 1 heavy, 2 laboured) at weight `w`, dB.
    fn level_db(&self, layer: usize, w: f32) -> f32 {
        let full = [self.calm_db, self.heavy_db, self.laboured_db][layer.min(2)];
        full + 20.0 * w.max(1e-4).log10()
    }

    fn validate(&self) -> Result<(), String> {
        let fades = [self.fade_in, self.calm_to_heavy, self.heavy_to_laboured];
        for v in fades.iter().flat_map(|&(a, b)| [a, b]).chain([
            self.calm_db,
            self.heavy_db,
            self.laboured_db,
        ]) {
            if !v.is_finite() {
                return Err(format!("breath: {v} is not finite"));
            }
        }
        for (a, b) in fades {
            if !(0.0..=1.0).contains(&a) || !(0.0..=1.0).contains(&b) || a >= b {
                return Err(format!("breath: fade ({a}, {b}) must rise within [0, 1]"));
            }
        }
        if self.fade_in.1 > self.calm_to_heavy.0 || self.calm_to_heavy.1 > self.heavy_to_laboured.0
        {
            return Err("breath: the fades must come one after another".into());
        }
        Ok(())
    }
}

/// A voice's level and playback speed (pitch).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceParams {
    /// Level, dB.
    pub level_db: f32,
    /// Playback speed (1 = as synthesised; 2 = an octave up).
    pub speed: f32,
}

impl VoiceParams {
    fn fixed(level_db: f32) -> Self {
        Self {
            level_db,
            speed: 1.0,
        }
    }
}

/// What the pilot perceives of the hull now: the parameters of the foley.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HullFeel {
    /// |Effective throttle|, `[0, 1]` (the engine telegraph).
    pub throttle: f32,
    /// How far past the rating, `max(0, (depth − rating) / rating)` (depth
    /// gauge and the hull's placard).
    pub over_depth: f32,
    /// A leak's severity in `[0, 1]`, if the hull leaks. **Hook:** always
    /// `None` until a leak model exists (Q120).
    pub leak: Option<f32>,
    /// The cabin thermometer, °C; `None` when there is no reading (no
    /// gauges), which counts as warm.
    pub cabin_temp_c: Option<f32>,
    /// Gains of the calm, heavy and laboured breath loops (Q288):
    /// [`BreathTuning::weights`] of the squeeze module's breathing factor.
    pub breath: [f32; 3],
    /// Hull integrity, whole percent (Q288): for damage creaks.
    pub hull_pct: f32,
    /// Damage creak rate, Hz (Q288): from the squeeze module for convenience,
    /// so the foley doesn't need to compute it again.
    pub damage_creak_rate_hz: f32,
}

impl HullFeel {
    /// From the cockpit gauges.
    pub fn from_hud(hud: &HudState) -> Self {
        let over = if hud.depth_rating_m > 0.0 && hud.depth_m.is_finite() {
            ((hud.depth_m - hud.depth_rating_m) / hud.depth_rating_m).max(0.0)
        } else {
            0.0
        };
        Self {
            throttle: (f32::from(hud.throttle_pct).abs() / 100.0).min(1.0),
            over_depth: over,
            leak: None,
            cabin_temp_c: hud.cabin_temp_c.is_finite().then_some(hud.cabin_temp_c),
            hull_pct: if hud.hull_pct.is_finite() {
                hud.hull_pct.clamp(0.0, 100.0)
            } else {
                100.0
            },
            ..Default::default()
        }
    }
}

/// Whether the hull foley plays `cue` (all `self` cues); every other cue is
/// the hydrophone emitters' (P5-03). Q118.
pub fn owns_cue(cue: &HeardCue) -> bool {
    cue.is_self
}

/// The sound the foley plays for `cue`, if it owns it and the bank has one.
pub fn cue_sound(cue: &HeardCue) -> Option<Sound> {
    if owns_cue(cue) {
        Sound::for_signature(cue.signature_id)
    } else {
        None
    }
}

/// The level and speed of `sound` for the hull as felt now.
/// `creak_full_over_depth` is the noise model's (where creaks stop getting
/// faster).
pub fn voice_params(
    sound: Sound,
    feel: &HullFeel,
    tuning: &FoleyTuning,
    creak_full_over_depth: f32,
) -> VoiceParams {
    let t = tuning;
    match sound {
        Sound::ScrubberHum => VoiceParams::fixed(t.scrubber_db),
        Sound::HeaterTick => VoiceParams::fixed(t.heater_db),
        Sound::ThrusterHum => t.thrusters.at(feel.throttle),
        Sound::Cavitation => VoiceParams::fixed(t.cavitation_db),
        Sound::PumpLoop => VoiceParams::fixed(t.pump_db),
        Sound::VentHiss => VoiceParams::fixed(t.vent_hiss_db),
        Sound::FloodRush => VoiceParams::fixed(t.flood_db),
        Sound::ManipulatorWhine => VoiceParams::fixed(t.manipulator_db),
        Sound::HullCreak => {
            let full = if creak_full_over_depth > 0.0 {
                creak_full_over_depth
            } else {
                1.0
            };
            t.creak.at(feel.over_depth / full)
        }
        Sound::ImpactThud => VoiceParams::fixed(t.impact_db),
        Sound::PingTick => VoiceParams::fixed(t.ping_tick_db),
        Sound::PingSweep => VoiceParams::fixed(t.ping_sweep_db),
        Sound::ClatterLaunch => VoiceParams::fixed(t.clatter_launch_db),
        Sound::LeakHiss => t.leak.at(feel.leak.unwrap_or(0.0)),
        // Each drop also varies around this ([`DripClock`]).
        Sound::CondensationDrip => VoiceParams::fixed(t.drip.level_db),
        Sound::ReachTone => VoiceParams::fixed(t.reach_tone_db),
        Sound::BreathCalm | Sound::BreathHeavy | Sound::BreathLaboured => {
            let layer = BreathTuning::LAYERS
                .iter()
                .position(|&s| s == sound)
                .unwrap_or(0);
            VoiceParams::fixed(t.breath.level_db(layer, feel.breath[layer]))
        }
        // Not hull sounds: never voiced here.
        Sound::TestTone
        | Sound::LatcherScrape
        | Sound::ListenerPresence
        | Sound::ClatterClick
        | Sound::ChattererClick
        | Sound::ListenerKill
        | Sound::ListenerWarning
        | Sound::AirDrone => VoiceParams::fixed(super::settings::MUTE_DB),
    }
}

/// A hull-foley sampler: what it plays and which self cue it voices
/// (`None` for hull feel without a cue: the leak, the drips). For P5-10's
/// parity check.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoleyVoice {
    /// The bank sound.
    pub sound: Sound,
    /// The self cue it voices.
    pub cue_id: Option<u64>,
}

/// What should be playing, from the cues heard and the hull as felt.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FoleyPlan {
    /// Loops that should be playing: (sound, its cue). A continuous self cue
    /// that started and ended since the last frame is in here for one frame,
    /// so every cue gets its sampler start.
    pub loops: Vec<(Sound, Option<u64>)>,
    /// One-shots to start now: (sound, its cue), in cue order.
    pub one_shots: Vec<(Sound, u64)>,
    /// The newest cue id seen (the next frame's `last_id`).
    pub last_id: u64,
}

/// Plan the foley: `cues` are every cue the hydrophone holds (active and
/// recently ended), `active` says which are still active, `last_id` is the
/// newest cue id an earlier frame saw.
pub fn plan<'a>(
    cues: impl IntoIterator<Item = (&'a HeardCue, bool)>,
    last_id: u64,
    feel: &HullFeel,
) -> FoleyPlan {
    let mut out = FoleyPlan {
        last_id,
        ..default()
    };
    for (cue, active) in cues {
        out.last_id = out.last_id.max(cue.id);
        let Some(sound) = cue_sound(cue) else {
            continue;
        };
        let new = cue.id > last_id;
        if sound.loops() {
            if active || new {
                out.loops.push((sound, Some(cue.id)));
            }
        } else if new {
            out.one_shots.push((sound, cue.id));
        }
    }
    if feel.leak.is_some() {
        out.loops.push((Sound::LeakHiss, None));
    }
    // Breathing (Q288): each breath loop whose weight is audible (none at
    // the CO2 baseline: `BreathTuning::fade_in`).
    for (sound, w) in BreathTuning::LAYERS.into_iter().zip(feel.breath) {
        if w > BREATH_MIN_WEIGHT {
            out.loops.push((sound, None));
        }
    }
    out.loops.sort_by_key(|&(s, id)| (id, s));
    out.one_shots.sort_by_key(|&(s, id)| (id, s));
    out
}

/// The label the drip randomness derives from the run seed.
pub const DRIP_SEED_LABEL: &str = "audio.condensation_drip";

/// Most drops that fall in one [`DripClock::advance`] (a long frame does not
/// pour them all at once; the rest are dropped).
pub const MAX_DRIPS_PER_STEP: usize = 2;

/// When condensation drops fall: a jittered renewal process whose rate may
/// change at any time. `phase` counts mean gaps elapsed since the last drop;
/// a drop falls when it reaches the next gap's random length. Presentation
/// only: its own seeded RNG, never the simulation's.
#[derive(Debug, Clone)]
pub struct DripClock {
    rng: ChaCha8Rng,
    phase: f32,
    next: f32,
}

impl DripClock {
    /// A clock for a run with `seed` (derives [`DRIP_SEED_LABEL`]).
    pub fn new(seed: Seed, tuning: &DripTuning) -> Self {
        let mut rng = ChaCha8Rng::seed_from_u64(seed.derive(DRIP_SEED_LABEL).0);
        let next = gap(&mut rng, tuning);
        Self {
            rng,
            phase: 0.0,
            next,
        }
    }

    /// Let `dt_s` seconds pass at `rate_hz` mean drops per second. Returns
    /// each drop that fell, with its level and speed. At rate 0 nothing
    /// falls and the clock restarts, so drips begin a while after the cabin
    /// turns cold, not at once.
    pub fn advance(&mut self, dt_s: f32, rate_hz: f32, tuning: &DripTuning) -> Vec<VoiceParams> {
        let mut drops = Vec::new();
        if !(rate_hz > 0.0 && rate_hz.is_finite()) {
            self.phase = 0.0;
            return drops;
        }
        if !(dt_s > 0.0 && dt_s.is_finite()) {
            return drops;
        }
        self.phase += dt_s * rate_hz;
        while self.phase >= self.next {
            self.phase -= self.next;
            self.next = gap(&mut self.rng, tuning);
            if drops.len() == MAX_DRIPS_PER_STEP {
                self.phase = 0.0;
                break;
            }
            let level = tuning.level_db + tuning.level_jitter_db * signed(&mut self.rng);
            let speed = 1.0 + tuning.speed_jitter * signed(&mut self.rng);
            drops.push(VoiceParams {
                level_db: level,
                speed,
            });
        }
        drops
    }
}

/// Uniform in `[0, 1)`.
fn unit(rng: &mut ChaCha8Rng) -> f32 {
    (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32
}

/// Uniform in `[-1, 1)`.
fn signed(rng: &mut ChaCha8Rng) -> f32 {
    unit(rng) * 2.0 - 1.0
}

/// The next gap, in mean gaps: `1 ± jitter`.
fn gap(rng: &mut ChaCha8Rng, tuning: &DripTuning) -> f32 {
    (1.0 + tuning.jitter * signed(rng)).max(0.05)
}

/// The drips' clock and the last sim tick it saw. Reset between dives.
#[derive(Resource, Debug, Clone, Default)]
pub struct DripState {
    /// The clock of this dive, once it started.
    pub clock: Option<DripClock>,
    /// The sim tick of the previous frame.
    pub last_tick: Option<u64>,
}

/// The foley's memory between frames.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct FoleyState {
    /// The newest cue id already considered.
    pub last_id: u64,
    /// Whether a recorder was in reach at the last frame (Q290).
    pub in_reach: bool,
    /// The sim tick of the last "in reach" tone.
    pub reach_tone_tick: Option<u64>,
}

impl FoleyState {
    /// Whether the "in reach" tone (Q290) sounds now: on the frame the
    /// cargo lamp `in_reach` comes on, unless one sounded less than `gap_s`
    /// ago. Follows the lamp the HUD shows, so the tone says nothing the
    /// cockpit does not.
    pub fn reach_tone_due(&mut self, in_reach: bool, tick: u64, gap_s: f32) -> bool {
        let rising = in_reach && !self.in_reach;
        self.in_reach = in_reach;
        let rested = self.reach_tone_tick.is_none_or(|last| {
            tick.saturating_sub(last) as f64 >= f64::from(gap_s) * FIXED_TICK_HZ
        });
        if rising && rested {
            self.reach_tone_tick = Some(tick);
        }
        rising && rested
    }
}

/// Damage creaks (Q288): the label the clock derives from the run seed.
pub const CREAK_DAMAGE_SEED_LABEL: &str = "audio.creak_damage";

/// A clock for hull-damage creaks (Q288), like [`DripClock`]. Fires
/// one-shot HullCreak sounds at a rate that rises as hull integrity falls.
/// Presentation only: no emission, creatures do not hear these extra creaks.
#[derive(Debug, Clone)]
pub struct DamageCreakClock {
    rng: ChaCha8Rng,
    phase: f32,
    next: f32,
}

impl DamageCreakClock {
    pub fn new(seed: Seed) -> Self {
        let mut rng = ChaCha8Rng::seed_from_u64(seed.derive(CREAK_DAMAGE_SEED_LABEL).0);
        let next = 1.0 + 0.8 * signed(&mut rng);
        Self {
            rng,
            phase: 0.0,
            next,
        }
    }

    /// Advance by `dt_s` at `rate_hz`. Returns the number of creaks to fire.
    pub fn advance(&mut self, dt_s: f32, rate_hz: f32) -> u32 {
        let mut count = 0;
        if !(rate_hz > 0.0 && rate_hz.is_finite() && dt_s > 0.0 && dt_s.is_finite()) {
            self.phase = 0.0;
            return 0;
        }
        self.phase += dt_s * rate_hz;
        while self.phase >= self.next {
            self.phase -= self.next;
            self.next = 1.0 + 0.8 * signed(&mut self.rng);
            if count >= 2 {
                self.phase = 0.0;
                break;
            }
            count += 1;
        }
        count
    }
}

/// Damage creak clock state, reset per dive.
#[derive(Resource, Debug, Clone, Default)]
pub struct DamageCreakState {
    pub clock: Option<DamageCreakClock>,
    pub last_tick: Option<u64>,
}

/// The hull foley. Added by [`PingerAudioPlugin`](super::PingerAudioPlugin).
#[derive(Debug, Clone, Copy, Default)]
pub struct FoleyPlugin;

impl Plugin for FoleyPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<FoleyTuning>() {
            app.insert_resource(FoleyTuning::load(&FoleyTuning::default_path()));
        }
        app.init_resource::<FoleyState>()
            .init_resource::<DripState>()
            .init_resource::<DamageCreakState>()
            .add_systems(Update, run_foley.in_set(FoleySystems));
    }
}

/// The foley system, in `Update` (after the fixed ticks of the frame).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FoleySystems;

/// `Update`: start, stop and steer the hull foley from the self cues and
/// the gauges. See the [module docs](self).
#[allow(clippy::too_many_arguments)]
fn run_foley(
    mut commands: Commands,
    bank: Option<Res<SoundBank>>,
    hearing: Option<Res<HearingState>>,
    hud: Option<Res<HudState>>,
    noise: Option<Res<Tuned<NoiseTuning>>>,
    tuning: Res<FoleyTuning>,
    mut state: ResMut<FoleyState>,
    (tick, seed, mut drip_state, mut creak_state): (
        Option<Res<SimTick>>,
        Option<Res<RunSeed>>,
        ResMut<DripState>,
        ResMut<DamageCreakState>,
    ),
    squeeze_tuning: Option<Res<crate::tuning::Tuned<crate::squeeze::SqueezeTuning>>>,
    resource_tuning: Option<Res<crate::tuning::Tuned<pinger_vessel::ResourceTuning>>>,
    voices: Query<(Entity, &FoleyVoice, Option<&SampleEffects>)>,
    mut playback: Query<&mut PlaybackSettings, With<FoleyVoice>>,
    mut volumes: Query<&mut VolumeNode>,
) {
    let Some(hearing) = hearing else {
        // Not in a dive: the hull is silent.
        for (entity, voice, _) in &voices {
            if voice.sound.loops() {
                commands.entity(entity).despawn();
            }
        }
        *state = FoleyState::default();
        *drip_state = DripState::default();
        *creak_state = DamageCreakState::default();
        return;
    };
    if hearing.is_added() {
        // A new dive: cue ids start again.
        *state = FoleyState::default();
        *drip_state = DripState::default();
        *creak_state = DamageCreakState::default();
    }
    // Compute squeeze inline from gauges (Q288). The Squeeze resource isn't
    // used; instead we compute breathing and damage creak rates directly.
    let (sq_co2, sq_creak) = match (
        hud.as_deref(),
        squeeze_tuning.as_deref(),
        resource_tuning.as_deref(),
    ) {
        (Some(h), Some(st), Some(rt)) if h.depth_m > 0.0 || h.battery_pct > 0.0 => {
            // The worse of CO2 and the oxygen left (Q289).
            let q = st.breathing(h, rt);
            let cr = st.damage_creak_rate(h.hull_pct);
            (q, cr)
        }
        _ => (0.0, 0.0),
    };
    let now = tick.as_deref().map_or(0, |t| t.0);
    let in_reach = hud
        .as_deref()
        .and_then(|h| h.cargo)
        .is_some_and(|c| c.in_reach);
    let reach_tone = state.reach_tone_due(in_reach, now, tuning.reach_tone_gap_s);
    let encounter = hearing
        .active()
        .map(|c| (c, true))
        .chain(hearing.recent().map(|c| (c, false)))
        .map(|(c, active)| tuning.encounter_breath.for_cue(c, now, active))
        .fold(0.0, f32::max);
    let feel = hud
        .map(|h| {
            let mut f = HullFeel::from_hud(&h);
            f.breath = tuning.breath.weights(sq_co2.max(encounter));
            f.damage_creak_rate_hz = sq_creak;
            f
        })
        .unwrap_or_default();
    let creak_full = noise
        .map(|n| n.creak_full_over_depth)
        .unwrap_or_else(|| NoiseTuning::default().creak_full_over_depth);
    let cues = hearing
        .active()
        .map(|c| (c, true))
        .chain(hearing.recent().map(|c| (c, false)));
    let plan = plan(cues, state.last_id, &feel);
    state.last_id = plan.last_id;
    let run_tick = tick.as_ref().map(|t| t.0);
    let run_seed = seed.as_ref().map_or(Seed(0), |s| s.0);
    let drops = advance_drips(&mut drip_state, run_tick, run_seed, &feel, &tuning.drip);

    // Stop loops whose cue (or hook) ended; steer the rest.
    let mut playing: Vec<(Sound, Option<u64>)> = Vec::new();
    for (entity, voice, effects) in &voices {
        if !voice.sound.loops() {
            continue;
        }
        let key = (voice.sound, voice.cue_id);
        if !plan.loops.contains(&key) {
            commands.entity(entity).despawn();
            continue;
        }
        playing.push(key);
        let p = voice_params(voice.sound, &feel, &tuning, creak_full);
        if let Ok(mut settings) = playback.get_mut(entity)
            && settings.speed != f64::from(p.speed)
        {
            settings.speed = f64::from(p.speed);
        }
        if let Some(effects) = effects
            && let Ok(mut node) = volumes.get_effect_mut(effects)
            && node.volume != Volume::Decibels(p.level_db)
        {
            node.volume = Volume::Decibels(p.level_db);
        }
    }

    let Some(bank) = bank else {
        return;
    };
    let starts = plan
        .loops
        .iter()
        .filter(|k| !playing.contains(k))
        .copied()
        .chain(plan.one_shots.iter().map(|&(s, id)| (s, Some(id))));
    for (sound, cue_id) in starts {
        let Some(handle) = bank.get(sound) else {
            continue;
        };
        let p = voice_params(sound, &feel, &tuning, creak_full);
        let player = SamplePlayer::new(handle);
        let player = if sound.loops() {
            player.looping()
        } else {
            player
        };
        spawn_on_bus(
            &mut commands,
            BusKind::Hull,
            (
                player,
                PlaybackSettings::default().with_speed(f64::from(p.speed)),
                FoleyVoice { sound, cue_id },
                sample_effects![sample_volume(p.level_db)],
                Name::new(format!("Foley: {}", sound.name())),
            ),
        );
    }
    if let Some(handle) = bank.get(Sound::CondensationDrip) {
        for p in drops {
            spawn_on_bus(
                &mut commands,
                BusKind::Hull,
                (
                    SamplePlayer::new(handle.clone()),
                    PlaybackSettings::default().with_speed(f64::from(p.speed)),
                    FoleyVoice {
                        sound: Sound::CondensationDrip,
                        cue_id: None,
                    },
                    sample_effects![sample_volume(p.level_db)],
                    Name::new("Foley: condensation_drip"),
                ),
            );
        }
    }
    // The "in reach" tone (Q290): the cargo lamp coming on, made audible.
    if reach_tone && let Some(handle) = bank.get(Sound::ReachTone) {
        let p = voice_params(Sound::ReachTone, &feel, &tuning, creak_full);
        spawn_on_bus(
            &mut commands,
            BusKind::Hull,
            (
                SamplePlayer::new(handle.clone()),
                PlaybackSettings::default().with_speed(f64::from(p.speed)),
                FoleyVoice {
                    sound: Sound::ReachTone,
                    cue_id: None,
                },
                sample_effects![sample_volume(p.level_db)],
                Name::new("Foley: reach_tone"),
            ),
        );
    }
    // Damage creaks (Q288): extra hull creaks from structural damage.
    // Presentation only: no emission, creatures do not hear them.
    let damage_creaks = advance_damage_creaks(&mut creak_state, run_tick, run_seed, &feel);
    if let Some(handle) = bank.get(Sound::HullCreak) {
        let p = voice_params(Sound::HullCreak, &feel, &tuning, creak_full);
        for _ in 0..damage_creaks {
            spawn_on_bus(
                &mut commands,
                BusKind::Hull,
                (
                    SamplePlayer::new(handle.clone()),
                    PlaybackSettings::default().with_speed(f64::from(p.speed)),
                    FoleyVoice {
                        sound: Sound::HullCreak,
                        cue_id: None,
                    },
                    sample_effects![sample_volume(p.level_db)],
                    Name::new("Foley: hull_creak (damage)"),
                ),
            );
        }
    }
}

/// Run the drip clock over the sim ticks since the last frame (none while
/// the sim stands still, e.g. paused). The first frame of a dive starts the
/// clock from `seed`.
pub fn advance_drips(
    state: &mut DripState,
    tick: Option<u64>,
    seed: Seed,
    feel: &HullFeel,
    tuning: &DripTuning,
) -> Vec<VoiceParams> {
    let Some(tick) = tick else {
        return Vec::new();
    };
    let ticks = state.last_tick.map_or(0, |last| tick.saturating_sub(last));
    state.last_tick = Some(tick);
    let clock = state
        .clock
        .get_or_insert_with(|| DripClock::new(seed, tuning));
    clock.advance(
        (ticks as f64 / FIXED_TICK_HZ) as f32,
        tuning.rate_hz(feel),
        tuning,
    )
}

/// Run the damage creak clock over the sim ticks since the last frame.
pub fn advance_damage_creaks(
    state: &mut DamageCreakState,
    tick: Option<u64>,
    seed: Seed,
    feel: &HullFeel,
) -> u32 {
    let Some(tick) = tick else {
        return 0;
    };
    let ticks = state.last_tick.map_or(0, |last| tick.saturating_sub(last));
    state.last_tick = Some(tick);
    let clock = state
        .clock
        .get_or_insert_with(|| DamageCreakClock::new(seed));
    clock.advance(
        (ticks as f64 / FIXED_TICK_HZ) as f32,
        feel.damage_creak_rate_hz,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::Elevation;
    use pinger_core::Band;

    #[test]
    fn encounter_breath_uses_only_heard_threats_and_settles_in_silence() {
        let t = EncounterBreathTuning::default();
        let mut threat = cue(1, "listener.presence", false);
        threat.onset_tick = 100;
        threat.duration_ticks = 181;
        threat.snr_db = 24;
        assert_eq!(t.for_cue(&threat, 100, true), 0.0);
        assert_eq!(t.for_cue(&threat, 280, true), t.max_stress);
        assert!(t.for_cue(&threat, 400, false) < t.max_stress);
        assert_eq!(t.for_cue(&threat, 800, false), 0.0);
        threat.signature_id = "chatterer.click";
        assert_eq!(t.for_cue(&threat, 280, true), 0.0);
        threat.signature_id = "listener.presence";
        threat.is_self = true;
        assert_eq!(t.for_cue(&threat, 280, true), 0.0);
        threat.is_self = false;
        threat.snr_db = 6;
        assert_eq!(t.for_cue(&threat, 280, true), 0.0);
    }

    #[test]
    fn breath_goes_calm_then_heavy_then_laboured_with_equal_power() {
        let t = BreathTuning::default();
        assert_eq!(t.weights(0.0), [0.0, 0.0, 0.0], "silent at the baseline");
        assert_eq!(t.weights(0.2), [1.0, 0.0, 0.0]);
        assert_eq!(t.weights(0.6), [0.0, 1.0, 0.0]);
        assert_eq!(t.weights(1.0), [0.0, 0.0, 1.0]);
        assert_eq!(t.weights(f32::NAN), [0.0, 0.0, 0.0]);
        // Equal power through every fade once the calm loop is in.
        for i in 150..=1000 {
            let w = t.weights(i as f32 / 1000.0);
            let power: f32 = w.iter().map(|g| g * g).sum();
            assert!((power - 1.0).abs() < 1e-4, "x {i}‰: {w:?}");
            assert!(w.iter().filter(|g| **g > BREATH_MIN_WEIGHT).count() <= 2);
        }
        // Louder as the stress rises: the loudest layer's full level climbs.
        assert!(t.calm_db < t.heavy_db && t.heavy_db < t.laboured_db);
        assert_eq!(FoleyTuning::default().validate(), Ok(()));
        let mut bad = t;
        bad.calm_to_heavy = (0.8, 0.9);
        assert!(bad.validate().is_err(), "overlapping fades");
    }

    #[test]
    fn plan_plays_only_the_audible_breath_loops_at_their_own_speed() {
        let t = FoleyTuning::default();
        let breath_loops = |x: f32| {
            let feel = HullFeel {
                breath: t.breath.weights(x),
                ..default()
            };
            plan(std::iter::empty(), 0, &feel).loops
        };
        assert!(breath_loops(0.0).is_empty());
        assert_eq!(breath_loops(0.2), vec![(Sound::BreathCalm, None)]);
        assert_eq!(
            breath_loops(0.42),
            vec![(Sound::BreathCalm, None), (Sound::BreathHeavy, None)]
        );
        assert_eq!(breath_loops(1.0), vec![(Sound::BreathLaboured, None)]);
        let feel = HullFeel {
            breath: t.breath.weights(1.0),
            ..default()
        };
        let p = voice_params(Sound::BreathLaboured, &feel, &t, 1.0);
        assert_eq!(p.speed, 1.0);
        assert!((p.level_db - t.breath.laboured_db).abs() < 1e-4);
    }

    fn cue(id: u64, sig: &'static str, is_self: bool) -> HeardCue {
        HeardCue {
            id,
            signature_id: sig,
            band: Band::Low,
            level_db: 60,
            snr_db: 10,
            bearing_deg: (!is_self).then_some(90),
            elevation: Elevation::Level,
            onset_tick: id,
            duration_ticks: 1,
            is_self,
            muffle_db: 0,
            across_layer: false,
        }
    }

    #[test]
    fn the_shipped_file_is_the_default() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio/foley.ron"),
        )
        .expect("assets/audio/foley.ron");
        assert_eq!(FoleyTuning::parse(&text), Ok(FoleyTuning::default()));
        assert_eq!(FoleyTuning::default().validate(), Ok(()));
        let mut bad = FoleyTuning::default();
        bad.creak.full_speed = 0.5;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn creaks_rise_in_rate_pitch_and_level_with_depth_stress() {
        let tuning = FoleyTuning::default();
        let noise = NoiseTuning::default();
        let full = noise.creak_full_over_depth;
        let at = |over: f32| {
            let feel = HullFeel {
                over_depth: over,
                ..default()
            };
            (
                noise.creak_rate_hz(over),
                voice_params(Sound::HullCreak, &feel, &tuning, full),
            )
        };
        let mut last = at(0.0);
        for k in 1..=60 {
            let over = k as f32 * 0.01;
            let now = at(over);
            assert!(now.0 >= last.0, "rate fell at {over}");
            assert!(now.1.speed >= last.1.speed, "pitch fell at {over}");
            assert!(now.1.level_db >= last.1.level_db, "level fell at {over}");
            last = now;
        }
        // Past the rating they are clearly faster, higher and louder than
        // just past it.
        let (r0, p0) = at(0.01);
        let (r1, p1) = at(full);
        assert!(r1 > 3.0 * r0, "rate {r0} → {r1}");
        assert!(
            p1.speed > 1.5 * p0.speed,
            "pitch {} → {}",
            p0.speed,
            p1.speed
        );
        assert!(p1.level_db > p0.level_db + 8.0);
        // Within the rating the noise model makes no creak at all.
        let feel = HullFeel::from_hud(&HudState {
            depth_m: 3000.0,
            depth_rating_m: 3150.0,
            ..default()
        });
        assert_eq!(feel.over_depth, 0.0);
        let past = HullFeel::from_hud(&HudState {
            depth_m: 3150.0 * 1.1,
            depth_rating_m: 3150.0,
            ..default()
        });
        assert!((past.over_depth - 0.1).abs() < 1e-4);
    }

    #[test]
    fn thrusters_rise_with_throttle() {
        let tuning = FoleyTuning::default();
        let p = |pct: i16| {
            let feel = HullFeel::from_hud(&HudState {
                throttle_pct: pct,
                ..default()
            });
            voice_params(Sound::ThrusterHum, &feel, &tuning, 0.25)
        };
        assert!(p(50).speed > p(0).speed && p(100).speed > p(50).speed);
        assert!(p(100).level_db > p(0).level_db);
        // Astern sounds like ahead.
        assert_eq!(p(-60), p(60));
    }

    #[test]
    fn self_cues_are_the_foleys_and_world_cues_are_not() {
        for sig in ["scrubber", "ping.tick", "hull_creak", "clatter.launch"] {
            assert!(owns_cue(&cue(1, sig, true)));
            assert!(cue_sound(&cue(1, sig, true)).is_some(), "{sig}");
        }
        // The hydrophone's: creatures, charges, and the world's machinery.
        for sig in [
            "latcher.scrape",
            "listener.presence",
            "clatter.click",
            "pump",
        ] {
            assert!(!owns_cue(&cue(1, sig, false)));
            assert_eq!(cue_sound(&cue(1, sig, false)), None);
        }
    }

    #[test]
    fn plan_loops_continuous_cues_and_fires_impulses_once() {
        let feel = HullFeel::default();
        let scrubber = cue(1, "scrubber", true);
        let creak = cue(2, "hull_creak", true);
        let ping = cue(3, "ping.tick", true);
        let latcher = cue(4, "latcher.scrape", false);
        let cues = [
            (&scrubber, true),
            (&creak, true),
            (&ping, false),
            (&latcher, true),
        ];
        let p = plan(cues, 0, &feel);
        assert_eq!(p.loops, vec![(Sound::ScrubberHum, Some(1))]);
        assert_eq!(
            p.one_shots,
            vec![(Sound::HullCreak, 2), (Sound::PingTick, 3)]
        );
        assert_eq!(p.last_id, 4);
        // Next frame: the impulses are not fired again; the loop holds.
        let p2 = plan(cues, p.last_id, &feel);
        assert_eq!(p2.loops, p.loops);
        assert!(p2.one_shots.is_empty());
        // The scrubber stopped: its loop goes.
        let p3 = plan([(&scrubber, false)], p.last_id, &feel);
        assert!(p3.loops.is_empty());
        // A switch flicked off and on between frames: the new cue gets its
        // own loop, the ended one is in the plan for this frame only.
        let again = cue(5, "scrubber", true);
        let flick = cue(6, "scrubber", true);
        let p4 = plan([(&again, false), (&flick, true)], 4, &feel);
        assert_eq!(
            p4.loops,
            vec![(Sound::ScrubberHum, Some(5)), (Sound::ScrubberHum, Some(6))]
        );
    }

    #[test]
    fn the_leak_hook_plays_only_when_set() {
        let p = plan(std::iter::empty(), 0, &HullFeel::default());
        assert!(p.loops.is_empty());
        let leaking = HullFeel {
            leak: Some(0.5),
            ..default()
        };
        let p = plan(std::iter::empty(), 0, &leaking);
        assert_eq!(p.loops, vec![(Sound::LeakHiss, None)]);
        let tuning = FoleyTuning::default();
        let lo = voice_params(
            Sound::LeakHiss,
            &HullFeel {
                leak: Some(0.1),
                ..default()
            },
            &tuning,
            0.25,
        );
        let hi = voice_params(
            Sound::LeakHiss,
            &HullFeel {
                leak: Some(0.9),
                ..default()
            },
            &tuning,
            0.25,
        );
        assert!(hi.level_db > lo.level_db && hi.speed > lo.speed);
    }

    fn at_temp(temp_c: f32) -> HullFeel {
        HullFeel {
            cabin_temp_c: Some(temp_c),
            ..default()
        }
    }

    /// Drops over `secs` of sim time at 60 ticks a second (one frame a tick).
    fn drops_over(secs: u64, feel: &HullFeel, seed: Seed) -> Vec<(u64, VoiceParams)> {
        let tuning = DripTuning::default();
        let mut state = DripState::default();
        let mut out = Vec::new();
        for tick in 0..secs * 60 {
            for d in advance_drips(&mut state, Some(tick), seed, feel, &tuning) {
                out.push((tick, d));
            }
        }
        out
    }

    #[test]
    fn drips_follow_the_cabin_thermometer_and_the_leak() {
        let t = DripTuning::default();
        // Warm, or no reading, and no leak: dry.
        for feel in [
            HullFeel::default(),
            at_temp(14.0),
            at_temp(t.start_temp_c),
            at_temp(f32::NAN),
        ] {
            assert_eq!(t.rate_hz(&feel), 0.0, "{feel:?}");
        }
        // The gauges' reading: the thermometer is what the HUD shows.
        let feel = HullFeel::from_hud(&HudState {
            cabin_temp_c: 6.5,
            ..default()
        });
        assert_eq!(feel.cabin_temp_c, Some(6.5));
        // Just below the comfort threshold: now and then; colder: faster,
        // never slower, up to the fastest at full_temp_c.
        let first = t.rate_hz(&at_temp(t.start_temp_c - 0.1));
        assert!(first > 0.0 && first < 1.0 / (0.9 * t.slow_interval_s));
        let mut last = first;
        for k in 1..=120 {
            let temp = t.start_temp_c - 0.1 * k as f32;
            let r = t.rate_hz(&at_temp(temp));
            assert!(r >= last, "rate fell at {temp} °C");
            last = r;
        }
        assert!((t.rate_hz(&at_temp(t.full_temp_c)) - 1.0 / t.fast_interval_s).abs() < 1e-5);
        assert_eq!(
            t.rate_hz(&at_temp(t.full_temp_c)),
            t.rate_hz(&at_temp(-3.0))
        );
        // A leak drips even in a warm cabin, more as it worsens, and adds to
        // the cold drops.
        let leak = |s: f32, temp: f32| {
            t.rate_hz(&HullFeel {
                leak: Some(s),
                cabin_temp_c: Some(temp),
                ..default()
            })
        };
        assert!(leak(0.0, 14.0) > 0.0);
        assert!(leak(1.0, 14.0) > leak(0.2, 14.0));
        assert!(leak(0.5, 8.0) > t.rate_hz(&at_temp(8.0)));
    }

    #[test]
    fn the_drip_clock_drops_irregularly_at_its_rate() {
        let seed = Seed(7);
        let secs = 600;
        // Warm and dry: not one drop.
        assert!(drops_over(secs, &at_temp(14.0), seed).is_empty());
        // Cold: about the rate's worth; colder: more; a leak: more again.
        let t = DripTuning::default();
        let count = |feel: &HullFeel| {
            let n = drops_over(secs, feel, seed).len() as f32;
            let want = t.rate_hz(feel) * secs as f32;
            assert!(
                (n - want).abs() <= 0.25 * want + 2.0,
                "{n} drops, want ~{want}"
            );
            n
        };
        let cool = count(&at_temp(10.0));
        let cold = count(&at_temp(5.0));
        let leaking = count(&HullFeel {
            leak: Some(0.3),
            cabin_temp_c: Some(5.0),
            ..default()
        });
        assert!(cool >= 10.0 && cold > 2.0 * cool && leaking > cold);
        // Irregular gaps, and each drop its own pitch and level, inside the
        // tuning's spread.
        let drops = drops_over(secs, &at_temp(5.0), seed);
        let gaps: Vec<u64> = drops.windows(2).map(|w| w[1].0 - w[0].0).collect();
        let (min, max) = (gaps.iter().min(), gaps.iter().max());
        assert!(
            *max.expect("gaps") as f32 > 2.0 * *min.expect("gaps") as f32,
            "gaps {gaps:?}"
        );
        let speeds: Vec<f32> = drops.iter().map(|(_, d)| d.speed).collect();
        assert!(speeds.iter().any(|s| *s > 1.03) && speeds.iter().any(|s| *s < 0.97));
        for (_, d) in &drops {
            assert!((d.speed - 1.0).abs() <= t.speed_jitter + 1e-6);
            assert!((d.level_db - t.level_db).abs() <= t.level_jitter_db + 1e-4);
        }
        // Deterministic per run seed; another seed drips differently.
        assert_eq!(
            format!("{drops:?}"),
            format!("{:?}", drops_over(secs, &at_temp(5.0), seed))
        );
        assert_ne!(
            format!("{drops:?}"),
            format!("{:?}", drops_over(secs, &at_temp(5.0), Seed(8)))
        );
    }

    #[test]
    fn the_drip_clock_waits_for_time_and_never_pours() {
        let t = DripTuning::default();
        let cold = at_temp(0.0);
        let mut state = DripState::default();
        // No sim tick (not in a dive) or a sim standing still: nothing.
        assert!(advance_drips(&mut state, None, Seed(1), &cold, &t).is_empty());
        for _ in 0..1000 {
            assert!(advance_drips(&mut state, Some(5), Seed(1), &cold, &t).is_empty());
        }
        // A long jump (a hitch, a fast-forward) drops at most a couple.
        let n = advance_drips(&mut state, Some(5 + 60 * 600), Seed(1), &cold, &t).len();
        assert!((1..=MAX_DRIPS_PER_STEP).contains(&n), "{n}");
        // The first drop of a cold spell comes after a gap, not at once.
        let mut clock = DripClock::new(Seed(1), &t);
        assert!(clock.advance(1.0 / 60.0, t.rate_hz(&cold), &t).is_empty());
    }

    #[test]
    fn bad_drip_tunings_are_rejected() {
        let ok = FoleyTuning::default();
        assert_eq!(ok.validate(), Ok(()));
        let bad: [fn(&mut DripTuning); 5] = [
            |d| d.full_temp_c = d.start_temp_c + 1.0,
            |d| d.fast_interval_s = 0.0,
            |d| d.slow_interval_s = d.fast_interval_s / 2.0,
            |d| d.jitter = 1.0,
            |d| d.speed_jitter = f32::NAN,
        ];
        for f in bad {
            let mut t = FoleyTuning::default();
            f(&mut t.drip);
            assert!(t.validate().is_err(), "{:?}", t.drip);
        }
    }
}

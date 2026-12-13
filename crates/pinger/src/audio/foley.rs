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
//! | `ping.tick` / `ping.sweep` / `ping.pulse` | [`Sound::PingTick`] … | one-shot per accepted ping | fixed level |
//! | `clatter.launch` | [`Sound::ClatterLaunch`] | one-shot per launch | fixed level |
//! | (none yet: leaks) | [`Sound::LeakHiss`] | loop while [`HullFeel::leak`] is `Some` | pitch and level rise with the leak |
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
//! # Ownership: no sound plays twice (Q118)
//! Every `self` cue is the foley's ([`owns_cue`]); every other cue belongs to
//! the hydrophone emitters (P5-03). So a sound the sub makes is heard once,
//! in the hull, never again through the hydrophone. The audio/perception
//! parity test (P5-10) pairs each [`FoleyVoice`] with the self cue in its
//! `cue_id`.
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
use pinger_vessel::NoiseTuning;
use serde::{Deserialize, Serialize};

use super::bank::SoundBank;
use super::buses::{sample_volume, spawn_on_bus};
use super::synth::{BusKind, Sound};
use crate::perception::{HeardCue, HearingState, HudState};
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
    /// Own pings: Tick, Sweep, Pulse.
    pub ping_tick_db: f32,
    /// Own Sweep.
    pub ping_sweep_db: f32,
    /// Own Pulse.
    pub ping_pulse_db: f32,
    /// Clatter charge launch.
    pub clatter_launch_db: f32,
    /// Leak hiss, from a trickle (severity 0) to a burst seam (1). A hook:
    /// no leak model yet.
    pub leak: Ramp,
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
            ping_tick_db: -14.0,
            ping_sweep_db: -12.0,
            ping_pulse_db: -9.0,
            clatter_launch_db: -10.0,
            leak: Ramp {
                level_db: -22.0,
                full_db: -8.0,
                speed: 0.9,
                full_speed: 1.2,
            },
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
            ("ping_pulse_db", self.ping_pulse_db),
            ("clatter_launch_db", self.clatter_launch_db),
        ] {
            if !v.is_finite() {
                return Err(format!("{name}: {v} is not finite"));
            }
        }
        self.thrusters.validate("thrusters")?;
        self.creak.validate("creak")?;
        self.leak.validate("leak")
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
        Sound::PingPulse => VoiceParams::fixed(t.ping_pulse_db),
        Sound::ClatterLaunch => VoiceParams::fixed(t.clatter_launch_db),
        Sound::LeakHiss => t.leak.at(feel.leak.unwrap_or(0.0)),
        // Not hull sounds: never voiced here.
        Sound::TestTone | Sound::LatcherScrape | Sound::ListenerPresence | Sound::ClatterClick => {
            VoiceParams::fixed(super::settings::MUTE_DB)
        }
    }
}

/// A hull-foley sampler: what it plays and which self cue it voices
/// (`None` for a hook without a cue: the leak). For P5-10's parity check.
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
    out.loops.sort_by_key(|&(s, id)| (id, s));
    out.one_shots.sort_by_key(|&(s, id)| (id, s));
    out
}

/// The foley's memory between frames.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct FoleyState {
    /// The newest cue id already considered.
    pub last_id: u64,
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
        state.last_id = 0;
        return;
    };
    if hearing.is_added() {
        // A new dive: cue ids start again.
        state.last_id = 0;
    }
    let feel = hud.map(|h| HullFeel::from_hud(&h)).unwrap_or_default();
    let creak_full = noise
        .map(|n| n.creak_full_over_depth)
        .unwrap_or_else(|| NoiseTuning::default().creak_full_over_depth);
    let cues = hearing
        .active()
        .map(|c| (c, true))
        .chain(hearing.recent().map(|c| (c, false)));
    let plan = plan(cues, state.last_id, &feel);
    state.last_id = plan.last_id;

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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::Elevation;
    use pinger_core::Band;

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
}

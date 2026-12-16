//! Haptics (P5-07): gamepad rumble through Bevy's gamepad API (`bevy_gilrs`),
//! drawn from what the pilot perceives, never from world truth (ADR 0008 R3).
//!
//! | Event | Source (fair) | Rumble |
//! |---|---|---|
//! | Hull impact | [`ImpactObservation`] (the hit as felt) | strength and length from [`ImpactTuning::rumble`] (by closing speed); a damaging hit on the **strong** (low) motor with a little weak motor, a scrape on the **weak** (high) motor only |
//! | Ballast blow | the `vent_hiss` self cue in the [`HearingState`] (the blow the pilot hears) | a short rush on both motors |
//! | Listener near | the loudest heard `listener.presence` cue's **level** (`HeardCue::level_db`) | a low pulse on the strong motor, stronger and quicker the louder it is heard; none when it is not heard |
//!
//! The Listener pulse uses the received level only: never the true distance,
//! the creature's position or state. A silent Listener (at rest, Q60) or one
//! masked by the sub's own noise gives no pulse, exactly as it gives no
//! sound.
//!
//! [`HapticsPlanner::plan`] is the whole mapping, a pure function of these
//! inputs, the tunables (`assets/tuning/haptics.ron`, open question Q131) and
//! the player's settings (`haptics.enabled`, `haptics.intensity`,
//! [`Settings::rumble_scale`]). [`rumble`] sends its requests to every
//! connected gamepad.
//!
//! # When it runs
//! Only where a human holds the pad: [`HapticsPlugin`] is added with the
//! human input ([`human_input_available`](crate::input::human_input_available):
//! the windowed game, not a replay). Headless runs, agents and tests never
//! build it; without a gamepad it sends nothing. Nothing here feeds back into
//! the simulation or the `StateHash`.

use std::time::Duration;

use bevy::ecs::message::Messages;
use bevy::input::gamepad::{Gamepad, GamepadRumbleIntensity, GamepadRumbleRequest};
use bevy::prelude::*;
use pinger_core::EmissionKind;
use pinger_core::units::FIXED_TICK_HZ;
use serde::{Deserialize, Serialize};

use crate::perception::hearing::signature_id;
use crate::perception::{HeardCue, HearingState, ImpactFeel, ImpactObservation, ImpactSeverity};
use crate::settings::Settings;
use crate::sim::SimTick;
use crate::tuning::Tuned;
use crate::vessel::impact::{ImpactSeen, ImpactTuning};

/// The haptics tunables (`assets/tuning/haptics.ron`, open question Q131).
/// Motor strengths are `0..=1`; the player's rumble strength scales them all.
/// Impact strength and length are [`ImpactTuning`]'s (`impact.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HapticsTuning {
    /// A damaging hit's weak motor, as a share of its strength (strong motor:
    /// the full strength).
    pub impact_weak_share: f32,
    /// A blow's strong motor.
    pub blow_strong: f32,
    /// A blow's weak motor.
    pub blow_weak: f32,
    /// A blow's rumble, s.
    pub blow_duration_s: f32,
    /// No pulse below this heard level of the Listener's presence, dB.
    pub listener_min_db: f32,
    /// Full pulse at and above this heard level, dB.
    pub listener_full_db: f32,
    /// Strong motor of the faintest pulse.
    pub listener_strength_min: f32,
    /// Strong motor of the fullest pulse.
    pub listener_strength_max: f32,
    /// Time between pulses at `listener_min_db`, s.
    pub listener_period_far_s: f32,
    /// Time between pulses at `listener_full_db`, s.
    pub listener_period_near_s: f32,
    /// One pulse, s.
    pub listener_pulse_s: f32,
}

impl Default for HapticsTuning {
    fn default() -> Self {
        Self {
            impact_weak_share: 0.3,
            blow_strong: 0.2,
            blow_weak: 0.45,
            blow_duration_s: 0.6,
            listener_min_db: 65.0,
            listener_full_db: 100.0,
            listener_strength_min: 0.12,
            listener_strength_max: 0.6,
            listener_period_far_s: 1.6,
            listener_period_near_s: 0.7,
            listener_pulse_s: 0.18,
        }
    }
}

impl HapticsTuning {
    /// Reject strengths outside `[0, 1]`, negative times and an empty level range.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("impact_weak_share", self.impact_weak_share),
            ("blow_strong", self.blow_strong),
            ("blow_weak", self.blow_weak),
            ("listener_strength_min", self.listener_strength_min),
            ("listener_strength_max", self.listener_strength_max),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{name} {v} outside [0, 1]"));
            }
        }
        for (name, v) in [
            ("blow_duration_s", self.blow_duration_s),
            ("listener_pulse_s", self.listener_pulse_s),
            ("listener_period_far_s", self.listener_period_far_s),
            ("listener_period_near_s", self.listener_period_near_s),
        ] {
            if !(0.0..=10.0).contains(&v) {
                return Err(format!("{name} {v} outside [0, 10] s"));
            }
        }
        if self.listener_period_near_s < 1.0 / FIXED_TICK_HZ as f32 {
            return Err("listener_period_near_s must be at least one tick".into());
        }
        if !self.listener_full_db.is_finite()
            || !self.listener_min_db.is_finite()
            || self.listener_full_db <= self.listener_min_db
        {
            return Err(format!(
                "listener_full_db {} must be above listener_min_db {}",
                self.listener_full_db, self.listener_min_db
            ));
        }
        Ok(())
    }

    /// How near the Listener sounds, `[0, 1]`: 0 at `listener_min_db`, 1 at
    /// `listener_full_db`; `None` below the minimum (no pulse).
    pub fn listener_nearness(&self, level_db: i16) -> Option<f32> {
        let db = f32::from(level_db);
        (db >= self.listener_min_db).then(|| {
            ((db - self.listener_min_db) / (self.listener_full_db - self.listener_min_db))
                .clamp(0.0, 1.0)
        })
    }
}

/// What a rumble is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RumbleSource {
    /// A hull impact.
    Impact,
    /// A ballast blow.
    Blow,
    /// The Listener's presence, heard.
    Listener,
}

/// One rumble to play on every gamepad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rumble {
    /// What it is for.
    pub source: RumbleSource,
    /// Strong (low-frequency) motor, `[0, 1]`.
    pub strong: f32,
    /// Weak (high-frequency) motor, `[0, 1]`.
    pub weak: f32,
    /// Seconds.
    pub duration_s: f32,
}

/// The planner's inputs for one frame: perception only.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HapticInputs {
    /// The fixed tick now.
    pub tick: u64,
    /// A hull impact felt since the last frame.
    pub impact: Option<ImpactFeel>,
    /// Blows heard since the last frame.
    pub blows: u32,
    /// The loudest heard level of the Listener's presence now, dB, if heard.
    pub listener_db: Option<i16>,
}

/// The rumble planner: the pure mapping of the [module docs](self), plus the
/// Listener pulse's clock.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HapticsPlanner {
    /// The tick of the next Listener pulse, while it is heard.
    next_pulse: Option<u64>,
}

impl HapticsPlanner {
    /// The rumbles for this frame's `input`, scaled by the player's rumble
    /// strength `scale` (`0`: off, nothing is played; the pulse clock still runs).
    pub fn plan(
        &mut self,
        input: &HapticInputs,
        t: &HapticsTuning,
        impact: &ImpactTuning,
        scale: f32,
    ) -> Vec<Rumble> {
        let mut out = Vec::new();
        if let Some(feel) = input.impact
            && let Some((strength, secs)) = impact.rumble(feel.speed_mps)
        {
            let (strong, weak) = match feel.severity {
                ImpactSeverity::Damaging => (strength, strength * t.impact_weak_share),
                ImpactSeverity::Scrape => (0.0, strength),
            };
            out.push(Rumble {
                source: RumbleSource::Impact,
                strong,
                weak,
                duration_s: secs,
            });
        }
        // Blows in one frame merge into one rush.
        if input.blows > 0 {
            out.push(Rumble {
                source: RumbleSource::Blow,
                strong: t.blow_strong,
                weak: t.blow_weak,
                duration_s: t.blow_duration_s,
            });
        }
        match input.listener_db.and_then(|db| t.listener_nearness(db)) {
            Some(near) => {
                if self.next_pulse.is_none_or(|next| input.tick >= next) {
                    let period = lerp(t.listener_period_far_s, t.listener_period_near_s, near);
                    let ticks = (f64::from(period) * FIXED_TICK_HZ).round().max(1.0) as u64;
                    self.next_pulse = Some(input.tick + ticks);
                    out.push(Rumble {
                        source: RumbleSource::Listener,
                        strong: lerp(t.listener_strength_min, t.listener_strength_max, near),
                        weak: 0.0,
                        duration_s: t.listener_pulse_s,
                    });
                }
            }
            None => self.next_pulse = None,
        }
        let scale = if scale.is_finite() {
            scale.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if scale == 0.0 {
            return Vec::new();
        }
        for r in &mut out {
            r.strong = (r.strong * scale).clamp(0.0, 1.0);
            r.weak = (r.weak * scale).clamp(0.0, 1.0);
        }
        out.retain(|r| r.duration_s > 0.0 && (r.strong > 0.0 || r.weak > 0.0));
        out
    }
}

fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

/// The loudest heard level of the Listener's presence among `cues`: world
/// (non-self) `listener.presence` cues only, their received level only.
pub fn listener_level<'a>(cues: impl IntoIterator<Item = &'a HeardCue>) -> Option<i16> {
    let presence = signature_id(EmissionKind::ListenerPresence);
    cues.into_iter()
        .filter(|c| !c.is_self && c.signature_id == presence)
        .map(|c| c.level_db)
        .max()
}

/// Blow cues (`vent_hiss` self cues) among `cues` with an id above `seen`,
/// and the highest id of any cue there (the next `seen`).
pub fn new_blows<'a>(cues: impl IntoIterator<Item = &'a HeardCue>, seen: u64) -> (u32, u64) {
    let hiss = signature_id(EmissionKind::VentHiss);
    let mut top = seen;
    let mut blows = 0;
    for c in cues {
        if c.id > seen && c.is_self && c.signature_id == hiss {
            blows += 1;
        }
        top = top.max(c.id);
    }
    (blows, top)
}

/// What [`rumble`] has acted on so far.
#[derive(Resource, Debug, Default)]
pub struct HapticsState {
    /// The planner and its pulse clock.
    pub planner: HapticsPlanner,
    impact_seen: ImpactSeen,
    /// The highest cue id considered (blows), this dive.
    cue_seen: u64,
}

/// Gamepad rumble. Added with the human input (windowed only; see the
/// [module docs](self)).
pub struct HapticsPlugin;

impl Plugin for HapticsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HapticsState>().add_systems(
            Update,
            rumble.run_if(resource_exists::<Messages<GamepadRumbleRequest>>),
        );
    }
}

/// `Update`: plan this frame's rumbles from perception and send them to
/// every connected gamepad (none connected: nothing is sent).
pub fn rumble(
    tick: Res<SimTick>,
    settings: Res<Settings>,
    tuning: Res<Tuned<HapticsTuning>>,
    impact_tuning: Res<Tuned<ImpactTuning>>,
    impacts: Res<ImpactObservation>,
    hearing: Option<Res<HearingState>>,
    mut state: ResMut<HapticsState>,
    gamepads: Query<Entity, With<Gamepad>>,
    mut requests: MessageWriter<GamepadRumbleRequest>,
) {
    let state = &mut *state;
    let (blows, listener_db) = match hearing.as_deref() {
        Some(h) => {
            let (blows, top) = new_blows(h.active().chain(h.recent()), state.cue_seen);
            state.cue_seen = top;
            (blows, listener_level(h.active()))
        }
        None => {
            // Out of a dive: cue ids start again with the next one.
            state.cue_seen = 0;
            (0, None)
        }
    };
    let input = HapticInputs {
        tick: tick.0,
        impact: state.impact_seen.take_new(&impacts),
        blows,
        listener_db,
    };
    let plan = state
        .planner
        .plan(&input, &tuning, &impact_tuning, settings.rumble_scale());
    for r in plan {
        for gamepad in &gamepads {
            requests.write(GamepadRumbleRequest::Add {
                gamepad,
                intensity: GamepadRumbleIntensity {
                    strong_motor: r.strong,
                    weak_motor: r.weak,
                },
                duration: Duration::from_secs_f32(r.duration_s),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::{Elevation, ImpactSide};
    use pinger_core::Band;

    fn cue(id: u64, kind: EmissionKind, level_db: i16, is_self: bool) -> HeardCue {
        HeardCue {
            id,
            signature_id: signature_id(kind),
            band: Band::Low,
            level_db,
            snr_db: 10,
            bearing_deg: (!is_self).then_some(90),
            elevation: Elevation::Level,
            muffle_db: 0,
            across_layer: false,
            onset_tick: 1,
            duration_ticks: 1,
            is_self,
        }
    }

    fn plan_one(input: HapticInputs, scale: f32) -> Vec<Rumble> {
        HapticsPlanner::default().plan(
            &input,
            &HapticsTuning::default(),
            &ImpactTuning::default(),
            scale,
        )
    }

    fn hit(speed: f32, severity: ImpactSeverity) -> ImpactFeel {
        ImpactFeel {
            tick: 5,
            speed_mps: speed,
            severity,
            side: ImpactSide::Bow,
        }
    }

    #[test]
    fn impacts_rumble_by_speed_and_severity() {
        let ram = plan_one(
            HapticInputs {
                impact: Some(hit(2.0, ImpactSeverity::Damaging)),
                ..default()
            },
            1.0,
        );
        assert_eq!(ram.len(), 1);
        let (s, d) = ImpactTuning::default().rumble(2.0).expect("felt");
        assert_eq!(ram[0].source, RumbleSource::Impact);
        assert_eq!((ram[0].strong, ram[0].duration_s), (s, d));
        assert!(ram[0].weak < ram[0].strong, "a ram is felt low");
        let scrape = plan_one(
            HapticInputs {
                impact: Some(hit(0.5, ImpactSeverity::Scrape)),
                ..default()
            },
            1.0,
        );
        assert_eq!(scrape[0].strong, 0.0, "a scrape is felt high");
        assert!(scrape[0].weak > 0.0 && scrape[0].weak < ram[0].strong);
        // A hit too soft to feel: nothing.
        assert!(
            plan_one(
                HapticInputs {
                    impact: Some(hit(0.0, ImpactSeverity::Scrape)),
                    ..default()
                },
                1.0
            )
            .is_empty()
        );
    }

    #[test]
    fn a_blow_rumbles_once() {
        let t = HapticsTuning::default();
        let r = plan_one(
            HapticInputs {
                blows: 2,
                ..default()
            },
            1.0,
        );
        assert_eq!(
            r,
            [Rumble {
                source: RumbleSource::Blow,
                strong: t.blow_strong,
                weak: t.blow_weak,
                duration_s: t.blow_duration_s,
            }]
        );
    }

    #[test]
    fn the_listener_pulse_follows_the_heard_level_only() {
        let t = HapticsTuning::default();
        let imp = ImpactTuning::default();
        let pulse = |db: Option<i16>| {
            plan_one(
                HapticInputs {
                    listener_db: db,
                    ..default()
                },
                1.0,
            )
        };
        assert!(pulse(None).is_empty(), "not heard: no pulse");
        assert!(pulse(Some(60)).is_empty(), "too faint: no pulse");
        let faint = pulse(Some(66))[0];
        let near = pulse(Some(90))[0];
        let full = pulse(Some(120))[0];
        assert_eq!(faint.source, RumbleSource::Listener);
        assert_eq!(faint.weak, 0.0, "a low pulse: strong motor only");
        assert!(faint.strong < near.strong && near.strong < full.strong);
        assert_eq!(full.strong, t.listener_strength_max);

        // Pulses repeat, quicker when louder; a gap in hearing resets them.
        let period = |db: i16| {
            let mut p = HapticsPlanner::default();
            let mut ticks = Vec::new();
            for tick in 0..600 {
                let input = HapticInputs {
                    tick,
                    listener_db: Some(db),
                    ..default()
                };
                if !p.plan(&input, &t, &imp, 1.0).is_empty() {
                    ticks.push(tick);
                }
            }
            ticks[1] - ticks[0]
        };
        assert_eq!(period(65), 96, "1.6 s far");
        assert_eq!(period(100), 42, "0.7 s near");
        let mut p = HapticsPlanner::default();
        let at = |p: &mut HapticsPlanner, tick, db| {
            let input = HapticInputs {
                tick,
                listener_db: db,
                ..default()
            };
            p.plan(&input, &t, &imp, 1.0).len()
        };
        assert_eq!(at(&mut p, 0, Some(80)), 1);
        assert_eq!(at(&mut p, 1, Some(80)), 0);
        assert_eq!(at(&mut p, 2, None), 0);
        assert_eq!(at(&mut p, 3, Some(80)), 1, "heard again: pulse at once");

        // The level comes from the heard cues: world `listener.presence`
        // only, the loudest; self cues and other signatures never count.
        let cues = [
            cue(1, EmissionKind::ListenerPresence, 72, false),
            cue(2, EmissionKind::ListenerPresence, 81, false),
            cue(3, EmissionKind::LatcherScrape, 120, false),
            cue(4, EmissionKind::Scrubber, 130, true),
        ];
        assert_eq!(listener_level(&cues), Some(81));
        assert_eq!(listener_level(&cues[2..]), None);
    }

    #[test]
    fn new_blows_counts_each_hiss_cue_once() {
        let cues = [
            cue(3, EmissionKind::Scrubber, 100, true),
            cue(7, EmissionKind::VentHiss, 110, true),
            cue(8, EmissionKind::Flood, 110, true),
        ];
        assert_eq!(new_blows(&cues, 0), (1, 8));
        assert_eq!(new_blows(&cues, 8), (0, 8), "seen");
        assert_eq!(new_blows(&[], 8), (0, 8));
    }

    #[test]
    fn the_setting_scales_and_switches_off_every_rumble() {
        let input = HapticInputs {
            impact: Some(hit(2.0, ImpactSeverity::Damaging)),
            blows: 1,
            listener_db: Some(90),
            ..default()
        };
        let full = plan_one(input, 1.0);
        assert_eq!(full.len(), 3);
        let half = plan_one(input, 0.5);
        for (a, b) in full.iter().zip(&half) {
            assert!((a.strong * 0.5 - b.strong).abs() < 1e-6);
            assert!((a.weak * 0.5 - b.weak).abs() < 1e-6);
        }
        assert!(plan_one(input, 0.0).is_empty());
        assert!(plan_one(input, f32::NAN).is_empty());
        let mut off = Settings::default();
        off.apply(
            crate::settings::HAPTICS_KEY,
            &pinger_agent_protocol::SettingValue::Bool(false),
        );
        assert!(plan_one(input, off.rumble_scale()).is_empty());
    }

    #[test]
    fn shipped_file_parses_as_default_and_bad_values_are_rejected() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/tuning/haptics.ron");
        let text = std::fs::read_to_string(path).expect("shipped haptics.ron");
        let t: HapticsTuning = ron::from_str(&text).expect("parses");
        assert_eq!(t, HapticsTuning::default());
        assert_eq!(t.validate(), Ok(()));
        let bad = HapticsTuning {
            blow_weak: 1.5,
            ..t
        };
        assert!(bad.validate().is_err());
        let bad = HapticsTuning {
            listener_full_db: 60.0,
            ..t
        };
        assert!(bad.validate().is_err());
        let bad = HapticsTuning {
            listener_period_near_s: 0.0,
            ..t
        };
        assert!(bad.validate().is_err());
    }
}

//! Hull impacts in the game (P2-13).
//!
//! The motion model reports the fastest impact of each step
//! ([`StepEvents::impact`](pinger_vessel::StepEvents::impact)); the vessel
//! tick has already charged its hull damage (P2-06) and emitted its
//! `EmissionKind::Impact` thud (P2-07). On top of that, every impact becomes:
//!
//! 1. a [`HullImpact`] message, written in `FixedUpdate` by the vessel step
//!    ([`super::VesselSystems::Step`]) on the tick of the hit. It carries the
//!    true contact point and normal: it is game-internal (oracle-grade), not
//!    an observation;
//! 2. a fair perception entry, [`ImpactObservation`](crate::perception::ImpactObservation):
//!    what a pilot *feels* (when, how hard, from which side of the hull,
//!    whether it hurt), which the HUD (P2-12) and the agent observation
//!    (P2-14) read;
//! 3. presentation, which only draws that entry: a short CRT jolt
//!    ([`crate::crt::jolt`]).
//!
//! # Scrape or damage
//! Whether an impact hurts is the resources model's rule
//! ([`ResourceTuning::impact_damage`](pinger_vessel::ResourceTuning::impact_damage)):
//! nothing at or below `impact_threshold_mps` (0.9 m/s), so anything at crawl
//! speed (≈ 0.86 m/s) is a **scrape**: a [`HullImpact`] with
//! `damage_pct == 0`, a quiet thud (≈ 129 dB) and a small jolt. A head-on ram
//! at the 3 m/s top speed costs about 29 % of the hull (Q352).
//!
//! The feel of an impact (the jolt) is in [`ImpactTuning`]
//! (`assets/tuning/impact.ron`).

use bevy::prelude::*;
use pinger_core::TrenchPos;
use pinger_vessel::{Impact, ResourceTuning};
use serde::{Deserialize, Serialize};

use crate::perception::ImpactObservation;

/// The hull hit rock this tick (at most one per tick: the fastest impact of
/// the step). Written in `FixedUpdate` by [`super::VesselSystems::Step`].
///
/// Game-internal: `point` and `normal` are world truth. Fair consumers read
/// [`ImpactObservation`] instead.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct HullImpact {
    /// The fixed tick of the hit ([`crate::SimTick`]).
    pub tick: u64,
    /// Speed into the wall along its normal just before the hit, m/s.
    pub speed: f32,
    /// Hull lost to this impact, percent of a full hull (0 for a scrape).
    pub damage_pct: f32,
    /// Hull point that hit, metres.
    pub point: TrenchPos,
    /// Unit wall normal, pointing out of the rock.
    pub normal: Vec3,
}

impl HullImpact {
    /// The message for motion impact `hit` on fixed tick `tick`, for a hull
    /// at `hull_before` percent before the step: the damage is the resources
    /// model's ([`ResourceTuning::impact_damage`]), capped at what was left.
    pub fn new(tick: u64, hit: &Impact, hull_before: f64, resources: &ResourceTuning) -> Self {
        let damage = f64::from(resources.impact_damage(hit.speed)).min(hull_before.max(0.0));
        Self {
            tick,
            speed: hit.speed,
            damage_pct: damage as f32,
            point: hit.point,
            normal: hit.normal,
        }
    }
}

/// How an impact feels: the CRT jolt
/// (`assets/tuning/impact.ron`). Presentation only; the damage is
/// [`ResourceTuning`](pinger_vessel::ResourceTuning)'s.
///
/// It scales linearly with the impact speed `v` (m/s into the wall), up to a
/// cap: amplitude `min(per_mps · v, max)`, duration `min(per_mps · v, max)`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImpactTuning {
    /// Jolt amplitude per m/s of impact speed, fraction of the screen
    /// height (the scope image moves by at most this much at the start).
    pub jolt_amplitude_per_mps: f32,
    /// Largest jolt amplitude, fraction of the screen height.
    pub jolt_amplitude_max: f32,
    /// Jolt duration per m/s of impact speed, seconds.
    pub jolt_duration_per_mps: f32,
    /// Longest jolt, seconds.
    pub jolt_duration_max_s: f32,
    /// Shake frequency of the jolt, Hz (0 = a single decaying push).
    pub jolt_frequency_hz: f32,
}

impl Default for ImpactTuning {
    fn default() -> Self {
        Self {
            jolt_amplitude_per_mps: 0.005,
            jolt_amplitude_max: 0.02,
            jolt_duration_per_mps: 0.12,
            jolt_duration_max_s: 0.45,
            jolt_frequency_hz: 14.0,
        }
    }
}

impl ImpactTuning {
    /// Reject negative or non-finite values.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("jolt_amplitude_per_mps", self.jolt_amplitude_per_mps),
            ("jolt_amplitude_max", self.jolt_amplitude_max),
            ("jolt_duration_per_mps", self.jolt_duration_per_mps),
            ("jolt_duration_max_s", self.jolt_duration_max_s),
            ("jolt_frequency_hz", self.jolt_frequency_hz),
        ] {
            if !(v >= 0.0 && v.is_finite()) {
                return Err(format!("{name} {v} must be finite and >= 0"));
            }
        }
        Ok(())
    }

    /// Jolt amplitude at impact speed `speed` m/s, fraction of the screen
    /// height. 0 for a non-finite or non-positive speed.
    pub fn jolt_amplitude(&self, speed: f32) -> f32 {
        scaled(speed, self.jolt_amplitude_per_mps, self.jolt_amplitude_max)
    }

    /// Jolt duration at impact speed `speed` m/s, seconds.
    pub fn jolt_duration(&self, speed: f32) -> f32 {
        scaled(speed, self.jolt_duration_per_mps, self.jolt_duration_max_s)
    }
}

fn scaled(speed: f32, per_mps: f32, max: f32) -> f32 {
    if speed.is_finite() && speed > 0.0 {
        (per_mps * speed).min(max)
    } else {
        0.0
    }
}

/// The last impact a presentation system acted on (`(tick, count)`).
#[derive(Debug, Default)]
pub struct ImpactSeen(Option<(u64, u32)>);

impl ImpactSeen {
    /// The observation's last impact, if not taken before.
    pub fn take_new(&mut self, obs: &ImpactObservation) -> Option<crate::perception::ImpactFeel> {
        let feel = obs.last?;
        let key = (feel.tick, obs.count);
        if self.0 == Some(key) {
            return None;
        }
        self.0 = Some(key);
        Some(feel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feel_scales_with_speed_and_caps() {
        let t = ImpactTuning::default();
        assert_eq!(t.jolt_amplitude(0.0), 0.0);
        assert_eq!(t.jolt_amplitude(f32::NAN), 0.0);
        assert_eq!(t.jolt_amplitude(-1.0), 0.0);
        assert!(t.jolt_amplitude(0.86) < t.jolt_amplitude(3.0));
        assert!(t.jolt_duration(0.86) < t.jolt_duration(3.0));
        assert_eq!(t.jolt_amplitude(1e6), t.jolt_amplitude_max);
        assert_eq!(t.jolt_duration(1e6), t.jolt_duration_max_s);
    }

    #[test]
    fn each_impact_is_taken_once() {
        use crate::perception::{ImpactFeel, ImpactSeverity, ImpactSide};
        let feel = |tick| ImpactFeel {
            tick,
            speed_mps: 3.0,
            severity: ImpactSeverity::Damaging,
            side: ImpactSide::Bow,
        };
        let mut seen = ImpactSeen::default();
        let mut obs = ImpactObservation::default();
        assert_eq!(seen.take_new(&obs), None);
        obs.feel(feel(5));
        assert_eq!(seen.take_new(&obs), Some(feel(5)));
        assert_eq!(seen.take_new(&obs), None, "once");
        obs.feel(feel(9));
        assert_eq!(seen.take_new(&obs), Some(feel(9)));
        // A new dive resets the observation; its first impact is new again.
        let mut obs = ImpactObservation::default();
        obs.feel(feel(9));
        obs.count = 7;
        assert_eq!(seen.take_new(&obs), Some(feel(9)));
    }

    #[test]
    fn validate_rejects_bad_values() {
        assert_eq!(ImpactTuning::default().validate(), Ok(()));
        for bad in [
            ImpactTuning {
                jolt_amplitude_max: -0.1,
                ..default()
            },
            ImpactTuning {
                jolt_frequency_hz: f32::NAN,
                ..default()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}

//! The fauna tunables (`assets/tuning/fauna.ron`): one [`SpeciesTuning`]
//! section per creature type.
//!
//! The `latcher` and `listener` sections are starting points taken from the
//! P3-05 / P3-06 specs (speeds, what they hear, contact mode); those tasks own
//! and retune them. A section left out of the file takes these defaults; a
//! field left out of a section takes the **generic** default of its struct
//! (`SpeciesTuning::default()`), so keep the shipped file complete.

use pinger_acoustics::ledger::{HearingSpec, PerBand};
use pinger_core::EmissionKind;
use serde::{Deserialize, Serialize};

use crate::brain::{BrainTuning, ContactMode, TargetTuning};
use crate::perception::PerceptionTuning;
use crate::prey::PreyBrainTuning;

/// Everything that makes one species behave as it does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SpeciesTuning {
    /// Its ears for the ledger (threshold, SNR, ambient); `None` uses the
    /// ledger's `default_listener` (`acoustics.ron`).
    pub hearing: Option<HearingSpec>,
    /// What it hears and how well it places it.
    pub perception: PerceptionTuning,
    /// How it reacts.
    pub brain: BrainTuning,
}

impl SpeciesTuning {
    /// Reject values the species cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(h) = &self.hearing {
            let ambient = [h.ambient_db.low, h.ambient_db.mid, h.ambient_db.high];
            if !(h.threshold_db.is_finite()
                && h.snr_min_db.is_finite()
                && ambient.iter().all(|v| v.is_finite()))
            {
                return Err(format!("hearing {h:?} must be finite"));
            }
        }
        self.perception
            .validate()
            .map_err(|e| format!("perception: {e}"))?;
        self.brain.validate().map_err(|e| format!("brain: {e}"))
    }
}

/// The hull-vibration sources (continuous, from the sub's machinery).
pub const HULL_VIBRATION: [EmissionKind; 5] = [
    EmissionKind::Scrubber,
    EmissionKind::HeaterTick,
    EmissionKind::Thrusters,
    EmissionKind::Cavitation,
    EmissionKind::Pump,
];

/// The contract's locator beacons (P6-02): steady, periodic machine clicks
/// that the Listener ignores (open question Q122).
pub const BEACONS: [EmissionKind; 2] = [EmissionKind::RecorderBeacon, EmissionKind::BuoyBeacon];

/// Everything that makes a prey species behave as it does (P6-12).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PreySpeciesTuning {
    /// Its ears for the ledger; `None` uses the ledger's `default_listener`.
    pub hearing: Option<HearingSpec>,
    /// What it hears (its threats) and how well it places them.
    pub perception: PerceptionTuning,
    /// How it reacts.
    pub brain: PreyBrainTuning,
}

impl PreySpeciesTuning {
    /// Reject values the species cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        SpeciesTuning {
            hearing: self.hearing,
            perception: self.perception.clone(),
            brain: BrainTuning::default(),
        }
        .validate()?;
        self.brain.validate().map_err(|e| format!("brain: {e}"))
    }
}

/// The Chatterer swarm's threats: the Listener moving and the Listener
/// feeding (P6-12, open question Q214).
pub const CHATTERER_THREATS: [EmissionKind; 2] =
    [EmissionKind::ListenerPresence, EmissionKind::ListenerKill];

/// All fauna tunables. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FaunaTuning {
    /// The Latcher (P3-05).
    pub latcher: SpeciesTuning,
    /// The Listener (P3-06).
    pub listener: SpeciesTuning,
    /// The Chatterer swarm (P6-12): the Listener's prey.
    pub chatterer: PreySpeciesTuning,
}

impl Default for FaunaTuning {
    fn default() -> Self {
        Self {
            // Slow (<= 1.5 m/s), rests in a silt bed, hears only continuous
            // hull vibration within ~60 m, attaches, lets go after 8 s of quiet.
            latcher: SpeciesTuning {
                hearing: None,
                perception: PerceptionTuning {
                    max_range_m: Some(60.0),
                    kinds: Some(HULL_VIBRATION.to_vec()),
                    ..PerceptionTuning::default()
                },
                brain: BrainTuning {
                    contact: ContactMode::Attach,
                    attack_hold_s: None,
                    release_after_s: 8.0,
                    patrol_speed_mps: 0.5,
                    investigate_speed_mps: 1.0,
                    hunt_speed_mps: 1.5,
                    ..BrainTuning::default()
                },
            },
            // Patrols, hears everything but the beacons (low-frequency ears), one heavy strike
            // then recoils; loses interest after 20 s without a sound (P3-06:
            // within 30 s). Tuned in P3-06 (open question Q54).
            listener: SpeciesTuning {
                hearing: Some(HearingSpec {
                    threshold_db: 60.0,
                    snr_min_db: 6.0,
                    ambient_db: PerBand {
                        low: 60.0,
                        mid: 56.0,
                        high: 62.0,
                    },
                }),
                perception: PerceptionTuning {
                    sigma_k_m: 60.0,
                    // ... and its own kills (P6-12) and warning calls (Q240).
                    ignores: [
                        BEACONS.as_slice(),
                        &[EmissionKind::ListenerKill, EmissionKind::ListenerWarning],
                    ]
                    .concat(),
                    ..PerceptionTuning::default()
                },
                brain: BrainTuning {
                    contact: ContactMode::Strike,
                    fuse_window_s: 30.0,
                    track_gate_sigmas: 5.0,
                    attack_hold_s: Some(3.0),
                    // Q238 (user, 2026-12-16): territorial, not feeding.
                    post_strike_warning_s: 25.0,
                    ping_ends_warning: true,
                    // Q244: a hull silent this long is rock to it.
                    contact_needs_sound_within_s: Some(3.0),
                    // Q223 (user, 2026-12-14): needs a close or loud sound.
                    investigate_interest: 0.4,
                    hunt_interest: 0.8,
                    lose_interest_after_s: 20.0,
                    patrol_speed_mps: 1.5,
                    investigate_speed_mps: 2.5,
                    hunt_speed_mps: 3.5,
                    arrive_radius_m: 6.0,
                    // P6-12: hunts Chatterer swarms too, and prefers them
                    // (open questions Q211, Q212).
                    targets: TargetTuning {
                        prey_kinds: vec![EmissionKind::ChattererClick],
                        prey_bias: 0.3,
                        stale_per_s: 0.05,
                        switch_margin: 0.1,
                        feed_s: 30.0,
                    },
                    ..BrainTuning::default()
                },
            },
            // Hears the Listener (low-frequency ears like the Listener's),
            // flees silently (P6-12, Q214).
            chatterer: PreySpeciesTuning {
                hearing: Some(HearingSpec {
                    threshold_db: 60.0,
                    snr_min_db: 6.0,
                    ambient_db: PerBand {
                        low: 60.0,
                        mid: 56.0,
                        high: 62.0,
                    },
                }),
                perception: PerceptionTuning {
                    sigma_k_m: 60.0,
                    kinds: Some(CHATTERER_THREATS.to_vec()),
                    ..PerceptionTuning::default()
                },
                brain: PreyBrainTuning::default(),
            },
        }
    }
}

impl FaunaTuning {
    /// Reject values the game cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        self.latcher
            .validate()
            .map_err(|e| format!("latcher.{e}"))?;
        self.listener
            .validate()
            .map_err(|e| format!("listener.{e}"))?;
        self.chatterer
            .validate()
            .map_err(|e| format!("chatterer.{e}"))
    }
}

//! The fauna tunables (`assets/tuning/fauna.ron`): one [`SpeciesTuning`]
//! section per creature type.
//!
//! The `latcher` and `listener` sections are starting points taken from the
//! P3-05 / P3-06 specs (speeds, what they hear, contact mode); those tasks own
//! and retune them. A section left out of the file takes these defaults; a
//! field left out of a section takes the **generic** default of its struct
//! (`SpeciesTuning::default()`), so keep the shipped file complete.
//!
//! # The Listener by sector (open question Q246)
//! The Listener grows more dangerous as a campaign goes on (user,
//! 2026-12-16). The `listener` section is the Listener of a campaign's
//! first sector (index 0, and of the test sector).
//! [`FaunaTuning::listener_later_sectors`] lists what changes after it, one
//! [`ListenerTier`] per sector index from 1; the last entry holds for every
//! later sector. A tier sets two things only: how long a silent hull takes
//! to be rock to it (how forgiving it is of a pilot who went dark late) and
//! the least time it warns after a strike (Q316: past that the warning
//! holds until the sub is out of its reach, so this is how soon a sub that
//! got clear fast can be hunted again).
//! [`FaunaTuning::listener_brain`] gives the brain constants in force.

use std::borrow::Cow;

use pinger_acoustics::ledger::{HearingSpec, PerBand};
use pinger_core::EmissionKind;
use serde::{Deserialize, Serialize};

use crate::brain::{AftermathTuning, BrainTuning, ContactMode, TargetTuning};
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
pub const HULL_VIBRATION: [EmissionKind; 4] = [
    EmissionKind::Scrubber,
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
    /// The Siltback (Q356): a Latcher's ears and hold, but it lies still in
    /// the silt until a hull hums close by, and it tires of holding on.
    pub siltback: SpeciesTuning,
    /// The Chatterer swarm (P6-12): the Listener's prey.
    pub chatterer: PreySpeciesTuning,
    /// The Listener in later sectors (Q246): entry `i` is for sector index
    /// `i + 1`, and the last holds from there on. Empty: one Listener for
    /// the whole campaign.
    pub listener_later_sectors: Vec<ListenerTier>,
    /// Q322: in the first generated sector of a campaign (not the test
    /// sector) the Listener is heard, never met (`keeps_distance`). Off
    /// since Q325: there too it warns, then bites.
    pub listener_first_sector_keeps_distance: bool,
}

/// What changes about the Listener in a later sector (Q246). Both fields
/// replace the `listener.brain` fields of the same name.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ListenerTier {
    /// A touch strikes only if it heard the sub within this many seconds
    /// (Q244); `None`: every touch strikes.
    pub contact_needs_sound_within_s: Option<f32>,
    /// After a strike it is wary of the sub at least this long, seconds
    /// (Q238, Q316).
    pub post_strike_warning_s: f32,
}

impl ListenerTier {
    /// `brain` with this tier's values.
    fn apply(&self, brain: &BrainTuning) -> BrainTuning {
        BrainTuning {
            contact_needs_sound_within_s: self.contact_needs_sound_within_s,
            post_strike_warning_s: self.post_strike_warning_s,
            ..brain.clone()
        }
    }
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
                    // 120 until Q333 took the heater away, half of what it
                    // knew of an idling sub's place.
                    sigma_k_m: 84.0,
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
                    // Q318 (user, 2026-12-22): not a ping already sent.
                    ping_grace_s: 3.0,
                    // Q316 (user, 2026-12-22): the warning holds until the
                    // sub is out of its reach, and comes before the first
                    // bite too.
                    warning_release_m: Some(45.0),
                    warning_max_s: 60.0,
                    warn_before_strike_m: Some(35.0),
                    // Q346 (user, 2026-12-26; 150 s before): a knock warns of a
                    // bite that comes while the pilot still remembers it.
                    warning_memory_s: 40.0,
                    lures: vec![EmissionKind::ClatterClick],
                    // Q317 (user, 2026-12-22): an animal, not a timer.
                    warning_jitter: 0.3,
                    impatient_chance: 0.2,
                    // Q244: a hull silent this long is rock to it.
                    contact_needs_sound_within_s: Some(3.0),
                    // Q223 (user, 2026-12-14): needs a close or loud sound.
                    investigate_interest: 0.4,
                    hunt_interest: 0.8,
                    lose_interest_after_s: 20.0,
                    // P6-14: a quiet pause, an audible local recheck, then withdrawal.
                    aftermath: Some(AftermathTuning::default()),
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
            // Lies in the silt, hears a hull within 25 m, is on it faster than
            // a sub at half speed, and lets go after 30 s at the most: one
            // that something else hunts cannot lie still for it (Q356).
            siltback: SpeciesTuning {
                hearing: None,
                perception: PerceptionTuning {
                    max_range_m: Some(25.0),
                    kinds: Some(HULL_VIBRATION.to_vec()),
                    sigma_k_m: 84.0,
                    ..PerceptionTuning::default()
                },
                brain: BrainTuning {
                    contact: ContactMode::Attach,
                    attack_hold_s: Some(30.0),
                    release_after_s: 12.0,
                    // Right back onto its bed, where it passes for silt.
                    arrive_radius_m: 1.0,
                    patrol_speed_mps: 0.4,
                    investigate_speed_mps: 2.0,
                    hunt_speed_mps: 2.5,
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
            // Q246 (provisional, measured in diagnosis section 20): less
            // forgiving and a shorter warning, in two steps.
            listener_later_sectors: vec![
                ListenerTier {
                    contact_needs_sound_within_s: Some(4.0),
                    post_strike_warning_s: 21.0,
                },
                ListenerTier {
                    contact_needs_sound_within_s: Some(5.0),
                    post_strike_warning_s: 18.0,
                },
            ],
            // Q325 (user, 2026-12-23): the first sector's warns, then bites.
            listener_first_sector_keeps_distance: false,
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
        self.siltback
            .validate()
            .map_err(|e| format!("siltback.{e}"))?;
        self.chatterer
            .validate()
            .map_err(|e| format!("chatterer.{e}"))?;
        for (i, tier) in self.listener_later_sectors.iter().enumerate() {
            tier.apply(&self.listener.brain)
                .validate()
                .map_err(|e| format!("listener_later_sectors[{i}].{e}"))?;
        }
        Ok(())
    }

    /// The Listener's tier in sector `sector_index` of a campaign, if that
    /// sector has one (sector 0 never does; the last tier holds).
    pub fn listener_tier(&self, sector_index: u32) -> Option<&ListenerTier> {
        let later = (sector_index as usize).checked_sub(1)?;
        self.listener_later_sectors
            .get(later)
            .or(self.listener_later_sectors.last())
    }

    /// The Listener's brain constants in sector `sector_index` (Q246).
    pub fn listener_brain(&self, sector_index: u32) -> Cow<'_, BrainTuning> {
        match self.listener_tier(sector_index) {
            Some(tier) => Cow::Owned(tier.apply(&self.listener.brain)),
            None => Cow::Borrowed(&self.listener.brain),
        }
    }

    /// The Listener's brain constants in a sector: `sector_index`, and
    /// whether it is a campaign's first generated sector (Q322: there,
    /// with `listener_first_sector_keeps_distance`, heard, never met; the
    /// test sector, also index 0, keeps the Listener as written).
    pub fn listener_brain_in(
        &self,
        sector_index: u32,
        first_generated: bool,
    ) -> Cow<'_, BrainTuning> {
        let brain = self.listener_brain(sector_index);
        if first_generated && self.listener_first_sector_keeps_distance {
            Cow::Owned(BrainTuning {
                keeps_distance: true,
                ..brain.into_owned()
            })
        } else {
            brain
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listener_hardens_by_sector_and_the_last_tier_holds() {
        let t = FaunaTuning::default();
        let base = &t.listener.brain;
        assert_eq!(&*t.listener_brain(0), base, "sector 0: as written");
        let mut warning = base.post_strike_warning_s;
        let mut rock = base.contact_needs_sound_within_s.expect("the rule is on");
        for index in 1..=2 {
            let b = t.listener_brain(index);
            let r = b.contact_needs_sound_within_s.expect("still on");
            assert!(b.post_strike_warning_s < warning && r > rock, "{index}");
            (warning, rock) = (b.post_strike_warning_s, r);
            // Nothing else changes.
            let mut same = b.into_owned();
            same.post_strike_warning_s = base.post_strike_warning_s;
            same.contact_needs_sound_within_s = base.contact_needs_sound_within_s;
            assert_eq!(&same, base);
        }
        assert_eq!(t.listener_brain(9), t.listener_brain(2));
    }

    #[test]
    fn no_tiers_is_one_listener_and_bad_tiers_are_rejected() {
        let mut t = FaunaTuning {
            listener_later_sectors: Vec::new(),
            ..FaunaTuning::default()
        };
        assert_eq!(t.listener_tier(3), None);
        assert_eq!(&*t.listener_brain(3), &t.listener.brain);
        t.listener_later_sectors = vec![ListenerTier {
            contact_needs_sound_within_s: None,
            post_strike_warning_s: -1.0,
        }];
        let err = t.validate().expect_err("negative warning");
        assert!(err.starts_with("listener_later_sectors[0]."), "{err}");
        t.listener_later_sectors[0].post_strike_warning_s = 10.0;
        t.validate().expect("every touch strikes is allowed");
        assert_eq!(t.listener_brain(1).contact_needs_sound_within_s, None);
    }

    /// Q325: as shipped the first sector's Listener is the one written. With
    /// Q322's switch on it keeps its distance there, and in no other sector
    /// (nor the test sector, index 0 too).
    #[test]
    fn only_the_switch_keeps_the_first_sectors_listener_away() {
        let shipped = FaunaTuning::default();
        assert_eq!(
            &*shipped.listener_brain_in(0, true),
            &shipped.listener.brain
        );
        let t = FaunaTuning {
            listener_first_sector_keeps_distance: true,
            ..FaunaTuning::default()
        };
        assert!(t.listener_brain_in(0, true).keeps_distance);
        assert_eq!(&*t.listener_brain_in(0, false), &t.listener.brain);
        for index in 1..=3 {
            assert!(!t.listener_brain_in(index, false).keeps_distance);
        }
    }
}

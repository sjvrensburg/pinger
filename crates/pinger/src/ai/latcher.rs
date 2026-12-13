//! The Latcher (P3-05): a slow hull parasite that lives in silt beds, hears
//! only the sub's continuous **hull vibration** (thrusters, pumps, scrubber,
//! heater, cavitation) within about 60 m, homes on it, and holds on.
//!
//! Its brain is the shared FSM (`pinger_fauna::CreatureBrain`) with the
//! `latcher` section of `fauna.ron`: no patrol (it rests at its silt bed),
//! `ContactMode::Attach`, speeds 0.5 / 1.0 / 1.5 m/s. What hears and moves
//! it is the generic runtime ([`super`]); this module holds what is
//! Latcher-only, in [`LatcherTuning`] (`creatures.ron`):
//!
//! * **Attach.** Touching the hull ([`hull_gap_m`](super::creature::hull_gap_m)
//!   ≤ `body.contact_gap_m`) is `Touch::Contact`; the brain answers with the
//!   `attach` action and the body is pinned to the hull point nearest it
//!   ([`Attachment`]), moving with the sub.
//! * **Scrape.** While attached it emits, every tick, a continuous
//!   [`EmissionKind::LatcherScrape`] (`scrape_level_db`, 115 dB, in
//!   `scrape_band`) from its point on the hull ([`scrape`]), before the
//!   sounds in flight record the tick. It is a creature's sound, so the
//!   hydrophone hears it as a world cue `latcher.scrape` with a bearing
//!   (not a `self` cue: the pilot hears a contact on their own hull), and
//!   every other creature can hear it (the Listener hears everything).
//! * **Detach** ([`detach_check`]) is `Touch::Dislodged`, on any of:
//!   * (a) the sub **dark and still** for `release_still_s` (8 s): no
//!     scrubber, heater or thrusters running (the powered switches) and no
//!     pump moving water, and speed below `still_speed_mps`. The brain also
//!     lets go on its own after `release_after_s` (8 s) without hearing hull
//!     vibration (`fauna.ron`), which a dark sub that is still drifting also
//!     triggers;
//!   * (b) a **scrape on rock**: a hull impact this tick that cost hull
//!     (the existing impact rule, P2-13: more than 1 m/s into the wall)
//!     while sliding along it at `dislodge_tangential_mps` or more;
//!   * (c) the **deterrent** (P7 upgrade; for now the debug command
//!     `UiCommand::Select { id: "debug.deterrent" }`, honoured only when
//!     `creatures.ron` sets `debug_deterrent: true`; open question Q43).
//!
//!   The brain answers `Dislodged` with `release`; the body recoils from
//!   the hull at `recoil_speed_mps` and the brain loses interest. It cannot
//!   take hold again for `regrip_after_s` (6 s): the FSM re-engages a
//!   creature that still hears the sub at once, so without the wait a
//!   deterrent fired at a humming sub would buy nothing. A sub that goes
//!   dark, or drives off (3 m/s against its 1.5), is left behind.
//!
//! An attached Latcher adds no drag (the spec asks only for the scrape;
//! open question Q42).

use bevy::math::Vec3;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind};
use pinger_fauna::Touch;
use serde::{Deserialize, Serialize};

use super::creature::{Attachment, BodyTuning, Hull};

/// The Latcher's body and contact rules (`creatures.ron`, `latcher`). See
/// the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LatcherTuning {
    /// Its body.
    pub body: BodyTuning,
    /// Source level of the scrape while attached, dB at 1 m.
    pub scrape_level_db: f32,
    /// The scrape's band.
    pub scrape_band: Band,
    /// Detach path (a): the sub dark and still this long, seconds (> 0).
    pub release_still_s: f32,
    /// "Still": slower than this, m/s (>= 0).
    pub still_speed_mps: f32,
    /// Detach path (b): a damaging impact sliding along the rock at least
    /// this fast, m/s (>= 0).
    pub dislodge_tangential_mps: f32,
    /// Speed it pushes off the hull at when it lets go, m/s (>= 0).
    pub recoil_speed_mps: f32,
    /// After letting go it cannot take hold again for this long, seconds
    /// (>= 0): a deterrent or a scrape buys the pilot time even with the
    /// sub still humming.
    pub regrip_after_s: f32,
}

impl Default for LatcherTuning {
    fn default() -> Self {
        Self {
            body: BodyTuning {
                radius_m: 0.6,
                half_height_m: None,
                accel_mps2: 0.5,
                contact_gap_m: 1.0,
            },
            scrape_level_db: 115.0,
            scrape_band: Band::Mid,
            release_still_s: 8.0,
            still_speed_mps: 0.1,
            dislodge_tangential_mps: 0.5,
            recoil_speed_mps: 1.0,
            regrip_after_s: 6.0,
        }
    }
}

impl LatcherTuning {
    /// Reject values the Latcher cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        self.body.validate().map_err(|e| format!("body: {e}"))?;
        for (name, v) in [
            ("scrape_level_db", self.scrape_level_db),
            ("release_still_s", self.release_still_s),
            ("still_speed_mps", self.still_speed_mps),
            ("dislodge_tangential_mps", self.dislodge_tangential_mps),
            ("recoil_speed_mps", self.recoil_speed_mps),
            ("regrip_after_s", self.regrip_after_s),
        ] {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
            if name != "scrape_level_db" && v < 0.0 {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if self.release_still_s <= 0.0 {
            return Err("release_still_s must be > 0".into());
        }
        Ok(())
    }
}

/// What an attached Latcher feels of the sub this tick (game truth; it
/// never reaches the brain, only the [`Touch`] it decides).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubFeel {
    /// The hull now.
    pub hull: Hull,
    /// The sub's velocity, m/s.
    pub vel: Vec3,
    /// No scrubber, heater or thrusters running and no pump moving water.
    pub dark: bool,
    /// A hull impact this tick: (hull lost, percent; speed along the rock, m/s).
    pub impact: Option<(f32, f32)>,
    /// The deterrent fired this tick.
    pub deterrent: bool,
}

/// The tangential speed of `vel` along a wall with unit `normal`, m/s.
pub fn tangential_speed(vel: Vec3, normal: Vec3) -> f32 {
    (vel - vel.dot(normal) * normal).length()
}

/// Whether an attached Latcher is knocked off this tick (advancing its
/// dark-and-still timer by `dt`). See the [module docs](self).
pub fn detach_check(att: &mut Attachment, sub: &SubFeel, t: &LatcherTuning, dt: f32) -> Touch {
    if sub.dark && sub.vel.length() < t.still_speed_mps {
        att.still_dark_s += dt;
    } else {
        att.still_dark_s = 0.0;
    }
    let scraped = sub
        .impact
        .is_some_and(|(damage, along)| damage > 0.0 && along >= t.dislodge_tangential_mps);
    // A thousandth of a second of slack: 480 ticks of f32 1/60 s are 8 s.
    if sub.deterrent || scraped || att.still_dark_s + 1e-3 >= t.release_still_s {
        Touch::Dislodged
    } else {
        Touch::None
    }
}

/// The scrape of a Latcher attached at `pos` on tick `tick` (1-based): one
/// tick of a continuous source.
pub fn scrape(pos: pinger_core::TrenchPos, tick: u64, t: &LatcherTuning) -> Emission {
    Emission {
        kind: EmissionKind::LatcherScrape,
        pos,
        t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
        source_level_db: t.scrape_level_db,
        band: t.scrape_band,
        duration_s: (1.0 / FIXED_TICK_HZ) as f32,
        directivity: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::TrenchPos;

    fn feel() -> SubFeel {
        SubFeel {
            hull: Hull {
                pos: TrenchPos::new(0.0, 0.0, 3040.0),
                heading: 0.0,
                half: Vec3::new(3.0, 1.5, 1.5),
            },
            vel: Vec3::ZERO,
            dark: true,
            impact: None,
            deterrent: false,
        }
    }

    fn attached() -> Attachment {
        Attachment {
            offset: Vec3::new(0.0, 1.5, 0.0),
            still_dark_s: 0.0,
        }
    }

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn dark_and_still_for_eight_seconds_detaches() {
        let t = LatcherTuning::default();
        let mut a = attached();
        let mut ticks = 0;
        while detach_check(&mut a, &feel(), &t, DT) == Touch::None {
            ticks += 1;
            assert!(ticks < 10_000);
        }
        assert_eq!(ticks + 1, 480, "8 s at 60 Hz");
        // Any running system, a pump or motion resets the count.
        for sub in [
            SubFeel {
                dark: false,
                ..feel()
            },
            SubFeel {
                vel: Vec3::new(0.0, 0.2, 0.0),
                ..feel()
            },
        ] {
            let mut a = attached();
            for _ in 0..479 {
                assert_eq!(detach_check(&mut a, &feel(), &t, DT), Touch::None);
            }
            assert_eq!(detach_check(&mut a, &sub, &t, DT), Touch::None);
            assert_eq!(a.still_dark_s, 0.0);
        }
    }

    #[test]
    fn a_damaging_scrape_or_the_deterrent_detaches_at_once() {
        let t = LatcherTuning::default();
        let hit = |damage: f32, along: f32| SubFeel {
            dark: false,
            impact: Some((damage, along)),
            ..feel()
        };
        let check = |s: SubFeel| detach_check(&mut attached(), &s, &t, DT);
        assert_eq!(check(hit(2.0, 1.5)), Touch::Dislodged, "a scrape that hurt");
        assert_eq!(check(hit(0.0, 1.5)), Touch::None, "a harmless brush");
        assert_eq!(check(hit(10.0, 0.1)), Touch::None, "a head-on ram");
        assert_eq!(
            check(SubFeel {
                dark: false,
                deterrent: true,
                ..feel()
            }),
            Touch::Dislodged
        );
    }

    #[test]
    fn tangential_speed_drops_the_normal_part() {
        let n = Vec3::new(1.0, 0.0, 0.0);
        let v = Vec3::new(-2.0, 1.5, 0.0);
        assert!((tangential_speed(v, n) - 1.5).abs() < 1e-6);
    }

    #[test]
    fn the_scrape_is_a_continuous_creature_sound() {
        let t = LatcherTuning::default();
        let e = scrape(TrenchPos::new(1.0, 2.0, 3.0), 61, &t);
        assert!(e.kind.is_continuous() && e.kind.is_creature());
        assert_eq!(e.source_level_db, 115.0);
        assert!((e.t - 1.0).abs() < 1e-12);
        assert!((e.duration_s - 1.0 / 60.0).abs() < 1e-9);
    }

    #[test]
    fn validate_rejects_bad_values() {
        assert!(LatcherTuning::default().validate().is_ok());
        for bad in [
            LatcherTuning {
                release_still_s: 0.0,
                ..Default::default()
            },
            LatcherTuning {
                scrape_level_db: f32::NAN,
                ..Default::default()
            },
            LatcherTuning {
                recoil_speed_mps: -1.0,
                ..Default::default()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}

//! What a pilot feels of a hull impact (P2-13), as data.
//!
//! A human in the sub feels a hit: when it happened, how hard (the jolt
//! scales with the closing speed, which the pilot also knows from the speed
//! readout), roughly where on the hull, and whether it hurt (the hull gauge
//! drops). [`ImpactObservation`] holds exactly that for the last impact of
//! the dive, plus a running count so a consumer that samples now and then
//! does not miss hits in between. The true contact point and wall normal stay
//! in the game-internal [`HullImpact`] message (oracle-grade).
//!
//! Updated in `FixedUpdate` right after the vessel step
//! ([`PerceptionSystems::Impact`](super::PerceptionSystems::Impact)); reset on
//! entering a dive. The CRT jolt and the rumble draw from it; the HUD (P2-12)
//! and the agent observation (P2-14) include it.

use bevy::prelude::*;
use pinger_core::units::FIXED_TICK_HZ;
use serde::{Deserialize, Serialize};

use crate::vessel::{HullImpact, Vessel};

/// Whether an impact hurt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactSeverity {
    /// No hull damage (at or below the damage threshold, e.g. crawl speed).
    Scrape,
    /// The hull lost integrity.
    Damaging,
}

/// The side of the hull that hit, in the sub's own frame: the dominant axis
/// of the direction into the wall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactSide {
    /// Ahead (the bow).
    Bow,
    /// Behind (the stern).
    Stern,
    /// Right.
    Starboard,
    /// Left.
    Port,
    /// Underneath (floor).
    Keel,
    /// Above (ceiling).
    Top,
}

impl ImpactSide {
    /// The side of a hull facing `into_wall` (world, unit-ish; `z` down) for
    /// a sub on compass `heading` (radians, clockwise from north). Ties go to
    /// bow/stern, then the beam, then keel/top.
    pub fn classify(into_wall: Vec3, heading: f32) -> Self {
        let (s, c) = heading.sin_cos();
        let fwd = into_wall.dot(Vec3::new(s, c, 0.0));
        let stbd = into_wall.dot(Vec3::new(c, -s, 0.0));
        let down = into_wall.z;
        let (af, ab, ad) = (fwd.abs(), stbd.abs(), down.abs());
        if af >= ab && af >= ad {
            if fwd >= 0.0 { Self::Bow } else { Self::Stern }
        } else if ab >= ad {
            if stbd >= 0.0 {
                Self::Starboard
            } else {
                Self::Port
            }
        } else if down >= 0.0 {
            Self::Keel
        } else {
            Self::Top
        }
    }
}

/// One impact as the pilot feels it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImpactFeel {
    /// The fixed tick of the hit.
    pub tick: u64,
    /// Closing speed into the wall, m/s (how hard it felt).
    pub speed_mps: f32,
    /// Whether it hurt.
    pub severity: ImpactSeverity,
    /// Which side of the hull hit.
    pub side: ImpactSide,
}

impl ImpactFeel {
    /// The feel of `hit` for a sub on compass `heading`.
    pub fn of(hit: &HullImpact, heading: f32) -> Self {
        Self {
            tick: hit.tick,
            speed_mps: hit.speed,
            severity: if hit.damage_pct > 0.0 {
                ImpactSeverity::Damaging
            } else {
                ImpactSeverity::Scrape
            },
            side: ImpactSide::classify(-hit.normal, heading),
        }
    }

    /// Seconds from the hit to fixed tick `now` (0 on the tick of the hit,
    /// never negative).
    pub fn age_s(&self, now: u64) -> f32 {
        (now.saturating_sub(self.tick) as f64 / FIXED_TICK_HZ) as f32
    }
}

/// The impacts of the current dive as the pilot perceives them.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ImpactObservation {
    /// The most recent impact, if any this dive.
    pub last: Option<ImpactFeel>,
    /// Impacts felt this dive (scrapes included).
    pub count: u32,
}

impl ImpactObservation {
    /// Record one impact.
    pub fn feel(&mut self, feel: ImpactFeel) {
        self.last = Some(feel);
        self.count = self.count.saturating_add(1);
    }

    /// The last impact if it happened within `window_s` seconds before fixed
    /// tick `now` (a "recent impact" for HUD and observations).
    pub fn recent(&self, now: u64, window_s: f32) -> Option<ImpactFeel> {
        self.last.filter(|f| f.age_s(now) <= window_s)
    }
}

/// `FixedUpdate`, after the vessel step: fold this tick's [`HullImpact`]s
/// into the [`ImpactObservation`].
pub(super) fn feel_impacts(
    mut hits: MessageReader<HullImpact>,
    subs: Query<&Vessel>,
    mut obs: ResMut<ImpactObservation>,
) {
    for hit in hits.read() {
        let heading = subs.iter().next().map_or(0.0, |v| v.state.heading);
        obs.feel(ImpactFeel::of(hit, heading));
    }
}

/// `OnEnter(Dive)`: a fresh dive has felt nothing yet.
pub(super) fn reset_impacts(mut obs: ResMut<ImpactObservation>) {
    *obs = ImpactObservation::default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::TrenchPos;
    use std::f32::consts::FRAC_PI_2;

    fn hit(tick: u64, speed: f32, damage_pct: f32, normal: Vec3) -> HullImpact {
        HullImpact {
            tick,
            speed,
            damage_pct,
            point: TrenchPos::new(0.0, 0.0, 3000.0),
            normal,
        }
    }

    #[test]
    fn sides_follow_the_heading() {
        // Facing north: a wall to the north (normal pointing south) is ahead.
        assert_eq!(ImpactSide::classify(Vec3::Y, 0.0), ImpactSide::Bow);
        assert_eq!(ImpactSide::classify(-Vec3::Y, 0.0), ImpactSide::Stern);
        assert_eq!(ImpactSide::classify(Vec3::X, 0.0), ImpactSide::Starboard);
        assert_eq!(ImpactSide::classify(-Vec3::X, 0.0), ImpactSide::Port);
        assert_eq!(ImpactSide::classify(Vec3::Z, 0.0), ImpactSide::Keel);
        assert_eq!(ImpactSide::classify(-Vec3::Z, 0.0), ImpactSide::Top);
        // Facing east, the east wall is ahead and the north wall to port.
        assert_eq!(ImpactSide::classify(Vec3::X, FRAC_PI_2), ImpactSide::Bow);
        assert_eq!(ImpactSide::classify(Vec3::Y, FRAC_PI_2), ImpactSide::Port);
        // A glancing floor hit while moving ahead: mostly the keel.
        let v = Vec3::new(0.0, 0.3, 0.9).normalize();
        assert_eq!(ImpactSide::classify(v, 0.0), ImpactSide::Keel);
    }

    #[test]
    fn feel_is_fair_and_classifies_damage() {
        // A bow ram: the wall normal points back at the sub (south).
        let ram = ImpactFeel::of(&hit(10, 3.0, 15.0, -Vec3::Y), 0.0);
        assert_eq!(ram.severity, ImpactSeverity::Damaging);
        assert_eq!(ram.side, ImpactSide::Bow);
        assert_eq!(ram.speed_mps, 3.0);
        let scrape = ImpactFeel::of(&hit(20, 0.86, 0.0, Vec3::X), 0.0);
        assert_eq!(scrape.severity, ImpactSeverity::Scrape);
        assert_eq!(scrape.side, ImpactSide::Port);

        let mut obs = ImpactObservation::default();
        assert_eq!(obs.recent(0, 1.0), None);
        obs.feel(ram);
        obs.feel(scrape);
        assert_eq!(obs.count, 2);
        assert_eq!(obs.last, Some(scrape));
        assert_eq!(scrape.age_s(20), 0.0);
        assert_eq!(scrape.age_s(5), 0.0, "never negative");
        assert!((scrape.age_s(80) - 1.0).abs() < 1e-6);
        assert_eq!(obs.recent(80, 1.0), Some(scrape));
        assert_eq!(obs.recent(81, 1.0), None);
        // Serialised: snake_case enums, no world positions.
        let text = ron::to_string(&obs).expect("ron");
        assert!(text.contains("scrape") && text.contains("port"), "{text}");
        assert!(
            !text.contains("point") && !text.contains("normal"),
            "{text}"
        );
    }
}

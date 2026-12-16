//! The P3-12 Listener encounter in `test_sector` (open question Q62): where
//! the sub starts, where the Listener waits, and the bots' briefing, all
//! drawn from the run seed and set up **only through what a `.pingrec`
//! records**: the seed, the tunables in force (`dive` for the sub's start,
//! `creatures` for the Listener) and the bot's commands.
//!
//! * **The sub** starts hovering in chamber B (3082–3087 m, 6 m above its
//!   floor), 22–38 m from the B–C chimney's mouth on the tunnel side (the
//!   mouth's bearing toward the A–B tunnel ± 40°), facing the mouth.
//! * **The Listener** rests (no patrol) in B, 60–90 m from the mouth toward
//!   B's centre (± 55°), 3070–3086 m, in open water for its body, at least
//!   58 m from the sub's straight way to the mouth: out of earshot of a
//!   crawling sub (~55 m), well within it of a ping, a flood or a sub at
//!   speed. Resting, it is silent; when it hears the sub it comes.
//! * No Latcher: the encounter is the Listener's.
//! * **The route** (a briefing, like P2-16's): to the chimney mouth, down the
//!   chimney across the 3100 m thermocline into C, and across C to the
//!   mouth of the C–D tunnel. **Survive**: the dive did not end (the hull
//!   was not breached: two Listener hits) and the bot reached the C–D
//!   tunnel mouth within 10 game minutes.

#![allow(dead_code)]

use std::collections::BTreeMap;

use pinger::ai::creature::obstruction;
use pinger::ai::{CreatureTuning, SpawnPoint, Species};
use pinger::tuning::Tunable;
use pinger::vessel::{DiveStart, DiveTuning};
use pinger_bots::{Briefing, Leg, LegKind, Xy};
use pinger_core::TrenchPos;
use pinger_trench::fixtures::TestSector;
use pinger_trench::shared_test_sector;

/// One seed's encounter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Encounter {
    /// The run seed.
    pub seed: u64,
    /// The sub's start.
    pub sub: TrenchPos,
    /// Its heading, compass degrees (toward the chimney mouth, whole).
    pub heading_deg: f32,
    /// Where the Listener rests.
    pub listener: TrenchPos,
}

/// splitmix64: the encounter's seeded variation.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        let unit = (self.next() >> 40) as f32 / (1u64 << 24) as f32;
        lo + (hi - lo) * unit
    }
}

/// The chimney's mouth in B (its top), metres.
pub fn mouth(s: &TestSector) -> TrenchPos {
    s.chimney.a
}

fn bearing_deg(from: TrenchPos, to: TrenchPos) -> f32 {
    Xy::new(to.x - from.x, to.y - from.y).bearing_deg()
}

fn along(from: TrenchPos, bearing: f32, d: f32, z: f32) -> TrenchPos {
    let off = Xy::from_bearing(bearing, d);
    TrenchPos::new(from.x + off.x, from.y + off.y, z)
}

/// Horizontal distance from `p` to the segment `a`–`b`, metres.
fn segment_distance(p: TrenchPos, a: TrenchPos, b: TrenchPos) -> f32 {
    let (ab, ap) = (Xy::new(b.x - a.x, b.y - a.y), Xy::new(p.x - a.x, p.y - a.y));
    let t = ((ap.x * ab.x + ap.y * ab.y) / (ab.x * ab.x + ab.y * ab.y).max(1e-6)).clamp(0.0, 1.0);
    Xy::new(ap.x - t * ab.x, ap.y - t * ab.y).length()
}

/// Seed `seed`'s encounter. See the [module docs](self).
pub fn encounter(seed: u64) -> Encounter {
    let s = shared_test_sector();
    let field = &s.volume;
    let mut mix = Mix(seed ^ 0x5EED_3012);
    let m = mouth(s);
    let toward_tunnel = bearing_deg(m, s.tunnel_ab.b);
    let toward_b = bearing_deg(m, s.chambers[1].centre);
    let body = CreatureTuning::default().listener.extent();
    let listener_clear = pinger::ai::creature::Extent {
        horizontal_m: body.horizontal_m + 1.0,
        vertical_m: body.vertical_m + 1.0,
    };
    // Rejection sampling: a start with room for the hull (6 x 3 x 3 m and a
    // margin), then a resting place for the Listener; a start that leaves
    // the Listener no place is drawn again.
    let (sub, listener) = 'draw: loop {
        let sub = along(
            m,
            toward_tunnel + mix.range(-40.0, 40.0),
            mix.range(22.0, 38.0),
            mix.range(3082.0, 3087.0),
        );
        if obstruction(field, sub, 5.0).is_some() {
            continue;
        }
        for _ in 0..64 {
            let p = along(
                m,
                toward_b + mix.range(-55.0, 55.0),
                mix.range(60.0, 90.0),
                mix.range(3070.0, 3086.0),
            );
            // Out of earshot of a crawl along the sub's way to the mouth.
            if segment_distance(p, sub, m) >= 58.0
                && obstruction(field, p, listener_clear).is_none()
            {
                break 'draw (sub, p);
            }
        }
    };
    Encounter {
        seed,
        sub,
        heading_deg: bearing_deg(sub, m).round() % 360.0,
        listener,
    }
}

impl Encounter {
    /// The tunables that set it up (carried in the replay): the sub's start
    /// (`dive`) and the Listener alone (`creatures`).
    pub fn tunables(&self) -> BTreeMap<String, String> {
        let creatures = CreatureTuning {
            spawn: true,
            spawns: vec![SpawnPoint {
                species: Species::Listener,
                at: self.listener,
                patrol: Vec::new(),
            }],
            ..CreatureTuning::default().no_prey()
        };
        let dive = DiveTuning {
            start: Some(DiveStart {
                at: self.sub,
                heading_deg: self.heading_deg,
            }),
            ..Default::default()
        };
        [
            (
                CreatureTuning::NAME.to_owned(),
                ron::to_string(&creatures).expect("creatures RON"),
            ),
            (
                DiveTuning::NAME.to_owned(),
                ron::to_string(&dive).expect("dive RON"),
            ),
        ]
        .into()
    }

    /// The bots' briefing: from the start to the chimney mouth, down the
    /// chimney into C, across C to the C–D tunnel mouth. A chart, rounded
    /// like P2-16's: bearings to 1°, distances and depths to 1 m.
    pub fn briefing(&self) -> Briefing {
        let s = shared_test_sector();
        let m = mouth(s);
        let c = &s.chambers[2];
        let goal = s.tunnel_cd.a;
        let start = TrenchPos::new(self.sub.x, self.sub.y, self.sub.z.round());
        let top = TrenchPos::new(m.x, m.y, start.z);
        let c_mid = ((c.ceiling_m + c.floor_m) / 2.0).round();
        let leg = |name: &str, kind, from: TrenchPos, to: TrenchPos, arrives: Option<&str>| {
            let off = Xy::new(to.x - from.x, to.y - from.y);
            Leg {
                name: name.into(),
                kind,
                bearing_deg: off.bearing_deg().round() % 360.0,
                distance_m: off.length().round(),
                depth_m: to.z.round(),
                arrives_in: arrives.map(str::to_owned),
                radius_m: None,
                task: None,
            }
        };
        let mut shaft = leg(
            "chimney B-C",
            LegKind::Shaft,
            top,
            TrenchPos::new(m.x, m.y, c_mid),
            Some(c.name),
        );
        shaft.bearing_deg = 0.0;
        shaft.distance_m = 0.0;
        shaft.radius_m = Some(s.chimney.radius_m);
        Briefing {
            name: "Listener encounter: B to C by the chimney".into(),
            start: format!(
                "{} by the chimney mouth, {:.0} m from it bearing {:03.0}; a Listener is reported in B",
                s.chambers[1].name,
                Xy::new(m.x - start.x, m.y - start.y).length(),
                self.heading_deg
            ),
            start_depth_m: start.z,
            thermoclines_m: vec![s.thermocline.depth_m],
            legs: vec![
                leg("to the chimney mouth", LegKind::Transit, start, top, None),
                shaft,
                leg(
                    "across C to tunnel C-D",
                    LegKind::Transit,
                    TrenchPos::new(m.x, m.y, c_mid),
                    goal,
                    None,
                ),
            ],
        }
    }
}

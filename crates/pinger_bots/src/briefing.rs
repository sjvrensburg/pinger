//! A route briefing, as a pilot would get it on paper.
//!
//! No coordinates: the briefing starts at a known place ("the centre of
//! chamber A, 3040 m") and each leg says which way, how far and how deep,
//! relative to the end of the previous leg. Bearings are compass degrees
//! (clockwise from north), distances metres, depths metres (positive down),
//! all rounded the way a chart gives them.
//!
//! [`Briefing::waypoints`] turns the legs into positions in the bot's own
//! frame (metres east and north of the start), which is all a navigator
//! with a compass, a speed log and a depth gauge needs.

use serde::{Deserialize, Serialize};

use crate::geom::Xy;

/// What kind of water a leg crosses; the pilot flies each differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegKind {
    /// Open water inside a chamber: head for the point, settle at the depth.
    Transit,
    /// A tunnel or ramp: follow the straight line, the depth changing evenly
    /// from the previous leg's to this one's, keeping off rock with the
    /// fathometer.
    Passage,
    /// A vertical shaft at the end of the previous leg: find its mouth, then
    /// sink or rise through it to `depth_m` (bearing and distance are 0).
    Shaft,
}

/// What the pilot does at the end of a leg (the contract's work: P6-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegTask {
    /// A recorder lies here: stop, and work the arm once the cargo panel
    /// shows one in reach, until it is aboard.
    Recover,
    /// The extraction buoy is here: stop at its dock and hold still until
    /// the dive ends.
    Extract,
    /// The drone waits here with the bottle of air (Q326): stop, and work the
    /// arm once the cargo panel shows it in reach, until the air is aboard.
    TakeAir,
}

/// One leg of a route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Leg {
    /// Name for notes and reports ("tunnel A-B").
    pub name: String,
    /// How to fly it.
    pub kind: LegKind,
    /// Compass bearing from the previous waypoint, degrees.
    pub bearing_deg: f32,
    /// Horizontal distance from the previous waypoint, metres.
    pub distance_m: f32,
    /// Depth at the end of the leg, metres.
    pub depth_m: f32,
    /// The chamber the leg ends in, if it ends in one (for notes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrives_in: Option<String>,
    /// For a [`LegKind::Shaft`]: its radius, metres, as charted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_m: Option<f32>,
    /// What to do at the end of the leg, if anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<LegTask>,
}

/// A route on paper. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Briefing {
    /// Route name.
    pub name: String,
    /// Where the route starts, in words ("centre of A").
    pub start: String,
    /// Depth at the start, metres.
    pub start_depth_m: f32,
    /// Charted thermocline depths, metres (informational).
    #[serde(default)]
    pub thermoclines_m: Vec<f32>,
    /// The legs, in order.
    pub legs: Vec<Leg>,
}

/// A leg turned into the bot's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Waypoint {
    /// The leg.
    pub leg: Leg,
    /// Where the leg starts (bot frame).
    pub from: Xy,
    /// Depth where the leg starts.
    pub from_depth_m: f32,
    /// Where the leg ends (bot frame).
    pub to: Xy,
}

/// The committed test-sector ring briefing (A -> B -> chimney -> C -> D ->
/// ramp -> A), `examples/test_sector_briefing.json`, as JSON. The game
/// crate's `bot_briefing_fixture` test keeps it equal to the chart computed
/// from the `test_sector` landmark table.
pub const TEST_SECTOR_JSON: &str = include_str!("../examples/test_sector_briefing.json");

impl Briefing {
    /// The test sector's ring route ([`TEST_SECTOR_JSON`]): what
    /// `scripts/watch-bot.sh` and `pinger-playtest` fly there.
    pub fn test_sector() -> Self {
        serde_json::from_str(TEST_SECTOR_JSON).expect("the committed briefing fixture parses")
    }

    /// The legs as positions in the bot's frame (the start is the origin).
    pub fn waypoints(&self) -> Vec<Waypoint> {
        let mut at = Xy::ZERO;
        let mut depth = self.start_depth_m;
        self.legs
            .iter()
            .map(|leg| {
                let to = at + Xy::from_bearing(leg.bearing_deg, leg.distance_m);
                let wp = Waypoint {
                    leg: leg.clone(),
                    from: at,
                    from_depth_m: depth,
                    to,
                };
                at = to;
                depth = leg.depth_m;
                wp
            })
            .collect()
    }

    /// Whether the route is the contract (it ends at the buoy): flown to
    /// the end, the dive ends in extraction.
    pub fn is_contract(&self) -> bool {
        self.legs.iter().any(|l| l.task == Some(LegTask::Extract))
    }

    /// The briefing as text, one line per leg (for notes and logs).
    pub fn describe(&self) -> String {
        let mut s = format!(
            "{}: start {} at {:.0} m",
            self.name, self.start, self.start_depth_m
        );
        for (i, l) in self.legs.iter().enumerate() {
            let mut place = l
                .arrives_in
                .as_deref()
                .map(|c| format!(", into {c}"))
                .unwrap_or_default();
            match l.task {
                Some(LegTask::Recover) => place.push_str("; recover the recorder"),
                Some(LegTask::Extract) => place.push_str("; dock at the buoy"),
                Some(LegTask::TakeAir) => place.push_str("; take the air"),
                None => {}
            }
            match l.kind {
                LegKind::Shaft => s.push_str(&format!(
                    "\n{}. {}: shaft to {:.0} m{place}",
                    i + 1,
                    l.name,
                    l.depth_m
                )),
                _ => s.push_str(&format!(
                    "\n{}. {}: {:03.0} deg, {:.0} m, to {:.0} m{place}",
                    i + 1,
                    l.name,
                    l.bearing_deg,
                    l.distance_m,
                    l.depth_m
                )),
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sector_briefing_parses() {
        let b = Briefing::test_sector();
        assert_eq!(b.legs.len(), 9);
        assert_eq!(b.thermoclines_m, [3100.0]);
        assert!(b.legs.iter().any(|l| l.kind == LegKind::Shaft));
    }

    #[test]
    fn waypoints_accumulate_legs() {
        let b = Briefing {
            name: "test".into(),
            start: "here".into(),
            start_depth_m: 100.0,
            thermoclines_m: vec![],
            legs: vec![
                Leg {
                    name: "east".into(),
                    kind: LegKind::Transit,
                    bearing_deg: 90.0,
                    distance_m: 10.0,
                    depth_m: 110.0,
                    arrives_in: None,
                    radius_m: None,
                    task: None,
                },
                Leg {
                    name: "down".into(),
                    kind: LegKind::Shaft,
                    bearing_deg: 0.0,
                    distance_m: 0.0,
                    depth_m: 150.0,
                    arrives_in: Some("C".into()),
                    radius_m: Some(10.0),
                    task: None,
                },
                Leg {
                    name: "north".into(),
                    kind: LegKind::Passage,
                    bearing_deg: 0.0,
                    distance_m: 20.0,
                    depth_m: 160.0,
                    arrives_in: None,
                    radius_m: None,
                    task: None,
                },
            ],
        };
        let w = b.waypoints();
        assert_eq!(w.len(), 3);
        assert!((w[0].to.x - 10.0).abs() < 1e-4 && w[0].to.y.abs() < 1e-4);
        assert_eq!(w[1].from, w[1].to);
        assert_eq!(w[1].from_depth_m, 110.0);
        assert!((w[2].to.y - 20.0).abs() < 1e-4);
        assert_eq!(w[2].from_depth_m, 150.0);
        let text = b.describe();
        assert!(text.contains("2. down: shaft to 150 m, into C"), "{text}");
        assert!(text.contains("1. east: 090 deg, 10 m, to 110 m"), "{text}");
        // Briefings are plain JSON on paper.
        let json = serde_json::to_string(&b).expect("json");
        let back: Briefing = serde_json::from_str(&json).expect("back");
        assert_eq!(back, b);
    }
}

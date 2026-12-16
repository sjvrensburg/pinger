//! The P2-04 test sector's route briefing (A -> B -> chimney -> C -> D ->
//! ramp -> A), computed from the fixture's landmark table the way a pilot
//! gets a chart: bearings, distances and depths, never coordinates during
//! the run.
//!
//! Shared by the agent gate (`agent_waypoint_pilot.rs`) and the committed
//! fixture `crates/pinger_bots/examples/test_sector_briefing.json` that
//! `scripts/watch-bot.sh` flies (`bot_briefing_fixture.rs` keeps it equal).

use pinger_bots::{Briefing, Leg, LegKind, Xy};
use pinger_core::TrenchPos;
use pinger_trench::fixtures::{Chamber, TestSector};

/// The committed briefing, relative to the workspace root.
#[allow(dead_code)]
pub const FIXTURE: &str = "crates/pinger_bots/examples/test_sector_briefing.json";

/// A leg from `from` to `to`, rounded as a chart gives it (whole degrees
/// and metres).
fn leg(
    name: &str,
    kind: LegKind,
    from: TrenchPos,
    to: TrenchPos,
    arrives_in: Option<&Chamber>,
) -> Leg {
    let off = Xy::new(to.x - from.x, to.y - from.y);
    Leg {
        name: name.into(),
        kind,
        bearing_deg: off.bearing_deg().round() % 360.0,
        distance_m: off.length().round(),
        depth_m: to.z.round(),
        arrives_in: arrives_in.map(|c| c.name.to_string()),
        radius_m: None,
        task: None,
    }
}

/// The route A -> B -> (chimney) -> C -> D -> (ramp) -> A, on paper, from the
/// fixture's landmark table.
pub fn briefing(s: &TestSector) -> Briefing {
    let [a, b, c, d] = &s.chambers;
    let ab = &s.tunnel_ab;
    let ch = &s.chimney;
    let cd = &s.tunnel_cd;
    let ramp = &s.ramp;
    // Hover in B over the chimney mouth, sink to the middle of C.
    let chimney_top = TrenchPos::new(ch.a.x, ch.a.y, ch.a.z);
    let c_mid = (c.ceiling_m + c.floor_m) / 2.0;
    let mut shaft = leg(
        "chimney B-C",
        LegKind::Shaft,
        chimney_top,
        TrenchPos::new(ch.a.x, ch.a.y, c_mid),
        Some(c),
    );
    shaft.bearing_deg = 0.0;
    shaft.distance_m = 0.0;
    shaft.radius_m = Some(ch.radius_m);
    Briefing {
        name: "test sector ring".into(),
        start: format!("centre of {}", a.name),
        start_depth_m: s.spawn.z.round(),
        thermoclines_m: vec![s.thermocline.depth_m],
        legs: vec![
            leg("A to tunnel A-B", LegKind::Transit, s.spawn, ab.a, None),
            leg(ab.name, LegKind::Passage, ab.a, ab.b, Some(b)),
            leg(
                "B to the chimney",
                LegKind::Transit,
                ab.b,
                chimney_top,
                None,
            ),
            shaft,
            leg("C to tunnel C-D", LegKind::Transit, chimney_top, cd.a, None),
            leg(cd.name, LegKind::Passage, cd.a, cd.b, Some(d)),
            leg("D to the ramp", LegKind::Transit, cd.b, ramp.a, None),
            leg(ramp.name, LegKind::Passage, ramp.a, ramp.b, Some(a)),
            leg("A centre", LegKind::Transit, ramp.b, s.spawn, None),
        ],
    }
}

/// The briefing as the committed fixture spells it (pretty JSON, newline
/// at the end).
#[allow(dead_code)]
pub fn fixture_text(s: &TestSector) -> String {
    let mut text = serde_json::to_string_pretty(&briefing(s)).expect("briefing json");
    text.push('\n');
    text
}

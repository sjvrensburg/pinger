//! The map builder on real observations recorded from the game (fair
//! channel, CPU backend, P2-04 test sector), stored as JSON fixtures:
//!
//! * `obs_chamber_a_pulse.json`: 0.9 s after a Pulse at the spawn point,
//!   the centre of chamber A (radius 45 m, open 3020–3060 m), at 3040 m;
//! * `obs_chimney_pulse.json`: 0.4 s after a Pulse in chamber B at 3086 m,
//!   3.0 m west of the chimney's axis (the chimney, radius 10 m, opens in
//!   B's floor and shows as an amber ghost ring 15 m below).
//!
//! (Recorded with a scripted session before Q258 dropped the Pulse, the
//! long omni ping the sub then had; kept as recorded scope data.
//! Recorded with a scripted session; the oracle positions written here are
//! for the assertions only.)

use pinger_agent_protocol::ObservationMsg;
use pinger_bots::geom::Xy;
use pinger_bots::map::{Plane, ScopeView, fit_circle_robust};
use pinger_bots::{MapConfig, Occupancy, OccupancyMap};

fn fixture(name: &str) -> ObservationMsg {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).expect("fixture");
    serde_json::from_str(&text).expect("an observation")
}

#[test]
fn chamber_a_pulse_maps_the_chamber_wall() {
    let obs = fixture("obs_chamber_a_pulse.json");
    assert!(obs.oracle.is_none(), "fixtures are fair observations");
    let scope = obs.scope.as_ref().expect("scope");
    let depth = obs.hud.as_ref().expect("hud").depth_m;
    let mut map = OccupancyMap::new(MapConfig::default());
    let stats = map.integrate_scope(scope, Xy::ZERO, depth, obs.time_s as f32);
    map.integrate_fathometer(obs.fathometer.as_ref().expect("fathometer"), Xy::ZERO, 1.0);
    println!("{stats:?}");
    assert!(stats.wall_px > 40 && stats.open_px > 300, "{stats:?}");

    let t = obs.time_s as f32;
    // The chamber is 45 m in radius: water inside, rock on the rim, all
    // round (the tunnel to B leaves at 055 and slopes away below this slice).
    for bearing in (0..360).step_by(15) {
        let b = bearing as f32;
        let c = map.clearance(Xy::ZERO, b, depth, t, 80.0, 0.0);
        println!("{bearing:3}: {c:?}");
        assert!(
            (36.0..=50.0).contains(&c.free_m),
            "bearing {bearing}: {c:?}"
        );
        assert!(c.unknown_frac < 0.15, "bearing {bearing}: {c:?}");
        assert_eq!(
            map.occupancy(Xy::from_bearing(b, 20.0), depth, t),
            Occupancy::Open
        );
    }
    // Another depth band knows nothing; nor does the far side of the wall.
    assert_eq!(
        map.occupancy(Xy::new(0.0, 20.0), depth + 20.0, t),
        Occupancy::Unknown
    );
    assert_eq!(
        map.occupancy(Xy::new(0.0, 80.0), depth, t),
        Occupancy::Unknown
    );
    // The fathometer column under the spawn point: ceiling 3020, floor 3060.
    let col = map.column(Xy::ZERO).expect("column");
    assert!(
        (col.ceiling_m.expect("ceiling") - 3020.5).abs() < 1.0,
        "{col:?}"
    );
    assert!(
        (col.floor_m.expect("floor") - 3059.5).abs() < 1.0,
        "{col:?}"
    );
}

#[test]
fn chimney_pulse_shows_the_shaft_rim_below() {
    let obs = fixture("obs_chimney_pulse.json");
    let scope = obs.scope.as_ref().expect("scope");
    // Truth (oracle at recording): the chimney's axis is 3.0 m east of the
    // sub. The plot puts it 4 m off, as dead reckoning would.
    let truth = Xy::new(3.03, -0.06);
    let plotted = Xy::new(5.0, 3.0);
    let pts = ScopeView::new(scope).points(Plane::Amber, 40, Xy::ZERO, plotted, 16.0);
    let (centre, r) = fit_circle_robust(&pts).expect("a ring");
    println!("{} points, centre {centre:?}, radius {r}", pts.len());
    assert!(centre.distance(truth) < 2.0, "{centre:?} vs {truth:?}");
    assert!((8.0..=12.0).contains(&r), "{r}");
    // The fathometer looks down the shaft into C (floor ~3152 m).
    let floor = obs
        .fathometer
        .as_ref()
        .and_then(|f| f.trace.last())
        .and_then(|s| s.floor_m)
        .expect("floor");
    assert!(floor > 3140.0, "{floor}");
}

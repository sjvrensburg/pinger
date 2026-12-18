//! Q257: the fathometer's clearances and its look-ahead, through an agent
//! session (`headless-cpu`, fair channel): an own ping paints the ceiling
//! and floor ahead of the bow as its returns come back, each kind of ping to
//! its own reach, and the picture goes after its lifetime. What is asserted
//! is the fair observation, the same data the strip draws.

use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger_agent_protocol::{
    Channel, FathometerAhead, FathometerFrame, PilotAction, PilotCommand, PingKind, UiCommand,
};
use pinger_core::TrenchPos;
use pinger_trench::{column, shared_test_sector};

const HZ: u64 = 60;

/// A session in a dive, the sub at the test sector's spawn (the centre of
/// chamber A) on `heading_deg`.
fn session(seed: u64, heading_deg: f32) -> AgentSession {
    let at = shared_test_sector().spawn;
    let start = format!(
        "(start: Some((at: (x: {:?}, y: {:?}, z: {:?}), heading_deg: {heading_deg:?})))",
        at.x, at.y, at.z
    );
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, seed).with_channel(Channel::Fair);
    cfg.wave_threads = Some(1);
    cfg.salient = Vec::new();
    cfg.tunables
        .insert("creatures".into(), "(spawn: false)".into());
    cfg.tunables.insert("dive".into(), start);
    let mut s = AgentSession::new(cfg).expect("session");
    for _ in 0..10 {
        if s.observe().screen == "title" {
            break;
        }
        s.step(1);
    }
    s.act(UiCommand::Select { id: "dive".into() });
    s.step(2);
    assert_eq!(s.observe().screen, "dive");
    s
}

fn ping(s: &mut AgentSession, kind: PingKind, aim_deg: Option<f32>) {
    s.act(PilotCommand {
        actions: vec![PilotAction::Ping { kind, aim_deg }],
        ..Default::default()
    });
    s.step(1);
    s.act(PilotCommand::default());
}

fn fathometer(s: &AgentSession) -> FathometerFrame {
    s.observe().fathometer.expect("the fathometer in a dive")
}

fn ahead(s: &AgentSession) -> Option<FathometerAhead> {
    fathometer(s).ahead
}

/// Every sample of `a` is the sector's own column at that range along its
/// bearing from `origin`, at the ping's depth.
fn assert_matches_the_sector(a: &FathometerAhead, origin: TrenchPos) {
    let sector = shared_test_sector();
    let bearing = a.bearing_deg.to_radians();
    for sample in &a.samples {
        let at = TrenchPos::new(
            origin.x + bearing.sin() * sample.range_m,
            origin.y + bearing.cos() * sample.range_m,
            origin.z,
        );
        let col = column(&sector.volume, at.cell());
        assert!(
            !col.is_solid_at(origin.z),
            "a sample inside rock: {sample:?}"
        );
        assert_eq!(sample.ceiling_m, col.ceiling_depth(origin.z), "{sample:?}");
        assert_eq!(sample.floor_m, col.floor_depth(origin.z), "{sample:?}");
    }
}

#[test]
fn clearances_read_the_water_above_and_below_the_hull() {
    let s = session(3, 0.0);
    let spawn = shared_test_sector().spawn;
    let col = column(&shared_test_sector().volume, spawn.cell());
    let f = fathometer(&s);
    let up = f.clearance_up_m.expect("a ceiling over chamber A");
    let down = f.clearance_down_m.expect("a floor under chamber A");
    let to_ceiling = col.distance_to_ceiling(spawn.z).expect("ceiling");
    let to_floor = col.distance_to_floor(spawn.z).expect("floor");
    // Less than to the centre line by the hull's half height, on both sides.
    let (hull_up, hull_down) = (to_ceiling - up, to_floor - down);
    assert!(hull_up > 0.2 && hull_up < 3.0, "up {up} of {to_ceiling}");
    assert!(
        (hull_up - hull_down).abs() < 0.2,
        "{hull_up} vs {hull_down}"
    );
    // No ping yet: nothing is known of the way ahead.
    assert!(f.ahead.is_none());
}

#[test]
fn a_ping_paints_the_way_ahead_and_the_picture_expires() {
    let mut s = session(3, 40.0);
    let origin = shared_test_sector().spawn;
    ping(&mut s, PingKind::Tick, None);
    s.step(1);
    let early = ahead(&s).expect("a look-ahead from the tick after the ping");
    assert!(
        (early.bearing_deg - 40.0).abs() < 0.5,
        "{}",
        early.bearing_deg
    );
    // The returns come back in order of range: little at first, all of it
    // within a few seconds.
    s.step(3 * HZ);
    let full = ahead(&s).expect("still there");
    assert!(
        early.samples.len() < full.samples.len(),
        "{} then {}",
        early.samples.len(),
        full.samples.len()
    );
    assert_eq!(full.ping_t_s, early.ping_t_s);
    assert!(full.reach_m > 0.0);
    let far = full.samples.last().expect("samples").range_m;
    assert!(far <= full.reach_m, "{far} within {}", full.reach_m);
    // Either the ping saw its whole reach, or rock closed the way there.
    let step = full.samples[0].range_m;
    let end = full.blocked_m.unwrap_or(full.reach_m);
    assert!(far + step >= end - 0.01, "{far} + {step} reaches {end}");
    assert_matches_the_sector(&full, origin);
    // At rest the sub has not advanced along it.
    assert!(full.advanced_m.abs() < 0.5, "{}", full.advanced_m);

    // It stays for its lifetime (12 s by default), then goes.
    s.step(20 * HZ);
    assert!(ahead(&s).is_none(), "the look-ahead outlived its lifetime");
}

#[test]
fn the_sweep_looks_farthest_and_where_it_is_aimed() {
    let mut s = session(3, 40.0);
    let origin = shared_test_sector().spawn;
    ping(&mut s, PingKind::Tick, None);
    s.step(3 * HZ);
    let tick = ahead(&s).expect("the tick's look-ahead");

    // A sweep aimed 90 degrees to starboard replaces it.
    ping(&mut s, PingKind::Sweep, Some(90.0));
    s.step(4 * HZ);
    let sweep = ahead(&s).expect("the sweep's look-ahead");
    assert!(sweep.ping_t_s > tick.ping_t_s);
    assert!(
        (sweep.bearing_deg - 130.0).abs() < 0.5,
        "{}",
        sweep.bearing_deg
    );
    assert!(
        sweep.reach_m > tick.reach_m,
        "{} > {}",
        sweep.reach_m,
        tick.reach_m
    );
    assert_matches_the_sector(&sweep, origin);
}

#[test]
fn the_sub_advances_along_its_look_ahead() {
    let mut s = session(3, 40.0);
    ping(&mut s, PingKind::Pulse, None);
    s.act(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    s.step(5 * HZ);
    let a = ahead(&s).expect("the pulse's look-ahead");
    assert!(
        a.advanced_m > 1.0,
        "advanced {} m in 5 s ahead",
        a.advanced_m
    );
}

#[test]
fn the_look_ahead_is_deterministic() {
    let run = || {
        let mut s = session(9, 40.0);
        ping(&mut s, PingKind::Sweep, Some(-30.0));
        s.act(PilotCommand {
            throttle: 0.6,
            ..Default::default()
        });
        s.step(4 * HZ);
        (ahead(&s), s.checksum())
    };
    let (a, ca) = run();
    let (b, cb) = run();
    assert!(a.is_some());
    assert_eq!(a, b);
    assert_eq!(ca, cb);
}

/// `PINGER_FATHOMETER_REC=path` keeps a short replay with pings of each
/// kind while under way (for `--export-frames`: the strip is checked by
/// eye).
#[test]
fn a_replay_of_the_look_ahead_on_request() {
    let Some(path) = std::env::var_os("PINGER_FATHOMETER_REC") else {
        return;
    };
    let mut s = session(6, 40.0);
    let ahead_slow = PilotCommand {
        throttle: 0.5,
        ..Default::default()
    };
    s.step(HZ);
    for kind in [PingKind::Sweep, PingKind::Pulse, PingKind::Tick] {
        s.act(PilotCommand {
            actions: vec![PilotAction::Ping {
                kind,
                aim_deg: None,
            }],
            ..ahead_slow.clone()
        });
        s.step(1);
        s.act(ahead_slow.clone());
        s.step(6 * HZ);
    }
    s.save_replay(&path).expect("save the replay");
}

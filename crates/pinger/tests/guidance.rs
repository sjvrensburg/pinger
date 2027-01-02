//! Q255, Q259: Moss calls the next leg from where the surface last fixed
//! the sub, and the fair observation carries it (`Observation.guidance`):
//! the same compass point, rough distance and charted depth the scope's
//! mark and the comms readout show. Driven headlessly through commands and
//! tunables only.
//!
//! * a dive opens with a call, and a silent sub flies on it as it is: the
//!   call does not follow the sub;
//! * a ping buys a fix: the call is worked again from where the sub is;
//! * close to a recorder the leg ends at it, at its compass point;
//! * recovering it is a fix too, and brings the next call;
//! * with no recorder waiting the leg ends at the buoy;
//! * a thermocline crossing drops the link: the call is held, and a ping
//!   in the dropout is not heard;
//! * the fair observation still never gives coordinates, and two runs of
//!   the same commands give the same calls;
//! * `agent_moss_and_pings_*` (`#[ignore]`d, `PINGER_AGENT_TESTS=1`): a
//!   pilot that reads nothing but Moss's calls and the cockpit gauges, and
//!   pings for a fix every 3 s, still gets through the test sector: the
//!   legs chain from the start to the buoy. It never looks at the scope, so
//!   it pays in hull (49 % left when this was written; before Q259 the same
//!   pilot flew the dive without one ping). In a generated sector it is
//!   lost, which is the point of Q259 and is not asserted.

use std::collections::BTreeSet;

use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::perception::guidance::{
    Clearance, TurnBackCause, bearing_deg, clear_way, compass_name, compass_point_deg, next_leg,
};
use pinger::perception::{Guidance, MossComms};
use pinger::recorders::RecorderState;
use pinger::trench::SectorLayout;
use pinger_agent_protocol::{
    AirLamp, ArmLamp, Channel, DiveOutcome, GuidanceFrame, GuidanceGoal, PilotAction, PilotCommand,
    PingKind, TrimSetting, UiCommand,
};
use pinger_core::{DensityField, TrenchPos};
use pinger_trench::shared_test_sector;

const HZ: u64 = 60;

// The test sector's sites (recorders.ron `test_sector`).
const REC_B: [f32; 3] = [300.0, 350.0, 3092.0];
/// Above the B recorder (5 m), in B.
const OVER_B: [f32; 3] = [300.0, 350.0, 3087.0];

fn config(seed: u64, tunables: &[(&str, &str)]) -> SessionConfig {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, seed).with_channel(Channel::Oracle);
    cfg.wave_threads = Some(1);
    cfg.salient = Vec::new();
    cfg.tunables
        .insert("creatures".into(), "(spawn: false)".into());
    for (name, text) in tunables {
        cfg.tunables.insert((*name).into(), (*text).into());
    }
    cfg
}

fn start_at(at: [f32; 3]) -> String {
    format!(
        "(start: Some((at: (x: {}, y: {}, z: {}), heading_deg: 0.0)))",
        at[0], at[1], at[2]
    )
}

fn dive(seed: u64, tunables: &[(&str, &str)]) -> AgentSession {
    let mut s = AgentSession::new(config(seed, tunables)).expect("session");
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

fn dive_at(seed: u64, at: [f32; 3], extra: &[(&str, &str)]) -> AgentSession {
    let start = start_at(at);
    let mut tunables = vec![("dive", start.as_str())];
    tunables.extend_from_slice(extra);
    dive(seed, &tunables)
}

fn guidance(s: &AgentSession) -> GuidanceFrame {
    s.observe().guidance.expect("guidance in a dive")
}

fn sub(s: &AgentSession) -> TrenchPos {
    let v = s.oracle().expect("oracle channel").vessel.expect("a sub");
    TrenchPos::new(v.x_m, v.y_m, v.z_m)
}

/// The true compass bearing from the sub to the end of the leg Moss has
/// called (oracle: the test's own check of the call).
fn true_bearing(s: &AgentSession) -> u16 {
    let target = s
        .world()
        .resource::<Guidance>()
        .fix
        .as_ref()
        .expect("a call")
        .target
        .pos;
    bearing_deg(sub(s), target)
}

fn ping(s: &mut AgentSession) {
    s.act(PilotCommand {
        actions: vec![PilotAction::Ping {
            kind: PingKind::Tick,
            aim_deg: None,
        }],
        ..Default::default()
    });
    s.step(1);
    s.act(PilotCommand::default());
}

#[test]
fn a_dive_opens_with_a_call_and_a_silent_sub_flies_on_it_as_it_is() {
    let mut s = dive(1, &[]);
    assert_eq!(
        AgentSession::new(config(1, &[]))
            .expect("session")
            .observe()
            .guidance,
        None,
        "no directions on the title"
    );
    s.step(1);
    let g = guidance(&s);
    assert_eq!(g.leg, 1);
    assert!(g.link);
    assert!(g.call_tick <= s.tick() && g.fix_tick <= g.call_tick);
    assert!(
        g.call.contains(compass_name(g.bearing_deg).1),
        "the call names the compass point: {g:?}"
    );
    assert!(g.call.contains(&g.distance_m.to_string()), "{g:?}");
    assert_eq!(g.bearing_deg % 45, 0, "one of eight points: {g:?}");
    assert_eq!(g.distance_m % 10, 0, "to the nearest 10 m: {g:?}");
    // It is the leg the rule gives for the sector's own graph: the way to
    // the nearest recorder, one point at a time.
    let layout = s.world().resource::<SectorLayout>();
    let waiting: Vec<TrenchPos> = s
        .world()
        .resource::<RecorderState>()
        .recorders
        .iter()
        .map(|r| r.pos)
        .collect();
    assert_eq!(waiting.len(), 3);
    let field: &dyn DensityField = layout.volume.as_ref();
    let clear = |a: TrenchPos, b: TrenchPos, wide: bool| {
        let room = if wide {
            Clearance {
                side_m: 2.5,
                vertical_m: 1.5,
            }
        } else {
            Clearance::NONE
        };
        clear_way(field, a, b, room, 1.5)
    };
    let leg = next_leg(
        &layout.sub_nav,
        sub(&s),
        &waiting,
        None,
        8.0,
        25.0,
        None,
        &clear,
    )
    .expect("a leg");
    assert_eq!(g.goal, leg.goal);
    assert_eq!(
        g.bearing_deg,
        compass_point_deg(bearing_deg(sub(&s), leg.pos), 8)
    );
    assert_eq!(g.depth_m, leg.pos.z.round() as i32);
    assert!(g.distance_m > 8, "a leg worth flying: {g:?}");

    // Flying a circle for 30 s without a ping: the sub moves, the true
    // bearing to the leg's end swings, and Moss says nothing new.
    let from = sub(&s);
    for _ in 0..30 {
        s.act(PilotCommand {
            throttle: 0.6,
            yaw: 0.5,
            ..Default::default()
        });
        s.step(HZ);
        assert_eq!(guidance(&s), g, "nothing changes without a fix");
    }
    let moved = (sub(&s).x - from.x).hypot(sub(&s).y - from.y);
    assert!(moved > 3.0, "the sub did move: {moved} m");
}

#[test]
fn a_ping_buys_a_fix() {
    // The B chamber is open water round its recorder: from 17 m south-west
    // of the site the leg ends at it.
    let mut s = dive_at(7, [REC_B[0] - 12.0, REC_B[1] - 12.0, 3087.0], &[]);
    s.step(5);
    let opened = guidance(&s);
    assert_eq!(opened.goal, GuidanceGoal::Recorder, "{opened:?}");
    assert_eq!(opened.bearing_deg, 45, "north-east: {opened:?}");
    // Past the recorder, heading north (the start's heading), silent.
    s.act(PilotCommand {
        throttle: 0.7,
        ..Default::default()
    });
    let mut flown = 0;
    while sub(&s).y < REC_B[1] + 6.0 {
        s.step(HZ);
        flown += 1;
        assert!(flown < 60, "the sub got north of the site: {:?}", sub(&s));
    }
    s.act(PilotCommand::default());
    assert_eq!(guidance(&s), opened, "still the call from the start");
    let truth = true_bearing(&s);
    assert!(
        (90..=180).contains(&truth),
        "the site is now to the south-east: {truth}"
    );
    // One Tick: the surface hears it and the call is worked again.
    let pinged_at = s.tick() + 1;
    ping(&mut s);
    s.step(2);
    let fresh = guidance(&s);
    assert_eq!(fresh.fix_tick, pinged_at, "{fresh:?}");
    assert_eq!(fresh.call_tick, pinged_at);
    assert_eq!(fresh.leg, opened.leg, "the same leg, read from a new fix");
    assert_ne!(fresh.call, opened.call);
    assert_eq!(fresh.bearing_deg, compass_point_deg(truth, 8), "{fresh:?}");
    assert!(
        fresh.call.contains(compass_name(fresh.bearing_deg).1),
        "{fresh:?}"
    );
}

#[test]
fn close_to_a_recorder_the_leg_ends_at_it() {
    // 20 m south of the B recorder, a little above it.
    let mut s = dive_at(2, [300.0, 330.0, 3087.0], &[]);
    s.step(5);
    let g = guidance(&s);
    assert_eq!(g.goal, GuidanceGoal::Recorder, "{g:?}");
    assert_eq!(g.bearing_deg, 0, "north: {g:?}");
    assert_eq!(g.distance_m, 20, "{g:?}");
    assert_eq!(g.depth_m, REC_B[2] as i32);
    assert!(
        g.call.contains("RECORDER") && g.call.contains("NORTH"),
        "{}",
        g.call
    );
    // Q291: Moss says how far below the fix it lies, not its depth.
    assert_eq!(g.down_m, Some(5), "{g:?}");
    assert!(
        g.call.contains("5 METRES BELOW") && !g.call.contains("DEPTH"),
        "{}",
        g.call
    );
}

/// Q291, the lead's second dive: the sub circled a recorder 20 m above it
/// on a call that said "ABOUT 10 METRES" and an absolute depth. Each ping
/// now buys how far down it is, and close in the distance is called to 5 m.
#[test]
fn over_a_recorder_moss_says_how_far_down_it_is() {
    let tick = || PilotCommand {
        actions: vec![PilotAction::Ping {
            kind: PingKind::Tick,
            aim_deg: None,
        }],
        ..Default::default()
    };
    // 11 m north of the B recorder over the ground, 20 m above it.
    let above = [REC_B[0], REC_B[1] + 11.0, REC_B[2] - 20.0];
    let mut s = dive_at(4, above, &[]);
    s.step(5);
    let g = guidance(&s);
    assert_eq!(g.goal, GuidanceGoal::Recorder, "{g:?}");
    assert_eq!(
        (g.bearing_deg, g.distance_m, g.down_m),
        (180, 10, Some(20)),
        "{g:?}"
    );
    assert!(
        g.call.contains("SOUTH") && g.call.contains("20 METRES BELOW"),
        "{}",
        g.call
    );
    // Straight over it: no compass point, only the way down.
    let mut s = dive_at(4, [REC_B[0] + 1.0, REC_B[1], REC_B[2] - 20.0], &[]);
    s.step(5);
    let g = guidance(&s);
    assert_eq!((g.distance_m, g.down_m), (0, Some(20)), "{g:?}");
    assert!(
        g.call.contains("RIGHT UNDER YOU") && g.call.contains("20"),
        "{}",
        g.call
    );
    // The call is the fix's: sinking without a ping changes nothing ...
    let before = g.clone();
    s.act(PilotCommand {
        trim: TrimSetting::Negative,
        ..Default::default()
    });
    s.step(8 * HZ);
    let sunk = s.observe().hud.expect("hud").depth_m - (REC_B[2] - 20.0);
    assert!(sunk > 2.5, "the sub sank {sunk} m");
    assert_eq!(guidance(&s), before);
    // ... and a Tick buys the new height.
    s.act(tick());
    s.step(1);
    s.act(PilotCommand::default());
    s.step(1);
    let after = guidance(&s);
    assert!(after.fix_tick > before.fix_tick, "{after:?}");
    assert!(
        after.down_m.expect("a recorder leg") < 20,
        "nearer the recorder's depth: {after:?}"
    );
}

#[test]
fn recovering_a_recorder_brings_the_next_call() {
    let mut s = dive_at(3, OVER_B, &[]);
    s.step(HZ);
    let before = guidance(&s);
    assert_eq!(before.goal, GuidanceGoal::Recorder);
    assert_eq!(before.distance_m, 0, "right over it: {before:?}");
    assert!(before.down_m.is_some(), "{before:?}");
    s.act(PilotCommand {
        actions: vec![PilotAction::Manipulator],
        ..Default::default()
    });
    s.step(1);
    s.act(PilotCommand::default());
    // The arm's 3 s, then the pause between calls.
    s.step(8 * HZ);
    let cargo = s.observe().hud.expect("hud").cargo.expect("cargo");
    assert_eq!(cargo.recorders_aboard, 1);
    let after = guidance(&s);
    assert!(after.leg > before.leg, "{before:?} then {after:?}");
    assert!(after.call_tick > before.call_tick);
    assert!(
        after.fix_tick > before.fix_tick,
        "a recovery is a fix: {before:?} then {after:?}"
    );
    assert_ne!(after.call, before.call);
    assert!(
        after.distance_m > 8,
        "the leg leads away from the empty site: {after:?}"
    );
}

/// No recorder to fetch, and the buoy in B.
const BUOY_AHEAD: &str =
    "(test_sector: (recorders: [], buoy: Some((x: 300.0, y: 345.0, z: 3087.0))))";

#[test]
fn with_no_recorder_waiting_the_leg_ends_at_the_buoy() {
    let mut s = dive_at(4, [300.0, 330.0, 3087.0], &[("recorders", BUOY_AHEAD)]);
    s.step(5);
    let g = guidance(&s);
    assert_eq!(g.goal, GuidanceGoal::Buoy, "{g:?}");
    assert!((10..=20).contains(&g.distance_m), "{g:?}");
    assert!(g.call.contains("BUOY"), "{}", g.call);
}

#[test]
fn a_thermocline_crossing_drops_the_link_and_no_fix_is_taken() {
    // In the chimney from B down to C, just above the layer at 3100 m.
    let c = shared_test_sector().chimney.a;
    let mut s = dive_at(5, [c.x, c.y, 3098.5], &[]);
    s.step(5);
    assert!(guidance(&s).link);
    s.act(PilotCommand {
        trim: TrimSetting::Negative,
        actions: vec![PilotAction::Flood],
        ..Default::default()
    });
    let mut last_linked = guidance(&s);
    let mut dropped = None;
    for _ in 0..40 * HZ {
        s.step(1);
        let g = guidance(&s);
        if !g.link {
            dropped = Some(g);
            break;
        }
        last_linked = g;
    }
    let dropped = dropped.expect("the sub sank through the layer");
    assert_eq!(
        dropped,
        GuidanceFrame {
            link: false,
            ..last_linked.clone()
        },
        "the last call, held"
    );
    // The link is out for 2 s (thermocline_fx.ron `dropout_s`), the sub
    // still sinking: nothing moves, and a ping is not heard.
    ping(&mut s);
    s.act(PilotCommand {
        trim: TrimSetting::Negative,
        ..Default::default()
    });
    s.step(HZ - 1);
    assert_eq!(guidance(&s), dropped);
    assert!(
        !s.world()
            .resource::<Guidance>()
            .fix
            .as_ref()
            .expect("a fix")
            .link
    );
    s.step(2 * HZ);
    let back = guidance(&s);
    assert!(back.link, "{back:?}");
    assert_eq!(
        back.fix_tick, dropped.fix_tick,
        "no fix in the dropout: {back:?}"
    );
    // With the link up again the next ping is heard.
    let pinged_at = s.tick() + 1;
    ping(&mut s);
    s.step(1);
    assert_eq!(guidance(&s).fix_tick, pinged_at);
}

fn collect_keys(v: &serde_json::Value, out: &mut BTreeSet<String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, v) in m {
                out.insert(k.clone());
                collect_keys(v, out);
            }
        }
        serde_json::Value::Array(a) => a.iter().for_each(|v| collect_keys(v, out)),
        _ => {}
    }
}

#[test]
fn guidance_is_fair_and_deterministic() {
    let run = || {
        let mut s = dive(6, &[]);
        let mut frames = Vec::new();
        for i in 0..20 {
            s.act(PilotCommand {
                throttle: 0.5,
                yaw: if i % 4 == 0 { 0.4 } else { -0.1 },
                actions: if i % 5 == 4 {
                    vec![PilotAction::Ping {
                        kind: PingKind::Tick,
                        aim_deg: None,
                    }]
                } else {
                    Vec::new()
                },
                ..Default::default()
            });
            s.step(30);
            frames.push(s.observe().guidance);
        }
        (frames, s.checksum(), s.observe())
    };
    let (a, sum_a, obs) = run();
    let (b, sum_b, _) = run();
    assert_eq!(a, b);
    assert_eq!(sum_a, sum_b);
    assert!(a.iter().all(Option::is_some));
    let fixes: BTreeSet<u64> = a.iter().flatten().map(|g| g.fix_tick).collect();
    assert!(fixes.len() >= 3, "the pings were fixes: {fixes:?}");

    // A compass point and a rough distance, never a position.
    let json = serde_json::to_value(&obs).expect("json");
    let mut keys = BTreeSet::new();
    collect_keys(&json, &mut keys);
    assert!(keys.contains("guidance"));
    for leak in ["recorders", "buoy", "x_m", "y_m", "z_m", "target", "pos"] {
        assert!(!keys.contains(leak), "fair has {leak:?}");
    }
    // On the leg to the buoy, so the frame has every field but a recorder's
    // height, which the buoy's mark has too.
    let frame = &serde_json::to_value(full_frame()).expect("json");
    let mut frame_keys = BTreeSet::new();
    collect_keys(frame, &mut frame_keys);
    let mut want: BTreeSet<String> = [
        "leg",
        "goal",
        "bearing_deg",
        "distance_m",
        "depth_m",
        "fix_tick",
        "link",
        "call",
        "call_tick",
        // Q301, Q358: the buoy's rim mark, a compass point, a rough distance and
        // a height from the same fix (its keys repeat the leg's, with
        // `down_m`).
        "buoy_mark",
        "down_m",
        // Q300: whether he has turned the legs to the buoy.
        "turn_back",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(frame_keys, want);
    want.remove("buoy_mark");
    let mut mark_keys = BTreeSet::new();
    collect_keys(&frame["buoy_mark"], &mut mark_keys);
    let mark_want: BTreeSet<String> = ["bearing_deg", "distance_m", "down_m", "fix_tick"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(mark_keys, mark_want);
}

/// A frame on the leg that ends at the buoy.
fn full_frame() -> GuidanceFrame {
    let mut s = dive_at(4, [300.0, 330.0, 3087.0], &[("recorders", BUOY_AHEAD)]);
    s.step(5);
    guidance(&s)
}

/// The rules before Q326: the buoy hangs from the start of the dive.
const OLD_RULES: (&str, &str) = ("recorders", "(exit_in_recorders: false)");

/// Q326: until the whole contract is aboard nothing says where the buoy will
/// hang, or turns the legs to it, whatever the air does. Then Moss knows.
#[test]
fn the_exit_is_unknown_until_every_recorder_is_aboard() {
    // All three within the arm's reach of where the sub hangs.
    let cluster = "(exit_in_recorders: true, test_sector: (recorders: [(x: 300.0, y: 350.0, z: 3092.0), (x: 303.0, y: 351.0, z: 3092.0), (x: 297.0, y: 351.0, z: 3092.0)], buoy: Some((x: 100.0, y: 250.0, z: 3030.0))))";
    let air = ("resources", "(o2_use_pct_per_min: 15.0)");
    let mut s = dive_at(7, OVER_B, &[air, ("recorders", cluster)]);
    for second in 0..360 {
        let g = guidance(&s);
        assert!(
            g.buoy_mark.is_none() && !g.turn_back,
            "{second} s in: {g:?}"
        );
        assert_ne!(g.goal, GuidanceGoal::Buoy);
        s.step(HZ);
    }
    assert!(s.observe().hud.expect("hud").o2_pct < 11.0);
    let heard = |s: &AgentSession| {
        let h = s.observe().heard.expect("hearing");
        h.active.iter().any(|c| c.signature_id == "buoy.beacon")
    };
    assert!(!heard(&s));
    // The recorders come aboard.
    for _ in 0..3 {
        s.act(PilotCommand {
            actions: vec![PilotAction::Manipulator],
            ..Default::default()
        });
        s.step(1);
        s.act(PilotCommand::default());
        s.step(3 * HZ);
    }
    s.step(6 * HZ);
    // The way leads to it by the passages: a leg, and no mark of the buoy
    // itself yet (Q358), but its beacon sounds.
    let g = guidance(&s);
    assert_eq!(g.goal, GuidanceGoal::Waypoint, "{g:?}");
    assert!(g.buoy_mark.is_none() && !g.turn_back, "{g:?}");
    assert!(s.oracle().expect("oracle").buoy.is_some());
    let lines = pinger::flow::GameText::default().moss.lines;
    let said = &s.world().resource::<MossComms>().said;
    assert!(
        said.iter().any(|(_, l)| lines[*l].id == "exit_found"),
        "{said:?}"
    );
}

/// Q326: called from some way off, the drone comes from where the dive began
/// and stops short of the sub; the surface has a fix from the call, and once
/// the drone waits the legs lead to it, not to a recorder, until the arm has
/// its bottle.
#[test]
fn the_legs_lead_to_the_drone_while_it_waits() {
    let fast = "(o2_use_pct_per_min: 40.0)";
    let start = [100.0, 220.0, 3033.0];
    let mut s = dive_at(7, start, &[("resources", fast)]);
    s.act(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    let range = |s: &AgentSession| (sub(s).x - start[0]).hypot(sub(s).y - start[1]);
    while range(&s) < 45.0 {
        s.step(HZ);
        assert!(s.tick() < 60 * HZ, "stuck at {:?}", sub(&s));
    }
    s.act(PilotCommand::default());
    let cargo = |s: &AgentSession| s.observe().hud.expect("hud").cargo.expect("cargo");
    while !cargo(&s).air_callable {
        s.step(HZ);
        assert!(s.tick() < 90 * HZ, "{:?}", cargo(&s));
    }
    let called_at = sub(&s);
    s.act(PilotCommand {
        actions: vec![PilotAction::CallAir],
        ..Default::default()
    });
    s.step(1);
    s.act(PilotCommand::default());
    s.step(5);
    let before = guidance(&s);
    assert_ne!(before.goal, GuidanceGoal::Air, "still at sea");
    assert!(before.fix_tick + 10 >= s.tick(), "a fix by the call");
    let eta = cargo(&s).air_eta_s.expect("coming");
    assert!((16..=40).contains(&eta), "{eta}");
    s.step(u64::from(eta) * HZ + 5 * HZ);
    assert_eq!(cargo(&s).air, AirLamp::Waiting);
    let at = {
        let state = s.world().resource::<RecorderState>();
        state.drone.waiting_at().expect("there")
    };
    let off = pinger_fauna::nav::distance(at, called_at);
    assert!((20.0..=30.0).contains(&off), "{off} m from the call");
    let g = guidance(&s);
    assert_eq!(g.goal, GuidanceGoal::Air, "{g:?}");
    assert!(g.call.contains("YOUR AIR IS ON THIS LEG"), "{g:?}");
    assert_eq!(
        g.bearing_deg,
        compass_point_deg(bearing_deg(called_at, at), 8),
        "{g:?}"
    );
}

/// Q300 (the lead's third dive: with one recorder aboard and five minutes of
/// air Moss said "return to the buoy" while his legs led to the next
/// recorder, and the sub followed them away from it). The legs lead to
/// recorders while the air covers the way to the buoy with room to spare;
/// once it only just does, Moss says so and they lead to the buoy, recorders
/// waiting or not.
#[test]
fn moss_turns_the_legs_to_the_buoy_when_the_air_just_covers_the_way() {
    // Air for 400 s in place of 1200, over the B recorder: the buoy is some
    // 230 m off as the crow flies.
    let air = ("resources", "(o2_use_pct_per_min: 15.0)");
    let mut s = dive_at(7, OVER_B, &[air, OLD_RULES]);
    s.step(5);
    let opened = guidance(&s);
    assert_eq!(opened.goal, GuidanceGoal::Recorder, "{opened:?}");
    assert!(!opened.turn_back);
    let buoy = s.oracle().expect("oracle").buoy.expect("a buoy");
    let straight =
        pinger_fauna::nav::distance(sub(&s), TrenchPos::new(buoy.x_m, buoy.y_m, buoy.z_m));
    let o2 = |s: &AgentSession| s.observe().hud.expect("hud").o2_pct;
    let mut turned = None;
    for second in 1..=300 {
        s.step(HZ);
        if guidance(&s).turn_back {
            turned = Some(second);
            break;
        }
        assert_eq!(guidance(&s).goal, GuidanceGoal::Recorder, "{second} s in");
    }
    let turned = turned.expect("Moss turned the legs within 300 s");
    // The air left at the turn covers the way at 1 m/s with a quarter to
    // spare and 20 s for the dock (guidance.ron): no less than the straight
    // line would take, no more than twice it.
    let left_s = o2(&s) / 15.0 * 60.0;
    assert!(
        (straight * 1.25 + 15.0..=2.0 * straight * 1.25 + 25.0).contains(&left_s),
        "{left_s} s of air left at the turn, {turned} s in; the buoy {straight} m off"
    );
    let g = guidance(&s);
    assert!(g.turn_back);
    assert_ne!(g.goal, GuidanceGoal::Recorder, "{g:?}");
    assert!(g.leg > opened.leg, "a new leg: {g:?}");
    // The leg now runs along the way to the buoy, though all three
    // recorders wait.
    let world = s.world();
    let waiting = world
        .resource::<RecorderState>()
        .recorders
        .iter()
        .filter(|r| r.waiting())
        .count();
    assert_eq!(waiting, 3);
    let turn = world.resource::<Guidance>().turn_back.expect("the turn");
    assert_eq!(turn.cause, TurnBackCause::Air);
    let said: Vec<String> = world
        .resource::<MossComms>()
        .said
        .iter()
        .map(|(_, line)| {
            pinger::flow::GameText::default().moss.lines[*line]
                .id
                .clone()
        })
        .collect();
    assert!(said.contains(&"turn_back".to_string()), "{said:?}");
    // Once turned, always turned: the legs go on to the buoy.
    s.step(20 * HZ);
    let later = guidance(&s);
    assert!(
        later.turn_back && later.goal != GuidanceGoal::Recorder,
        "{later:?}"
    );
}

/// Q306: "return to the buoy" for the CO2 and the battery used to come with
/// legs that led on to a recorder. Now the legs turn with the critical alarm,
/// and go back to the recorders when the scrubber has cleared the CO2.
#[test]
fn a_critical_co2_or_battery_alarm_turns_the_legs_while_it_lasts() {
    let said = |s: &AgentSession| -> Vec<String> {
        let lines = pinger::flow::GameText::default().moss.lines;
        let moss = s.world().resource::<MossComms>();
        moss.said
            .iter()
            .map(|(_, l)| lines[*l].id.clone())
            .collect()
    };
    let cause = |s: &AgentSession| {
        let turn = s.world().resource::<Guidance>().turn_back;
        turn.map(|t| t.cause)
    };
    let until = |s: &mut AgentSession, turned: bool| {
        for _ in 0..90 * HZ {
            if guidance(s).turn_back == turned {
                break;
            }
            s.step(1);
        }
        let g = guidance(s);
        assert_eq!(g.turn_back, turned, "{g:?}");
        assert_eq!(g.goal != GuidanceGoal::Recorder, turned, "{g:?}");
    };
    // Breath fouls the air ten times as fast, and the scrubber keeps up.
    let co2 = "(co2_production_pct_per_min: 8.0, scrubber_removal_pct_per_min: 12.0)";
    let mut s = dive_at(7, OVER_B, &[("resources", co2), OLD_RULES]);
    let scrub = |on| PilotCommand {
        scrubber: on,
        ..PilotCommand::default()
    };
    s.act(scrub(false));
    s.step(5);
    until(&mut s, false);
    until(&mut s, true);
    assert_eq!(cause(&s), Some(TurnBackCause::Co2));
    assert!(s.observe().hud.expect("hud").co2_pct >= 3.4);
    s.step(5 * HZ);
    assert!(
        said(&s).contains(&"co2_critical".to_string()),
        "{:?}",
        said(&s)
    );
    s.act(scrub(true));
    until(&mut s, false);
    assert_eq!(cause(&s), None);

    // A battery for a minute or so. It does not come back.
    let small = "(battery_capacity_wh: 12.0)";
    let mut s = dive_at(7, OVER_B, &[("resources", small), OLD_RULES]);
    s.step(5);
    until(&mut s, false);
    until(&mut s, true);
    assert_eq!(cause(&s), Some(TurnBackCause::Battery));
    s.step(2 * HZ);
    let said = said(&s);
    assert!(said.contains(&"low_battery".to_string()), "{said:?}");
    assert!(said.contains(&"battery_critical".to_string()), "{said:?}");
}

/// Q301 (the lead's third dive: the buoy hung 171 m from the start in a
/// chamber the sub never entered, and nothing marked it). On the leg that
/// ends at the buoy (Q358) the frame says which way it hangs from the last
/// fix, and a ping reads it again.
#[test]
fn the_buoy_is_marked_on_its_own_leg_and_a_ping_reads_it_again() {
    let mut s = dive_at(
        7,
        [REC_B[0] - 12.0, REC_B[1] - 12.0, 3087.0],
        &[("recorders", BUOY_AHEAD)],
    );
    s.step(5);
    let buoy = s.oracle().expect("oracle").buoy.expect("a buoy");
    let buoy = TrenchPos::new(buoy.x_m, buoy.y_m, buoy.z_m);
    let opened = guidance(&s);
    assert_eq!(opened.goal, GuidanceGoal::Buoy, "{opened:?}");
    let mark = opened.buoy_mark.expect("the buoy's mark");
    assert_eq!(
        mark.bearing_deg,
        compass_point_deg(bearing_deg(sub(&s), buoy), 8),
        "{mark:?}"
    );
    let range = (buoy.x - sub(&s).x).hypot(buoy.y - sub(&s).y);
    assert!(
        (mark.distance_m as f32 - range).abs() <= 5.0,
        "{mark:?} for {range}"
    );
    assert!(
        (mark.down_m as f32 - (buoy.z - sub(&s).z)).abs() <= 2.5,
        "{mark:?}"
    );
    assert_eq!(mark.fix_tick, opened.fix_tick);
    // North past the recorder in silence: the mark does not follow the sub.
    s.act(PilotCommand {
        throttle: 0.7,
        ..Default::default()
    });
    let mut flown = 0;
    while sub(&s).y < REC_B[1] + 20.0 {
        s.step(HZ);
        flown += 1;
        assert!(flown < 60, "the sub got north: {:?}", sub(&s));
    }
    s.act(PilotCommand::default());
    assert_eq!(guidance(&s).buoy_mark, Some(mark));
    let pinged_at = s.tick() + 1;
    ping(&mut s);
    s.step(2);
    let fresh = guidance(&s).buoy_mark.expect("the buoy's mark");
    assert_eq!(fresh.fix_tick, pinged_at, "{fresh:?}");
    let range = (buoy.x - sub(&s).x).hypot(buoy.y - sub(&s).y);
    assert!(
        (fresh.distance_m as f32 - range).abs() <= 6.0,
        "{fresh:?} for {range}"
    );
    assert_ne!(fresh.distance_m, mark.distance_m, "32 m further north");
}

// --- flying a whole dive on Moss's word alone ------------------------------------

fn wrap_deg(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

/// A pilot that reads only the fair observation: Moss's call (compass
/// point, rough distance, depth), the compass, the depth gauge, the speed
/// log and the cargo lamps. It Ticks whenever the fix is `ping_every_s`
/// old, flies along the called point, works the arm at a recorder and holds
/// still at the buoy. It never looks at the scope; jammed against rock it
/// backs out and goes round a little to one side. Returns the legs it was
/// called.
fn follow_moss(s: &mut AgentSession, max_s: u64, ping_every_s: u64) -> Vec<GuidanceFrame> {
    const STEP: u64 = 6;
    // Full ahead and not moving for this long: jammed. Then astern for
    // ESCAPE_BACK_S, and on for ESCAPE_AROUND_S steering ESCAPE_DEG to one
    // side of the call.
    const JAMMED_S: u64 = 3;
    const ESCAPE_BACK_S: u64 = 3;
    const ESCAPE_AROUND_S: u64 = 6;
    const ESCAPE_DEG: f32 = 25.0;
    let levers = |throttle: f32, yaw: f32, trim: TrimSetting| PilotCommand {
        throttle,
        yaw,
        trim,
        scrubber: true,
        thrusters: true,
        ..Default::default()
    };
    let mut calls: Vec<GuidanceFrame> = Vec::new();
    // Where the current leg began: (depth, range), for the glide slope.
    let mut leg_start = (0.0f32, 1.0f32);
    // The depth gauge a second ago, for the rate of descent.
    let mut depths: std::collections::VecDeque<f32> = std::collections::VecDeque::new();
    // Jammed against rock (full ahead, the speed log at nothing): how long
    // for, and the way out being flown: (until tick, heading offset).
    let mut jammed_ticks = 0u64;
    let mut escape: Option<(u64, f32)> = None;
    let mut escape_side = 1.0f32;
    for _ in 0..max_s * HZ / STEP {
        let obs = s.observe();
        if obs.screen != "dive" {
            return calls;
        }
        let hud = obs.hud.expect("hud");
        let cargo = hud.cargo.expect("cargo");
        depths.push_back(hud.depth_m);
        if depths.len() > 10 {
            depths.pop_front();
        }
        let sink_mps = (hud.depth_m - depths[0]) / (depths.len().max(2) - 1) as f32 * 10.0;
        let Some(g) = obs.guidance else {
            s.act(levers(0.0, 0.0, TrimSetting::Neutral));
            s.step(STEP);
            continue;
        };
        // Q358: one mark at a time, the whole dive long.
        assert_eq!(g.buoy_mark.is_some(), g.goal == GuidanceGoal::Buoy, "{g:?}");
        if calls.last().is_none_or(|c| c.leg != g.leg) {
            leg_start = (hud.depth_m, (g.distance_m as f32).max(1.0));
            calls.push(g.clone());
        }
        // An old fix: a Tick buys a new one.
        let ping = if g.link && obs.tick.saturating_sub(g.fix_tick) >= ping_every_s * HZ {
            vec![PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            }]
        } else {
            Vec::new()
        };
        // At a recorder: stop, then the arm. At the buoy: stop and wait.
        let at_site = (g.goal == GuidanceGoal::Recorder && cargo.in_reach)
            || (g.goal == GuidanceGoal::Buoy && cargo.at_buoy);
        if at_site {
            let stopped = hud.speed_mps.abs() < 0.1 && sink_mps.abs() < 0.15;
            let mut cmd = levers(
                -0.6 * hud.speed_mps.clamp(-1.0, 1.0),
                0.0,
                TrimSetting::Neutral,
            );
            if stopped {
                cmd.throttle = 0.0;
                if g.goal == GuidanceGoal::Recorder && cargo.arm == ArmLamp::Idle {
                    cmd.actions = vec![PilotAction::Manipulator];
                    s.act(cmd);
                    s.step(1);
                    s.act(levers(0.0, 0.0, TrimSetting::Neutral));
                    s.step(STEP);
                    continue;
                }
            }
            s.act(cmd);
            s.step(STEP);
            continue;
        }
        // Hover a little above a recorder; otherwise the leg's own depth,
        // reached along the leg.
        let end_depth = match g.goal {
            GuidanceGoal::Recorder => g.depth_m as f32 - 3.0,
            _ => g.depth_m as f32,
        };
        let h = g.distance_m as f32;
        // The leg's own slope, a few metres ahead of where the sub is on
        // it; a steep leg (a chimney) and the last metres: the end's depth.
        let steep = (end_depth - leg_start.0).abs() > leg_start.1;
        let done = (1.0 - (h - 5.0) / leg_start.1).clamp(0.0, 1.0);
        let depth_goal = if h < 10.0 || steep {
            end_depth
        } else {
            leg_start.0 + (end_depth - leg_start.0) * done
        };
        let err = depth_goal - (hud.depth_m + sink_mps * 1.5);
        let trim = if err > 0.8 {
            TrimSetting::Negative
        } else if err < -0.8 {
            TrimSetting::Positive
        } else {
            TrimSetting::Neutral
        };
        // Blind, it sometimes noses into a pocket of the wall and sits
        // there. As a pilot would: back out, then go round it a little to
        // one side, the other side next time.
        if escape.is_some_and(|(until, _)| obs.tick >= until) {
            escape = None;
        }
        if let Some((until, _)) = escape
            && until - obs.tick > ESCAPE_AROUND_S * HZ
        {
            s.act(levers(-0.6, 0.0, trim));
            s.step(STEP);
            continue;
        }
        let around = escape.map_or(0.0, |(_, side)| side * ESCAPE_DEG);
        let off = wrap_deg(f32::from(g.bearing_deg) + around - f32::from(hud.heading_deg));
        let depth_off = (depth_goal - hud.depth_m).abs();
        let mut v_want = (0.3 * h).min(2.2);
        if depth_off > 2.0 {
            v_want *= (1.0 - (depth_off - 2.0) / 4.0).clamp(0.1, 1.0);
        }
        // Over the end but not at its depth yet: wait for the ballast.
        if off.abs() > 50.0 || h < 1.5 || !g.link {
            v_want = 0.0;
        } else {
            v_want *= off.to_radians().cos();
        }
        let ff = (500.0 * v_want * v_want + 150.0 * v_want) / 4950.0;
        let throttle = (ff + 0.6 * (v_want - hud.speed_mps)).clamp(-0.6, 0.75);
        let yaw = if h < 1.5 {
            0.0
        } else {
            (off / 25.0).clamp(-1.0, 1.0)
        };
        if throttle > 0.4 && hud.speed_mps.abs() < 0.15 {
            jammed_ticks += STEP;
        } else {
            jammed_ticks = 0;
        }
        if jammed_ticks >= JAMMED_S * HZ && escape.is_none() {
            escape = Some((
                obs.tick + (ESCAPE_BACK_S + ESCAPE_AROUND_S) * HZ,
                escape_side,
            ));
            escape_side = -escape_side;
            jammed_ticks = 0;
        }
        let mut cmd = levers(throttle, yaw, trim);
        cmd.actions = ping;
        s.act(cmd);
        s.step(1);
        s.act(levers(throttle, yaw, trim));
        s.step(STEP - 1);
    }
    let obs = s.observe();
    panic!(
        "the dive did not end in {max_s} s: tick {}, guidance {:?}, cargo {:?}, at {:?}; calls {:#?}",
        s.tick(),
        obs.guidance,
        obs.hud.and_then(|h| h.cargo),
        s.oracle().and_then(|o| o.vessel),
        calls
    );
}

fn dive_on_moss_and_pings(seed: u64, tunables: &[(&str, &str)]) -> AgentSession {
    let mut cfg = config(seed, tunables);
    cfg.obs.scope = false;
    cfg.obs.passive_dots = false;
    cfg.obs.fathometer_trace = false;
    let mut s = AgentSession::new(cfg).expect("session");
    for _ in 0..10 {
        if s.observe().screen == "title" {
            break;
        }
        s.step(1);
    }
    s.act(UiCommand::Select {
        id: "new_dive".into(),
    });
    s.step(2);
    assert_eq!(s.observe().screen, "briefing");
    s.act(UiCommand::Select {
        id: "start_dive".into(),
    });
    s.step(2);
    assert_eq!(s.observe().screen, "dive");
    let calls = follow_moss(&mut s, 1500, 3);
    let obs = s.observe();
    assert_eq!(obs.screen, "extraction", "{calls:#?}");
    s.act(UiCommand::Advance);
    s.step(2);
    let r = s.observe().debrief.expect("report");
    assert_eq!(r.outcome, DiveOutcome::Extracted);
    assert_eq!((r.recorders_recovered, r.recorders_total), (3, 3));
    // It never looks at the scope, so it finds the walls with its hull:
    // the dive is made, not made well.
    assert!(r.hull_pct > 0.0, "{r:?}");
    let recorders = calls
        .iter()
        .filter(|c| c.goal == GuidanceGoal::Recorder)
        .count();
    assert!(recorders >= 3, "a call for each recorder: {calls:#?}");
    assert_eq!(calls.last().map(|c| c.goal), Some(GuidanceGoal::Buoy));
    eprintln!(
        "on Moss and pings, seed {seed}: {} ticks ({:.0} s game), {} calls, hull {:.0} %",
        s.tick(),
        s.tick() as f64 / HZ as f64,
        calls.len(),
        r.hull_pct
    );
    s
}

#[test]
#[ignore = "a whole dive: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_moss_and_pings_lead_a_dive_through_the_test_sector() {
    // `PINGER_MOSS_DIVE_REC=path` keeps the replay (for `scripts/replay-video.sh`).
    // The test is of Moss's directions. Flown blind, this dive hits rock for
    // half the hull at the damage of before Q352, and for all of it since.
    let soft_rock = [("resources", "(impact_damage_pct_per_mps2: 1.6)")];
    let s = dive_on_moss_and_pings(31, &soft_rock);
    if let Some(path) = std::env::var_os("PINGER_MOSS_DIVE_REC") {
        s.save_replay(&path).expect("save the replay");
    }
}

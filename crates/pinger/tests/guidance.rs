//! Q255: Moss calls the next leg, and the fair observation carries it
//! (`Observation.guidance`): the same bearing, range and depth the scope's
//! marker and the comms readout show. Driven headlessly through commands
//! and tunables only.
//!
//! * a dive opens with a call, and the fix follows the sub;
//! * close to a recorder the leg ends at it, at its bearing and range;
//! * recovering it brings the next call, for somewhere else;
//! * with no recorder waiting the leg ends at the buoy;
//! * a thermocline crossing drops the link: the fix freezes, then a call;
//! * the fair observation still never gives coordinates, and two runs of
//!   the same commands give the same calls;
//! * `agent_moss_alone_*` (`#[ignore]`d, `PINGER_AGENT_TESTS=1`): a pilot
//!   that reads nothing but Moss's leg and the cockpit gauges recovers all
//!   three recorders and docks, in the test sector and a generated one.

use std::collections::BTreeSet;

use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::perception::Guidance;
use pinger::perception::guidance::{Clearance, bearing_deg, clear_way, next_leg};
use pinger::recorders::RecorderState;
use pinger::trench::SectorLayout;
use pinger_agent_protocol::{
    ArmLamp, Channel, DiveOutcome, GuidanceFrame, GuidanceGoal, PilotAction, PilotCommand,
    TrimSetting, UiCommand,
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

#[test]
fn a_dive_opens_with_a_call_and_the_fix_follows_the_sub() {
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
    assert!(g.call_tick <= s.tick());
    assert!(
        g.call.contains(&format!("{:03}", g.bearing_deg)),
        "the call gives the bearing: {g:?}"
    );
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
    let leg = next_leg(&layout.sub_nav, sub(&s), &waiting, None, 8.0, None, &clear).expect("a leg");
    assert_eq!(g.goal, leg.goal);
    assert_eq!(g.bearing_deg, bearing_deg(sub(&s), leg.pos));
    assert_eq!(g.depth_m, leg.pos.z.round() as i32);
    assert!(g.distance_m > 8, "a leg worth flying: {g:?}");

    // Flying it: the range comes down, the call stays as it was.
    let mut closing = None;
    for _ in 0..40 * HZ {
        let now = guidance(&s);
        if now.leg > 1 {
            break;
        }
        let off = (f32::from(now.bearing_deg)
            - f32::from(s.observe().hud.expect("hud").heading_deg))
        .rem_euclid(360.0);
        let off = if off > 180.0 { off - 360.0 } else { off };
        s.act(PilotCommand {
            throttle: if off.abs() < 30.0 { 0.6 } else { 0.0 },
            yaw: (off / 30.0).clamp(-1.0, 1.0),
            ..Default::default()
        });
        s.step(6);
        closing = Some(guidance(&s));
    }
    let flown = closing.expect("flew");
    assert!(
        flown.leg > 1 || flown.distance_m + 5 < g.distance_m,
        "following the bearing closes the leg: {g:?} then {flown:?}"
    );
    if flown.leg == 1 {
        assert_eq!(flown.call, g.call, "one call per leg");
    }
}

#[test]
fn close_to_a_recorder_the_leg_ends_at_it() {
    // 20 m south of the B recorder, a little above it.
    let mut s = dive_at(2, [300.0, 330.0, 3087.0], &[]);
    s.step(5);
    let g = guidance(&s);
    assert_eq!(g.goal, GuidanceGoal::Recorder, "{g:?}");
    assert!(
        g.bearing_deg <= 2 || g.bearing_deg >= 358,
        "due north: {g:?}"
    );
    assert!((18..=22).contains(&g.distance_m), "{g:?}");
    assert_eq!(g.depth_m, REC_B[2] as i32);
    assert!(g.call.contains("RECORDER"), "{}", g.call);
}

#[test]
fn recovering_a_recorder_brings_the_next_call() {
    let mut s = dive_at(3, OVER_B, &[]);
    s.step(HZ);
    let before = guidance(&s);
    assert_eq!(before.goal, GuidanceGoal::Recorder);
    assert!(before.distance_m <= 2, "right over it: {before:?}");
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
    assert_ne!(after.call, before.call);
    assert!(
        after.distance_m > 8,
        "the leg leads away from the empty site: {after:?}"
    );
}

#[test]
fn with_no_recorder_waiting_the_leg_ends_at_the_buoy() {
    let tuning = "(test_sector: (recorders: [], buoy: Some((x: 300.0, y: 345.0, z: 3087.0))))";
    let mut s = dive_at(4, [300.0, 330.0, 3087.0], &[("recorders", tuning)]);
    s.step(5);
    let g = guidance(&s);
    assert_eq!(g.goal, GuidanceGoal::Buoy, "{g:?}");
    assert!((13..=17).contains(&g.distance_m), "{g:?}");
    assert!(g.call.contains("BUOY"), "{}", g.call);
}

#[test]
fn a_thermocline_crossing_drops_the_link_and_the_fix_freezes() {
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
        "the last fix, held"
    );
    // The link is out for 2 s (thermocline_fx.ron `dropout_s`), the sub
    // still sinking: nothing moves.
    s.step(HZ);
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

    // A bearing and a range, never a position.
    let json = serde_json::to_value(&obs).expect("json");
    let mut keys = BTreeSet::new();
    collect_keys(&json, &mut keys);
    assert!(keys.contains("guidance"));
    for leak in ["recorders", "buoy", "x_m", "y_m", "z_m", "target", "pos"] {
        assert!(!keys.contains(leak), "fair has {leak:?}");
    }
    let frame = &json["guidance"];
    let mut frame_keys = BTreeSet::new();
    collect_keys(frame, &mut frame_keys);
    let want: BTreeSet<String> = [
        "leg",
        "goal",
        "bearing_deg",
        "distance_m",
        "depth_m",
        "link",
        "call",
        "call_tick",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(frame_keys, want);
}

// --- flying a whole dive on Moss's word alone ------------------------------------

fn wrap_deg(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

/// A pilot that reads only the fair observation: Moss's leg (bearing,
/// range, depth), the compass, the depth gauge, the speed log and the cargo
/// lamps. Flies each leg in a straight line, works the arm at a recorder
/// and holds still at the buoy. Returns the legs it was called.
fn follow_moss(s: &mut AgentSession, max_s: u64) -> Vec<GuidanceFrame> {
    const STEP: u64 = 6;
    let levers = |throttle: f32, yaw: f32, trim: TrimSetting| PilotCommand {
        throttle,
        yaw,
        trim,
        scrubber: true,
        heater: true,
        thrusters: true,
        ..Default::default()
    };
    let mut calls: Vec<GuidanceFrame> = Vec::new();
    // Where the current leg began: (depth, range), for the glide slope.
    let mut leg_start = (0.0f32, 1.0f32);
    // The depth gauge a second ago, for the rate of descent.
    let mut depths: std::collections::VecDeque<f32> = std::collections::VecDeque::new();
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
        if calls.last().is_none_or(|c| c.leg != g.leg) {
            leg_start = (hud.depth_m, (g.distance_m as f32).max(1.0));
            calls.push(g.clone());
        }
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
        let off = wrap_deg(f32::from(g.bearing_deg) - f32::from(hud.heading_deg));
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
        s.act(levers(throttle, yaw, trim));
        s.step(STEP);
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

fn dive_on_moss_alone(seed: u64, tunables: &[(&str, &str)]) -> AgentSession {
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
    let calls = follow_moss(&mut s, 1500);
    let obs = s.observe();
    assert_eq!(obs.screen, "extraction", "{calls:#?}");
    s.act(UiCommand::Advance);
    s.step(2);
    let r = s.observe().debrief.expect("report");
    assert_eq!(r.outcome, DiveOutcome::Extracted);
    assert_eq!((r.recorders_recovered, r.recorders_total), (3, 3));
    assert!(r.hull_pct > 50.0, "{r:?}");
    let recorders = calls
        .iter()
        .filter(|c| c.goal == GuidanceGoal::Recorder)
        .count();
    assert!(recorders >= 3, "a call for each recorder: {calls:#?}");
    assert_eq!(calls.last().map(|c| c.goal), Some(GuidanceGoal::Buoy));
    eprintln!(
        "on Moss alone, seed {seed}: {} ticks ({:.0} s game), {} calls, hull {:.0} %",
        s.tick(),
        s.tick() as f64 / HZ as f64,
        calls.len(),
        r.hull_pct
    );
    s
}

#[test]
#[ignore = "a whole dive: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_moss_alone_leads_a_dive_through_the_test_sector() {
    // `PINGER_MOSS_DIVE_REC=path` keeps the replay (for `scripts/replay-video.sh`).
    let s = dive_on_moss_alone(31, &[]);
    if let Some(path) = std::env::var_os("PINGER_MOSS_DIVE_REC") {
        s.save_replay(&path).expect("save the replay");
    }
}

#[test]
#[ignore = "a whole dive: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_moss_alone_leads_a_dive_through_a_generated_sector() {
    let _ = dive_on_moss_alone(
        32,
        &[(
            "dive",
            "(sector: Generated(campaign: Some(42), index: 0, retries: 8))",
        )],
    );
}

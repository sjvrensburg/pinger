//! P6-02: recorders, the manipulator arm and extraction at the buoy, driven
//! headlessly through `UiCommand`s, `PilotCommand`s and tunables only.
//!
//! * the arm: a recovery within reach takes 3 s, input cancels it, nothing
//!   in reach is refused, and the count goes up;
//! * a recovered recorder disappears (oracle) and stops beaconing (fair);
//! * the locator beacons are heard with a bearing within range and not
//!   beyond, and the fair observation never says where a recorder or the
//!   buoy is (the oracle does);
//! * docking: with all three recorders a success, and the debrief says so;
//!   with fewer there is no buoy yet (Q326), but once a spare bottle of air
//!   can be called for, whose drone the Listener hears too, and the arm takes
//!   it;
//! * under the rules before Q326 (`exit_in_recorders`, what recordings from
//!   before it keep) the arm hooks the line and the extraction is partial;
//! * a run is deterministic and replays bit for bit through the binary;
//! * `agent_full_dive_*` (`#[ignore]`d, `PINGER_AGENT_TESTS=1`): a whole
//!   dive, title → briefing → dive → three recoveries → buoy → debrief, in
//!   the test sector and in a generated sector. The harness reads the
//!   oracle to steer, but only its commands are recorded, and the replay of
//!   those alone ends the same. `PINGER_FULL_DIVE_REC=path` keeps the test
//!   sector's replay (for `scripts/replay-video.sh`).

use std::collections::BTreeSet;
use std::process::Command;

use pinger::agent::oracle::oracle_nav;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::flow::GameText;
use pinger::recorders::RecorderTuning;
use pinger::trench::sector::attempt_seed;
use pinger::trench::{SectorLayout, SectorSource};
use pinger::tuning::Tuned;
use pinger_agent_protocol::{
    AirLamp, ArmLamp, ArmOutcome, CargoFrame, Channel, DiveEndCause, DiveOutcome, GameEventKind,
    HeardCue, MacroStop, Observation, OracleNav, OracleObservation, OracleVessel, PilotAction,
    PilotCommand, PingKind, PingRec, SalientEvent, TrimSetting, UiCommand,
};
use pinger_procgen::GenConfig;

const HZ: u64 = 60;
/// Recovering a recorder: 3 s.
const WORK_TICKS: u64 = 3 * HZ;
/// Docking: 5 s.
const DOCK_TICKS: u64 = 5 * HZ;

// The test sector's sites (recorders.ron `test_sector`, open question Q125).
const REC_B: [f32; 3] = [300.0, 350.0, 3092.0];
const REC_C: [f32; 3] = [335.0, 300.0, 3149.0];
const REC_D: [f32; 3] = [384.0, 128.0, 3182.0];
const BUOY: [f32; 3] = [100.0, 250.0, 3030.0];

fn config(seed: u64, tunables: &[(&str, &str)]) -> SessionConfig {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, seed).with_channel(Channel::Oracle);
    cfg.wave_threads = Some(1);
    cfg.salient = Vec::new();
    // Creatures off unless a test says otherwise: these are the arm's and
    // the dock's rules, not an encounter.
    cfg.tunables
        .insert("creatures".into(), "(spawn: false)".into());
    for (name, text) in tunables {
        cfg.tunables.insert((*name).into(), (*text).into());
    }
    cfg
}

fn start_at(at: [f32; 3], heading_deg: f32) -> String {
    format!(
        "(start: Some((at: (x: {}, y: {}, z: {}), heading_deg: {heading_deg})))",
        at[0], at[1], at[2]
    )
}

/// A session in a dive (the title's quick dive), the sub at `at`.
fn dive_at(seed: u64, at: [f32; 3], heading_deg: f32, extra: &[(&str, &str)]) -> AgentSession {
    let start = start_at(at, heading_deg);
    let mut tunables = vec![("dive", start.as_str())];
    tunables.extend_from_slice(extra);
    let mut s = AgentSession::new(config(seed, &tunables)).expect("session");
    enter_quick_dive(&mut s);
    s
}

fn enter_quick_dive(s: &mut AgentSession) {
    for _ in 0..10 {
        if s.observe().screen == "title" {
            break;
        }
        s.step(1);
    }
    s.act(UiCommand::Select { id: "dive".into() });
    s.step(2);
    assert_eq!(s.observe().screen, "dive");
}

fn still() -> PilotCommand {
    PilotCommand::default()
}

fn arm() -> PilotCommand {
    PilotCommand {
        actions: vec![PilotAction::Manipulator],
        ..Default::default()
    }
}

fn cargo(s: &AgentSession) -> CargoFrame {
    s.observe()
        .hud
        .expect("hud in a dive")
        .cargo
        .expect("cargo panel in a dive")
}

fn oracle(s: &AgentSession) -> OracleObservation {
    s.oracle().expect("oracle channel")
}

fn recovered(s: &AgentSession) -> Vec<bool> {
    oracle(s).recorders.iter().map(|r| r.recovered).collect()
}

fn active(obs: &Observation, signature: &str) -> Vec<HeardCue> {
    obs.heard
        .as_ref()
        .map(|h| {
            h.active
                .iter()
                .filter(|c| c.signature_id == signature)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn bearing_off(cue: &HeardCue, true_deg: f32) -> f32 {
    let b = f32::from(cue.bearing_deg.expect("a foreign cue has a bearing"));
    let d = (b - true_deg).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// Above the B recorder (5 m), in B.
const OVER_B: [f32; 3] = [300.0, 350.0, 3087.0];

// --- the arm -------------------------------------------------------------------

#[test]
fn a_recovery_in_reach_takes_three_seconds_and_counts() {
    let mut s = dive_at(1, OVER_B, 0.0, &[]);
    s.step(HZ);
    let c = cargo(&s);
    assert_eq!((c.recorders_aboard, c.recorders_total), (0, 3));
    assert!(c.in_reach, "5 m from the B recorder");
    assert_eq!(c.arm, ArmLamp::Idle);

    s.act(arm());
    s.step(1);
    let c = cargo(&s);
    assert_eq!(c.arm, ArmLamp::Working);
    let o = oracle(&s);
    assert!(o.recorders[0].being_recovered && !o.recorders[0].recovered);
    // The arm whines, and the pilot hears it as their own.
    s.act(still());
    s.step(HZ);
    let whine = active(&s.observe(), "manipulator.whine");
    assert!(
        whine.iter().any(|c| c.is_self),
        "the arm is heard: {:?}",
        s.observe().heard
    );
    let c = cargo(&s);
    assert_eq!(c.arm, ArmLamp::Working);
    assert!((30..=40).contains(&c.arm_pct), "{}", c.arm_pct);

    // 3 s from the press: the start tick plus 179.
    s.step(WORK_TICKS - 1 - HZ - 1);
    assert_eq!(cargo(&s).arm, ArmLamp::Working, "not yet");
    assert_eq!(recovered(&s), [false, false, false]);
    s.step(1);
    let c = cargo(&s);
    assert_eq!(c.arm, ArmLamp::Recovered);
    assert_eq!(c.recorders_aboard, 1);
    assert!(!c.in_reach, "the only one in reach is aboard");
    assert_eq!(recovered(&s), [true, false, false]);
    // The whine stops; the notice fades.
    s.step(3 * HZ);
    let c = cargo(&s);
    assert_eq!(c.arm, ArmLamp::Idle);
    assert!(active(&s.observe(), "manipulator.whine").is_empty());
    // Pressing again with nothing in reach is refused.
    s.act(arm());
    s.step(1);
    assert_eq!(cargo(&s).arm, ArmLamp::NothingInReach);
    assert_eq!(cargo(&s).recorders_aboard, 1);
}

/// Q311: how the arm's attempt ended is an event, once, on its tick, and stops
/// a macro, so a pilot who looks later than the lamp still learns of it.
#[test]
fn the_arms_result_is_an_event_that_stops_a_macro() {
    let mut s = dive_at(2, OVER_B, 0.0, &[]);
    s.set_salient(vec![SalientEvent::Arm]);
    s.step(HZ);
    let hold = |s: &mut AgentSession, pilot: PilotCommand, seconds| {
        let r = s.hold(pilot, seconds).expect("hold").result;
        let outcome = r.trigger.as_ref().map(|t| match &t.kind {
            GameEventKind::Arm { outcome } => *outcome,
            other => panic!("not the arm: {other:?}"),
        });
        (r.stop, r.ticks, outcome)
    };
    // The levers stop it.
    assert_eq!(hold(&mut s, arm(), 1.0).0, MacroStop::Elapsed);
    let turn = PilotCommand {
        yaw: 0.5,
        ..still()
    };
    assert_eq!(
        hold(&mut s, turn, 5.0),
        (MacroStop::Salient, 1, Some(ArmOutcome::Cancelled))
    );
    // Left alone it finishes, and the hold ends there.
    assert_eq!(
        hold(&mut s, arm(), 10.0),
        (MacroStop::Salient, WORK_TICKS, Some(ArmOutcome::Recovered))
    );
    // Nothing else in reach: refused at once.
    assert_eq!(
        hold(&mut s, arm(), 10.0),
        (MacroStop::Salient, 1, Some(ArmOutcome::NothingInReach))
    );
    // Long after the lamp went out, the events still say so, once each.
    s.step(5 * HZ);
    assert_eq!(cargo(&s).arm, ArmLamp::Idle);
    let events: Vec<_> = s
        .observe()
        .events
        .iter()
        .filter(|e| matches!(e.kind, GameEventKind::Arm { .. }))
        .cloned()
        .collect();
    assert_eq!(events.len(), 3, "{events:?}");
}

#[test]
fn input_cancels_the_arm() {
    let cancels = [
        PilotCommand {
            throttle: 0.3,
            ..Default::default()
        },
        PilotCommand {
            yaw: -0.5,
            ..Default::default()
        },
        PilotCommand {
            actions: vec![PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            }],
            ..Default::default()
        },
    ];
    for (i, cancel) in cancels.into_iter().enumerate() {
        let mut s = dive_at(2, OVER_B, 0.0, &[]);
        s.step(HZ);
        s.act(arm());
        s.step(HZ);
        assert_eq!(cargo(&s).arm, ArmLamp::Working);
        s.act(cancel);
        s.step(1);
        assert_eq!(cargo(&s).arm, ArmLamp::Cancelled, "case {i}");
        assert!(!oracle(&s).recorders[0].being_recovered);
        s.act(still());
        s.step(WORK_TICKS);
        assert_eq!(recovered(&s), [false, false, false], "case {i}");
        assert_eq!(cargo(&s).recorders_aboard, 0);
    }
    // The trim lever and the switches are not input: the arm works on.
    let mut s = dive_at(2, OVER_B, 0.0, &[]);
    s.step(HZ);
    s.act(arm());
    s.step(1);
    s.act(PilotCommand {
        trim: TrimSetting::Positive,
        scrubber: true,
        ..Default::default()
    });
    s.step(WORK_TICKS);
    assert_eq!(recovered(&s), [true, false, false]);
    // A held throttle at the press: the arm does not start.
    let mut s = dive_at(2, OVER_B, 0.0, &[]);
    s.step(HZ);
    s.act(PilotCommand {
        throttle: 0.5,
        actions: vec![PilotAction::Manipulator],
        ..Default::default()
    });
    s.step(1);
    assert_eq!(cargo(&s).arm, ArmLamp::Cancelled);
}

#[test]
fn out_of_reach_is_refused() {
    // 20 m south of the B recorder.
    let mut s = dive_at(3, [300.0, 330.0, 3087.0], 0.0, &[]);
    s.step(HZ);
    assert!(!cargo(&s).in_reach);
    s.act(arm());
    s.step(1);
    assert_eq!(cargo(&s).arm, ArmLamp::NothingInReach);
    s.act(still());
    s.step(WORK_TICKS + HZ);
    assert_eq!(recovered(&s), [false, false, false]);
    assert!(active(&s.observe(), "manipulator.whine").is_empty());
    assert!(
        s.observe()
            .heard
            .iter()
            .flat_map(|h| h.recent.iter())
            .all(|c| c.signature_id != "manipulator.whine"),
        "no whine without work"
    );
}

// --- the beacons ------------------------------------------------------------------

#[test]
fn a_recovered_recorder_disappears_and_stops_beaconing() {
    let mut s = dive_at(4, OVER_B, 0.0, &[]);
    s.step(5 * HZ);
    assert!(
        !active(&s.observe(), "recorder.beacon").is_empty(),
        "the B beacon, 5 m off: {:?}",
        s.observe().heard
    );
    s.act(arm());
    s.step(1);
    s.act(still());
    s.step(WORK_TICKS);
    assert_eq!(recovered(&s), [true, false, false]);
    // The oracle keeps it, recovered; the beacon falls silent (the cue ends
    // once its hold runs out) and no new one starts.
    s.step(8 * HZ);
    let obs = s.observe();
    assert!(
        active(&obs, "recorder.beacon").is_empty(),
        "{:?}",
        obs.heard
    );
    let since = s.tick() - 3 * HZ;
    s.step(10 * HZ);
    let obs = s.observe();
    let later: Vec<_> = obs
        .heard
        .iter()
        .flat_map(|h| h.active.iter().chain(h.recent.iter()))
        .filter(|c| c.signature_id == "recorder.beacon" && c.onset_tick > since)
        .collect();
    assert!(later.is_empty(), "{later:?}");
}

#[test]
fn beacons_are_heard_with_a_bearing_within_range_and_not_beyond() {
    // 20 m south of the B recorder, facing east: it is due north.
    let mut s = dive_at(5, [300.0, 330.0, 3087.0], 90.0, &[]);
    s.step(6 * HZ);
    let obs = s.observe();
    let rec = active(&obs, "recorder.beacon");
    assert_eq!(rec.len(), 1, "{:?}", obs.heard);
    assert!(!rec[0].is_self);
    assert!(bearing_off(&rec[0], 0.0) <= 15.0, "{:?}", rec[0]);
    assert!(
        active(&obs, "buoy.beacon").is_empty(),
        "the buoy is 215 m off"
    );

    // In chamber A, 15 m from where the buoy will hang, nothing aboard:
    // silence (Q326), and every recorder is 190 m or more off.
    let mut s = dive_at(5, [110.0, 256.0, 3040.0], 0.0, &[]);
    s.step(6 * HZ);
    let obs = s.observe();
    assert!(active(&obs, "buoy.beacon").is_empty(), "{:?}", obs.heard);
    assert!(active(&obs, "recorder.beacon").is_empty());
    // Under the rules before Q326 it is heard from the start of the dive
    // (Q301).
    let mut s = dive_at(5, [110.0, 256.0, 3040.0], 0.0, &[OLD_RULES]);
    s.step(6 * HZ);
    let obs = s.observe();
    assert_eq!(active(&obs, "buoy.beacon").len(), 1, "{:?}", obs.heard);
    assert!(active(&obs, "recorder.beacon").is_empty());

    // A buoy 20 m south of the B recorder is heard there, with a bearing,
    // before and after the recovery.
    let mut s = dive_at(
        5,
        OVER_B,
        90.0,
        &[(
            "recorders",
            "(test_sector: (recorders: [(x: 300.0, y: 350.0, z: 3092.0), (x: 335.0, y: 300.0, z: 3149.0), (x: 384.0, y: 128.0, z: 3182.0)], buoy: Some((x: 300.0, y: 330.0, z: 3087.0))))",
        )],
    );
    s.step(6 * HZ);
    assert_eq!(active(&s.observe(), "buoy.beacon").len(), 1);
    s.act(arm());
    s.step(1);
    s.act(still());
    s.step(WORK_TICKS + 6 * HZ);
    let obs = s.observe();
    let buoy = active(&obs, "buoy.beacon");
    assert_eq!(buoy.len(), 1, "{:?}", obs.heard);
    assert!(bearing_off(&buoy[0], 180.0) <= 15.0, "{:?}", buoy[0]);
    assert!(!cargo(&s).at_buoy);

    // Mid C-D tunnel: 80 m and more from every recorder, far from the buoy.
    let mut s = dive_at(5, [355.0, 220.0, 3152.0], 0.0, &[]);
    s.step(10 * HZ);
    let obs = s.observe();
    assert!(
        obs.heard
            .iter()
            .flat_map(|h| h.active.iter().chain(h.recent.iter()))
            .all(|c| !c.signature_id.ends_with(".beacon")),
        "{:?}",
        obs.heard
    );
}

#[test]
fn fair_observations_never_say_where_recorders_are_the_oracle_does() {
    let mut s = dive_at(6, OVER_B, 0.0, &[]);
    s.step(5 * HZ);
    let fair = serde_json::to_value(s.observe()).expect("json");
    let mut keys = BTreeSet::new();
    collect_keys(&fair, &mut keys);
    for leak in ["recorders", "buoy", "x_m", "y_m", "z_m", "being_recovered"] {
        assert!(!keys.contains(leak), "fair has {leak:?}");
    }
    for shown in [
        "cargo",
        "recorders_aboard",
        "recorders_total",
        "in_reach",
        "arm",
    ] {
        assert!(keys.contains(shown), "fair lacks {shown:?}");
    }
    let o = oracle(&s);
    let truth: Vec<[f32; 3]> = o.recorders.iter().map(|r| [r.x_m, r.y_m, r.z_m]).collect();
    assert_eq!(truth, [REC_B, REC_C, REC_D]);
    assert_eq!(
        o.recorders.iter().map(|r| r.index).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    let b = o.buoy.expect("buoy");
    assert_eq!([b.x_m, b.y_m, b.z_m], BUOY);
    assert_eq!(
        RecorderTuning::default().test_sector.recorders.len(),
        3,
        "the contract's three"
    );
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

// --- docking ----------------------------------------------------------------------

/// The buoy moved 5 m south of [`OVER_B`] and, for `cluster`, all three
/// recorders within reach of it.
fn near_buoy(cluster: bool) -> String {
    let recorders = if cluster {
        "[(x: 300.0, y: 350.0, z: 3092.0), (x: 303.0, y: 351.0, z: 3092.0), (x: 297.0, y: 351.0, z: 3092.0)]"
    } else {
        "[(x: 300.0, y: 350.0, z: 3092.0), (x: 335.0, y: 300.0, z: 3149.0), (x: 384.0, y: 128.0, z: 3182.0)]"
    };
    format!(
        "(exit_in_recorders: true, test_sector: (recorders: {recorders}, buoy: Some((x: 300.0, y: 345.0, z: 3087.0))))"
    )
}

/// Through the extraction screen to the debrief.
fn to_debrief(s: &mut AgentSession) -> Observation {
    for _ in 0..30 * HZ {
        if s.observe().screen != "dive" {
            break;
        }
        s.step(1);
    }
    assert_eq!(s.observe().screen, "extraction");
    s.act(UiCommand::Advance);
    s.step(2);
    let obs = s.observe();
    assert_eq!(obs.screen, "debrief");
    obs
}

/// The rules before Q326.
const OLD_RULES: (&str, &str) = ("recorders", "(exit_in_recorders: false)");

fn old_rules(recorders: &str) -> String {
    recorders.replace("exit_in_recorders: true", "exit_in_recorders: false")
}

/// Q302 (the lead's third dive: nothing refills the air, and the buoy did
/// nothing for a sub with no recorder aboard).
#[test]
fn with_no_recorder_the_buoy_takes_the_sub_up_once_the_arm_hooks_the_line() {
    let mut s = dive_at(7, [100.0, 250.0, 3033.0], 0.0, &[OLD_RULES]);
    // Sitting beside the buoy does nothing by itself.
    s.step(10 * HZ);
    let c = cargo(&s);
    assert!(
        c.at_buoy && !c.dock_ready && c.docking_pct.is_none(),
        "{c:?}"
    );
    assert_eq!(s.observe().screen, "dive");
    assert!(s.observe().debrief.is_none());
    // The arm hooks the line, and the dock counts.
    s.act(arm());
    s.step(1);
    s.act(still());
    let c = cargo(&s);
    assert!(c.dock_ready && c.recorders_aboard == 0, "{c:?}");
    assert_eq!(c.arm, ArmLamp::Idle, "hooking is not a miss");
    let obs = to_debrief(&mut s);
    let r = obs.debrief.expect("report");
    assert_eq!(r.outcome, DiveOutcome::Extracted);
    assert_eq!((r.recorders_recovered, r.recorders_total), (0, 3));
    assert!(!r.success, "alive, and the contract stands");
    let text = GameText::default().debrief;
    let model = obs.ui.expect("ui");
    assert_eq!(model.title, text.partial_title);
    assert_eq!(model.body[0], text.partial_line);
}

#[test]
fn one_recorder_docked_is_a_partial_extraction() {
    let buoy = old_rules(&near_buoy(false));
    let mut s = dive_at(8, OVER_B, 0.0, &[("recorders", buoy.as_str())]);
    s.step(HZ);
    assert!(cargo(&s).at_buoy);
    s.act(arm());
    s.step(1);
    s.act(still());
    s.step(WORK_TICKS);
    assert_eq!(cargo(&s).recorders_aboard, 1);
    // Q242: part of the contract does not dock by itself, however long the
    // hull sits beside the buoy.
    s.step(3 * DOCK_TICKS);
    let c = cargo(&s);
    assert!(
        c.at_buoy && !c.dock_ready && c.docking_pct.is_none(),
        "{c:?}"
    );
    assert_eq!(s.observe().screen, "dive");
    // The arm hooks the buoy's line (no recorder is in reach any more).
    s.act(arm());
    s.step(1);
    s.act(still());
    let c = cargo(&s);
    assert!(c.dock_ready && !c.in_reach, "{c:?}");
    assert_eq!(c.arm, ArmLamp::Idle, "hooking is not a miss");
    s.step(DOCK_TICKS / 2);
    let c = cargo(&s);
    assert!(
        c.docking_pct.is_some_and(|p| (40..=60).contains(&p)),
        "{c:?}"
    );
    assert_eq!(s.observe().screen, "dive");
    let obs = to_debrief(&mut s);
    let r = obs.debrief.expect("report");
    assert_eq!(r.outcome, DiveOutcome::Extracted);
    assert_eq!((r.recorders_recovered, r.recorders_total), (1, 3));
    assert!(!r.success);
    let text = GameText::default().debrief;
    let model = obs.ui.expect("ui");
    assert_eq!(model.title, text.partial_title);
    assert_eq!(model.body[0], text.partial_line);
    assert!(model.body.iter().any(|l| l.contains("1 / 3")), "{model:?}");
}

/// Three recoveries in a row at the buoy, then the dock. Returns the session
/// on the debrief.
fn three_and_dock(seed: u64) -> AgentSession {
    let buoy = near_buoy(true);
    let mut s = dive_at(seed, OVER_B, 0.0, &[("recorders", buoy.as_str())]);
    s.step(HZ);
    for n in 1..=3 {
        s.act(arm());
        s.step(1);
        s.act(still());
        s.step(WORK_TICKS);
        assert_eq!(cargo(&s).recorders_aboard, n);
        assert_eq!(s.observe().screen, "dive", "no docking while the arm works");
    }
    s
}

#[test]
fn all_three_docked_is_a_success() {
    let mut s = three_and_dock(9);
    let obs = to_debrief(&mut s);
    let r = obs.debrief.expect("report");
    assert_eq!(r.outcome, DiveOutcome::Extracted);
    assert_eq!((r.recorders_recovered, r.recorders_total), (3, 3));
    assert!(r.success);
    let text = GameText::default().debrief;
    let model = obs.ui.expect("ui");
    assert_eq!(model.title, text.extracted_title);
    assert_eq!(model.body[0], text.extracted_line);
    assert!(model.body.iter().any(|l| l.contains("3 / 3")), "{model:?}");
}

#[test]
fn moving_at_the_buoy_does_not_dock() {
    let buoy = old_rules(&near_buoy(false));
    let mut s = dive_at(10, OVER_B, 0.0, &[("recorders", buoy.as_str())]);
    s.step(HZ);
    s.act(arm());
    s.step(1);
    s.act(still());
    s.step(WORK_TICKS);
    // Spinning on the spot is fine (speed is the hull's), but backing away
    // leaves the dock and starts the count again.
    s.act(PilotCommand {
        throttle: -0.6,
        ..Default::default()
    });
    s.step(DOCK_TICKS + 3 * HZ);
    let c = cargo(&s);
    assert_eq!(s.observe().screen, "dive", "{c:?}");
}

/// Q313: Moss says "bringing you up" when the dock begins, so air that runs
/// out before it holds does not end the dive; with the dock broken it does.
/// The air here lasts 3.5 s of the 5 s dock.
#[test]
fn a_dock_that_has_begun_saves_a_pilot_whose_air_runs_out() {
    const AIR: &str = "(o2_use_pct_per_min: 1700.0)";
    let start = || {
        let at_buoy = [100.0, 250.0, 3033.0];
        let mut s = dive_at(12, at_buoy, 0.0, &[("resources", AIR), OLD_RULES]);
        s.act(arm());
        s.step(1);
        s.act(still());
        assert!(cargo(&s).dock_ready);
        s
    };
    let air_out = |s: &mut AgentSession| {
        s.step(4 * HZ);
        let obs = s.observe();
        assert_eq!(obs.hud.as_ref().expect("hud").o2_pct, 0.0);
        assert!(obs.dive_end.is_none(), "the dock holds the end off");
        assert!(cargo(s).docking_pct.is_some());
    };

    // Still at the buoy: up, alive.
    let mut s = start();
    air_out(&mut s);
    let r = to_debrief(&mut s).debrief.expect("report");
    assert_eq!(r.outcome, DiveOutcome::Extracted);
    assert_eq!(r.cause, None);
    replay_through_binary(&s, "dock_without_air");

    // Driving off breaks the dock, and the dive ends then.
    let mut s = start();
    air_out(&mut s);
    s.act(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    for _ in 0..HZ {
        if s.observe().dive_end.is_some() {
            break;
        }
        s.step(1);
    }
    let end = s.observe().dive_end.expect("the dock broke");
    assert_eq!(end.cause, DiveEndCause::O2Exhausted);

    // Not docking: the air ends the dive on its tick, as ever.
    let mut s = dive_at(
        12,
        [100.0, 250.0, 3033.0],
        0.0,
        &[("resources", AIR), OLD_RULES],
    );
    s.step(4 * HZ);
    let end = s.observe().dive_end.expect("no dock, no grace");
    assert_eq!(end.cause, DiveEndCause::O2Exhausted);
}

// --- the bottle of air (Q326) ----------------------------------------------------

/// The air falls 6 % a second: the bottle can be called after 5 s, there are
/// 16 s in all, and the bottle is worth 8, which it gives in two.
const FAST_AIR: (&str, &str) = (
    "resources",
    "(o2_use_pct_per_min: 360.0, o2_refill_pct_per_min: 1500.0)",
);
/// ... and the drone goes in at once: called where the dive began, it is there
/// after 2 s.
const FAST_DRONE: (&str, &str) = (
    "recorders",
    "(exit_in_recorders: true, drone: (launch_s: 2.0))",
);
const AT_BUOY: [f32; 3] = [100.0, 250.0, 3033.0];

fn o2(s: &AgentSession) -> f32 {
    s.observe().hud.expect("hud").o2_pct
}

fn press(s: &mut AgentSession, action: PilotAction) {
    s.act(PilotCommand {
        actions: vec![action],
        ..Default::default()
    });
    s.step(1);
    s.act(still());
}

/// There is no buoy where the buoy will hang, and one bottle of air: called
/// for, brought, taken with the arm. After that the air ends the dive.
#[test]
fn the_surface_sends_air_once_and_takes_nobody_up_without_the_contract() {
    let mut s = dive_at(21, AT_BUOY, 0.0, &[FAST_AIR, FAST_DRONE]);
    s.step(HZ);
    let c = cargo(&s);
    assert!(!c.at_buoy && !c.air_callable, "{c:?}");
    assert_eq!(c.air, AirLamp::Ready);
    // A nearly full sub cannot waste it.
    press(&mut s, PilotAction::CallAir);
    assert_eq!(cargo(&s).air, AirLamp::Ready);
    press(&mut s, PilotAction::Manipulator);
    assert_eq!(cargo(&s).arm, ArmLamp::NothingInReach);
    s.step(5 * HZ);
    let c = cargo(&s);
    assert!(c.air_callable && !c.at_buoy && !c.dock_ready, "{c:?}");

    press(&mut s, PilotAction::CallAir);
    let c = cargo(&s);
    assert_eq!((c.air, c.air_eta_s), (AirLamp::Coming, Some(2)), "{c:?}");
    assert!(active(&s.observe(), "drone.motor").is_empty());
    s.step(2 * HZ);
    let c = cargo(&s);
    assert_eq!(c.air, AirLamp::Waiting);
    assert!(c.air_in_reach && c.air_eta_s.is_none(), "{c:?}");
    // Its idle is heard, and is not the pilot's own.
    s.step(2 * HZ);
    let idle = active(&s.observe(), "drone.motor");
    assert!(idle.iter().any(|c| !c.is_self), "{:?}", s.observe().heard);

    press(&mut s, PilotAction::Manipulator);
    s.step(WORK_TICKS - 2);
    assert_eq!(cargo(&s).arm, ArmLamp::Working);
    let before = o2(&s);
    s.step(1);
    let c = cargo(&s);
    assert_eq!((c.air, c.arm), (AirLamp::Spent, ArmLamp::AirAboard));
    // Q355: not at a stroke; half of it after half the time.
    assert_eq!(c.air_flow_s, Some(2), "{c:?}");
    assert!((o2(&s) - before).abs() < 1.0, "{before} to {}", o2(&s));
    s.step(HZ);
    let half = o2(&s) - before;
    assert!((half - 19.0).abs() < 1.5, "{half} in a second");
    assert_eq!(cargo(&s).air_flow_s, Some(1));
    s.step(HZ);
    let all = o2(&s) - before;
    assert!((all - 38.0).abs() < 1.5, "{all} in two");
    assert_eq!(cargo(&s).air_flow_s, None);
    assert_eq!(recovered(&s), [false, false, false]);

    // No second one, no lift, and the air ends the dive.
    press(&mut s, PilotAction::CallAir);
    assert_eq!(cargo(&s).air, AirLamp::Spent);
    s.step(12 * HZ);
    let end = s.observe().dive_end.expect("out of air for good");
    assert_eq!(end.cause, DiveEndCause::O2Exhausted);
    replay_through_binary(&s, "bottle");
}

/// The gauge at zero does not kill a pilot whose arm is on the bottle, as
/// with a dock that has begun (Q313); letting go of it does.
#[test]
fn the_air_holds_while_the_arm_is_on_the_bottle() {
    let start = || {
        let mut s = dive_at(22, AT_BUOY, 0.0, &[FAST_AIR, FAST_DRONE]);
        s.step(12 * HZ);
        press(&mut s, PilotAction::CallAir);
        s.step(3 * HZ);
        press(&mut s, PilotAction::Manipulator);
        s.step(2 * HZ);
        assert_eq!(o2(&s), 0.0);
        assert_eq!(cargo(&s).arm, ArmLamp::Working);
        assert!(s.observe().dive_end.is_none(), "held");
        s
    };
    let mut s = start();
    s.step(HZ);
    assert_eq!(cargo(&s).air, AirLamp::Spent);
    s.step(2 * HZ);
    assert!(s.observe().dive_end.is_none() && o2(&s) > 30.0);

    let mut s = start();
    s.act(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    s.step(2);
    let end = s.observe().dive_end.expect("nothing to breathe");
    assert_eq!(end.cause, DiveEndCause::O2Exhausted);
}

// --- determinism and replay ------------------------------------------------------

#[test]
fn a_recovery_and_extraction_is_deterministic_and_replays() {
    let run = |seed| {
        let mut s = three_and_dock(seed);
        let obs = to_debrief(&mut s);
        assert!(obs.debrief.expect("report").success);
        s.step(HZ);
        s
    };
    let (a, b) = (run(11), run(11));
    assert_eq!(a.checkpoints(), b.checkpoints(), "same commands, same run");
    assert_eq!(a.checksum(), b.checksum());
    replay_through_binary(&a, "dock");
}

fn replay_through_binary(s: &AgentSession, name: &str) {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("recorders");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join(format!("{name}.pingrec"));
    s.save_replay(&path).expect("save");
    let rec = PingRec::load(&path).expect("load");
    assert!(
        rec.header.tunables.contains_key("recorders"),
        "recorders.ron is recorded"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--headless", "cpu", "--replay"])
        .arg(&path)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn pinger");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("replay ok"), "{stdout}");
    assert!(
        stdout.contains(&format!("checksum={}", s.checksum())),
        "{stdout}"
    );
}

// --- the full dive ------------------------------------------------------------------

/// A scripted pilot that steers by the oracle's true position along the
/// oracle's nav graph. Only its `PilotCommand`s reach the game.
struct OraclePilot {
    nav: OracleNav,
    /// What happened on the way (impacts, retries), for the report.
    log: Vec<String>,
    /// Impacts counted so far (the fair impact readout).
    impacts: u32,
}

/// What a leg ends with.
#[derive(Clone, Copy, PartialEq)]
enum Arrive {
    /// Passing a nav node: loose.
    Pass,
    /// The leg's goal: close, and slowed down.
    Stop,
}

fn wrap_deg(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

impl OraclePilot {
    fn new(s: &AgentSession) -> Self {
        let nav = sub_nav(s).expect("a dive's nav graph");
        assert!(!nav.nodes.is_empty());
        Self {
            nav,
            log: Vec::new(),
            impacts: 0,
        }
    }

    fn vessel(s: &AgentSession) -> OracleVessel {
        oracle(s).vessel.expect("the sub")
    }

    /// The nav node nearest `p` (depth weighted: levels matter more).
    fn nearest(&self, p: [f32; 3]) -> usize {
        let d = |i: usize| {
            let n = &self.nav.nodes[i];
            let dz = (n.z_m - p[2]) * 2.0;
            (n.x_m - p[0]).powi(2) + (n.y_m - p[1]).powi(2) + dz * dz
        };
        (0..self.nav.nodes.len())
            .min_by(|&a, &b| d(a).total_cmp(&d(b)))
            .expect("nodes")
    }

    /// Node ids from `a` to `b` along the shortest path (Dijkstra).
    fn path(&self, a: usize, b: usize) -> Vec<usize> {
        let n = self.nav.nodes.len();
        let mut dist = vec![f32::INFINITY; n];
        let mut prev = vec![usize::MAX; n];
        let mut done = vec![false; n];
        dist[a] = 0.0;
        while let Some(u) = (0..n)
            .filter(|&i| !done[i] && dist[i].is_finite())
            .min_by(|&x, &y| dist[x].total_cmp(&dist[y]))
        {
            done[u] = true;
            if u == b {
                break;
            }
            for e in &self.nav.edges {
                let (x, y) = (e.a as usize, e.b as usize);
                let v = if x == u {
                    y
                } else if y == u {
                    x
                } else {
                    continue;
                };
                let alt = dist[u] + e.length_m.max(0.1);
                if alt < dist[v] {
                    dist[v] = alt;
                    prev[v] = u;
                }
            }
        }
        assert!(dist[b].is_finite(), "no path {a} -> {b}");
        let mut out = vec![b];
        while *out.last().expect("path") != a {
            out.push(prev[*out.last().expect("path")]);
        }
        out.reverse();
        out
    }

    fn node(&self, i: usize) -> [f32; 3] {
        let n = &self.nav.nodes[i];
        [n.x_m, n.y_m, n.z_m]
    }

    /// Fly from where the sub is to `goal` over the nav graph, stopping
    /// there.
    fn go(&mut self, s: &mut AgentSession, goal: [f32; 3], what: &str) {
        let v = Self::vessel(s);
        let here = [v.x_m, v.y_m, v.z_m];
        let ids = self.path(self.nearest(here), self.nearest(goal));
        let mut legs: Vec<([f32; 3], Arrive)> =
            ids.iter().map(|&i| (self.node(i), Arrive::Pass)).collect();
        // Skip a first node behind the sub when the second is nearer.
        if legs.len() >= 2 && dist(here, legs[1].0) < dist(legs[0].0, legs[1].0) {
            legs.remove(0);
        }
        legs.push((goal, Arrive::Stop));
        let mut from = here;
        for (to, arrive) in legs {
            self.leg(s, from, to, arrive, what);
            from = to;
        }
    }

    /// One straight leg `from` → `to`: heading by yaw, speed by throttle,
    /// depth by the trim lever (interpolated along the leg).
    fn leg(
        &mut self,
        s: &mut AgentSession,
        from: [f32; 3],
        to: [f32; 3],
        arrive: Arrive,
        what: &str,
    ) {
        const STEP: u64 = 6;
        let leg_h = hdist(from, to).max(0.1);
        let (arrive_h, arrive_z) = match arrive {
            Arrive::Pass => (4.0, 3.0),
            Arrive::Stop => (2.0, 1.2),
        };
        let mut best = f32::INFINITY;
        let mut since_best = 0u64;
        let mut trim = TrimSetting::Neutral;
        for _ in 0..(600 * HZ / STEP) {
            let v = Self::vessel(s);
            let here = [v.x_m, v.y_m, v.z_m];
            let h = hdist(here, to);
            // Depth target: along the leg by horizontal progress.
            let t = (1.0 - h / leg_h).clamp(0.0, 1.0);
            let z_goal = if h < 6.0 {
                to[2]
            } else {
                from[2] + (to[2] - from[2]) * t
            };
            let dz_now = to[2] - v.z_m;
            let speed = v.vx_mps.hypot(v.vy_mps);
            if h < arrive_h && dz_now.abs() < arrive_z && (arrive == Arrive::Pass || speed < 0.15) {
                return;
            }
            let d3 = dist(here, to);
            if d3 + 0.5 < best {
                best = d3;
                since_best = 0;
            } else {
                since_best += STEP;
            }
            if since_best > 40 * HZ {
                panic!(
                    "stuck on the way to {what} ({to:?}) at {here:?}, tick {}; log {:?}",
                    s.tick(),
                    self.log
                );
            }
            // Trim on the predicted depth.
            let err = z_goal - (v.z_m + v.vz_mps * 1.5);
            let want = if err > 0.8 {
                TrimSetting::Negative
            } else if err < -0.8 {
                TrimSetting::Positive
            } else {
                TrimSetting::Neutral
            };
            if want != trim {
                trim = want;
            }
            // Heading and speed.
            let bearing = (to[0] - v.x_m).atan2(to[1] - v.y_m).to_degrees();
            let off = wrap_deg(bearing - v.heading_rad.to_degrees());
            let (fx, fy) = v.heading_rad.sin_cos();
            let fwd = v.vx_mps * fx + v.vy_mps * fy;
            let close = h < 1.0;
            let yaw = if close {
                0.0
            } else {
                (off / 25.0).clamp(-1.0, 1.0)
            };
            let depth_off = (z_goal - v.z_m).abs();
            let mut v_want = (0.3 * h).min(2.2);
            if depth_off > 2.0 {
                v_want *= (1.0 - (depth_off - 2.0) / 4.0).clamp(0.1, 1.0);
            }
            if off.abs() > 50.0 || close {
                v_want = 0.0;
            } else {
                v_want *= off.to_radians().cos();
            }
            let ff = (500.0 * v_want * v_want + 150.0 * v_want) / 4950.0;
            let throttle = (ff + 0.6 * (v_want - fwd)).clamp(-0.6, 0.75);
            s.act(PilotCommand {
                throttle,
                yaw,
                trim,
                scrubber: true,
                thrusters: true,
                ..Default::default()
            });
            s.step(STEP);
            let obs = s.observe();
            assert!(
                obs.dive_end.is_none(),
                "the dive ended on the way to {what}: {:?}; log {:?}",
                obs.dive_end,
                self.log
            );
            if let Some(i) = obs.impact.as_ref().filter(|i| i.count > self.impacts) {
                self.impacts = i.count;
                self.log.push(format!(
                    "t{} impact on the way to {what}: {:?}",
                    s.tick(),
                    i.last
                ));
            }
        }
        panic!("leg to {what} timed out");
    }

    /// Hold still (thrusters on, levers centred) until the hull settles.
    fn settle(s: &mut AgentSession) {
        for _ in 0..20 * HZ {
            let v = Self::vessel(s);
            if v.vx_mps.hypot(v.vy_mps) < 0.05 && v.vz_mps.abs() < 0.1 {
                return;
            }
            s.act(PilotCommand {
                scrubber: true,
                thrusters: true,
                ..Default::default()
            });
            s.step(6);
        }
    }

    /// Recover recorder `index`: fly above it, settle, work the arm.
    fn recover(&mut self, s: &mut AgentSession, index: usize) {
        for attempt in 0..3 {
            let r = oracle(s).recorders[index];
            let over = [r.x_m, r.y_m, r.z_m - 3.0];
            self.go(s, over, &format!("recorder {index}"));
            Self::settle(s);
            let c = cargo(s);
            assert!(c.in_reach, "recorder {index} in reach: {c:?}");
            let aboard = c.recorders_aboard;
            s.act(PilotCommand {
                scrubber: true,
                thrusters: true,
                actions: vec![PilotAction::Manipulator],
                ..Default::default()
            });
            s.step(1);
            s.act(PilotCommand {
                scrubber: true,
                thrusters: true,
                ..Default::default()
            });
            s.step(WORK_TICKS + 5);
            if oracle(s).recorders[index].recovered {
                assert_eq!(cargo(s).recorders_aboard, aboard + 1);
                return;
            }
            self.log
                .push(format!("recorder {index} attempt {attempt} failed"));
        }
        panic!("recorder {index} not recovered: {:?}", self.log);
    }

    /// Fly to the buoy and hold still there until the dive ends.
    fn dock(&mut self, s: &mut AgentSession) {
        let b = oracle(s).buoy.expect("a buoy");
        self.go(s, [b.x_m, b.y_m, b.z_m + 2.0], "the buoy");
        for _ in 0..30 * HZ / 6 {
            if s.observe().screen != "dive" {
                return;
            }
            s.act(PilotCommand {
                scrubber: true,
                thrusters: true,
                ..Default::default()
            });
            s.step(6);
        }
        panic!("did not dock: {:?}", cargo(s));
    }
}

/// The graph the harness routes on: the oracle's `sub_nav` (P4-11), every
/// link of the sector. (Its `nav` is the Listener's, which in a generated
/// sector leaves out the tunnels across a thermocline, Q86; the sub may
/// take them.)
fn sub_nav(s: &AgentSession) -> Option<OracleNav> {
    oracle(s).sub_nav
}

#[test]
fn the_oracle_gives_the_sub_every_link_of_a_generated_sector() {
    let mut cfg = config(23, &[]);
    cfg.tunables.insert(
        "dive".into(),
        "(sector: Generated(campaign: Some(42), index: 0, retries: 8))".into(),
    );
    let mut s = AgentSession::new(cfg).expect("session");
    enter_quick_dive(&mut s);
    let o = oracle(&s);
    let (nav, sub) = (o.nav.expect("nav"), o.sub_nav.expect("sub_nav"));
    // The generator's two graphs of the dive's sector, regenerated here.
    let layout = s.world().resource::<SectorLayout>();
    let SectorSource::Generated {
        campaign,
        index,
        attempt,
    } = layout.source
    else {
        panic!("a generated sector, got {:?}", layout.source);
    };
    let gen_cfg = s.world().resource::<Tuned<GenConfig>>();
    let gen_cfg = gen_cfg.for_sector(campaign, index);
    let sector = pinger_procgen::generate(attempt_seed(campaign, attempt), index, &gen_cfg)
        .expect("the dive's sector regenerates");
    assert_eq!(sub, oracle_nav(&sector.nav.nav_graph()));
    assert_eq!(nav, oracle_nav(&sector.nav.listener_nav_graph()));
    // Same nodes; the sub's links are a superset, here with the tunnels
    // across the thermocline that the Listener may not take.
    assert_eq!(sub.nodes, nav.nodes);
    assert!(nav.edges.iter().all(|e| sub.edges.contains(e)));
    assert!(
        sub.edges
            .iter()
            .any(|e| e.kind == "tunnel" && e.thermocline_crossings > 0 && !nav.edges.contains(e)),
        "campaign 42 has a tunnel across the thermocline"
    );
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn hdist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Title → briefing → dive → every recorder (nearest by path first) →
/// buoy → debrief → title.
fn full_dive(seed: u64, tunables: &[(&str, &str)]) -> AgentSession {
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
    let brief = s.observe();
    assert_eq!(brief.screen, "briefing");
    s.act(UiCommand::Select {
        id: "start_dive".into(),
    });
    s.step(2);
    assert_eq!(s.observe().screen, "dive");

    let mut pilot = OraclePilot::new(&s);
    let n = oracle(&s).recorders.len();
    assert_eq!(n, 3, "the contract's three recorders");
    let mut left: Vec<usize> = (0..n).collect();
    while !left.is_empty() {
        let v = OraclePilot::vessel(&s);
        let here = [v.x_m, v.y_m, v.z_m];
        let o = oracle(&s);
        let next = *left
            .iter()
            .min_by(|&&a, &&b| {
                let p = |i: usize| {
                    let r = &o.recorders[i];
                    dist(here, [r.x_m, r.y_m, r.z_m])
                };
                p(a).total_cmp(&p(b))
            })
            .expect("left");
        pilot.recover(&mut s, next);
        left.retain(|&i| i != next);
    }
    assert_eq!(cargo(&s).recorders_aboard, 3);
    pilot.dock(&mut s);
    let obs = to_debrief(&mut s);
    let r = obs.debrief.expect("report");
    assert_eq!(r.outcome, DiveOutcome::Extracted);
    assert_eq!((r.recorders_recovered, r.recorders_total), (3, 3));
    assert!(r.success, "{r:?}");
    assert!(r.hull_pct > 50.0, "{r:?}; {:?}", pilot.log);
    assert_eq!(
        obs.ui.expect("ui").title,
        GameText::default().debrief.extracted_title
    );
    s.act(UiCommand::Select { id: "title".into() });
    s.step(2);
    assert_eq!(s.observe().screen, "title");
    eprintln!(
        "full dive seed {seed}: {} ticks ({:.0} s game), hull {:.0} %, log {:?}",
        s.tick(),
        s.tick() as f64 / HZ as f64,
        r.hull_pct,
        pilot.log
    );
    s
}

#[test]
#[ignore = "a whole dive: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_full_dive_test_sector() {
    let s = full_dive(21, &[]);
    if let Some(path) = std::env::var_os("PINGER_FULL_DIVE_REC") {
        s.save_replay(&path).expect("save the replay");
    }
    replay_through_binary(&s, "full-dive-test-sector");
}

#[test]
#[ignore = "a whole dive: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_full_dive_generated_sector() {
    let s = full_dive(
        22,
        &[(
            "dive",
            "(sector: Generated(campaign: Some(42), index: 0, retries: 8))",
        )],
    );
    replay_through_binary(&s, "full-dive-generated");
}

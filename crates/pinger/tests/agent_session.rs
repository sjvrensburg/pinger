//! P2-14: the `AgentSession` API, driven only through session calls.
//!
//! The acceptance flight: from the spawn point in the P2-04 test sector's
//! chamber A (3040 m, facing north) the sub turns 90° to the east, comes right
//! a little more onto the ramp's bearing (116°), and flies down the ramp
//! toward chamber D until it is 20 m deeper, keeping clear of the floor with
//! the fathometer. It reads only the fair observation (compass, rate of turn,
//! depth, fathometer); the oracle is used for assertions only. CPU always;
//! the GPU twin is `#[ignore]`d (`PINGER_GPU_TESTS=1`).

use std::collections::BTreeSet;
use std::process::Command;

use pinger::agent::session::angle_between_deg;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger_agent_protocol::{
    Channel, GameEventKind, HudFrame, HullSide, ImpactSeverity, MacroAction, MacroStop,
    Observation, ObservationMsg, PilotAction, PilotCommand, PingKind, PingRec, SalientEvent,
    Severity, TrimSetting, UiCommand, WaitEvent, WarningKind,
};
use serde_json::Value;

const SPAWN_DEPTH_M: f32 = 3040.0;
/// Bearing of the ramp from chamber A toward chamber D, as a briefing gives it.
const RAMP_BEARING_DEG: f32 = 116.0;

fn session(mode: SessionMode, channel: Channel) -> AgentSession {
    let mut cfg = SessionConfig::new(mode, 7).with_channel(channel);
    // Parallel test binaries: keep each session on one core.
    cfg.wave_threads = Some(1);
    AgentSession::new(cfg).expect("session")
}

fn readout(s: &AgentSession) -> HudFrame {
    s.observe().hud.expect("in a dive")
}

fn heading(s: &AgentSession) -> f32 {
    f32::from(readout(s).heading_deg)
}

/// `UiCommand::Select { id: "dive" }`, then wait for the screen to change.
fn enter_dive(s: &mut AgentSession) {
    s.act(UiCommand::Select { id: "dive".into() });
    for _ in 0..5 {
        if s.observe().screen == "dive" {
            break;
        }
        let out = s
            .wait_until(WaitEvent::ScreenChanged, 1.0)
            .expect("wait_until");
        assert_eq!(out.result.stop, MacroStop::UntilMet, "{out:?}");
    }
    assert_eq!(s.observe().screen, "dive");
    assert!(s.observe().hud.is_some());
}

/// The test sector's dive starts under the buoy, whose beacon sounds from the
/// start (Q301): about 1.4 s in the hydrophone hears it, and a heard cue is
/// salient by default. Tests of other stops leave heard cues out of the set.
fn ignore_heard_cues(s: &mut AgentSession) {
    s.set_salient(
        SalientEvent::ALL
            .into_iter()
            .filter(|e| *e != SalientEvent::HeardCue)
            .collect(),
    );
}

fn signed_error(target: f32, heading: f32) -> f32 {
    let d = (target - heading).rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// Steer onto `target` (compass degrees) with a PD law on the compass (the
/// rate of turn read from its change every 0.1 s), keeping the other levers.
fn turn_to(s: &mut AgentSession, target: f32) {
    let mut last = heading(s);
    let mut rate: f32 = 0.0;
    for _ in 0..300 {
        let h = heading(s);
        let err = signed_error(target, h);
        if err.abs() <= 1.0 && rate.abs() < 0.5 {
            break;
        }
        let yaw = (err / 15.0 - rate / 10.0).clamp(-1.0, 1.0);
        s.act(PilotCommand { yaw, ..s.levers() });
        s.step(6);
        let now = heading(s);
        rate = signed_error(now, last) * 10.0;
        last = now;
    }
    s.act(PilotCommand {
        yaw: 0.0,
        ..s.levers()
    });
    s.step(30);
    let h = heading(s);
    assert!(angle_between_deg(h, target) <= 2.0, "{h} vs {target}");
}

/// Throttle and negative trim down the ramp until 20 m below the spawn depth;
/// neutral trim (holds depth) whenever the fathometer shows the floor within
/// 5 m. Returns the depth reached.
fn descend_20m(s: &mut AgentSession) -> f32 {
    let target = SPAWN_DEPTH_M + 20.0;
    s.act(PilotCommand {
        throttle: 0.8,
        trim: TrimSetting::Negative,
        ..s.levers()
    });
    for _ in 0..240 {
        let obs = s.observe();
        let v = obs.hud.expect("in a dive");
        if v.depth_m >= target {
            break;
        }
        let clearance = obs
            .fathometer
            .as_ref()
            .and_then(|f| f.trace.last())
            .and_then(|t| t.floor_m)
            .map(|floor| floor - v.depth_m);
        let trim = match clearance {
            Some(c) if c < 5.0 => TrimSetting::Neutral,
            _ => TrimSetting::Negative,
        };
        if s.levers().trim != trim {
            s.act(PilotCommand { trim, ..s.levers() });
        }
        let out = s
            .wait_until(
                WaitEvent::ArrivedAtDepth {
                    depth_m: target + 0.5,
                    tolerance_m: 0.5,
                },
                0.5,
            )
            .expect("wait_until");
        assert!(
            !out.events
                .iter()
                .any(|e| matches!(e.kind, GameEventKind::Impact { .. })),
            "hit something: {out:?}"
        );
    }
    // Stop: all stop, trim neutral (holds the depth reached).
    s.act(PilotCommand {
        throttle: 0.0,
        trim: TrimSetting::Neutral,
        ..s.levers()
    });
    s.step(1);
    readout(s).depth_m
}

fn fly_down_20m_and_turn_90(mode: SessionMode) -> AgentSession {
    let mut s = session(mode, Channel::Oracle);
    assert_eq!(s.tick(), 0);
    enter_dive(&mut s);
    let start = readout(&s);
    assert!((start.depth_m - SPAWN_DEPTH_M).abs() < 0.05);
    assert_eq!(start.heading_deg, 0);

    // Turn 90° to starboard.
    turn_to(&mut s, 90.0);
    let turned = readout(&s);
    assert!(
        angle_between_deg(f32::from(turned.heading_deg), 90.0) <= 2.0,
        "{}",
        turned.heading_deg
    );
    // On the spot: no throttle yet.
    assert!((turned.depth_m - start.depth_m).abs() < 0.1);

    // Onto the ramp and down.
    turn_to(&mut s, RAMP_BEARING_DEG);
    let depth = descend_20m(&mut s);
    assert!(depth >= start.depth_m + 20.0, "{depth}");
    let end = readout(&s);
    assert_eq!(end.trim, TrimSetting::Neutral);
    assert!(angle_between_deg(f32::from(end.heading_deg), RAMP_BEARING_DEG) <= 3.0);
    assert_eq!(end.hull_pct, 100.0, "no damage on the way");

    // The oracle agrees: 20 m down, out of chamber A into the ramp.
    let truth = s.oracle().and_then(|o| o.vessel).expect("oracle vessel");
    assert!(truth.z_m >= SPAWN_DEPTH_M + 20.0);
    let moved = ((truth.x_m - 110.0).powi(2) + (truth.y_m - 256.0).powi(2)).sqrt();
    assert!(moved > 45.0, "left the 45 m chamber: {moved}");
    s
}

#[test]
fn session_flies_down_20m_and_turns_90_cpu() {
    let s = fly_down_20m_and_turn_90(SessionMode::HeadlessCpu);
    assert!(s.observe().scope.is_some(), "the CPU backend has a scope");
}

#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_session_flies_down_20m_and_turns_90() {
    let s = fly_down_20m_and_turn_90(SessionMode::HeadlessGpu);
    let obs = s.observe();
    assert!(obs.scope.is_none(), "the GPU backend's scope is the screen");
    // The vessel model is the same on both backends: so is the flight.
    let cpu = fly_down_20m_and_turn_90(SessionMode::HeadlessCpu);
    assert_eq!(cpu.tick(), s.tick());
    assert_eq!(cpu.observe().hud, obs.hud);
}

#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_session_observes_screenshots() {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessGpu, 3);
    cfg.obs.screenshot = true;
    let mut s = AgentSession::new(cfg).expect("gpu session");
    enter_dive(&mut s);
    s.step(10);
    let obs = s.observe();
    let shot = obs.screenshot.expect("screenshot");
    assert_eq!((shot.width, shot.height), (960, 540));
    assert!(shot.tick + 2 >= obs.tick && shot.tick <= obs.tick);
    assert!(shot.png.starts_with(b"\x89PNG"));
}

// --- observe ----------------------------------------------------------------

/// The same script, observing (everything, oracle and PNG rasters included) or not.
fn scripted(observe: bool) -> (Vec<pinger_agent_protocol::Checkpoint>, Vec<ObservationMsg>) {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, 5).with_channel(Channel::Oracle);
    cfg.wave_threads = Some(1);
    cfg.obs.scope_png = true;
    let mut s = AgentSession::new(cfg).expect("session");
    let mut seen = Vec::new();
    let mut look = |s: &AgentSession| {
        if observe {
            let a = s.observe_msg();
            let b = s.observe_msg();
            assert_eq!(a, b, "observing twice gives the same");
            seen.push(a);
        }
    };
    look(&s);
    s.act(UiCommand::Select { id: "dive".into() });
    for i in 0..300u64 {
        if i == 30 {
            s.act(PilotCommand {
                throttle: 0.5,
                yaw: 0.3,
                trim: TrimSetting::Negative,
                ..Default::default()
            });
        }
        if i == 60 {
            s.ping_and_listen(PingKind::Sweep, None, 0.0).expect("ping");
        }
        look(&s);
        s.step(1);
    }
    look(&s);
    (s.checkpoints().to_vec(), seen)
}

#[test]
fn observe_never_mutates_state() {
    let (quiet, none) = scripted(false);
    let (watched, seen) = scripted(true);
    assert!(none.is_empty());
    assert_eq!(quiet.len(), 5, "checkpoints every 60 ticks");
    assert_eq!(quiet, watched, "observing changed the run");
    // It did see things: the dive, a scope with the ping's glow, the oracle.
    let last = seen.last().expect("observed");
    assert_eq!(last.screen, "dive");
    assert!(last.scope.as_ref().is_some_and(|f| f.png.is_some()));
    assert!(
        seen.iter().any(|o| o
            .scope
            .as_ref()
            .is_some_and(|f| f.green.iter().any(|&g| g > 0))),
        "the ping lit the scope"
    );
    assert!(last.oracle.as_ref().is_some_and(|o| o.vessel.is_some()));
}

// --- fair vs oracle -----------------------------------------------------------

fn keys(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                out.insert(k.clone());
                keys(v, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
        _ => {}
    }
}

fn observed_keys(obs: &ObservationMsg) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    keys(&serde_json::to_value(obs).expect("serialise"), &mut out);
    out
}

/// A dive with something in every part of the observation: motion, a ping
/// (scope glow, fathometer blips), a wall hit (impact) and an alarm.
fn eventful(channel: Channel) -> AgentSession {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, 7).with_channel(channel);
    cfg.wave_threads = Some(1);
    cfg.obs.recent_events_s = 60.0;
    let mut s = AgentSession::new(cfg).expect("session");
    enter_dive(&mut s);
    s.set_salient(Vec::new());
    s.ping_and_listen(PingKind::Sweep, None, 1.0).expect("ping");
    // Full ahead at the chamber's north wall until the first hit.
    let out = s
        .hold(
            PilotCommand {
                throttle: 1.0,
                ..Default::default()
            },
            40.0,
        )
        .expect("hold");
    assert_eq!(out.result.stop, MacroStop::Elapsed);
    s
}

/// Names that would leak world truth (positions, velocity vectors, the map,
/// hidden model state) and so must never appear in a fair observation.
const HIDDEN: [&str; 14] = [
    "oracle",
    "x_m",
    "y_m",
    "z_m",
    "vx_mps",
    "vy_mps",
    "vz_mps",
    "heading_rad",
    "ballast",
    "neutral_trim",
    "sector",
    "density_at_sub",
    "point",
    "normal",
];

#[test]
fn fair_observations_hold_no_hidden_fields_and_oracle_adds_them() {
    let fair = eventful(Channel::Fair).observe_msg();
    assert_eq!(fair.channel, Channel::Fair);
    assert!(fair.oracle.is_none());
    let k = observed_keys(&fair);
    for hidden in HIDDEN {
        assert!(
            !k.contains(hidden),
            "fair observation has {hidden:?}: {k:?}"
        );
    }
    // ... yet it is full of what the cockpit shows.
    for shown in [
        "hud",
        "depth_m",
        "heading_deg",
        "speed_mps",
        "systems",
        "hull_pct",
        "fathometer",
        "trace",
        "impact",
        "scope",
        "events",
    ] {
        assert!(k.contains(shown), "fair observation lacks {shown:?}: {k:?}");
    }

    let oracle = eventful(Channel::Oracle).observe_msg();
    assert_eq!(oracle.channel, Channel::Oracle);
    let k = observed_keys(&oracle);
    for key in [
        "oracle", "x_m", "y_m", "z_m", "vx_mps", "sector", "width_m", "ballast",
    ] {
        assert!(k.contains(key), "oracle observation lacks {key:?}: {k:?}");
    }
    // The same run underneath: the fair part is identical.
    assert_eq!(
        Observation {
            channel: Channel::Fair,
            ..oracle.fair.clone()
        },
        fair.fair
    );
    let truth = oracle.oracle.and_then(|o| o.vessel).expect("vessel");
    // The HUD rounds to gauge precision; the oracle does not.
    let hud = fair.fair.hud.expect("hud");
    assert!((truth.z_m - hud.depth_m).abs() <= 0.05 + 1e-3);
    assert_eq!(hud.depth_m, (hud.depth_m * 10.0).round() / 10.0);
    assert_eq!(hud.hull_pct, hud.hull_pct.round());
}

// --- macros -----------------------------------------------------------------------

#[test]
fn hold_into_a_wall_stops_at_the_impact() {
    let mut s = session(SessionMode::HeadlessCpu, Channel::Fair);
    enter_dive(&mut s);
    let start = s.tick();
    let ahead = PilotCommand {
        throttle: 1.0,
        ..Default::default()
    };
    let out = s.hold(ahead.clone(), 60.0).expect("hold");
    assert_eq!(out.result.stop, MacroStop::Salient, "{out:?}");
    let trigger = out.result.trigger.clone().expect("trigger");
    let GameEventKind::Impact {
        speed_mps,
        severity,
        side,
    } = trigger.kind
    else {
        panic!("not an impact: {trigger:?}")
    };
    assert_eq!(side, HullSide::Bow);
    assert_eq!(severity, ImpactSeverity::Damaging, "{speed_mps} m/s");
    assert!(out.result.ticks < 60 * 60, "stopped early");
    assert_eq!(s.tick(), start + out.result.ticks);
    assert_eq!(trigger.tick, s.tick(), "stopped on the tick of the hit");
    // Moss may remark on the bump on the same tick (Q286).
    assert!(out.events.contains(&trigger), "{:?}", out.events);
    let obs = s.observe();
    assert_eq!(
        obs.impact.and_then(|i| i.last).map(|l| l.tick),
        Some(trigger.tick)
    );
    assert!(obs.events.contains(&trigger), "recent events");
    let hud = obs.hud.expect("hud");
    assert!(hud.hull_pct < 100.0);
    assert!(
        hud.impact.is_some_and(|i| i.side == HullSide::Bow),
        "the impact lamp"
    );
    // The levers stay set after a hold.
    assert_eq!(s.levers(), ahead);

    // Without salient events the same hold runs its full time.
    let mut s = session(SessionMode::HeadlessCpu, Channel::Fair);
    enter_dive(&mut s);
    s.set_salient(Vec::new());
    let out = s.hold(ahead, 30.0).expect("hold");
    assert_eq!(out.result.stop, MacroStop::Elapsed);
    assert_eq!(out.result.ticks, 30 * 60);
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e.kind, GameEventKind::Impact { .. }))
    );
}

#[test]
fn wait_until_a_warning_and_salient_warnings() {
    // Scrubber off: the CO2 warning comes after 2 minutes (P2-06).
    let scrubber_off = PilotCommand {
        scrubber: false,
        ..Default::default()
    };
    let mut s = session(SessionMode::HeadlessCpu, Channel::Fair);
    ignore_heard_cues(&mut s);
    enter_dive(&mut s);
    s.act(scrubber_off.clone());
    let start = s.tick();
    let out = s.wait_until(WaitEvent::WarningRaised, 600.0).expect("wait");
    assert_eq!(out.result.stop, MacroStop::UntilMet, "{out:?}");
    let trigger = out.result.trigger.expect("trigger");
    let GameEventKind::Warning { id, severity, .. } = &trigger.kind else {
        panic!("{trigger:?}")
    };
    assert_eq!((id.as_str(), *severity), ("co2_warning", Severity::Warning));
    let secs = (s.tick() - start) as f32 / 60.0;
    assert!((100.0..140.0).contains(&secs), "{secs} s");
    // The cockpit shows it.
    let hud = readout(&s);
    assert_eq!(hud.warnings.len(), 1, "{:?}", hud.warnings);
    assert_eq!(
        (hud.warnings[0].kind, hud.warnings[0].severity),
        (WarningKind::Co2, Severity::Warning)
    );
    assert!(hud.co2_pct >= 2.0);

    // A hold stops at the same warning (warnings are salient by default) ...
    let mut s = session(SessionMode::HeadlessCpu, Channel::Fair);
    ignore_heard_cues(&mut s);
    enter_dive(&mut s);
    let out = s.hold(scrubber_off.clone(), 600.0).expect("hold");
    assert_eq!(out.result.stop, MacroStop::Salient);
    assert_eq!(out.result.trigger.map(|t| t.tick), Some(trigger.tick));
    // ... unless the salient set leaves warnings out.
    let mut s = session(SessionMode::HeadlessCpu, Channel::Fair);
    enter_dive(&mut s);
    s.set_salient(vec![SalientEvent::Impact]);
    let out = s.hold(scrubber_off, 150.0).expect("hold");
    assert_eq!(out.result.stop, MacroStop::Elapsed);
    assert!(out.events.iter().any(|e| e.tick == trigger.tick));
}

#[test]
fn state_conditions_ping_faded_and_bad_arguments() {
    let mut s = session(SessionMode::HeadlessCpu, Channel::Fair);
    ignore_heard_cues(&mut s);
    // Nothing pinged: faded at once, no time passes.
    let out = s.wait_until(WaitEvent::PingFaded, 5.0).expect("wait");
    assert_eq!(
        (out.result.stop, out.result.ticks),
        (MacroStop::UntilMet, 0)
    );
    enter_dive(&mut s);
    // The long range (dives start on the close view, Q288, where the
    // passive sweep's faint glow fills the picture near the sub).
    s.act(PilotCommand {
        actions: vec![PilotAction::ScopeRange],
        ..Default::default()
    });
    s.step(1);
    s.act(PilotCommand::default());
    // Already at the depth: met at once.
    let out = s
        .wait_until(
            WaitEvent::ArrivedAtDepth {
                depth_m: SPAWN_DEPTH_M,
                tolerance_m: 0.5,
            },
            5.0,
        )
        .expect("wait");
    assert_eq!(
        (out.result.stop, out.result.ticks),
        (MacroStop::UntilMet, 0)
    );
    // Timeout just waits.
    let t = s.tick();
    let out = s.wait_until(WaitEvent::Timeout, 0.5).expect("wait");
    assert_eq!(
        (out.result.stop, out.result.ticks),
        (MacroStop::Elapsed, 30)
    );
    assert_eq!(s.tick(), t + 30);

    // A Sweep lights the scope; its returns fade after the front has left
    // the 220 m scope (≈ 2.4 s at 90 m/s) and the longest glow is over.
    let out = s
        .run_macro(&MacroAction::PingAndListen {
            ping: PingKind::Sweep,
            aim_deg: None,
            seconds: 1.0,
        })
        .expect("ping");
    assert_eq!(
        (out.result.stop, out.result.ticks),
        (MacroStop::Elapsed, 60)
    );
    let lit = |s: &AgentSession| {
        s.observe()
            .scope
            .expect("scope")
            .green
            .iter()
            .filter(|&&g| g > 0)
            .count()
    };
    assert!(lit(&s) > 0, "the sweep shows");
    let out = s.wait_until(WaitEvent::PingFaded, 20.0).expect("wait");
    assert_eq!(out.result.stop, MacroStop::UntilMet);
    let since_ping = (60 + out.result.ticks) as f32 / 60.0;
    assert!((3.0..8.0).contains(&since_ping), "{since_ping} s");
    assert_eq!(lit(&s), 0, "faded from the scope");

    // Arguments.
    assert!(s.hold(PilotCommand::default(), f32::NAN).is_err());
    assert!(s.wait_until(WaitEvent::Timeout, -1.0).is_err());
}

// --- replays, notes, reset, tunables ----------------------------------------------

#[test]
fn save_replay_then_replay_reproduces_the_checksums() {
    let mut s = session(SessionMode::HeadlessCpu, Channel::Oracle);
    ignore_heard_cues(&mut s);
    enter_dive(&mut s);
    s.note("diving");
    s.hold(
        PilotCommand {
            throttle: 0.6,
            yaw: -0.4,
            trim: TrimSetting::Negative,
            ..Default::default()
        },
        4.0,
    )
    .expect("hold");
    s.ping_and_listen(PingKind::Sweep, Some(30.0), 2.0)
        .expect("ping");
    s.note("heard the wall");
    s.step(77);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("agent-session");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("session.pingrec");
    s.save_replay(&path).expect("save");

    let rec = PingRec::load(&path).expect("load");
    assert_eq!(rec.header.channel, "oracle");
    assert_eq!(rec.header.seed, 7);
    assert_eq!(rec.header.backend, "headless-cpu");
    assert_eq!(rec.notes.len(), 2);
    assert_eq!(rec.notes[1].text, "heard the wall");
    assert_eq!(rec.checkpoints, s.checkpoints());
    assert!(rec.checkpoints.len() >= 6);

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
    assert!(stdout.contains(&format!("ticks={}", s.tick())), "{stdout}");
    assert!(
        stdout.contains(&format!("checksum={}", s.checksum())),
        "{stdout}"
    );
}

#[test]
fn reset_starts_the_same_run_again_and_tunables_apply() {
    let mut s = session(SessionMode::HeadlessCpu, Channel::Fair);
    enter_dive(&mut s);
    s.note("first");
    s.step(120);
    let first = s.checkpoints().to_vec();
    s.reset().expect("reset");
    assert_eq!(s.tick(), 0);
    assert!(s.notes().is_empty());
    assert_eq!(s.observe().screen, "boot");
    enter_dive(&mut s);
    s.step(120);
    assert_eq!(s.checkpoints(), first);

    // Overrides land in the run (and its replay header and checksum).
    let mut cfg = s.config().clone();
    cfg.tunables.insert(
        "wave".into(),
        "(sound_speed_mps: 120.0, courant: 0.8)".into(),
    );
    s.reset_with(cfg.clone()).expect("reset");
    enter_dive(&mut s);
    s.step(120);
    assert_ne!(s.checkpoints(), first);
    assert!(s.recording().header.tunables["wave"].contains("120.0"));
    cfg.tunables
        .insert("wave".into(), "(sound_speed_mps: 9999.0)".into());
    assert!(s.reset_with(cfg).is_err(), "invalid tunables are refused");
    assert!(s.tick() > 0, "the old game is kept");
}

/// P3-12: the dive's start is a tunable (`dive.ron`), so a scripted
/// encounter that starts the sub elsewhere is set up by a reset's tunables
/// and carried in the replay header.
#[test]
fn the_dive_start_is_a_tunable() {
    let mut s = session(SessionMode::HeadlessCpu, Channel::Oracle);
    enter_dive(&mut s);
    let v = s.oracle().and_then(|o| o.vessel).expect("oracle vessel");
    assert_eq!(
        (v.x_m, v.y_m, v.z_m),
        (110.0, 256.0, SPAWN_DEPTH_M),
        "default: A's centre"
    );
    assert_eq!(heading(&s), 0.0, "facing north");

    let mut cfg = s.config().clone();
    cfg.tunables.insert(
        "dive".into(),
        "(start: Some((at: (x: 285.0, y: 350.0, z: 3085.0), heading_deg: 120.0)))".into(),
    );
    s.reset_with(cfg.clone()).expect("reset");
    enter_dive(&mut s);
    let v = s.oracle().and_then(|o| o.vessel).expect("oracle vessel");
    assert!(
        (v.x_m - 285.0).abs() < 0.01
            && (v.y_m - 350.0).abs() < 0.01
            && (v.z_m - 3085.0).abs() < 0.05,
        "{v:?}"
    );
    assert_eq!(heading(&s), 120.0);
    assert!(s.recording().header.tunables["dive"].contains("285.0"));

    cfg.tunables.insert(
        "dive".into(),
        "(start: Some((at: (x: NaN, y: 0.0, z: 0.0))))".into(),
    );
    assert!(s.reset_with(cfg).is_err(), "a non-finite start is refused");
}

/// P2-17 through the session: a refused ping shows up in the fair `sonar`
/// readout (when and which kind, never the charge), the gauge is in the HUD,
/// and the exact charge is oracle-only.
#[test]
fn refused_pings_and_the_capacitor_in_observations() {
    for channel in [Channel::Fair, Channel::Oracle] {
        let mut s = session(SessionMode::HeadlessCpu, channel);
        enter_dive(&mut s);
        let sweep = |s: &mut AgentSession| {
            s.act(PilotCommand {
                actions: vec![pinger_agent_protocol::PilotAction::Ping {
                    kind: PingKind::Sweep,
                    aim_deg: None,
                }],
                ..Default::default()
            });
            s.step(1);
        };
        sweep(&mut s); // a full capacitor: fires
        sweep(&mut s); // and again: 0.2 of a charge left
        sweep(&mut s); // not enough: refused
        let obs = s.observe_msg();
        let sonar = obs.sonar.expect("sonar readout in a dive");
        assert_eq!(sonar.refused_count, 1);
        let refused = sonar.last_refused.expect("one refusal");
        assert_eq!(refused.kind, PingKind::Sweep);
        assert_eq!(refused.tick, s.tick());
        let gauge = obs.hud.as_ref().and_then(|h| h.sonar).expect("gauge");
        assert!(!gauge.ready.sweep && gauge.lit < gauge.segments);

        let keys = observed_keys(&obs);
        let hidden = ["charge", "cycle_factor"];
        match channel {
            Channel::Fair => {
                assert!(obs.oracle.is_none());
                for k in hidden {
                    assert!(!keys.contains(k), "fair observation leaks {k}");
                }
            }
            Channel::Oracle => {
                let o = obs.oracle.and_then(|o| o.sonar).expect("oracle sonar");
                assert!((0.15..0.25).contains(&o.charge), "charge {}", o.charge);
                assert!((0.8..=1.2).contains(&o.cycle_factor));
            }
        }
    }
}

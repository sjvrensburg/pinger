//! Q256: the scope's range switch, driven headlessly through commands.
//!
//! * `PilotAction::ScopeRange` flips the scope between the long range and
//!   the close view, and the gauges say which (`HudFrame.scope_range_m`);
//! * the `scope` observation covers the range in force, at the same size:
//!   the close view is the same water, finer;
//! * every dive starts on the close view (`crt.ron` `start_close`, Q288);
//! * the switch is an instrument: it does not stop the manipulator arm;
//! * it is hashed state changed only by commands: runs agree, and a run
//!   left on the long range differs from one that never touched it.

use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::crt::CrtTuning;
use pinger_agent_protocol::{
    ArmLamp, Channel, PilotAction, PilotCommand, PingKind, ScopeFrame, UiCommand,
};

const HZ: u64 = 60;
/// Above the B recorder (5 m), in B.
const OVER_B: &str = "(start: Some((at: (x: 300.0, y: 350.0, z: 3087.0), heading_deg: 0.0)))";

fn session(seed: u64, tunables: &[(&str, &str)]) -> AgentSession {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, seed).with_channel(Channel::Fair);
    cfg.wave_threads = Some(1);
    cfg.salient = Vec::new();
    cfg.tunables
        .insert("creatures".into(), "(spawn: false)".into());
    for (name, text) in tunables {
        cfg.tunables.insert((*name).into(), (*text).into());
    }
    let mut s = AgentSession::new(cfg).expect("session");
    enter_dive(&mut s);
    s
}

fn enter_dive(s: &mut AgentSession) {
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

fn press(s: &mut AgentSession, actions: Vec<PilotAction>) {
    s.act(PilotCommand {
        actions,
        ..Default::default()
    });
    s.step(1);
    s.act(PilotCommand::default());
}

fn range_m(s: &AgentSession) -> u16 {
    s.observe()
        .hud
        .expect("hud in a dive")
        .scope_range_m
        .expect("the range in a dive")
}

fn scope(s: &AgentSession) -> ScopeFrame {
    s.observe().scope.expect("the scope observation")
}

#[test]
fn the_switch_flips_between_the_two_ranges() {
    let crt = CrtTuning::default();
    let (long, close) = (crt.range_m() as u16, crt.for_range(true).range_m() as u16);
    assert_eq!((long, close), (220, 80));
    let mut s = session(1, &[]);
    s.step(2);
    assert_eq!(range_m(&s), close, "a dive starts on the close view");
    press(&mut s, vec![PilotAction::ScopeRange]);
    assert_eq!(range_m(&s), long);
    s.step(HZ);
    assert_eq!(range_m(&s), long, "it stays where it is put");
    press(&mut s, vec![PilotAction::ScopeRange]);
    assert_eq!(range_m(&s), close);
    // Two presses on one tick: back where it was.
    press(
        &mut s,
        vec![PilotAction::ScopeRange, PilotAction::ScopeRange],
    );
    assert_eq!(range_m(&s), close);
}

#[test]
fn the_scope_observation_covers_the_range_in_force() {
    let mut s = session(2, &[]);
    press(
        &mut s,
        vec![PilotAction::Ping {
            kind: PingKind::Sweep,
            aim_deg: None,
        }],
    );
    // The front is ~45 m out: on both ranges.
    s.step(HZ / 2);
    let near = scope(&s);
    press(&mut s, vec![PilotAction::ScopeRange]);
    let far = scope(&s);
    assert_eq!(near.size, far.size, "the same picture size");
    let ratio = far.metres_per_px / near.metres_per_px;
    assert!((ratio - 220.0 / 80.0).abs() < 0.01, "{ratio}");
    let edge = |f: &ScopeFrame| f.metres_per_px * f.size as f32 * 0.5;
    assert!((edge(&far) - 220.0).abs() < 0.5 && (edge(&near) - 80.0).abs() < 0.5);
    // The same ping, finer: lit on both, and it fills more of the close view.
    let lit = |f: &ScopeFrame| f.green.iter().filter(|&&v| v > 0).count();
    assert!(lit(&far) > 0, "the ping shows on the long range");
    assert!(
        lit(&near) > 2 * lit(&far),
        "the close view magnifies it: {} against {}",
        lit(&near),
        lit(&far)
    );
}

#[test]
fn every_dive_starts_on_the_close_view() {
    let mut s = session(3, &[]);
    press(&mut s, vec![PilotAction::ScopeRange]);
    assert_eq!(range_m(&s), 220);
    s.reset().expect("reset");
    enter_dive(&mut s);
    s.step(2);
    assert_eq!(range_m(&s), 80);
}

#[test]
fn the_switch_does_not_stop_the_arm() {
    let mut s = session(4, &[("dive", OVER_B)]);
    s.step(HZ);
    press(&mut s, vec![PilotAction::Manipulator]);
    let cargo = |s: &AgentSession| s.observe().hud.expect("hud").cargo.expect("cargo");
    assert_eq!(cargo(&s).arm, ArmLamp::Working);
    s.step(HZ);
    press(&mut s, vec![PilotAction::ScopeRange]);
    assert_eq!(range_m(&s), 220);
    assert_eq!(cargo(&s).arm, ArmLamp::Working, "still working");
    s.step(3 * HZ);
    assert_eq!(cargo(&s).recorders_aboard, 1);
}

#[test]
fn the_switch_is_hashed_and_deterministic() {
    let run = |flips: &[u64]| {
        let mut s = session(5, &[]);
        for t in 0..10u64 {
            // The same levers and tick count either way; only the switch differs.
            let flip = flips.contains(&t);
            press(
                &mut s,
                if flip {
                    vec![PilotAction::ScopeRange]
                } else {
                    Vec::new()
                },
            );
            s.act(PilotCommand {
                throttle: 0.4,
                ..Default::default()
            });
            s.step(60);
        }
        (s.checksum(), s.checkpoints().to_vec(), range_m(&s))
    };
    let untouched = run(&[]);
    let long = run(&[2]);
    assert_eq!(long, run(&[2]), "the same commands, the same run");
    assert_eq!(long.2, 220);
    assert_ne!(
        long.1.last().map(|c| c.checksum),
        untouched.1.last().map(|c| c.checksum),
        "the switch is part of the state"
    );
    // Flipped there and back: the water never noticed.
    let back = run(&[2, 5]);
    assert_eq!(back.2, 80);
    assert_eq!(
        back.1.last().map(|c| c.checksum),
        untouched.1.last().map(|c| c.checksum),
        "the world ends the same"
    );
}

/// `PINGER_SCOPE_RANGE_REC=path` keeps a short replay that pings on both
/// ranges (for `--export-frames`: the lettering is checked by eye).
#[test]
fn a_replay_of_both_ranges_on_request() {
    let Some(path) = std::env::var_os("PINGER_SCOPE_RANGE_REC") else {
        return;
    };
    let start = "(start: Some((at: (x: 300.0, y: 340.0, z: 3087.0), heading_deg: 60.0)))";
    let mut s = session(6, &[("dive", start)]);
    let pulse = PilotAction::Ping {
        kind: PingKind::Sweep,
        aim_deg: None,
    };
    s.step(HZ);
    press(&mut s, vec![pulse]);
    s.step(4 * HZ);
    press(&mut s, vec![PilotAction::ScopeRange]);
    s.step(6 * HZ);
    press(&mut s, vec![pulse]);
    s.step(4 * HZ);
    s.save_replay(&path).expect("save the replay");
}

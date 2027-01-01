//! Q270: the cockpit console.
//!
//! * the backdrop's and the slow-scan picture's uniforms match their WGSL
//!   twins (naga);
//! * the view up is a command: `PilotAction::Focus` changes it, the
//!   observation says which (`hud.view`), every dive starts on the whole
//!   console, it does not stop the arm, and it is recorded and replayed;
//! * it changes nothing in the water or the sub: a run that looks at
//!   instruments and comes back has the checksums of one that never did,
//!   and a run without focus keeps the checksums it had before Q270;
//! * headless cpu builds none of the console;
//! * (`gpu_`) a replay exported as the player saw it draws the console and
//!   Moss's picture.

use std::mem::{offset_of, size_of};
use std::path::Path;
use std::process::Command;

use naga::TypeInner;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::console::{ConsoleParams, ConsoleScreen, SlowScanParams};
use pinger_agent_protocol::{
    ArmLamp, Channel, Checksum, ConsoleView, PilotAction, PilotCommand, PingRec, UiCommand,
};

const HZ: u64 = 60;
/// Above the B recorder (5 m), in B.
const OVER_B: &str = "(start: Some((at: (x: 300.0, y: 350.0, z: 3087.0), heading_deg: 0.0)))";

fn module(name: &str) -> naga::Module {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/shaders")
        .join(name);
    let src = std::fs::read_to_string(&path).expect("shader source");
    naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)))
}

fn assert_struct(module: &naga::Module, name: &str, size: usize, rust: &[(&str, usize)]) {
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("struct {name}"));
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("{name} is not a struct");
    };
    assert_eq!(*span as usize, size, "{name} size");
    assert_eq!(members.len(), rust.len(), "{name} member count");
    for (m, (field, offset)) in members.iter().zip(rust) {
        assert_eq!(m.name.as_deref(), Some(*field), "{name} member order");
        assert_eq!(m.offset as usize, *offset, "{name}.{field} offset");
    }
}

#[test]
fn console_params_match_the_wgsl_struct() {
    assert_struct(
        &module("console.wgsl"),
        "ConsoleParams",
        size_of::<ConsoleParams>(),
        &[
            ("console", offset_of!(ConsoleParams, console)),
            ("edge", offset_of!(ConsoleParams, edge)),
            ("shadow", offset_of!(ConsoleParams, shadow)),
            ("plate", offset_of!(ConsoleParams, plate)),
            ("face", offset_of!(ConsoleParams, face)),
            ("resolution", offset_of!(ConsoleParams, resolution)),
            ("panel_count", offset_of!(ConsoleParams, panel_count)),
            ("screen_count", offset_of!(ConsoleParams, screen_count)),
            ("plate_count", offset_of!(ConsoleParams, plate_count)),
            ("scale", offset_of!(ConsoleParams, scale)),
            ("_pad0", offset_of!(ConsoleParams, _pad0)),
            ("_pad1", offset_of!(ConsoleParams, _pad1)),
            ("panels", offset_of!(ConsoleParams, panels)),
            ("panel_sizes", offset_of!(ConsoleParams, panel_sizes)),
            ("screens", offset_of!(ConsoleParams, screens)),
            ("screen_bezels", offset_of!(ConsoleParams, screen_bezels)),
            ("plates", offset_of!(ConsoleParams, plates)),
        ],
    );
}

#[test]
fn wrap_params_match_the_wgsl_struct() {
    use pinger::console::wrap::ConsoleWrap;
    assert_struct(
        &module("console_wrap.wgsl"),
        "WrapParams",
        size_of::<ConsoleWrap>(),
        &[
            ("resolution", offset_of!(ConsoleWrap, resolution)),
            ("amount", offset_of!(ConsoleWrap, amount)),
            ("scale", offset_of!(ConsoleWrap, scale)),
            ("centre", offset_of!(ConsoleWrap, centre)),
            ("recess", offset_of!(ConsoleWrap, recess)),
            ("src", offset_of!(ConsoleWrap, src)),
            ("shade", offset_of!(ConsoleWrap, shade)),
            ("inverse", offset_of!(ConsoleWrap, inverse)),
            ("screens", offset_of!(ConsoleWrap, screens)),
            ("power", offset_of!(ConsoleWrap, power)),
            ("light", offset_of!(ConsoleWrap, light)),
            ("water", offset_of!(ConsoleWrap, water)),
            ("shake", offset_of!(ConsoleWrap, shake)),
        ],
    );
}

#[test]
fn flood_params_match_the_wgsl_struct() {
    use pinger::console::flood::FloodParams;
    assert_struct(
        &module("flood.wgsl"),
        "FloodParams",
        size_of::<FloodParams>(),
        &[
            ("amount", offset_of!(FloodParams, amount)),
            ("black", offset_of!(FloodParams, black)),
            ("side", offset_of!(FloodParams, side)),
            ("_pad", offset_of!(FloodParams, _pad)),
        ],
    );
}

#[test]
fn slow_scan_params_match_the_wgsl_struct() {
    assert_struct(
        &module("slowscan.wgsl"),
        "SlowScanParams",
        size_of::<SlowScanParams>(),
        &[
            ("tint", offset_of!(SlowScanParams, tint)),
            ("face", offset_of!(SlowScanParams, face)),
            ("caution", offset_of!(SlowScanParams, caution)),
            ("progress", offset_of!(SlowScanParams, progress)),
            ("quality_now", offset_of!(SlowScanParams, quality_now)),
            ("quality_prev", offset_of!(SlowScanParams, quality_prev)),
            ("lost_s", offset_of!(SlowScanParams, lost_s)),
            ("seed_now", offset_of!(SlowScanParams, seed_now)),
            ("seed_prev", offset_of!(SlowScanParams, seed_prev)),
            ("frame", offset_of!(SlowScanParams, frame)),
            ("lines", offset_of!(SlowScanParams, lines)),
        ],
    );
}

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

fn focus(s: &mut AgentSession, view: ConsoleView) {
    press(s, vec![PilotAction::Focus { view }]);
}

fn view(s: &AgentSession) -> ConsoleView {
    s.observe().hud.expect("hud in a dive").view
}

#[test]
fn focus_brings_each_view_up_and_the_observation_says_which() {
    let mut s = session(1, &[]);
    s.step(2);
    assert_eq!(
        view(&s),
        ConsoleView::Console,
        "a dive opens on the console"
    );
    for v in ConsoleView::ALL {
        focus(&mut s, v);
        assert_eq!(view(&s), v);
        s.step(HZ / 2);
        assert_eq!(view(&s), v, "it stays where it is put");
    }
    // Two in one tick: the last wins.
    press(
        &mut s,
        vec![
            PilotAction::Focus {
                view: ConsoleView::Btr,
            },
            PilotAction::Focus {
                view: ConsoleView::Comms,
            },
        ],
    );
    assert_eq!(view(&s), ConsoleView::Comms);
    // Every other gauge is there in every view.
    let hud = s.observe().hud.expect("hud");
    assert!(hud.scope_range_m.is_some() && hud.sonar.is_some());
    // A new dive starts on the console again.
    s.reset().expect("reset");
    enter_dive(&mut s);
    s.step(2);
    assert_eq!(view(&s), ConsoleView::Console);
}

#[test]
fn looking_at_an_instrument_does_not_stop_the_arm() {
    let mut s = session(4, &[("dive", OVER_B)]);
    s.step(HZ);
    press(&mut s, vec![PilotAction::Manipulator]);
    let cargo = |s: &AgentSession| s.observe().hud.expect("hud").cargo.expect("cargo");
    assert_eq!(cargo(&s).arm, ArmLamp::Working);
    s.step(HZ);
    focus(&mut s, ConsoleView::Sonar);
    focus(&mut s, ConsoleView::Console);
    assert_eq!(cargo(&s).arm, ArmLamp::Working, "still working");
    s.step(3 * HZ);
    assert_eq!(cargo(&s).recorders_aboard, 1);
}

/// Ten seconds of flying with the view changed at the given ticks (into
/// each one-second block); the checksum, the checkpoints, the final view and
/// the recording.
fn fly(focus_at: &[(u64, ConsoleView)]) -> (String, Vec<Checksum>, ConsoleView, AgentSession) {
    let mut s = session(5, &[]);
    for t in 0..10u64 {
        let actions = focus_at
            .iter()
            .filter(|(at, _)| *at == t)
            .map(|(_, view)| PilotAction::Focus { view: *view })
            .collect();
        press(&mut s, actions);
        s.act(PilotCommand {
            throttle: 0.4,
            yaw: 0.2,
            ..Default::default()
        });
        s.step(HZ);
    }
    let checks = s.checkpoints().iter().map(|c| c.checksum).collect();
    let v = view(&s);
    (s.checksum().to_string(), checks, v, s)
}

#[test]
fn the_view_is_recorded_and_hashed_but_the_water_never_notices() {
    let (_, untouched_checks, _, _) = fly(&[]);
    let (left, left_checks, v, _) = fly(&[(2, ConsoleView::Btr)]);
    assert_eq!(v, ConsoleView::Btr);
    assert_eq!(
        (left.clone(), left_checks.clone()),
        {
            let (a, b, _, _) = fly(&[(2, ConsoleView::Btr)]);
            (a, b)
        },
        "the same commands, the same run"
    );
    assert_ne!(
        left_checks.last(),
        untouched_checks.last(),
        "the view up is part of the recorded state"
    );
    // Looked at three instruments and came back: every checkpoint taken
    // on the console view is the one of the run that never looked (the
    // view is hashed only off the console, so recordings made before Q270,
    // which never leave it, keep their checksums), and the world ends the
    // same.
    let (_, back_checks, v, _) = fly(&[
        (2, ConsoleView::Sonar),
        (3, ConsoleView::Comms),
        (5, ConsoleView::Systems),
        (7, ConsoleView::Console),
    ]);
    assert_eq!(v, ConsoleView::Console);
    assert_eq!(back_checks.len(), untouched_checks.len());
    // Blocks are 61 ticks (a press, then a second): the view is off the
    // console from tick ~125 to ~430.
    for (k, (a, b)) in back_checks.iter().zip(&untouched_checks).enumerate() {
        let tick = (k as u64 + 1) * 60;
        let off_console = (120..=480).contains(&tick);
        if !off_console {
            assert_eq!(a, b, "checkpoint at tick {tick}");
        }
    }
    assert_ne!(back_checks, untouched_checks, "the views were recorded");
}

#[test]
fn a_recording_with_focus_replays_to_the_same_checksums() {
    let (checksum, _, _, s) = fly(&[(1, ConsoleView::Fathometer), (6, ConsoleView::Comms)]);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("console");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("focus.pingrec");
    s.save_replay(&path).expect("save");
    let rec = PingRec::load(&path).expect("load");
    let text = serde_json::to_string(&rec.commands).expect("json");
    assert!(
        text.contains(r#"{"type":"focus","view":"fathometer"}"#),
        "the focus is in the log"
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
    assert!(stdout.contains(&format!("checksum={checksum}")), "{stdout}");
}

#[test]
fn headless_cpu_builds_no_console() {
    let mut s = session(7, &[]);
    s.step(10);
    assert!(s.world().get_resource::<ConsoleScreen>().is_none());
}

/// `PINGER_GPU_TESTS=1`: a replay exported as the player saw it
/// (`--export-player-view`) shows the console, folded round the pilot
/// (Q336), its metal panels and Moss's picture on the comms screen.
#[test]
#[ignore = "needs a GPU (PINGER_GPU_TESTS=1)"]
fn gpu_player_view_export_draws_the_console() {
    let (_, _, _, s) = fly(&[]);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("console-gpu");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let rec = dir.join("run.pingrec");
    s.save_replay(&rec).expect("save");
    let frames = dir.join("frames");
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--headless", "gpu", "--replay"])
        .arg(&rec)
        .arg("--export-frames")
        .arg(&frames)
        .args([
            "--export-player-view",
            "--export-fps",
            "1",
            "--export-from-s",
            "8",
            "--export-to-s",
            "9",
            "--screen-size",
            "960x540",
        ])
        .env(
            "BEVY_ASSET_ROOT",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        )
        .output()
        .expect("spawn pinger");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let img = image::open(frames.join("frame_000000.png"))
        .expect("a frame")
        .to_rgb8();
    assert_eq!(img.dimensions(), (960, 540), "the player's screen, whole");
    let layout = pinger::console::ConsoleLayout::new(
        bevy::math::Vec2::new(960.0, 540.0),
        ConsoleView::Console,
    );
    // A panel between its title plate and its screen: metal, not black. The
    // lower corner of the row draws in, and leaves the dark behind it.
    let fold = pinger::console::wrap::Fold::new(&layout, 1.0);
    let comms = layout.slot(pinger::console::Instrument::Comms);
    let at = |x: f32, y: f32| {
        let p = fold.seen(bevy::math::Vec2::new(x, y));
        *img.get_pixel(p.x as u32, p.y as u32)
    };
    let metal = at(comms.panel.min.x + 4.0, comms.panel.center().y);
    assert!(
        metal.0.iter().all(|&c| (25..110).contains(&c)),
        "metal panel: {metal:?}"
    );
    let behind = *img.get_pixel(5, comms.panel.max.y as u32 - 8);
    assert!(
        behind.0.iter().all(|&c| c < 25),
        "the dark behind the folded row: {behind:?}"
    );
    // The comms screen shows a picture: lit, with detail.
    let screen = comms.screen;
    let mut lum = Vec::new();
    for j in 0..20 {
        for i in 0..20 {
            let p = at(
                screen.min.x + screen.width() * (i as f32 + 0.5) / 20.0,
                screen.min.y + screen.height() * (j as f32 + 0.5) / 20.0,
            );
            lum.push(u32::from(p.0[0]) + u32::from(p.0[1]) + u32::from(p.0[2]));
        }
    }
    let (lo, hi) = (lum.iter().min().copied(), lum.iter().max().copied());
    assert!(
        hi.unwrap_or(0) > 300 && hi.unwrap_or(0) - lo.unwrap_or(0) > 150,
        "a picture on the comms screen: {lo:?}..{hi:?}"
    );
}

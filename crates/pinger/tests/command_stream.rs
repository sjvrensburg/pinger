//! P0-09: the command stream is the only input to the rules.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use pinger::command::{
    CommandSource, CurrentCommands, PendingCommands, RecordedCommands, ReplayFeed,
};
use pinger::testing::{headless_app, step_fixed};
use pinger_agent_protocol::{PilotAction, PilotCommand, PingKind, TickCommands, UiCommand};

/// What a rule in `FixedUpdate` saw, per tick.
#[derive(Resource, Default)]
struct Seen(Vec<TickCommands>);

fn observe(cmds: Res<CurrentCommands>, mut seen: ResMut<Seen>) {
    seen.0.push(cmds.0.clone());
}

fn app_observing() -> App {
    let mut app = headless_app();
    app.init_resource::<Seen>()
        .add_systems(FixedUpdate, observe);
    app
}

fn ping() -> PilotAction {
    PilotAction::Ping {
        kind: PingKind::Sweep,
        aim_deg: None,
    }
}

#[test]
fn headless_defaults_to_agent_source() {
    let app = headless_app();
    assert_eq!(
        *app.world().resource::<CommandSource>(),
        CommandSource::Agent
    );
}

#[test]
fn levers_hold_and_actions_fire_once() {
    let mut app = app_observing();
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            throttle: 0.5,
            yaw: 7.0, // out of range: clamped
            actions: vec![ping()],
            ..Default::default()
        });
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Advance);
    step_fixed(&mut app, 3);

    let seen = &app.world().resource::<Seen>().0;
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].pilot.actions, vec![ping()]);
    assert_eq!(seen[0].ui, vec![UiCommand::Advance]);
    for s in seen {
        assert_eq!(s.pilot.throttle, 0.5);
        assert_eq!(s.pilot.yaw, 1.0);
    }
    for s in &seen[1..] {
        assert!(s.pilot.actions.is_empty() && s.ui.is_empty());
    }
    let log = &app.world().resource::<RecordedCommands>().0;
    assert_eq!(log.first_tick, 1);
    assert_eq!(log.len(), 3);
    assert_eq!(log.runs.len(), 2, "tick 1 differs, ticks 2-3 form one run");
}

#[test]
fn replay_source_reproduces_a_recording() {
    // Record a short session with lever changes and actions.
    let mut rec = app_observing();
    for (i, throttle) in [0.0, 0.25, 1.0, -0.5].into_iter().enumerate() {
        let mut pending = rec.world_mut().resource_mut::<PendingCommands>();
        pending.set_pilot(PilotCommand {
            throttle,
            ..Default::default()
        });
        if i % 2 == 1 {
            pending.push_action(ping());
        }
        step_fixed(&mut rec, 5);
    }
    let log = rec.world().resource::<RecordedCommands>().0.clone();
    let original = rec.world().resource::<Seen>().0.clone();

    let mut play = app_observing();
    play.insert_resource(CommandSource::Replay)
        .insert_resource(ReplayFeed { log: log.clone() });
    // Agent input must be ignored while replaying.
    play.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Decoy);
    step_fixed(&mut play, original.len() as u64);
    assert_eq!(play.world().resource::<Seen>().0, original);
    assert_eq!(play.world().resource::<RecordedCommands>().0, log);
    assert!(
        play.world()
            .resource::<ReplayFeed>()
            .finished_at(original.len() as u64 + 1)
    );
}

/// Identifiers that mean "reading raw input devices".
const RAW_INPUT: &[&str] = &[
    "ButtonInput",
    "Gamepad",
    "KeyCode",
    "MouseButton",
    "MouseMotion",
    "AccumulatedMouse",
    "CursorMoved",
    "TouchInput",
    // bevy_enhanced_input action state (P2-08)
    "bevy_enhanced_input",
    "ActionValue",
    "ActionState",
    "ActionEvents",
    "Fire<",
    "Ongoing<",
];

/// Files allowed to read raw input: the command layer itself, the human input
/// mapping (P2-08), dev/sandbox tooling that never affects gameplay, and the
/// replay viewer's playback keys (P2-19: pause, speed, seek; never a command),
/// the `--audio-bearing-test` aid (P5-03: turn and answer on the title
/// screen, audio only; never a command), haptics (P5-07: rumble
/// requests *to* the gamepads, an output; it reads no input state), and the
/// key bindings (P6-04: `KeyCode`s as data, the settings' `bind.*` values;
/// it reads no input state).
const ALLOWED: &[&str] = &[
    "command.rs",
    "input.rs",
    "dev.rs",
    "sandbox",
    "viewer",
    "bearing_test.rs",
    "haptics.rs",
    "bindings.rs",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read src dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn only_the_command_layer_reads_raw_input() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(
        files.len() > 5,
        "found too few sources in {}",
        src.display()
    );
    let mut offenders = Vec::new();
    for file in files {
        let rel = file.strip_prefix(&src).expect("under src");
        if rel
            .components()
            .any(|c| ALLOWED.contains(&c.as_os_str().to_str().unwrap_or("")))
        {
            continue;
        }
        let text = std::fs::read_to_string(&file).expect("read source");
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for needle in RAW_INPUT {
                if code.contains(needle) {
                    offenders.push(format!("{}:{}: {needle}", rel.display(), n + 1));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "raw input read outside the command layer (ADR 0008 R1); send it through \
         PendingCommands instead:\n{}",
        offenders.join("\n")
    );
}

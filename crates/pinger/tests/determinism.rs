//! P0-10: same seed + same commands ⇒ same checksum sequence, in-process and
//! across processes, and replays verify (or name the tick they diverge at).

use std::process::Command;

use bevy::prelude::*;
use pinger::LaunchOptions;
use pinger::command::{CurrentCommands, PendingCommands};
use pinger::determinism::{
    DeterminismSystems, StateHash, WorldChecksum, install_replay, recording,
};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, step_fixed};
use pinger_agent_protocol::{Checkpoint, PilotCommand, PingRec};

/// Stand-in gameplay state that depends on commands (until the vessel exists).
#[derive(Resource, Default)]
struct Odometer(f32);

fn integrate(cmds: Res<CurrentCommands>, mut odo: ResMut<Odometer>) {
    odo.0 += cmds.pilot.throttle * (1.0 / 60.0);
}

fn hash_odometer(odo: Res<Odometer>, mut hash: ResMut<StateHash>) {
    hash.add("test.odometer", |h| {
        h.write_f32(odo.0);
    });
}

fn app(seed: u64) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed,
        ..Default::default()
    });
    app.init_resource::<Odometer>()
        .add_systems(FixedUpdate, integrate)
        .add_systems(
            FixedLast,
            hash_odometer.in_set(DeterminismSystems::Contribute),
        );
    app
}

/// Drive 600 ticks with a lever change every 50 ticks; `twist` alters one command.
fn drive(app: &mut App, twist_at: Option<u64>) -> Vec<Checkpoint> {
    for block in 0..12u64 {
        let mut throttle = ((block * 37) % 7) as f32 / 7.0;
        if twist_at == Some(block) {
            throttle += 0.01;
        }
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .set_pilot(PilotCommand {
                throttle,
                ..Default::default()
            });
        step_fixed(app, 50);
    }
    app.world().resource::<WorldChecksum>().history().to_vec()
}

#[test]
fn same_inputs_same_checksums() {
    let a = drive(&mut app(1), None);
    let b = drive(&mut app(1), None);
    assert_eq!(a.len(), 10, "checkpoint every 60 ticks");
    assert_eq!(a, b);
}

#[test]
fn seed_and_commands_change_checksums() {
    let base = drive(&mut app(1), None);
    let other_seed = drive(&mut app(2), None);
    assert!(
        base.iter()
            .zip(&other_seed)
            .all(|(x, y)| x.checksum != y.checksum)
    );

    // Change the command in block 5 (ticks 251..=300): checkpoints before it agree.
    let twisted = drive(&mut app(1), Some(5));
    for (x, y) in base.iter().zip(&twisted) {
        if x.tick <= 250 {
            assert_eq!(x, y, "tick {} must not change", x.tick);
        } else {
            assert_ne!(x.checksum, y.checksum, "tick {} must change", x.tick);
        }
    }
}

#[test]
fn in_process_replay_matches_recording() {
    let mut original = app(7);
    drive(&mut original, None);
    let rec = recording(original.world());
    assert_eq!(rec.commands.len(), 600);

    let mut replay = app(rec.header.seed);
    let ticks = install_replay(&mut replay, &rec).expect("install replay");
    assert_eq!(ticks, 600);
    step_fixed(&mut replay, ticks);
    let got = replay
        .world()
        .resource::<WorldChecksum>()
        .history()
        .to_vec();
    assert_eq!(rec.first_divergence(&got), None);
    assert_eq!(got, rec.checkpoints);
}

/// A lever at `-0.0` equals one at `0.0`, so the command log's runs merge
/// them, but state that keeps the lever (the vessel's throttle) is hashed
/// by bit pattern: the latch must hand the rules `0.0` either way, or the
/// replay's state differs from the live run's (found by a bot braking at a
/// standstill, `-0.8 * 0.0`).
#[test]
fn a_negative_zero_lever_replays() {
    #[derive(Resource, Default)]
    struct Lever(f32);
    fn keep(cmds: Res<CurrentCommands>, mut lever: ResMut<Lever>) {
        lever.0 = cmds.pilot.throttle;
    }
    fn hash_lever(lever: Res<Lever>, mut hash: ResMut<StateHash>) {
        hash.add("test.lever", |h| {
            h.write_f32(lever.0);
        });
    }
    let build = |seed| {
        let mut app = app(seed);
        app.init_resource::<Lever>()
            .add_systems(FixedUpdate, keep)
            .add_systems(FixedLast, hash_lever.in_set(DeterminismSystems::Contribute));
        app
    };
    let mut original = build(7);
    for throttle in [0.0, -0.0, 0.0, -0.0] {
        original
            .world_mut()
            .resource_mut::<PendingCommands>()
            .set_pilot(PilotCommand {
                throttle,
                yaw: throttle,
                ..Default::default()
            });
        step_fixed(&mut original, 50);
    }
    let rec = recording(original.world());
    let mut replay = build(rec.header.seed);
    let ticks = install_replay(&mut replay, &rec).expect("install replay");
    step_fixed(&mut replay, ticks);
    let got = replay
        .world()
        .resource::<WorldChecksum>()
        .history()
        .to_vec();
    assert_eq!(rec.first_divergence(&got), None);
}

// --- process level -------------------------------------------------------

fn pinger(args: &[&str], rayon_threads: &str) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(args)
        .env("RAYON_NUM_THREADS", rayon_threads)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn pinger");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("determinism");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir.join(name)
}

#[test]
fn processes_agree_and_replays_verify() {
    let rec_path = scratch("run.pingrec");
    let rec_arg = rec_path.to_str().expect("utf8 path");
    let args = ["--headless", "cpu", "--seed", "11", "--ticks", "600"];
    let (code_a, out_a) = pinger(&[&args[..], &["--record", rec_arg]].concat(), "1");
    let (code_b, out_b) = pinger(&args, "8");
    assert_eq!((code_a, code_b), (0, 0), "{out_a}\n{out_b}");
    assert!(out_a.contains("checksum=0x"), "{out_a}");
    assert_eq!(
        out_a, out_b,
        "checksums differ across processes/thread counts"
    );

    let (code, out) = pinger(&["--headless", "cpu", "--replay", rec_arg], "3");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("replay ok checkpoints=10"), "{out}");

    // Tamper with the checkpoint at tick 300: the replay must name it.
    let mut rec = PingRec::load(&rec_path).expect("load");
    let cp = rec
        .checkpoints
        .iter_mut()
        .find(|c| c.tick == 300)
        .expect("checkpoint 300");
    cp.checksum.0 ^= 1;
    let bad_path = scratch("tampered.pingrec");
    rec.save(&bad_path).expect("save");
    let (code, out) = pinger(
        &[
            "--headless",
            "cpu",
            "--replay",
            bad_path.to_str().expect("utf8"),
        ],
        "1",
    );
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("replay diverged tick=300"), "{out}");
}

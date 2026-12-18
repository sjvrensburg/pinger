//! P2-08: the vessel bridge, driven headlessly (`headless-cpu`) through
//! `build_app` and `PendingCommands` only: entering a dive, flying the sub,
//! its sounds, the single ping route into the wave, and determinism.

use std::f32::consts::FRAC_PI_2;
use std::process::Command;

use bevy::prelude::*;
use pinger::command::{PendingCommands, RecordedCommands};
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::emission::SoundEmitted;
use pinger::runtime::RuntimeMode;
use pinger::sandbox::SANDBOX_SELECT_ID;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::trench::CurrentSector;
use pinger::vessel::{DIVE_SELECT_ID, ResourceAlarm, Vessel, VesselSystems};
use pinger::wave::{IN_SLICE_TOLERANCE_M, PendingEmissions, WaveFocus, WaveSystems};
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{PilotAction, PilotCommand, PingKind, PingRec, TrimSetting, UiCommand};
use pinger_core::{Band, Emission, EmissionKind, TrenchPos};
use pinger_trench::shared_test_sector;

/// Every sound of the run, by tick, as the wave saw them.
#[derive(Resource, Default)]
struct Heard(Vec<(u64, Emission)>);

/// Every alarm of the run.
#[derive(Resource, Default)]
struct Alarms(usize);

fn listen(
    tick: Res<pinger::SimTick>,
    mut sounds: MessageReader<SoundEmitted>,
    mut alarms: MessageReader<ResourceAlarm>,
    mut heard: ResMut<Heard>,
    mut count: ResMut<Alarms>,
) {
    heard.0.extend(sounds.read().map(|s| (tick.0, s.0)));
    count.0 += alarms.read().count();
}

fn launch(dive: bool) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive,
        ..Default::default()
    });
    app.init_resource::<Heard>()
        .init_resource::<Alarms>()
        .add_systems(
            FixedUpdate,
            listen
                .after(VesselSystems::Step)
                .before(WaveSystems::Commands),
        );
    app
}

fn state(app: &App) -> AppState {
    *app.world().resource::<State<AppState>>().get()
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

/// Step until the dive is entered and the sub exists.
fn enter(app: &mut App) {
    run_until(app, in_dive, 10).expect("dive entered");
    // The OnEnter spawn is applied in the transition; one tick runs with it.
    step_fixed(app, 1);
}

fn sub(app: &mut App) -> (Vessel, WaveFocus) {
    let mut q = app.world_mut().query::<(&Vessel, &WaveFocus)>();
    let (v, f) = q.single(app.world()).expect("one sub");
    (v.clone(), *f)
}

fn pending(app: &mut App) -> Mut<'_, PendingCommands> {
    app.world_mut().resource_mut::<PendingCommands>()
}

fn ping(app: &mut App, kind: PingKind, aim_deg: Option<f32>) {
    pending(app).push_action(PilotAction::Ping { kind, aim_deg });
}

fn fired(app: &App) -> u64 {
    app.world().resource::<PendingEmissions>().fired
}

fn pings_heard(app: &App, kind: PingKind) -> Vec<(u64, Emission)> {
    let want = EmissionKind::Ping(pinger::vessel::ping_kind(kind));
    app.world()
        .resource::<Heard>()
        .0
        .iter()
        .filter(|(_, e)| e.kind == want)
        .copied()
        .collect()
}

#[test]
fn dive_flag_enters_through_the_command_log() {
    let mut app = launch(true);
    enter(&mut app);
    let spawn = shared_test_sector().spawn;
    assert!(app.world().contains_resource::<CurrentSector>());
    let (v, f) = sub(&mut app);
    // One tick at rest: still at the spawn point (to float precision), facing north.
    assert!(
        (v.state.pos.z - spawn.z).abs() < 0.05,
        "{:?} vs {spawn:?}",
        v.state.pos
    );
    assert!(Vec2::new(v.state.pos.x - spawn.x, v.state.pos.y - spawn.y).length() < 0.05);
    assert_eq!(v.state.heading, 0.0);
    // The focus follows the sub: position, compass heading as a unit vector, depth.
    assert_eq!(f.pos, Vec2::new(v.state.pos.x, v.state.pos.y));
    assert_eq!(f.heading, Vec2::new(0.0, 1.0));
    assert_eq!(f.depth, v.state.pos.z);
    // The entry is a recorded UI command, so replays need no flag.
    let select = UiCommand::Select {
        id: DIVE_SELECT_ID.into(),
    };
    let log = &app.world().resource::<RecordedCommands>().0;
    let selects = (log.first_tick..log.next_tick())
        .filter(|&t| log.get(t).is_some_and(|c| c.ui.contains(&select)))
        .count();
    assert_eq!(selects, 1);
    // Default switches: scrubber, heater and thrusters hum every tick; no alarm at the start.
    let heard = &app.world().resource::<Heard>().0;
    for kind in [
        EmissionKind::Scrubber,
        EmissionKind::HeaterTick,
        EmissionKind::Thrusters,
    ] {
        assert!(heard.iter().any(|(_, e)| e.kind == kind), "{kind:?}");
    }
    assert_eq!(app.world().resource::<Alarms>().0, 0);
}

#[test]
fn title_select_enters_and_leaving_cleans_up() {
    let mut app = launch(false);
    step_fixed(&mut app, 3);
    assert_eq!(state(&app), AppState::Title);
    // No dive yet: no sector, no sub, no vessel sounds.
    assert!(!app.world().contains_resource::<CurrentSector>());
    assert!(app.world().resource::<Heard>().0.is_empty());
    pending(&mut app).push_ui(UiCommand::Select {
        id: DIVE_SELECT_ID.into(),
    });
    enter(&mut app);
    sub(&mut app);
    // Leaving the dive removes the sector and the sub.
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(AppState::Title);
    step_fixed(&mut app, 2);
    assert_eq!(state(&app), AppState::Title);
    assert!(!app.world().contains_resource::<CurrentSector>());
    let mut q = app.world_mut().query::<&Vessel>();
    assert_eq!(q.iter(app.world()).count(), 0);
}

#[test]
fn flood_and_negative_trim_sink_the_sub() {
    let mut app = launch(true);
    enter(&mut app);
    let z0 = sub(&mut app).0.state.pos.z;
    pending(&mut app).push_action(PilotAction::Flood);
    step_fixed(&mut app, 1);
    let (v, f) = sub(&mut app);
    assert_eq!(v.last_events.flood.map(|f| f > 0.0), Some(true));
    assert!(
        app.world()
            .resource::<Heard>()
            .0
            .iter()
            .any(|(_, e)| e.kind == EmissionKind::Flood),
        "a flood is loud"
    );
    step_fixed(&mut app, 180);
    let z1 = sub(&mut app).0.state.pos.z;
    assert!(z1 > z0 + 1.0, "flooded: {z0} → {z1}");
    assert_eq!(f.depth, v.state.pos.z, "the focus depth follows");

    // Negative trim on a fresh dive: the pumps make it heavy, and it sinks.
    let mut app = launch(true);
    enter(&mut app);
    let z0 = sub(&mut app).0.state.pos.z;
    pending(&mut app).set_pilot(PilotCommand {
        trim: TrimSetting::Negative,
        ..Default::default()
    });
    step_fixed(&mut app, 600);
    let (v, f) = sub(&mut app);
    assert!(
        v.state.pos.z > z0 + 1.0,
        "trimmed down: {z0} → {}",
        v.state.pos.z
    );
    assert_eq!(f.depth, v.state.pos.z);
}

#[test]
fn throttle_moves_the_sub_along_its_heading_and_yaw_turns_it() {
    let mut app = launch(true);
    enter(&mut app);
    let p0 = sub(&mut app).0.state.pos;
    pending(&mut app).set_pilot(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    step_fixed(&mut app, 120);
    let (v, f) = sub(&mut app);
    let (dx, dy) = (v.state.pos.x - p0.x, v.state.pos.y - p0.y);
    assert!(dy > 1.0, "north: moved {dx}, {dy}");
    assert!(dx.abs() < 0.05 * dy, "no strafe: {dx}, {dy}");
    assert_eq!(f.pos, Vec2::new(v.state.pos.x, v.state.pos.y));

    // Full starboard yaw: the heading turns clockwise and the focus heading follows.
    pending(&mut app).set_pilot(PilotCommand {
        yaw: 1.0,
        ..Default::default()
    });
    step_fixed(&mut app, 60);
    let (v, f) = sub(&mut app);
    assert!(
        v.state.heading > 0.2 && v.state.heading < 1.0,
        "{}",
        v.state.heading
    );
    let want = Vec2::new(v.state.heading.sin(), v.state.heading.cos());
    assert!(
        (f.heading - want).length() < 1e-6,
        "{} vs {want}",
        f.heading
    );

    // Silent running caps the throttle at a crawl: no cavitation.
    pending(&mut app).set_pilot(PilotCommand {
        throttle: 1.0,
        silent_running: true,
        ..Default::default()
    });
    step_fixed(&mut app, 2);
    let (v, _) = sub(&mut app);
    assert!(v.state.throttle > 0.0 && v.state.throttle < 0.2);
    assert!(!v.state.cavitating);
}

#[test]
fn sweep_is_one_emission_and_one_wave_ping_from_the_sub() {
    let mut app = launch(true);
    enter(&mut app);
    // Turn east first, so the heading is not trivially 0.
    pending(&mut app).set_pilot(PilotCommand {
        yaw: 1.0,
        ..Default::default()
    });
    step_fixed(&mut app, 90);
    pending(&mut app).set_pilot(PilotCommand::default());
    step_fixed(&mut app, 30);
    let before = fired(&app);
    assert_eq!(before, 0, "no ping yet");

    ping(&mut app, PingKind::Sweep, None);
    step_fixed(&mut app, 1);
    let (v, f) = sub(&mut app);
    let sweeps = pings_heard(&app, PingKind::Sweep);
    assert_eq!(sweeps.len(), 1, "{sweeps:?}");
    let (_, e) = sweeps[0];
    assert_eq!(e.pos, v.state.pos, "from the sub");
    assert_eq!(e.band, Band::Mid);
    let cone = e.directivity.expect("a Sweep has a cone");
    assert!(
        (cone.heading - v.state.heading).abs() < 1e-6,
        "{} vs {}",
        cone.heading,
        v.state.heading
    );
    assert!((cone.half_angle.to_degrees() - 45.0).abs() < 1e-3);
    // The wave fired it, once, from the sub along its heading.
    assert_eq!(fired(&app), before + 1);
    let (_, sched) = *app
        .world()
        .resource::<PendingEmissions>()
        .recent
        .iter()
        .next()
        .expect("recorded");
    assert_eq!(sched.kind(), pinger_acoustics::waveform::PingKind::Sweep);
    assert_eq!(sched.origin(), f.pos);
    assert!((sched.heading() - f.heading).length() < 1e-5);
    // Nothing more on later ticks.
    step_fixed(&mut app, 5);
    assert_eq!(fired(&app), before + 1);
    assert_eq!(pings_heard(&app, PingKind::Sweep).len(), 1);

    // An aimed Sweep: the cone and the wave ping turn with the aim (clockwise).
    ping(&mut app, PingKind::Sweep, Some(90.0));
    // And a Tick in the same tick: two emissions, two wave pings (the
    // capacitor has 0.6 left after the first Sweep: enough for 0.4 + 0.15).
    ping(&mut app, PingKind::Tick, None);
    step_fixed(&mut app, 1);
    let (v, _) = sub(&mut app);
    assert_eq!(fired(&app), before + 3);
    let aimed = pings_heard(&app, PingKind::Sweep)[1].1;
    let want = (v.state.heading + FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
    let cone = aimed.directivity.expect("cone");
    assert!(
        (cone.heading - want).abs() < 1e-4,
        "{} vs {want}",
        cone.heading
    );
    assert_eq!(pings_heard(&app, PingKind::Tick).len(), 1);
    let newest: Vec<_> = app
        .world()
        .resource::<PendingEmissions>()
        .recent
        .iter()
        .take(2)
        .map(|(_, p)| p.kind())
        .collect();
    use pinger_acoustics::waveform::PingKind as W;
    assert_eq!(newest, [W::Tick, W::Sweep], "firing order");
    let aimed_wave = app
        .world()
        .resource::<PendingEmissions>()
        .recent
        .iter()
        .nth(1)
        .expect("aimed sweep")
        .1;
    assert!((aimed_wave.heading() - cone.axis()).length() < 1e-5);
}

#[test]
fn a_sandbox_ping_still_fires_exactly_once() {
    let mut app = launch(false);
    pending(&mut app).push_ui(UiCommand::Select {
        id: SANDBOX_SELECT_ID.into(),
    });
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Sandbox,
        10,
    )
    .expect("sandbox");
    step_fixed(&mut app, 1);
    ping(&mut app, PingKind::Sweep, None);
    step_fixed(&mut app, 1);
    assert_eq!(fired(&app), 1);
    step_fixed(&mut app, 3);
    assert_eq!(fired(&app), 1);
    // No vessel there, so no sounds.
    assert!(app.world().resource::<Heard>().0.is_empty());
}

#[test]
fn only_in_slice_ping_emissions_reach_the_wave() {
    // On the title there is no focus: the slice is at depth 0.
    let mut app = launch(false);
    step_fixed(&mut app, 2);
    let at = |z: f32| {
        SoundEmitted(Emission {
            kind: EmissionKind::Ping(pinger_core::PingKind::Sweep),
            pos: TrenchPos::new(10.0, 20.0, z),
            t: 0.0,
            source_level_db: 190.0,
            band: Band::Low,
            duration_s: 0.15,
            directivity: None,
        })
    };
    app.world_mut().write_message(at(IN_SLICE_TOLERANCE_M));
    step_fixed(&mut app, 1);
    assert_eq!(fired(&app), 1, "at the edge of the slice");
    app.world_mut()
        .write_message(at(IN_SLICE_TOLERANCE_M + 0.5));
    app.world_mut().write_message(at(-20.0));
    step_fixed(&mut app, 1);
    assert_eq!(fired(&app), 1, "outside the slice");
}

#[test]
fn vessel_state_is_in_the_checksum() {
    // Scrubber off at tick 120: only the vessel's resources and its sounds
    // change (nothing that reaches the wave), yet the checksum must.
    let run = |scrubber_off: bool| {
        let mut app = launch(true);
        enter(&mut app);
        let now = pinger::testing::sim_tick(&app);
        step_fixed(&mut app, 120 - now);
        if scrubber_off {
            pending(&mut app).set_pilot(PilotCommand {
                scrubber: false,
                ..Default::default()
            });
        }
        step_fixed(&mut app, 120);
        app.world().resource::<WorldChecksum>().history().to_vec()
    };
    let base = run(false);
    let off = run(true);
    assert_eq!(base.len(), off.len());
    for (a, b) in base.iter().zip(&off) {
        if a.tick <= 120 {
            assert_eq!(a, b, "tick {}", a.tick);
        } else {
            assert_ne!(a.checksum, b.checksum, "tick {}", a.tick);
        }
    }
}

/// A short scripted dive: turn, throttle, flood, retrim, pings, switches.
/// The Sweep fires; 2 s later the Tick and a second Sweep fire and a third
/// Sweep is refused (the capacitor is not full again yet).
fn scripted_dive(app: &mut App) {
    enter(app);
    let script: [(PilotCommand, u64); 4] = [
        (
            PilotCommand {
                throttle: 0.6,
                yaw: 0.4,
                actions: vec![PilotAction::Ping {
                    kind: PingKind::Sweep,
                    aim_deg: Some(20.0),
                }],
                ..Default::default()
            },
            60,
        ),
        (
            PilotCommand {
                throttle: 1.0,
                actions: vec![PilotAction::Flood],
                ..Default::default()
            },
            60,
        ),
        (
            PilotCommand {
                silent_running: true,
                throttle: 1.0,
                heater: false,
                actions: vec![
                    PilotAction::Retrim,
                    PilotAction::Ping {
                        kind: PingKind::Tick,
                        aim_deg: None,
                    },
                    PilotAction::Ping {
                        kind: PingKind::Sweep,
                        aim_deg: None,
                    },
                    PilotAction::Ping {
                        kind: PingKind::Sweep,
                        aim_deg: None,
                    },
                ],
                ..Default::default()
            },
            60,
        ),
        (
            PilotCommand {
                trim: TrimSetting::Positive,
                actions: vec![PilotAction::Blow, PilotAction::Manipulator],
                ..Default::default()
            },
            60,
        ),
    ];
    for (cmd, ticks) in script {
        pending(app).set_pilot(cmd);
        step_fixed(app, ticks);
    }
}

#[test]
fn a_recorded_dive_replays_from_a_pingrec() {
    let mut original = launch(true);
    scripted_dive(&mut original);
    assert_eq!(fired(&original), 3);
    assert_eq!(
        original
            .world()
            .resource::<pinger::perception::SonarObservation>()
            .refused_count,
        1
    );
    let rec = recording(original.world());
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("vessel-dive.pingrec");
    rec.save(&path).expect("save");
    let rec = PingRec::load(&path).expect("load");

    // No `--dive` on the replay: the entry is in the log.
    let mut replay = launch(false);
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    let got = replay
        .world()
        .resource::<WorldChecksum>()
        .history()
        .to_vec();
    assert_eq!(rec.first_divergence(&got), None);
    assert_eq!(got, rec.checkpoints);
    assert_eq!(sub(&mut replay).0, sub(&mut original).0);
}

#[test]
fn dive_flag_records_and_replays_across_processes() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("vessel");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let rec = dir.join("dive.pingrec");
    let rec = rec.to_str().expect("utf8 path");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
            .args(args)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .expect("spawn pinger");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    let (code, out) = run(&[
        "--headless",
        "cpu",
        "--dive",
        "--ticks",
        "180",
        "--record",
        rec,
    ]);
    assert_eq!(code, 0, "{out}");
    let (code, replayed) = run(&["--headless", "cpu", "--replay", rec]);
    assert_eq!(code, 0, "{replayed}");
    assert!(replayed.contains("replay ok checkpoints=3"), "{replayed}");
    let checksum = |s: &str| {
        s.split_whitespace()
            .find(|w| w.starts_with("checksum="))
            .map(str::to_owned)
    };
    assert_eq!(checksum(&out), checksum(&replayed));
    // A dive is a different run from sitting on the title screen.
    let (_, title) = run(&["--headless", "cpu", "--ticks", "180"]);
    assert_ne!(checksum(&out), checksum(&title));
}

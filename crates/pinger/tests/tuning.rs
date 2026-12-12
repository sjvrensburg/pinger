//! P0-05: tunables load from RON, fall back safely, hot-reload, and replays
//! restore the values a run was recorded with.

use std::path::PathBuf;

use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy::time::TimeUpdateStrategy;
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::runtime::{RuntimeMode, prepare_manual};
use pinger::testing::{headless_app, headless_app_with, step_fixed};
use pinger::tuning::{TunablesInForce, Tuned, TuningDir, TuningText, apply_tunable_text};
use pinger::{LaunchOptions, PingerCorePlugin};
use pinger_acoustics::timing::WaveTiming;
use pinger_core::MaterialPalette;

fn dir_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("tuning")
        .join(name);
    std::fs::create_dir_all(&dir).expect("mkdir");
    for (file, text) in files {
        std::fs::write(dir.join(file), text).expect("write");
    }
    dir
}

fn app_in(dir: PathBuf) -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        tunables: Some(dir),
        ..Default::default()
    })
}

fn speed(app: &App) -> f32 {
    app.world().resource::<Tuned<WaveTiming>>().sound_speed_mps
}

#[test]
fn shipped_files_load_on_tick_one() {
    let app = headless_app();
    let dir = &app.world().resource::<TuningDir>().0;
    let wave = std::fs::read_to_string(dir.join("wave.ron")).expect("shipped wave.ron");
    let materials = std::fs::read_to_string(dir.join("materials.ron")).expect("shipped");
    // The text in force is the file's only if it parsed and validated.
    let force = &app.world().resource::<TunablesInForce>().0;
    assert_eq!(force.get("wave"), Some(&wave));
    assert_eq!(force.get("materials"), Some(&materials));
    // The shipped wave.ron matches the default (90 m/s, P1-17).
    assert_eq!(speed(&app), WaveTiming::default().sound_speed_mps);
    assert_eq!(speed(&app), 90.0);
    assert_eq!(
        **app.world().resource::<Tuned<MaterialPalette>>(),
        MaterialPalette::default()
    );
}

#[test]
fn tunables_dir_overrides() {
    let dir = dir_with(
        "fast",
        &[("wave.ron", "(sound_speed_mps: 120.0, courant: 0.5)")],
    );
    let app = app_in(dir);
    assert_eq!(speed(&app), 120.0);
    // materials.ron missing from that dir: defaults.
    assert_eq!(
        **app.world().resource::<Tuned<MaterialPalette>>(),
        MaterialPalette::default()
    );
}

#[test]
fn malformed_or_invalid_files_fall_back_to_defaults() {
    let broken = app_in(dir_with("broken", &[("wave.ron", "(sound_speed_mps: ")]));
    assert_eq!(speed(&broken), WaveTiming::default().sound_speed_mps);
    let unstable = app_in(dir_with(
        "unstable",
        &[("wave.ron", "(sound_speed_mps: 1000.0, courant: 0.5)")],
    ));
    assert_eq!(speed(&unstable), WaveTiming::default().sound_speed_mps);
}

#[test]
fn apply_text_validates_and_keeps_previous_on_error() {
    let mut app = headless_app();
    apply_tunable_text(
        app.world_mut(),
        "wave",
        "(sound_speed_mps: 60.0, courant: 0.5)",
    )
    .expect("valid");
    assert_eq!(speed(&app), 60.0);
    let err = apply_tunable_text(app.world_mut(), "wave", "(courant: 0.9)").expect_err("invalid");
    assert!(err.contains("wave.ron"), "{err}");
    assert_eq!(speed(&app), 60.0);
    assert!(apply_tunable_text(app.world_mut(), "nope", "()").is_err());
}

#[test]
fn replay_restores_recorded_tunables() {
    let mut original = app_in(dir_with(
        "replay",
        &[("wave.ron", "(sound_speed_mps: 150.0, courant: 0.5)")],
    ));
    step_fixed(&mut original, 120);
    let rec = recording(original.world());
    assert!(rec.header.tunables["wave"].contains("150.0"));

    let mut replay = headless_app(); // default dir: 90 m/s
    let ticks = install_replay(&mut replay, &rec).expect("install");
    assert_eq!(speed(&replay), 150.0);
    step_fixed(&mut replay, ticks);
    assert_eq!(
        replay.world().resource::<WorldChecksum>().history(),
        rec.checkpoints.as_slice()
    );

    // Tunables are part of the checksum: other values diverge.
    let mut other = headless_app();
    let mut changed = rec.clone();
    changed.header.tunables.insert(
        "wave".into(),
        "(sound_speed_mps: 151.0, courant: 0.5)".into(),
    );
    let ticks = install_replay(&mut other, &changed).expect("install");
    step_fixed(&mut other, ticks);
    assert!(
        rec.first_divergence(other.world().resource::<WorldChecksum>().history())
            .is_some()
    );
}

/// Windowed-mode hot reload, minus the window: an asset change (what the file
/// watcher produces) replaces the resource; a bad edit keeps the old values.
#[test]
fn hot_reload_applies_good_edits_and_ignores_bad_ones() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), StatesPlugin))
        .insert_resource(RuntimeMode::Windowed)
        .insert_resource(TimeUpdateStrategy::FixedTimesteps(1))
        .add_plugins(PingerCorePlugin);
    prepare_manual(&mut app);

    // Wait for the initial asset load of tuning/wave.ron.
    let loaded = |app: &App| app.world().resource::<Assets<TuningText>>().len() >= 2;
    for _ in 0..500 {
        if loaded(&app) {
            break;
        }
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(
        loaded(&app),
        "tuning texts never loaded through the asset loader"
    );
    app.update();
    assert_eq!(speed(&app), 90.0);

    let wave_id = {
        let texts = app.world().resource::<Assets<TuningText>>();
        texts
            .iter()
            .find(|(_, t)| t.0.contains("sound_speed_mps"))
            .map(|(id, _)| id)
            .expect("wave text asset")
    };
    let edit = |app: &mut App, text: &str| {
        app.world_mut()
            .resource_mut::<Assets<TuningText>>()
            .insert(wave_id, TuningText(text.into()))
            .expect("insert");
        app.update();
        app.update();
    };
    edit(&mut app, "(sound_speed_mps: 45.0, courant: 0.5)");
    assert_eq!(speed(&app), 45.0);
    assert!(app.world().resource::<TunablesInForce>().0["wave"].contains("45.0"));
    edit(&mut app, "(sound_speed_mps: oops");
    assert_eq!(
        speed(&app),
        45.0,
        "a malformed edit must keep the previous values"
    );
}

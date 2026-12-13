//! P5-01 / P5-09: the audio plugin, without an audio device.
//!
//! * Headless apps never build audio (no device, no audio thread).
//! * The real plugin on the offline backend: the buses exist in the
//!   Firewheel graph, a test tone on each bus reaches the master output,
//!   the volume settings (and `SetSetting` commands) reach the buses, and the
//!   hydrophone bus is spatialised.

use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy_seedling::node::DiffRate;
use bevy_seedling::prelude::{FirewheelNode, MainBus};
use pinger::audio::backend::OFFLINE_CHANNELS;
use pinger::audio::foley::DripState;
use pinger::audio::settings::MUTE_DB;
use pinger::audio::test_tone::{TestItem, TestPlacement, play_test_item, test_sequence};
use pinger::audio::{
    AudioOutput, AudioSettings, FoleyPlugin, HullBus, HydrophoneBus, OfflineAudio,
    PingerAudioPlugin, Sound, SoundBank, audio_enabled,
};
use pinger::cli::LaunchOptions;
use pinger::runtime::{HeadlessRunner, RuntimeMode, build_app};

fn opts(mode: RuntimeMode) -> LaunchOptions {
    LaunchOptions {
        mode,
        ticks: Some(1),
        ..Default::default()
    }
}

#[test]
fn only_the_windowed_game_has_audio() {
    assert!(audio_enabled(&opts(RuntimeMode::Windowed)));
    assert!(!audio_enabled(&LaunchOptions {
        no_audio: true,
        ..opts(RuntimeMode::Windowed)
    }));
    assert!(!audio_enabled(&opts(RuntimeMode::HeadlessCpu)));
    assert!(!audio_enabled(&opts(RuntimeMode::HeadlessGpu)));
}

#[test]
fn headless_cpu_app_has_no_audio_plugin() {
    let mut runner = HeadlessRunner::new(build_app(&opts(RuntimeMode::HeadlessCpu)));
    assert_eq!(runner.step(5), None);
    let app = runner.app();
    assert!(!app.is_plugin_added::<PingerAudioPlugin>());
    assert!(!app.is_plugin_added::<bevy_seedling::SeedlingCorePlugin>());
    // No hull foley either, so no condensation drips (P5-11).
    assert!(!app.is_plugin_added::<FoleyPlugin>());
    let world = app.world();
    assert!(world.get_resource::<DripState>().is_none());
    assert!(
        world
            .get_resource::<bevy_seedling::context::AudioContext>()
            .is_none()
    );
    assert!(world.get_resource::<AudioOutput>().is_none());
}

/// Needs a GPU: `PINGER_GPU_TESTS=1 scripts/check.sh`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_headless_app_has_no_audio_plugin() {
    let app = build_app(&opts(RuntimeMode::HeadlessGpu));
    assert!(!app.is_plugin_added::<PingerAudioPlugin>());
    assert!(
        app.world()
            .get_resource::<bevy_seedling::context::AudioContext>()
            .is_none()
    );
}

#[test]
fn audio_flags_are_windowed_only() {
    for args in [
        &["--headless", "cpu", "--ticks", "1", "--no-audio"][..],
        &["--headless", "cpu", "--ticks", "1", "--audio-test"][..],
        &["--no-audio", "--audio-test"][..],
        &["--headless", "cpu", "--ticks", "1", "--audio-bearing-test"][..],
        &["--no-audio", "--audio-bearing-test"][..],
        &["--dive", "--audio-bearing-test"][..],
    ] {
        assert!(
            LaunchOptions::parse(args.iter().copied()).is_err(),
            "{args:?}"
        );
    }
    let o = LaunchOptions::parse(["--audio-test"]).expect("parses");
    assert!(o.audio_test && audio_enabled(&o));
    let o = LaunchOptions::parse(["--audio-bearing-test"]).expect("parses");
    assert!(o.audio_bearing_test && audio_enabled(&o));
    let o = LaunchOptions::parse(["--no-audio"]).expect("parses");
    assert!(!audio_enabled(&o));
}

/// The plugin as the windowed game builds it, minus the device.
fn offline_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, AssetPlugin::default()))
        .add_plugins(PingerAudioPlugin::offline())
        // Diff ECS → audio every frame (the offline clock only moves when we render).
        .insert_resource(DiffRate(std::time::Duration::ZERO));
    app.finish();
    app.cleanup();
    // Startup: graph spawned; PostStartup: stream + bank; Last: connections.
    for _ in 0..3 {
        app.update();
    }
    app
}

fn render(app: &App, seconds: f32) -> Vec<f32> {
    let offline = app.world().resource::<OfflineAudio>();
    offline.render((seconds * offline.sample_rate() as f32) as usize)
}

/// Peak per channel (left, right).
fn peaks(buf: &[f32]) -> (f32, f32) {
    buf.as_chunks::<OFFLINE_CHANNELS>()
        .0
        .iter()
        .fold((0.0_f32, 0.0_f32), |(l, r), [fl, fr]| {
            (l.max(fl.abs()), r.max(fr.abs()))
        })
}

fn peak(buf: &[f32]) -> f32 {
    let (l, r) = peaks(buf);
    l.max(r)
}

fn play(app: &mut App, item: TestItem) {
    let bank = app.world().resource::<SoundBank>().clone();
    let mut commands = app.world_mut().commands();
    play_test_item(&mut commands, &bank, item).expect("bank has the sound");
    app.world_mut().flush();
    // Queue the sample (Last: pools, connections, flush to the processor).
    app.update();
}

/// Render in small steps with an app update between them, as a running
/// game would; returns everything rendered.
fn run_for(app: &mut App, seconds: f32) -> Vec<f32> {
    let step = 0.02;
    let mut out = Vec::new();
    let mut t = 0.0;
    while t < seconds {
        out.extend(render(app, step));
        app.update();
        t += step;
    }
    out
}

fn item(placement: TestPlacement) -> TestItem {
    TestItem {
        sound: Sound::TestTone,
        placement,
        label: "test",
    }
}

#[test]
fn offline_graph_has_both_buses_and_the_bank() {
    let mut app = offline_app();
    assert_eq!(*app.world().resource::<AudioOutput>(), AudioOutput::Offline);
    let bank = app.world().resource::<SoundBank>();
    assert_eq!(bank.sample_rate(), 48_000);
    for s in Sound::ALL {
        assert!(bank.get(s).is_some(), "{s:?} missing from the bank");
    }
    let world = app.world_mut();
    for (name, n) in [
        (
            "master",
            world
                .query_filtered::<&FirewheelNode, With<MainBus>>()
                .iter(world)
                .count(),
        ),
        (
            "hull",
            world
                .query_filtered::<&FirewheelNode, With<HullBus>>()
                .iter(world)
                .count(),
        ),
        (
            "hydrophone",
            world
                .query_filtered::<&FirewheelNode, With<HydrophoneBus>>()
                .iter(world)
                .count(),
        ),
    ] {
        assert_eq!(n, 1, "{name} bus has no audio node");
    }
    // Nothing plays by default.
    assert!(peak(&run_for(&mut app, 0.2)) < 1e-6);
}

#[test]
fn a_test_tone_on_each_bus_reaches_the_master() {
    let mut app = offline_app();
    assert!(peak(&run_for(&mut app, 0.1)) < 1e-6);

    play(&mut app, item(TestPlacement::Hull));
    let hull = run_for(&mut app, 1.2);
    let rate = app.world().resource::<OfflineAudio>().sample_rate() as f32;
    let window = |from_s: f32, to_s: f32| {
        let (a, b) = ((from_s * rate) as usize, (to_s * rate) as usize);
        &hull[a * OFFLINE_CHANNELS..b * OFFLINE_CHANNELS]
    };
    // The 0.8 s tone at −12 dB on a −6 dBFS buffer: 0.5 / 4 for its whole
    // length (the start may lag a block or two), then silence.
    for (from, to) in [(0.1, 0.3), (0.3, 0.5), (0.5, 0.7)] {
        let (l, r) = peaks(window(from, to));
        assert!(
            (l - 0.125).abs() < 0.01,
            "hull tone {from}–{to} s: left {l}"
        );
        // Dry and centred: both ears alike.
        assert!((l - r).abs() < 1e-4, "hull tone not centred: {l} / {r}");
    }
    assert!(peak(window(1.0, 1.2)) < 1e-4, "hull tone did not end");

    play(
        &mut app,
        item(TestPlacement::Hydrophone(Vec3::new(2.0, 0.0, 0.0))),
    );
    let right = run_for(&mut app, 0.4);
    let (l, r) = peaks(&right);
    assert!(r > 0.01, "hydrophone tone silent: {l} / {r}");
    assert!(
        r > 1.5 * l,
        "a tone from the right is not louder on the right: {l} / {r}"
    );
    run_for(&mut app, 0.8);

    play(
        &mut app,
        item(TestPlacement::Hydrophone(Vec3::new(-2.0, 0.0, 0.0))),
    );
    let left = run_for(&mut app, 0.4);
    let (l, r) = peaks(&left);
    assert!(
        l > 1.5 * r,
        "a tone from the left is not louder on the left: {l} / {r}"
    );
}

#[test]
fn bus_volumes_follow_the_settings() {
    let mut app = offline_app();
    // Mute the hull bus: a hull tone is silent, a hydrophone tone is not.
    app.world_mut().resource_mut::<AudioSettings>().hull_db = MUTE_DB;
    app.update();
    play(&mut app, item(TestPlacement::Hull));
    let muted = run_for(&mut app, 0.4);
    assert!(
        peak(&muted[muted.len() / 2..]) < 1e-4,
        "muted hull bus plays"
    );
    run_for(&mut app, 0.8);

    play(&mut app, item(TestPlacement::Hydrophone(Vec3::NEG_Z)));
    assert!(
        peak(&run_for(&mut app, 0.4)) > 0.01,
        "hydrophone bus muted too"
    );
    run_for(&mut app, 0.8);

    // −12 dB on the master: a quarter of the amplitude.
    let mut app = offline_app();
    play(&mut app, item(TestPlacement::Hull));
    let unity = peak(&run_for(&mut app, 0.4));
    run_for(&mut app, 0.8);
    app.world_mut().resource_mut::<AudioSettings>().master_db = -12.0;
    app.update();
    run_for(&mut app, 0.1);
    play(&mut app, item(TestPlacement::Hull));
    let quiet = peak(&run_for(&mut app, 0.4));
    let ratio = quiet / unity;
    assert!(
        (ratio - 10f32.powf(-12.0 / 20.0)).abs() < 0.05,
        "−12 dB master gave ×{ratio}"
    );
}

#[test]
fn the_test_sequence_covers_both_buses_and_every_placeholder() {
    let seq = test_sequence();
    assert!(seq.iter().any(|i| i.placement == TestPlacement::Hull));
    assert!(
        seq.iter()
            .any(|i| matches!(i.placement, TestPlacement::Hydrophone(o) if o.x > 0.0))
    );
    assert!(
        seq.iter()
            .any(|i| matches!(i.placement, TestPlacement::Hydrophone(o) if o.x < 0.0))
    );
    for s in Sound::ALL {
        assert!(seq.iter().any(|i| i.sound == s), "{s:?} not auditioned");
    }
    // Every item actually sounds through the graph.
    let mut app = offline_app();
    for it in seq {
        play(&mut app, it);
        let out = run_for(&mut app, 0.3);
        assert!(peak(&out) > 1e-3, "{} is silent", it.label);
        // Let loops and long sounds finish before the next.
        run_for(&mut app, 4.2);
    }
}

#[test]
fn set_setting_commands_change_the_volumes() {
    use pinger::command::CurrentCommands;
    use pinger_agent_protocol::{SettingValue, TickCommands, UiCommand};
    let mut app = offline_app();
    let set = |key: &str, db: f64| UiCommand::SetSetting {
        key: key.into(),
        value: SettingValue::Number(db),
    };
    app.insert_resource(CurrentCommands(TickCommands {
        ui: vec![
            set("audio.hull", MUTE_DB as f64),
            set("audio.hydrophone", -6.0),
            // Not audio: ignored here.
            UiCommand::SetSetting {
                key: "video.flicker".into(),
                value: SettingValue::Bool(false),
            },
        ],
        ..Default::default()
    }));
    app.world_mut().run_schedule(FixedUpdate);
    let s = *app.world().resource::<AudioSettings>();
    assert_eq!(
        (s.master_db, s.hull_db, s.hydrophone_db),
        (0.0, MUTE_DB, -6.0)
    );
    app.update();
    play(&mut app, item(TestPlacement::Hull));
    let out = run_for(&mut app, 0.4);
    assert!(
        peak(&out[out.len() / 2..]) < 1e-4,
        "SetSetting did not mute the hull bus"
    );
}

/// `--audio-bearing-test` on the offline backend: on the title screen a
/// contact loops on the hydrophone bus after the opening gap, ← / → turn
/// the listener, Space answers (logged, scored) and silences it.
#[test]
fn the_bearing_test_plays_a_contact_and_takes_answers() {
    use pinger::AppState;
    use pinger::audio::CueAudioTuning;
    use pinger::audio::bearing_test::{BearingTest, TRIALS};
    use pinger::tuning::Tuned;
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, AssetPlugin::default()))
        .add_plugins(PingerAudioPlugin {
            bearing_test: true,
            ..PingerAudioPlugin::offline()
        })
        .insert_resource(DiffRate(std::time::Duration::ZERO))
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(20),
        ))
        .insert_resource(Tuned(CueAudioTuning::default()))
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_state(AppState::Title);
    app.finish();
    app.cleanup();
    for _ in 0..3 {
        app.update();
    }
    // The opening gap (1.5 s; each update is 20 ms): silence.
    let quiet = run_for(&mut app, 0.6);
    assert!(peak(&quiet) < 1e-6, "the contact started before the gap");
    let test = app.world().resource::<BearingTest>();
    assert!(test.answers.is_empty());
    // Then a contact loops.
    run_for(&mut app, 1.0);
    let contact = run_for(&mut app, 0.5);
    assert!(peak(&contact) > 1e-3, "no contact");
    // Turn right for a while, then answer.
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::ArrowRight);
    for _ in 0..10 {
        app.update();
    }
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release(KeyCode::ArrowRight);
    keys.clear();
    keys.press(KeyCode::Space);
    app.update();
    let test = app.world().resource::<BearingTest>();
    assert_eq!(test.answers.len(), 1);
    // 10 updates of 20 ms at 60°/s.
    assert!(
        (test.answers[0].facing_deg - 12.0).abs() < 1e-3,
        "{:?}",
        test.answers
    );
    assert!(!test.done() && TRIALS > 1);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .clear();
    // The contact stops.
    run_for(&mut app, 0.3);
    let after = run_for(&mut app, 0.5);
    assert!(
        peak(&after) < 1e-4,
        "the contact kept playing after the answer"
    );
}

/// P6-04: the volumes of the player settings (what the settings menu
/// changes, at once while the clock is held) reach the buses.
#[test]
fn player_settings_volumes_reach_the_buses() {
    use pinger::settings::Settings;
    let mut app = offline_app();
    app.init_resource::<Settings>();
    app.update();
    play(&mut app, item(TestPlacement::Hull));
    let unity = peak(&run_for(&mut app, 0.4));
    run_for(&mut app, 0.8);

    // As the menu applies `SetSetting { key: "audio.hull", value: -12 }`.
    {
        let mut s = app.world_mut().resource_mut::<Settings>();
        assert!(s.apply(
            "audio.hull",
            &pinger_agent_protocol::SettingValue::Number(-12.0)
        ));
    }
    app.update();
    assert_eq!(app.world().resource::<AudioSettings>().hull_db, -12.0);
    let hull: Vec<f32> = {
        let mut q = app
            .world_mut()
            .query_filtered::<&bevy_seedling::prelude::VolumeNode, With<HullBus>>();
        q.iter(app.world()).map(|v| v.volume.decibels()).collect()
    };
    assert_eq!(hull.len(), 1);
    assert!((hull[0] + 12.0).abs() < 1e-3, "{hull:?}");
    run_for(&mut app, 0.1);
    play(&mut app, item(TestPlacement::Hull));
    let quiet = peak(&run_for(&mut app, 0.4));
    let ratio = quiet / unity;
    assert!(
        (ratio - 10f32.powf(-12.0 / 20.0)).abs() < 0.05,
        "−12 dB hull gave ×{ratio}"
    );
    run_for(&mut app, 0.8);

    // Muting the master silences everything.
    app.world_mut().resource_mut::<Settings>().audio.master_db = -60.0;
    app.update();
    run_for(&mut app, 0.1);
    play(&mut app, item(TestPlacement::Hydrophone(Vec3::NEG_Z)));
    let out = run_for(&mut app, 0.4);
    assert!(peak(&out[out.len() / 2..]) < 1e-4, "muted master plays");
}

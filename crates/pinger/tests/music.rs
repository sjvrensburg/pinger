//! Q345: the menu music, heard. The game with its real audio plugin on the
//! offline backend, driven through `UiCommand`s from the title to a dive:
//!
//! * the title's loop comes in, and stays under the title's menus;
//! * the briefing has its own, crossfaded;
//! * beginning the descent sinks it, and then the dive has no music;
//! * `audio.music` turns it down without touching the rest.

use bevy::prelude::*;
use pinger::audio::backend::OFFLINE_CHANNELS;
use pinger::audio::{
    AudioSettings, MusicTuning, MusicVoice, OfflineAudio, PingerAudioPlugin, Track,
};
use pinger::command::PendingCommands;
use pinger::flow::MenuOverlay;
use pinger::runtime::{RuntimeMode, build_app, prepare_manual, update_once};
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{SettingValue, UiCommand};

const HZ: usize = 60;

fn launch(settings: AudioSettings) -> App {
    let mut app = build_app(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 1,
        ..Default::default()
    });
    if !app.is_plugin_added::<AssetPlugin>() {
        app.add_plugins(AssetPlugin::default());
    }
    app.add_plugins(PingerAudioPlugin {
        settings: Some(settings),
        ..PingerAudioPlugin::offline()
    })
    .insert_resource(bevy_seedling::node::DiffRate(std::time::Duration::ZERO));
    prepare_manual(&mut app);
    app
}

/// All that was heard, for a listener (`PINGER_MUSIC_WAV=file.wav`).
#[derive(Resource, Default)]
struct Tape(Vec<f32>);

fn save(app: &mut App) {
    let Some(path) = std::env::var_os("PINGER_MUSIC_WAV") else {
        return;
    };
    let spec = hound::WavSpec {
        channels: OFFLINE_CHANNELS as u16,
        sample_rate: app.world().resource::<OfflineAudio>().sample_rate(),
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).expect("create wav");
    for x in &app.world().resource::<Tape>().0 {
        w.write_sample((x.clamp(-1.0, 1.0) * 32_767.0) as i16)
            .expect("write");
    }
    w.finalize().expect("finalize");
}

/// Run `seconds` at 60 frames a second; RMS of the output, dB.
fn listen(app: &mut App, seconds: f32) -> f32 {
    let (mut sum, mut n) = (0.0f64, 0usize);
    for _ in 0..(seconds * HZ as f32) as usize {
        update_once(app);
        let offline = app.world().resource::<OfflineAudio>();
        let x = offline.render(offline.sample_rate() as usize / HZ);
        sum += x.iter().map(|v| f64::from(v * v)).sum::<f64>();
        n += x.len();
        app.world_mut().get_resource_or_init::<Tape>().0.extend(x);
    }
    (10.0 * (sum / n.max(1) as f64).max(1e-12).log10()) as f32
}

fn tracks(app: &mut App) -> Vec<Track> {
    let mut q = app.world_mut().query::<&MusicVoice>();
    q.iter(app.world()).map(|v| v.track).collect()
}

fn ui(app: &mut App, cmd: UiCommand) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(cmd);
}

fn select(app: &mut App, id: &str) {
    ui(app, UiCommand::Select { id: id.into() });
}

fn state(app: &App) -> AppState {
    *app.world().resource::<State<AppState>>().get()
}

#[test]
fn the_menus_have_music_and_the_dive_has_none() {
    let mut app = launch(AudioSettings::default());
    let t = MusicTuning::default();

    // Decoding takes a second or two of frames, then it comes in.
    listen(&mut app, 10.0);
    assert_eq!(state(&app), AppState::Title);
    assert_eq!(tracks(&mut app), [Track::Title]);
    let title = listen(&mut app, 6.0);
    assert!(title > -45.0, "the title's music is heard: {title} dB");

    // A menu holds the clock, not the music.
    select(&mut app, "settings");
    let menu = listen(&mut app, 4.0);
    assert!(app.world().resource::<MenuOverlay>().is_open());
    assert_eq!(tracks(&mut app), [Track::Title]);
    assert!(menu > -45.0, "{menu} dB");

    // Turned down there, at once; and up again.
    let music = |db: f64| UiCommand::SetSetting {
        key: "audio.music".into(),
        value: SettingValue::Number(db),
    };
    ui(&mut app, music(-60.0));
    listen(&mut app, 0.5);
    let muted = listen(&mut app, 1.0);
    assert!(muted < -90.0, "muted music: {muted} dB");
    ui(&mut app, music(0.0));
    ui(&mut app, UiCommand::Back);
    listen(&mut app, 0.5);
    assert!(!app.world().resource::<MenuOverlay>().is_open());

    // The briefing: both for a moment, then its own.
    select(&mut app, "new_campaign");
    listen(&mut app, 1.0);
    assert_eq!(state(&app), AppState::Briefing);
    let mut both = tracks(&mut app);
    both.sort();
    assert_eq!(both, [Track::Title, Track::Briefing]);
    listen(&mut app, t.fade_out_s + 0.5);
    assert_eq!(tracks(&mut app), [Track::Briefing]);
    let briefing = listen(&mut app, 6.0);
    assert!(briefing > -45.0, "the briefing's music: {briefing} dB");

    // The descent.
    select(&mut app, "start_dive");
    for _ in 0..600 {
        if state(&app) == AppState::Dive {
            break;
        }
        listen(&mut app, 0.1);
    }
    assert_eq!(state(&app), AppState::Dive);
    listen(&mut app, t.sink_s * 0.5);
    let voice = {
        let mut q = app.world_mut().query::<&MusicVoice>();
        *q.single(app.world()).expect("still sinking")
    };
    assert_eq!(voice.track, Track::Briefing);
    assert!((0.4..0.6).contains(&voice.sunk), "{voice:?}");
    let dive = listen(&mut app, t.sink_s * 0.5 + 0.5);
    assert_eq!(tracks(&mut app), [], "a dive has no music");
    println!("title {title:.1}, briefing {briefing:.1}, first dive seconds {dive:.1} dB");
    println!("the dive itself {:.1} dB", listen(&mut app, 10.0));
    assert_eq!(tracks(&mut app), []);
    save(&mut app);
}

/// The sound of a dive is the approved mix: with music built in, a dive
/// started without a menu sounds as it does with the music muted.
#[test]
fn a_dive_never_plays_the_loops() {
    let mut app = launch(AudioSettings::default());
    listen(&mut app, 5.0);
    select(&mut app, "dive");
    listen(&mut app, 12.0);
    assert_eq!(state(&app), AppState::Dive);
    assert_eq!(tracks(&mut app), []);
    // Nor does pausing it.
    select(&mut app, "pause");
    listen(&mut app, 2.0);
    assert!(app.world().resource::<MenuOverlay>().is_open());
    assert_eq!(tracks(&mut app), []);
}

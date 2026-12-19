//! Moss's voiced lines (2026-12-18), driven headlessly through commands:
//!
//! * the dive opens with Moss's comms check, a few seconds in: a `moss_said`
//!   event with the line's text, and the subtitle state;
//! * a thermocline crossing drops the link (cutting him off), and when it
//!   comes back he says so;
//! * the same commands give the same lines on the same ticks.

use bevy::prelude::*;
use pinger::agent::AgentEvents;
use pinger::agent::events::collect_events;
use pinger::command::PendingCommands;
use pinger::flow::GameText;
use pinger::perception::{CommsDropout, MossComms, ThermoclineObservation};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::trench::CurrentSector;
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{GameEventKind, PilotAction, PilotCommand, TrimSetting};
use pinger_core::TrenchPos;
use pinger_trench::shared_test_sector;
use pinger_vessel::{MotionTuning, ResourceTuning};

const HZ: u64 = 60;

fn launch() -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 1,
        dive: true,
        ..Default::default()
    });
    app.init_resource::<AgentEvents>()
        .add_systems(FixedLast, collect_events);
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    app
}

/// Every `moss_said` so far: (tick, line, text).
fn said(app: &App) -> Vec<(u64, String, String)> {
    app.world()
        .resource::<AgentEvents>()
        .all()
        .iter()
        .filter_map(|e| match &e.kind {
            GameEventKind::MossSaid { line, text } => Some((e.tick, line.clone(), text.clone())),
            _ => None,
        })
        .collect()
}

fn speaking(app: &App) -> Option<String> {
    app.world()
        .resource::<MossComms>()
        .speaking
        .as_ref()
        .map(|s| s.id.clone())
}

fn place(app: &mut App, pos: TrenchPos) {
    let motion = app.world().resource::<Tuned<MotionTuning>>().0.clone();
    let resources = app.world().resource::<Tuned<ResourceTuning>>().0.clone();
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    *v = Vessel::new(pos, 0.0, &motion, &resources);
}

fn act(app: &mut App, trim: TrimSetting, action: PilotAction) {
    let mut p = app.world_mut().resource_mut::<PendingCommands>();
    p.set_pilot(PilotCommand {
        trim,
        ..Default::default()
    });
    p.push_action(action);
}

fn crossings(app: &App) -> u32 {
    app.world().resource::<ThermoclineObservation>().count
}

#[test]
fn the_dive_opens_with_mosss_comms_check() {
    let mut app = launch();
    let lines = GameText::default().moss;
    let open = lines
        .lines
        .iter()
        .find(|l| l.id == "dive_start")
        .expect("a dive_start line");
    step_fixed(&mut app, u64::from(open.after_s) * HZ - 10);
    assert!(said(&app).is_empty(), "nothing before {} s", open.after_s);
    step_fixed(&mut app, 20);
    let s = said(&app);
    assert_eq!(s.len(), 1, "{s:?}");
    assert_eq!(s[0].1, "dive_start");
    assert_eq!(s[0].2, open.text, "the transcript is the line's text");
    assert_eq!(speaking(&app).as_deref(), Some("dive_start"));
    // He finishes, and does not say it again.
    step_fixed(&mut app, u64::from(open.ms) * HZ / 1000 + 5 * HZ);
    assert_eq!(speaking(&app), None);
    assert_eq!(said(&app).len(), 1);
}

#[test]
fn a_layer_cuts_him_off_and_he_greets_the_link_back() {
    let mut app = launch();
    let layer = app
        .world()
        .resource::<CurrentSector>()
        .volume
        .thermoclines()[0]
        .depth_m;
    // Let the opening line start, then cross the layer while he speaks.
    step_fixed(&mut app, 4 * HZ);
    assert_eq!(speaking(&app).as_deref(), Some("dive_start"));
    let c = shared_test_sector().chimney.a;
    place(&mut app, TrenchPos::new(c.x, c.y, layer - 1.5));
    act(&mut app, TrimSetting::Negative, PilotAction::Flood);
    run_until(
        &mut app,
        |w| w.resource::<ThermoclineObservation>().count > 0,
        40 * HZ,
    )
    .expect("crossed down");
    step_fixed(&mut app, 1);
    let t = sim_tick(&app);
    assert!(app.world().resource::<CommsDropout>().active(t));
    assert_eq!(speaking(&app), None, "the dropout cuts the line");
    // The link comes back on its own (the dropout ends).
    run_until(
        &mut app,
        |w| {
            let t = w.resource::<pinger::sim::SimTick>().0;
            !w.resource::<CommsDropout>().active(t)
        },
        30 * HZ,
    )
    .expect("link back");
    step_fixed(&mut app, 2);
    let s = said(&app);
    assert!(
        s.iter().any(|(_, l, _)| l == "link_back"),
        "he greets the link coming back: {s:?}"
    );
    assert!(crossings(&app) >= 1);
}

#[test]
fn the_same_commands_give_the_same_lines() {
    let run = || {
        let mut app = launch();
        step_fixed(&mut app, 20 * HZ);
        said(&app)
    };
    let a = run();
    assert!(!a.is_empty());
    assert_eq!(a, run());
}

/// The real audio plugin on the offline backend, the hydrophone bus muted.
fn launch_with_audio() -> App {
    use pinger::audio::{AudioSettings, PingerAudioPlugin};
    let mut app = pinger::runtime::build_app(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 1,
        dive: true,
        ..Default::default()
    });
    if !app.is_plugin_added::<AssetPlugin>() {
        app.add_plugins(AssetPlugin::default());
    }
    app.add_plugins(PingerAudioPlugin {
        settings: Some(AudioSettings {
            hydrophone_db: pinger::audio::settings::MUTE_DB,
            ..Default::default()
        }),
        ..PingerAudioPlugin::offline()
    })
    .insert_resource(bevy_seedling::node::DiffRate(std::time::Duration::ZERO));
    pinger::runtime::prepare_manual(&mut app);
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    app
}

/// Render `ticks` ticks of audio; their RMS.
fn audio_rms(app: &mut App, ticks: u64) -> f32 {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for _ in 0..ticks {
        step_fixed(app, 1);
        let offline = app.world().resource::<pinger::audio::OfflineAudio>();
        let x = offline.render(offline.sample_rate() as usize / HZ as usize);
        sum += x.iter().map(|v| f64::from(v * v)).sum::<f64>();
        n += x.len();
    }
    (sum / n.max(1) as f64).sqrt() as f32
}

#[test]
fn his_voice_plays_on_the_cabin_speaker_while_he_speaks() {
    let mut app = launch_with_audio();
    let bank = app
        .world()
        .get_resource::<pinger::audio::comms::CommsVoiceBank>()
        .expect("the voice bank is built when the stream starts")
        .clone();
    assert!(
        bank.0.contains_key("dive_start"),
        "the shipped take: {:?}",
        bank.0.keys().collect::<Vec<_>>()
    );
    let open = GameText::default()
        .moss
        .lines
        .into_iter()
        .find(|l| l.id == "dive_start")
        .expect("line");
    let before = audio_rms(&mut app, u64::from(open.after_s) * HZ - 20);
    assert_eq!(speaking(&app), None);
    let during = audio_rms(&mut app, 3 * HZ);
    assert_eq!(speaking(&app).as_deref(), Some("dive_start"));
    assert!(
        during > 1.5 * before.max(1e-5),
        "the take is heard: rms {before} before, {during} during"
    );
}

fn set_o2(app: &mut App, pct: f64) {
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    v.resources.o2_pct = pct;
}

fn lines_said(app: &App) -> Vec<String> {
    said(app).into_iter().map(|(_, l, _)| l).collect()
}

/// Q285: Moss calls the air at half and again when its alarm lights.
#[test]
fn moss_calls_the_air_at_half_and_at_the_warning() {
    let mut app = launch();
    // Past the opening line.
    step_fixed(&mut app, 14 * HZ);
    assert_eq!(lines_said(&app), ["dive_start"]);
    // Just above half: the 20-minute clock takes it under within seconds.
    set_o2(&mut app, 50.2);
    step_fixed(&mut app, 6 * HZ);
    assert_eq!(lines_said(&app), ["dive_start", "air_half"]);
    step_fixed(&mut app, 6 * HZ);
    set_o2(&mut app, 30.2);
    step_fixed(&mut app, 6 * HZ);
    assert_eq!(
        lines_said(&app),
        ["dive_start", "air_half", "air_warning"],
        "the O2 alarm lights at 30 %"
    );
}

/// Into the chamber's north wall at `throttle`; the lines Moss said.
fn hit_the_wall(throttle: f32) -> Vec<String> {
    let mut app = launch();
    step_fixed(&mut app, 14 * HZ);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            throttle,
            ..Default::default()
        });
    run_until(
        &mut app,
        |w| w.resource::<pinger::perception::ImpactObservation>().count > 0,
        90 * HZ,
    )
    .expect("the sub reaches the wall");
    step_fixed(&mut app, 2);
    lines_said(&app)
}

/// Q286: a bump into the chamber wall gets a word from Moss; a ram that
/// knocks out a system gets the knock line instead.
#[test]
fn moss_remarks_on_a_bump_and_on_a_knock() {
    // About 1.3 m/s: below the 1.5 m/s knock.
    assert_eq!(hit_the_wall(0.2), ["dive_start", "bump"]);
    // Full speed: the bow hits, the sonar is knocked out.
    assert_eq!(hit_the_wall(1.0), ["dive_start", "knock"]);
}

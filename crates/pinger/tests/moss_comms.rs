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
use pinger::wave::PhosphorField;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{GameEventKind, PilotAction, PilotCommand, PingKind, TrimSetting};
use pinger_core::TrenchPos;
use pinger_trench::shared_test_sector;
use pinger_vessel::{MotionTuning, ResourceTuning};

const HZ: u64 = 60;

/// Places in the test sector, the ping fired there (due north) and whether it
/// lights enough of the amber contours near the sub to point at.
const AMBER_PLACES: [([f32; 3], PingKind, bool); 6] = [
    ([110.0, 256.0, 3040.0], PingKind::Tick, true),
    ([147.0, 282.0, 3045.0], PingKind::Tick, true),
    ([335.0, 300.0, 3145.0], PingKind::Tick, true),
    ([110.0, 256.0, 3040.0], PingKind::Sweep, true),
    ([205.0, 312.5, 3058.5], PingKind::Sweep, false),
    ([335.0, 300.0, 3145.0], PingKind::Sweep, false),
];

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

fn said_line(app: &App, id: &str) -> (u64, String, String) {
    said(app)
        .into_iter()
        .find(|(_, l, _)| l == id)
        .expect("the line was said")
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
    assert_eq!(hit_the_wall(0.2), ["dive_start", "bump_calm_1"]);
    // Full speed: the bow hits, the sonar is knocked out.
    assert_eq!(hit_the_wall(1.0), ["dive_start", "knock"]);
}

/// Q304 (the lead's third dive: the Listener bit a sub that sat still, and
/// Moss said "DAMMIT, PILOT!"). The Listener's body over a sub at rest: the
/// hull takes the hit, and Moss whispers that something hit it. No bump
/// remark, then or after.
#[test]
fn a_listener_that_hits_a_still_sub_is_not_called_a_bump() {
    use pinger::ai::listener_body::{ListenerBody, ListenerBodyTuning};
    let mut app = launch();
    step_fixed(&mut app, 14 * HZ);
    assert_eq!(lines_said(&app), ["dive_start"]);
    let (at, hull_before) = {
        let mut q = app.world_mut().query::<&Vessel>();
        let v = q.single(app.world()).expect("one sub");
        (v.state.pos, v.resources.hull_pct)
    };
    let tuning = app.world().resource::<Tuned<ListenerBodyTuning>>().0;
    app.world_mut()
        .spawn(ListenerBody::new(7, at, 0.0, &tuning));
    step_fixed(&mut app, 3);
    let hull = {
        let mut q = app.world_mut().query::<&Vessel>();
        q.single(app.world()).expect("one sub").resources.hull_pct
    };
    assert!(hull < hull_before - 20.0, "the hull took the hit: {hull}");
    let after: Vec<String> = lines_said(&app).into_iter().skip(1).collect();
    assert_eq!(after, ["struck_1"], "whispered: something hit you");
    let (_, _, text) = said_line(&app, "struck_1");
    assert!(text.contains("SOMETHING HIT YOU"), "{text}");
    step_fixed(&mut app, 12 * HZ);
    assert!(
        !lines_said(&app).iter().any(|l| l.starts_with("bump_")),
        "{:?}",
        lines_said(&app)
    );
}

#[test]
fn co2_calls_for_the_scrubber_without_claiming_oxygen_is_low() {
    let mut app = launch();
    step_fixed(&mut app, 14 * HZ);
    {
        let mut q = app.world_mut().query::<&mut Vessel>();
        q.single_mut(app.world_mut())
            .expect("sub")
            .resources
            .co2_pct = 1.99;
    }
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            scrubber: false,
            ..Default::default()
        });
    step_fixed(&mut app, 2 * HZ);
    assert!(lines_said(&app).contains(&"co2_warning".into()));
    assert!(!lines_said(&app).contains(&"air_warning".into()));
    {
        let mut q = app.world_mut().query::<&mut Vessel>();
        q.single_mut(app.world_mut())
            .expect("sub")
            .resources
            .co2_pct = 3.49;
    }
    step_fixed(&mut app, 2 * HZ);
    assert_eq!(speaking(&app).as_deref(), Some("co2_critical"));
    assert!(!lines_said(&app).contains(&"air_critical".into()));
}

#[test]
fn silent_running_on_an_old_fix_gets_no_navigation_nag() {
    let mut app = launch();
    step_fixed(&mut app, 14 * HZ);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            thrusters: false,
            scrubber: false,
            heater: false,
            ..Default::default()
        });
    step_fixed(&mut app, 80 * HZ);
    assert!(!lines_said(&app).contains(&"no_progress".into()));
}

/// Q292: hanging over a recorder but well above it, pinging without coming
/// down: Moss's nudge names the height, not the rock.
#[test]
fn hanging_high_over_a_recorder_moss_says_to_take_her_down() {
    let mut app = launch();
    step_fixed(&mut app, 14 * HZ);
    // 20 m above the test sector's recorder B, 5 m to its west.
    place(&mut app, TrenchPos::new(295.0, 350.0, 3072.0));
    for _ in 0..5 {
        act(
            &mut app,
            TrimSetting::default(),
            PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            },
        );
        step_fixed(&mut app, 1);
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .set_pilot(PilotCommand::default());
        step_fixed(&mut app, 20 * HZ);
    }
    let fix = app
        .world()
        .resource::<pinger::perception::Guidance>()
        .fix
        .clone()
        .expect("a fix");
    assert_eq!(fix.called.down_m, Some(20), "{:?}", fix.called);
    let said = lines_said(&app);
    assert!(said.contains(&"no_progress_high".into()), "{said:?}");
    assert!(!said.contains(&"no_progress".into()), "{said:?}");
    let (_, _, text) = said_line(&app, "no_progress_high");
    assert!(text.contains("TAKE HER DOWN"), "{text}");
}

/// Q290: with a recorder inside the arm's reach Moss says so, once for the
/// visit, and using the arm brings his next line instead.
#[test]
fn moss_says_when_a_recorder_is_in_reach() {
    let mut app = launch();
    // Past the opening line.
    step_fixed(&mut app, 14 * HZ);
    assert_eq!(lines_said(&app), ["dive_start"]);
    // The test sector's recorder B (recorders.ron `test_sector`).
    place(&mut app, TrenchPos::new(300.0, 350.0, 3090.0));
    step_fixed(&mut app, 4);
    let lamp = app
        .world()
        .resource::<pinger::perception::HudState>()
        .cargo
        .expect("cargo panel");
    assert!(lamp.in_reach, "{lamp:?}");
    assert_eq!(lines_said(&app), ["dive_start", "recorder_in_reach"]);
    let (_, _, text) = said(&app).pop().expect("the line");
    assert!(text.contains("USE THE ARM"), "{text}");
    // Holding still there: he does not repeat himself.
    step_fixed(&mut app, 20 * HZ);
    assert_eq!(lines_said(&app), ["dive_start", "recorder_in_reach"]);
    // The arm: 3 s of work, then the recorder is aboard.
    act(&mut app, TrimSetting::default(), PilotAction::Manipulator);
    step_fixed(&mut app, 5 * HZ);
    assert_eq!(
        lines_said(&app),
        ["dive_start", "recorder_in_reach", "recorder_aboard"]
    );
}

/// Q314: the first ping that lights amber contours gets Moss's line about
/// them, once a dive, and the amber he points at is on the scope then. He
/// says nothing of it before a ping, or where a ping lights none.
#[test]
fn moss_explains_the_amber_lines_once_when_a_ping_lights_some() {
    let bright = |app: &App| {
        app.world()
            .resource::<PhosphorField>()
            .texels()
            .iter()
            .filter(|t| t.amber > 0.3)
            .count()
    };
    let ping = |app: &mut App, kind: PingKind| {
        act(
            app,
            TrimSetting::default(),
            PilotAction::Ping {
                kind,
                aim_deg: None,
            },
        );
        step_fixed(app, 1);
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .set_pilot(PilotCommand::default());
        let mut most = 0;
        for _ in 0..HZ {
            step_fixed(app, 1);
            most = most.max(bright(app));
        }
        most
    };
    let count = |app: &App| {
        lines_said(app)
            .iter()
            .filter(|l| *l == "amber_lines")
            .count()
    };
    let lines = GameText::default().moss;
    let least = lines.amber_min_cells as usize;
    for (at, kind, lit) in AMBER_PLACES {
        let mut app = launch();
        place(&mut app, TrenchPos::new(at[0], at[1], at[2]));
        // Past the opening line; no ping yet, so nothing is amber.
        step_fixed(&mut app, 10 * HZ);
        assert_eq!((count(&app), bright(&app)), (0, 0), "{at:?}");
        place(&mut app, TrenchPos::new(at[0], at[1], at[2]));
        step_fixed(&mut app, 2);
        let seen = ping(&mut app, kind);
        assert_eq!(count(&app), usize::from(lit), "{at:?}: {seen} cells lit");
        if lit {
            assert!(seen >= least, "{at:?}: only {seen} cells lit");
        }
        if lit {
            step_fixed(&mut app, 20 * HZ);
            ping(&mut app, kind);
            assert_eq!(count(&app), 1, "once a dive");
            let (_, _, text) = said_line(&app, "amber_lines");
            assert!(text.contains("ROCK ABOVE YOU, OR BELOW"), "{text}");
        }
    }
}

/// Catch missing takes and stale durations whenever a line is re-recorded.
#[test]
fn every_shipped_moss_line_has_matching_audio_and_animation() {
    let text = GameText::default();
    let clips_dir = GameText::default_dir()
        .parent()
        .expect("assets directory")
        .join(pinger::console::clips::CLIP_DIR);
    let sheets = pinger::console::clips::load_sheets(&clips_dir, &text);
    for line in &text.moss.lines {
        let path = pinger::audio::comms::voice_dir().join(format!("{}.wav", line.id));
        let reader = hound::WavReader::open(&path).expect("shipped take");
        let duration_ms = 1000.0 * reader.duration() as f64 / reader.spec().sample_rate as f64;
        assert!(
            (duration_ms - f64::from(line.ms)).abs() <= 1.0,
            "{}: duration {duration_ms} vs {}",
            line.id,
            line.ms
        );
        if line.frames > 0 {
            assert_eq!(
                sheets.0.get(&line.id).expect("shipped animation").0.len(),
                line.frames as usize,
                "{}: truncated animation sheet",
                line.id
            );
            assert!(
                (f64::from(line.frames) * 100.0 - duration_ms).abs() < 250.0,
                "{}: stale mouth animation",
                line.id
            );
        }
    }
}

#[test]
fn scrubber_commands_recover_from_silent_running_but_oxygen_keeps_falling() {
    let mut app = launch();
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            thrusters: false,
            scrubber: false,
            heater: false,
            ..Default::default()
        });
    step_fixed(&mut app, 60 * HZ);
    let cabin = |app: &mut App| {
        let mut q = app.world_mut().query::<&Vessel>();
        let r = &q.single(app.world()).expect("sub").resources;
        (r.co2_pct, r.o2_pct)
    };
    let (dark_co2, dark_o2) = cabin(&mut app);
    assert!((dark_co2 - 1.3).abs() < 0.01);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            thrusters: false,
            scrubber: true,
            heater: false,
            ..Default::default()
        });
    step_fixed(&mut app, 120 * HZ);
    let (recovered_co2, recovered_o2) = cabin(&mut app);
    assert!((recovered_co2 - 0.5).abs() < 0.01);
    assert!((dark_o2 - recovered_o2 - 10.0).abs() < 0.01);
}

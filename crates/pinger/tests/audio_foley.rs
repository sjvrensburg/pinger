//! P5-02: hull foley, driven headlessly through pilot commands, with the
//! real audio plugin on the offline backend (the "windowed-equivalent" app
//! P5-10 also uses: a `headless-cpu` dive plus `PingerAudioPlugin::offline()`).
//!
//! * Each sound starts and stops with its system (loops by sampler entity,
//!   and by what reaches the master output).
//! * Every `self` cue is voiced exactly once, on the hull bus; world cues
//!   never are (they are the hydrophone's, P5-03): no double play.
//! * Creaks come faster and play higher and louder further past the rated
//!   depth, and not at all within it.
//! * Headless runs build no foley.

use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy_seedling::node::DiffRate;
use bevy_seedling::prelude::PlaybackSettings;
use pinger::AppState;
use pinger::LaunchOptions;
use pinger::acoustics::AcousticsSystems;
use pinger::audio::foley::{FoleyState, FoleySystems};
use pinger::audio::{
    FoleyTuning, FoleyVoice, HullPool, HydrophonePool, OfflineAudio, PingerAudioPlugin, Sound,
    SoundFiles,
};
use pinger::command::PendingCommands;
use pinger::emission::SoundEmitted;
use pinger::perception::HearingState;
use pinger::runtime::{RuntimeMode, build_app, prepare_manual};
use pinger::sim::SimTick;
use pinger::testing::{run_until, sim_tick, step_fixed};
use pinger::tuning::{Tuned, pin_tunable_text};
use pinger::vessel::Vessel;
use pinger_agent_protocol::{PilotAction, PilotCommand, PingKind, TrimSetting};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind, TrenchPos};
use pinger_vessel::ResourceTuning;

/// Every foley voice started: (tick, sound, cue, playback speed).
#[derive(Resource, Default)]
struct Started(Vec<(u64, Sound, Option<u64>, f64)>);

fn record_starts(
    tick: Res<SimTick>,
    added: Query<(&FoleyVoice, &PlaybackSettings), Added<FoleyVoice>>,
    mut log: ResMut<Started>,
) {
    for (v, p) in &added {
        log.0.push((tick.0, v.sound, v.cue_id, p.speed));
    }
}

/// World sounds to inject: (tick, metres east of the sub, kind).
#[derive(Resource, Default)]
struct Inject(Vec<(u64, f32, EmissionKind)>);

fn inject(
    tick: Res<SimTick>,
    plan: Res<Inject>,
    subs: Query<&Vessel>,
    mut out: MessageWriter<SoundEmitted>,
) {
    let Ok(sub) = subs.single() else { return };
    for &(t, east, kind) in plan.0.iter().filter(|p| p.0 == tick.0) {
        let p = sub.state.pos;
        out.write(SoundEmitted(Emission {
            kind,
            pos: TrenchPos::new(p.x + east, p.y, p.z),
            t: (t - 1) as f64 / FIXED_TICK_HZ,
            source_level_db: 140.0,
            band: Band::Mid,
            duration_s: 0.3,
            directivity: None,
        }));
    }
}

/// A `headless-cpu` dive with the real audio plugin on the offline backend.
fn launch() -> App {
    let mut app = build_app(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive: true,
        ..Default::default()
    });
    if !app.is_plugin_added::<AssetPlugin>() {
        app.add_plugins(AssetPlugin::default());
    }
    app.insert_resource(SoundFiles { dir: None })
        .add_plugins(PingerAudioPlugin::offline())
        .insert_resource(DiffRate(std::time::Duration::ZERO))
        .init_resource::<Started>()
        .init_resource::<Inject>()
        .add_systems(Update, record_starts.after(FoleySystems))
        .add_systems(FixedUpdate, inject.before(AcousticsSystems::Record));
    prepare_manual(&mut app);
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 2);
    app
}

fn pilot(app: &mut App, cmd: PilotCommand) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(cmd);
}

fn command(scrubber: bool, heater: bool, thrusters: bool) -> PilotCommand {
    PilotCommand {
        scrubber,
        heater,
        thrusters,
        ..Default::default()
    }
}

/// The loops playing now.
fn loops(app: &mut App) -> Vec<Sound> {
    let world = app.world_mut();
    let mut v: Vec<Sound> = world
        .query::<&FoleyVoice>()
        .iter(world)
        .filter(|v| v.sound.loops())
        .map(|v| v.sound)
        .collect();
    v.sort();
    v
}

fn starts_of(app: &App, sound: Sound) -> usize {
    app.world()
        .resource::<Started>()
        .0
        .iter()
        .filter(|s| s.1 == sound)
        .count()
}

/// Render `seconds` of the graph, one fixed tick (and app update) per 1/60 s.
fn run_audio(app: &mut App, seconds: f32) -> Vec<f32> {
    let ticks = (seconds * FIXED_TICK_HZ as f32).round() as usize;
    let mut out = Vec::new();
    for _ in 0..ticks {
        step_fixed(app, 1);
        let offline = app.world().resource::<OfflineAudio>();
        out.extend(offline.render(offline.sample_rate() as usize / FIXED_TICK_HZ as usize));
    }
    out
}

fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0.0_f32, |m, x| m.max(x.abs()))
}

#[test]
fn foley_starts_and_stops_with_each_system() {
    let mut app = launch();
    // The default command runs the scrubber, heater and (idle) thrusters.
    pilot(&mut app, command(true, true, true));
    let out = run_audio(&mut app, 0.3);
    assert_eq!(
        loops(&mut app),
        vec![Sound::ScrubberHum, Sound::HeaterTick, Sound::ThrusterHum]
    );
    assert!(peak(&out[out.len() / 2..]) > 1e-3, "the hull is silent");

    // Each switch stops its own sound, and only that.
    pilot(&mut app, command(false, true, true));
    step_fixed(&mut app, 2);
    assert_eq!(loops(&mut app), vec![Sound::HeaterTick, Sound::ThrusterHum]);
    pilot(&mut app, command(false, false, true));
    step_fixed(&mut app, 2);
    assert_eq!(loops(&mut app), vec![Sound::ThrusterHum]);

    // Throttle raises the thrusters' pitch while they play.
    let speed = |app: &mut App| {
        let world = app.world_mut();
        world
            .query::<(&FoleyVoice, &PlaybackSettings)>()
            .iter(world)
            .find(|(v, _)| v.sound == Sound::ThrusterHum)
            .map(|(_, p)| p.speed)
            .expect("thrusters playing")
    };
    let idle = speed(&mut app);
    pilot(
        &mut app,
        PilotCommand {
            throttle: 1.0,
            ..command(false, false, true)
        },
    );
    step_fixed(&mut app, 120);
    assert!(speed(&mut app) > idle + 0.2, "{idle} → {}", speed(&mut app));

    // Dark: nothing plays, and the hull falls silent.
    pilot(&mut app, command(false, false, false));
    step_fixed(&mut app, 2);
    assert_eq!(loops(&mut app), Vec::<Sound>::new());
    let out = run_audio(&mut app, 0.5);
    assert!(peak(&out[out.len() / 2..]) < 1e-4, "dark hull still sounds");

    // The pumps run only while they move water.
    pilot(
        &mut app,
        PilotCommand {
            trim: TrimSetting::Negative,
            ..command(false, false, false)
        },
    );
    let started = run_until(
        &mut app,
        |w| {
            let mut q = w.try_query::<&FoleyVoice>().expect("query");
            q.iter(w).any(|v| v.sound == Sound::PumpLoop)
        },
        60,
    );
    assert!(started.is_some(), "pumps never sounded");
    let stopped = run_until(
        &mut app,
        |w| {
            let mut q = w.try_query::<&FoleyVoice>().expect("query");
            !q.iter(w).any(|v| v.sound == Sound::PumpLoop)
        },
        60 * 120,
    );
    assert!(stopped.is_some(), "pumps never stopped");
    assert_eq!(starts_of(&app, Sound::PumpLoop), 1);

    // One-shots: one per event.
    for (action, sound) in [
        (PilotAction::Blow, Sound::VentHiss),
        (PilotAction::Flood, Sound::FloodRush),
        (
            PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            },
            Sound::PingTick,
        ),
    ] {
        pilot(
            &mut app,
            PilotCommand {
                actions: vec![action],
                ..command(false, false, false)
            },
        );
        step_fixed(&mut app, 1);
        pilot(&mut app, command(false, false, false));
        step_fixed(&mut app, 3);
        assert_eq!(starts_of(&app, sound), 1, "{action:?}");
    }
}

#[test]
fn every_self_cue_is_voiced_once_and_world_cues_never() {
    let mut app = launch();
    // A world sound 40 m east every half second: heard, with a bearing.
    app.world_mut().resource_mut::<Inject>().0 = (1..20)
        .map(|k| (sim_tick(&app) + 30 * k, 40.0, EmissionKind::Impact))
        .collect();
    let script: Vec<(u64, PilotCommand)> = vec![
        (0, command(true, true, true)),
        (20, command(false, true, true)),
        (25, command(true, true, true)),
        (
            40,
            PilotCommand {
                actions: vec![PilotAction::Ping {
                    kind: PingKind::Sweep,
                    aim_deg: None,
                }],
                ..command(true, true, true)
            },
        ),
        (41, command(true, true, true)),
        (
            60,
            PilotCommand {
                actions: vec![PilotAction::Blow],
                trim: TrimSetting::Positive,
                throttle: 0.6,
                ..command(true, false, true)
            },
        ),
        (61, command(true, false, true)),
        (200, command(false, false, false)),
        (
            300,
            PilotCommand {
                // The arm (P6-02) only works with a recorder in reach, so
                // flood instead: another one-shot self cue.
                actions: vec![PilotAction::Flood],
                ..command(false, false, false)
            },
        ),
        (301, command(false, false, false)),
        (500, command(false, false, false)),
    ];
    // Every cue the hydrophone heard: id → (signature, self).
    let mut cues: BTreeMap<u64, (&'static str, bool)> = BTreeMap::new();
    let start = sim_tick(&app);
    let end = start + script.last().expect("script").0;
    let mut next = 0;
    while sim_tick(&app) < end {
        let t = sim_tick(&app) - start;
        while next < script.len() && script[next].0 <= t {
            pilot(&mut app, script[next].1.clone());
            next += 1;
        }
        step_fixed(&mut app, 1);
        let hearing = app.world().resource::<HearingState>();
        for c in hearing.active().chain(hearing.recent()) {
            cues.insert(c.id, (c.signature_id, c.is_self));
        }
    }
    let started = &app.world().resource::<Started>().0;
    let mut voiced: BTreeMap<u64, Vec<Sound>> = BTreeMap::new();
    for &(_, sound, cue, _) in started {
        let cue = cue.expect("every voice in a dive has a cue");
        voiced.entry(cue).or_default().push(sound);
    }
    let own_cues = cues.values().filter(|c| c.1).count();
    let world = cues.values().filter(|c| !c.1).count();
    assert!(
        own_cues >= 8,
        "too few self cues to mean anything: {cues:?}"
    );
    assert!(world >= 5, "no world cues heard: {cues:?}");
    for (id, (sig, is_self)) in &cues {
        let v = voiced.get(id).cloned().unwrap_or_default();
        if *is_self {
            let want = Sound::for_signature(sig).expect("a sound for every self cue");
            assert_eq!(v, vec![want], "self cue {id} ({sig}) voiced {v:?}");
        } else {
            assert!(v.is_empty(), "world cue {id} ({sig}) voiced by the foley");
        }
    }
    for id in voiced.keys() {
        assert!(cues.contains_key(id), "voice for unknown cue {id}");
    }
    // Foley samplers live in the hull pool only.
    let world = app.world_mut();
    let in_hydrophone = world
        .query_filtered::<(), (With<FoleyVoice>, With<HydrophonePool>)>()
        .iter(world)
        .count();
    assert_eq!(in_hydrophone, 0);
    let in_hull = world
        .query_filtered::<(), (With<FoleyVoice>, Without<HullPool>)>()
        .iter(world)
        .count();
    assert_eq!(in_hull, 0, "a foley voice outside the hull pool");
}

/// Pin the hull rating so the sub, where it is, is `over` past it.
fn rate_hull(app: &mut App, over: f32) {
    let world = app.world_mut();
    let depth = world
        .query::<&Vessel>()
        .single(world)
        .expect("a sub")
        .state
        .pos
        .z;
    let mut r: ResourceTuning = world.resource::<Tuned<ResourceTuning>>().0.clone();
    r.depth_rating_m = depth / (1.0 + over);
    let text = ron::to_string(&r).expect("ron");
    pin_tunable_text(world, "resources", &text).expect("valid resources");
}

/// Creaks heard in `seconds` at `over` past the rating: (count, mean speed).
fn creaks(over: f32, seconds: f32) -> (usize, f64) {
    let mut app = launch();
    pilot(&mut app, command(false, false, false));
    rate_hull(&mut app, over);
    let from = app.world().resource::<Started>().0.len();
    step_fixed(&mut app, (seconds * FIXED_TICK_HZ as f32) as u64);
    let speeds: Vec<f64> = app.world().resource::<Started>().0[from..]
        .iter()
        .filter(|s| s.1 == Sound::HullCreak)
        .map(|s| s.3)
        .collect();
    let mean = speeds.iter().sum::<f64>() / speeds.len().max(1) as f64;
    (speeds.len(), mean)
}

#[test]
fn creaks_intensify_past_the_rated_depth() {
    let (within, _) = creaks(-0.05, 8.0);
    let (just, just_speed) = creaks(0.02, 8.0);
    let (deep, deep_speed) = creaks(0.25, 8.0);
    assert_eq!(within, 0, "creaks within the rating");
    assert!(just >= 1, "no creak just past the rating");
    assert!(deep > 2 * just, "{just} creaks just past, {deep} deep");
    assert!(
        deep_speed > just_speed + 0.3,
        "creak pitch {just_speed} → {deep_speed}"
    );
}

#[test]
fn headless_runs_have_no_foley() {
    let mut app = build_app(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive: true,
        ..Default::default()
    });
    prepare_manual(&mut app);
    step_fixed(&mut app, 30);
    let world = app.world_mut();
    assert!(world.get_resource::<FoleyState>().is_none());
    assert!(world.get_resource::<FoleyTuning>().is_none());
    assert_eq!(world.query::<&FoleyVoice>().iter(world).count(), 0);
}

#[test]
fn a_heard_encounter_brings_in_breath_and_silence_lets_it_settle() {
    let mut app = launch();
    pilot(&mut app, command(false, false, false));
    let start = sim_tick(&app);
    // An audible body passing to starboard; no creature position is handed
    // to the presentation. The emission traverses the real hearing pipeline.
    app.world_mut().resource_mut::<Inject>().0 = (1..=180)
        .map(|k| (start + k, 10.0, EmissionKind::ListenerPresence))
        .collect();
    step_fixed(&mut app, 4 * 60);
    assert!(starts_of(&app, Sound::BreathCalm) > 0);
    let breath_count = |app: &mut App| {
        let world = app.world_mut();
        world
            .query::<&FoleyVoice>()
            .iter(world)
            .filter(|v| {
                matches!(
                    v.sound,
                    Sound::BreathCalm | Sound::BreathHeavy | Sound::BreathLaboured
                )
            })
            .count()
    };
    assert!(breath_count(&mut app) > 0);
    // Normal air throughout; the creature's departure, not a resource edit,
    // settles the breath. No suffocation loop for an encounter alone.
    step_fixed(&mut app, 10 * 60);
    assert_eq!(breath_count(&mut app), 0);
    assert_eq!(starts_of(&app, Sound::BreathLaboured), 0);
}

fn move_sub(app: &mut App, at: [f32; 3]) {
    let world = app.world_mut();
    let mut subs = world.query::<&mut Vessel>();
    let mut sub = subs.single_mut(world).expect("one sub");
    sub.state.pos = TrenchPos::new(at[0], at[1], at[2]);
    sub.state.vel = Default::default();
}

/// Q290: the cabin tone sounds once when a recorder comes within the arm's
/// reach (the cargo lamp `in_reach`), not while it stays there, and not
/// again at once when the sub drifts out and back.
#[test]
fn a_recorder_coming_into_reach_sounds_the_tone_once() {
    // The test sector's recorder B (recorders.ron `test_sector`).
    const REC_B: [f32; 3] = [300.0, 350.0, 3092.0];
    let mut app = launch();
    let home = {
        let world = app.world_mut();
        let p = world
            .query::<&Vessel>()
            .single(world)
            .expect("one sub")
            .state
            .pos;
        [p.x, p.y, p.z]
    };
    pilot(&mut app, command(false, false, false));
    step_fixed(&mut app, 30);
    assert_eq!(starts_of(&app, Sound::ReachTone), 0, "nothing in reach yet");

    let in_reach = |app: &App| {
        app.world()
            .resource::<pinger::perception::HudState>()
            .cargo
            .is_some_and(|c| c.in_reach)
    };
    move_sub(&mut app, REC_B);
    step_fixed(&mut app, 4);
    assert!(in_reach(&app), "the lamp is on over the recorder");
    assert_eq!(starts_of(&app, Sound::ReachTone), 1);
    {
        let started = &app.world().resource::<Started>().0;
        let tone = started
            .iter()
            .find(|s| s.1 == Sound::ReachTone)
            .expect("the tone");
        assert_eq!(tone.2, None, "the tone voices no cue");
    }
    // Holding there: no more tones.
    step_fixed(&mut app, 2 * FIXED_TICK_HZ as u64);
    assert_eq!(starts_of(&app, Sound::ReachTone), 1);

    // Out and straight back in: inside the gap, silent.
    move_sub(&mut app, home);
    step_fixed(&mut app, 4);
    assert!(!in_reach(&app));
    move_sub(&mut app, REC_B);
    step_fixed(&mut app, 4);
    assert!(in_reach(&app));
    assert_eq!(starts_of(&app, Sound::ReachTone), 1, "within the gap");

    // Away for longer than the gap, then back: it sounds again.
    let gap_s = app.world().resource::<FoleyTuning>().reach_tone_gap_s;
    move_sub(&mut app, home);
    step_fixed(&mut app, (f64::from(gap_s) * FIXED_TICK_HZ) as u64 + 10);
    move_sub(&mut app, REC_B);
    step_fixed(&mut app, 4);
    assert_eq!(starts_of(&app, Sound::ReachTone), 2);
}

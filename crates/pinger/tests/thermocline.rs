//! P5-04: thermocline crossings, driven headlessly through pilot commands.
//!
//! * The sub crosses the test sector's thermocline down (flooding) and back
//!   up (blowing): one `ThermoclineCrossed` each, the observation, the agent
//!   event, and the comms dropout hook for P6-03.
//! * The same in a generated sector, at one of its own layers.
//! * The hydrophone bus's low-pass sweep reaches the audio graph (the real
//!   audio plugin on the offline backend): the filter node is in the graph
//!   and its cutoff dives and reopens over half a second after the crossing.
//! * The CRT static burst in the composite's uniform (`headless-gpu`):
//!   capped, flicker untouched, and gone with `video.static` 0.

use bevy::prelude::*;
use firewheel::nodes::svf::SvfNode;
use pinger::agent::AgentEvents;
use pinger::agent::events::collect_events;
use pinger::audio::{
    AudioSettings, HydrophonePool, HydrophoneSweep, OfflineAudio, PingerAudioPlugin, Sound,
    SoundBank, SoundFiles,
};
use pinger::command::PendingCommands;
use pinger::perception::{
    CommsDropout, CrossingDirection, ThermoclineCrossed, ThermoclineFxTuning,
    ThermoclineObservation,
};
use pinger::runtime::{RuntimeMode, build_app, prepare_manual};
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::trench::{CurrentSector, SectorChoice};
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{GameEventKind, PilotAction, PilotCommand, SettingValue, UiCommand};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{DensityField, TrenchPos};
use pinger_trench::shared_test_sector;
use pinger_vessel::{MotionTuning, ResourceTuning};

const HZ: u64 = 60;

/// Collects every crossing message (the hook's consumers read these).
#[derive(Resource, Default)]
struct Crossed(Vec<ThermoclineCrossed>);

fn collect(mut msgs: MessageReader<ThermoclineCrossed>, mut log: ResMut<Crossed>) {
    log.0.extend(msgs.read().copied());
}

fn opts(mode: RuntimeMode, seed: u64, sector: Option<SectorChoice>) -> LaunchOptions {
    LaunchOptions {
        mode,
        seed,
        dive: true,
        sector,
        ..Default::default()
    }
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

/// Add the crossing log and the agent events, enter the dive, run a tick.
fn enter(mut app: App) -> App {
    // `AgentEventsPlugin`'s parts (the app is already finished).
    app.init_resource::<Crossed>()
        .init_resource::<AgentEvents>()
        .add_systems(FixedLast, collect_events)
        .add_systems(FixedPostUpdate, collect);
    run_until(&mut app, in_dive, 10).expect("dive entered");
    step_fixed(&mut app, 1);
    app
}

fn launch(seed: u64, sector: Option<SectorChoice>) -> App {
    enter(headless_app_with(&opts(
        RuntimeMode::HeadlessCpu,
        seed,
        sector,
    )))
}

/// Put the sub at `pos`, at rest and trimmed neutral there (scenario setup).
fn place(app: &mut App, pos: TrenchPos) {
    let motion = app.world().resource::<Tuned<MotionTuning>>().0.clone();
    let resources = app.world().resource::<Tuned<ResourceTuning>>().0.clone();
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    *v = Vessel::new(pos, 0.0, &motion, &resources);
}

fn depth(app: &mut App) -> f32 {
    let mut q = app.world_mut().query::<&Vessel>();
    q.single(app.world()).expect("one sub").state.pos.z
}

fn act(app: &mut App, trim: pinger_agent_protocol::TrimSetting, action: Option<PilotAction>) {
    let mut p = app.world_mut().resource_mut::<PendingCommands>();
    p.set_pilot(PilotCommand {
        trim,
        ..Default::default()
    });
    if let Some(a) = action {
        p.push_action(a);
    }
}

fn obs(app: &App) -> ThermoclineObservation {
    app.world().resource::<ThermoclineObservation>().clone()
}

/// Flood and trim down until the sub crosses a layer going down (within
/// `max_s`), then blow and trim up until it crosses back. Returns the two
/// crossings.
fn down_and_up(app: &mut App, max_s: u64) -> (ThermoclineCrossed, ThermoclineCrossed) {
    use pinger_agent_protocol::TrimSetting::{Negative, Positive};
    let before = obs(app).count;
    act(app, Negative, Some(PilotAction::Flood));
    if run_until(
        app,
        |w| w.resource::<ThermoclineObservation>().count > before,
        max_s * HZ,
    )
    .is_none()
    {
        panic!("no crossing going down (at {} m)", depth(app));
    }
    let down = obs(app).last.expect("crossed");
    act(app, Positive, Some(PilotAction::Blow));
    if run_until(
        app,
        |w| w.resource::<ThermoclineObservation>().count > before + 1,
        max_s * HZ,
    )
    .is_none()
    {
        panic!("no crossing going up (at {} m)", depth(app));
    }
    let up = obs(app).last.expect("crossed");
    (down, up)
}

fn crossing_events(app: &App) -> Vec<(u64, GameEventKind)> {
    app.world()
        .resource::<AgentEvents>()
        .all()
        .iter()
        .filter(|e| matches!(e.kind, GameEventKind::ThermoclineCrossed { .. }))
        .map(|e| (e.tick, e.kind.clone()))
        .collect()
}

#[test]
fn the_sub_crosses_the_test_sectors_thermocline_down_and_up() {
    let s = shared_test_sector();
    let mut app = launch(1, None);
    let layer = app
        .world()
        .resource::<CurrentSector>()
        .volume
        .thermoclines()[0]
        .depth_m;
    assert_eq!(layer, 3100.0);
    // Idling in chamber A, far above the layer: nothing.
    step_fixed(&mut app, 30);
    assert_eq!(obs(&app).count, 0);
    assert!(
        !app.world()
            .resource::<CommsDropout>()
            .active(sim_tick(&app))
    );

    // In the chimney from B down to C, just above the layer.
    let c = s.chimney.a;
    place(&mut app, TrenchPos::new(c.x, c.y, layer - 1.5));
    step_fixed(&mut app, 5);
    assert_eq!(
        obs(&app).count,
        0,
        "placing above the layer crosses nothing"
    );
    let (down, up) = down_and_up(&mut app, 40);
    let h = ThermoclineFxTuning::default().hysteresis_m;

    assert_eq!(down.direction, CrossingDirection::Down);
    assert_eq!(down.depth_m, layer);
    assert_eq!(up.direction, CrossingDirection::Up);
    assert!(up.tick > down.tick);
    assert_eq!(obs(&app).count, 2);
    assert!(depth(&mut app) < layer - h + 1.0);

    // Every crossing was a message, and an agent event on its tick.
    assert_eq!(app.world().resource::<Crossed>().0, [down, up]);
    let events = crossing_events(&app);
    assert_eq!(
        events,
        [
            (
                down.tick,
                GameEventKind::ThermoclineCrossed {
                    direction: pinger_agent_protocol::CrossingDirection::Down,
                    depth_m: layer
                }
            ),
            (
                up.tick,
                GameEventKind::ThermoclineCrossed {
                    direction: pinger_agent_protocol::CrossingDirection::Up,
                    depth_m: layer
                }
            ),
        ]
    );

    // The comms dropout hook: out from the last crossing for `dropout_s`.
    let d = *app.world().resource::<CommsDropout>();
    let ticks = ThermoclineFxTuning::default().dropout_ticks();
    assert_eq!((d.from_tick, d.until_tick), (up.tick, up.tick + ticks));
    assert!(d.active(up.tick) && d.active(up.tick + ticks - 1));
    assert!(!d.active(up.tick + ticks));
}

#[test]
fn a_generated_sector_crosses_its_own_layer() {
    let mut app = launch(7, Some(SectorChoice::generated(0)));
    let volume = app.world().resource::<CurrentSector>().volume.clone();
    let layers: Vec<f32> = volume.thermoclines().iter().map(|t| t.depth_m).collect();
    assert!(!layers.is_empty(), "generated sectors have thermoclines");
    // A column of open water across a layer (its chimney): 6 m above to 6 m
    // below, with room round it.
    let open = |x: f32, y: f32, z: f32| {
        [(0.0, 0.0), (3.0, 0.0), (-3.0, 0.0), (0.0, 3.0), (0.0, -3.0)]
            .iter()
            .all(|(dx, dy)| volume.density(TrenchPos::new(x + dx, y + dy, z)) < 0.2)
    };
    let mut spot = None;
    'search: for &z in &layers {
        for y in (8..volume.height() as i32 - 8).step_by(2) {
            for x in (8..volume.width() as i32 - 8).step_by(2) {
                let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                if (-6..=6).all(|dz| open(x, y, z + dz as f32)) {
                    spot = Some(TrenchPos::new(x, y, z - 1.5));
                    break 'search;
                }
            }
        }
    }
    let start = spot.expect("an open column across a thermocline");
    place(&mut app, start);
    step_fixed(&mut app, 5);
    assert_eq!(obs(&app).count, 0);
    let (down, up) = down_and_up(&mut app, 40);
    assert_eq!(down.direction, CrossingDirection::Down);
    assert_eq!(up.direction, CrossingDirection::Up);
    assert!(layers.contains(&down.depth_m) && layers.contains(&up.depth_m));
    assert_eq!(crossing_events(&app).len(), 2);
    assert!(app.world().resource::<CommsDropout>().active(up.tick));
}

/// Two identical runs cross on the same ticks with the same checksums (the
/// crossings are hashed).
#[test]
fn crossings_are_deterministic() {
    use pinger::determinism::WorldChecksum;

    let c = shared_test_sector().chimney.a;
    let run = || {
        let mut app = launch(3, None);
        place(&mut app, TrenchPos::new(c.x, c.y, 3098.5));
        let crossings = down_and_up(&mut app, 40);
        step_fixed(&mut app, 30);
        let checks = app.world().resource::<WorldChecksum>().history().to_vec();
        (crossings, checks, sim_tick(&app))
    };
    let (a, b) = (run(), run());
    assert!(!a.1.is_empty());
    assert_eq!(a, b);
}

// --- audio ------------------------------------------------------------------

/// A `headless-cpu` dive with the real audio plugin on the offline backend
/// (the "windowed-equivalent" app of P5-02 / P5-10).
fn launch_with_audio() -> App {
    let mut app = build_app(&opts(RuntimeMode::HeadlessCpu, 1, None));
    if !app.is_plugin_added::<AssetPlugin>() {
        app.add_plugins(AssetPlugin::default());
    }
    // The hull bus muted: only the hydrophone bus reaches the output.
    app.insert_resource(SoundFiles { dir: None })
        .add_plugins(PingerAudioPlugin {
            settings: Some(AudioSettings {
                hull_db: pinger::audio::settings::MUTE_DB,
                ..Default::default()
            }),
            ..PingerAudioPlugin::offline()
        })
        .insert_resource(bevy_seedling::node::DiffRate(std::time::Duration::ZERO));
    prepare_manual(&mut app);
    enter(app)
}

fn sweep_cutoff(app: &mut App) -> (f32, bool) {
    let w = app.world_mut();
    let mut q = w.query_filtered::<(&SvfNode, Has<bevy_seedling::prelude::FirewheelNode>), With<HydrophoneSweep>>();
    let found: Vec<(f32, bool)> = q
        .iter(w)
        .map(|(n, in_graph)| (n.cutoff_hz, in_graph))
        .collect();
    assert_eq!(found.len(), 1, "one sweep filter");
    found[0]
}

/// A steady 440 Hz tone looping on the hydrophone bus, ahead.
fn play_tone(app: &mut App) {
    use bevy::ecs::system::RunSystemOnce;
    use bevy_seedling::prelude::sample_effects;
    let ok = app
        .world_mut()
        .run_system_once(|mut commands: Commands, bank: Res<SoundBank>| {
            let player = bank.player(Sound::TestTone, 0.0).expect("bank").looping();
            commands.spawn((
                HydrophonePool,
                player,
                sample_effects![
                    pinger::audio::buses::sample_volume(-6.0),
                    pinger::audio::buses::default_hrtf()
                ],
            ));
        });
    ok.expect("tone");
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// Step one tick and render that tick's audio.
fn tick_audio(app: &mut App) -> Vec<f32> {
    step_fixed(app, 1);
    let offline = app.world().resource::<OfflineAudio>();
    offline.render(offline.sample_rate() as usize / FIXED_TICK_HZ as usize)
}

#[test]
fn the_low_pass_sweep_reaches_the_hydrophone_bus() {
    use pinger_agent_protocol::TrimSetting::Negative;

    let s = shared_test_sector();
    let c = s.chimney.a;
    let mut app = launch_with_audio();
    let t = app.world().resource::<Tuned<ThermoclineFxTuning>>().sweep;
    for _ in 0..3 {
        tick_audio(&mut app);
    }
    let (open, in_graph) = sweep_cutoff(&mut app);
    assert!(in_graph, "the sweep filter is a node of the audio graph");
    assert_eq!(open, t.open_hz, "wide open at rest");

    play_tone(&mut app);
    place(&mut app, TrenchPos::new(c.x, c.y, 3098.5));
    act(&mut app, Negative, Some(PilotAction::Flood));
    let mut ticks = 0;
    let mut before = Vec::new();
    while obs(&app).count == 0 {
        let out = tick_audio(&mut app);
        assert!(out.iter().all(|x| x.is_finite()));
        before.push(rms(&out));
        assert_eq!(sweep_cutoff(&mut app).0, t.open_hz, "no sweep before");
        ticks += 1;
        assert!(ticks < 40 * HZ, "no crossing");
    }
    let crossed = obs(&app).last.expect("crossed").tick;
    // The cutoff over the next 0.6 s, one value per tick.
    let mut curve = vec![sweep_cutoff(&mut app).0];
    let mut level = Vec::new();
    for _ in 0..(0.8 * FIXED_TICK_HZ) as usize {
        let out = tick_audio(&mut app);
        assert!(out.iter().all(|x| x.is_finite()));
        level.push(rms(&out));
        curve.push(sweep_cutoff(&mut app).0);
    }
    // What reaches the output: the tone drops by more than 10 dB at the
    // bottom of the sweep (440 Hz over a 300 Hz, 24 dB/octave low-pass) and
    // comes back once the filter is open.
    let steady = before[before.len() - 10..].iter().sum::<f32>() / 10.0;
    assert!(steady > 1e-3, "the tone plays: {steady}");
    let dip = level[4..12].iter().copied().fold(f32::MAX, f32::min);
    let after = level[level.len() - 5..].iter().sum::<f32>() / 5.0;
    let db = |x: f32| 20.0 * (x / steady).log10();
    assert!(db(dip) < -10.0, "dull at the dip: {:.1} dB", db(dip));
    assert!(db(after).abs() < 1.5, "open again: {:.1} dB", db(after));
    eprintln!(
        "tone at the dip {:.1} dB, after {:.1} dB",
        db(dip),
        db(after)
    );
    curve.truncate((0.6 * FIXED_TICK_HZ) as usize + 1);
    assert_eq!(sim_tick(&app), crossed + level.len() as u64);
    let (bottom_at, bottom) = curve
        .iter()
        .copied()
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("ticks");
    // Tick by tick the node follows the sweep curve.
    for (i, c) in curve.iter().enumerate() {
        let want = pinger::audio::thermocline::sweep_cutoff_hz(&t, Some(i as u64));
        assert_eq!(*c, want, "tick {i} after the crossing");
    }
    let dip_ticks = (f64::from(t.dip_s) * FIXED_TICK_HZ).round() as usize;
    assert_eq!(bottom_at, dip_ticks, "the bottom at dip_s");
    assert!(bottom < t.floor_hz * 1.05, "down to the floor: {bottom}");
    assert!(
        curve[1] < t.open_hz && curve[1] > bottom,
        "it starts at once"
    );
    let end = (f64::from(t.duration_s) * FIXED_TICK_HZ).round() as usize;
    assert_eq!(curve[end], t.open_hz, "open again after duration_s");
    assert!(curve[end..].iter().all(|c| *c == t.open_hz));
}

// --- CRT static (GPU) -------------------------------------------------------

/// The composite's uniform as drawn now.
fn crt_params(app: &mut App) -> pinger::crt::CrtParams {
    use pinger::crt::{CrtMaterial, CrtScreen};
    let w = app.world_mut();
    let mut q = w.query_filtered::<&MeshMaterial2d<CrtMaterial>, With<CrtScreen>>();
    let handle = q.iter(w).next().expect("a CRT view").0.clone();
    w.resource::<Assets<CrtMaterial>>()
        .get(&handle)
        .expect("the material")
        .params
}

/// A `headless-gpu` dive through the chimney with the static setting at
/// `strength`: the uniform's noise and flicker each tick from the crossing
/// for 0.7 s, and a screenshot at the burst's peak. `None` without an adapter.
fn gpu_burst(
    strength: f64,
) -> Option<(Vec<(f32, f32)>, pinger::perception::ScreenshotObservation)> {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use pinger::perception::{LatestScreenshot, ScreenshotCapture};
    use pinger_agent_protocol::TrimSetting::Negative;

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&opts(RuntimeMode::HeadlessGpu, 1, None))
    }));
    let app = match built {
        Ok(app)
            if app
                .world()
                .contains_resource::<bevy::render::renderer::RenderDevice>() =>
        {
            app
        }
        _ => return None,
    };
    let mut app = enter(app);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::SetSetting {
            key: "video.static".into(),
            value: SettingValue::Number(strength),
        });
    step_fixed(&mut app, 2);
    let c = shared_test_sector().chimney.a;
    place(&mut app, TrenchPos::new(c.x, c.y, 3098.5));
    act(&mut app, Negative, Some(PilotAction::Flood));
    run_until(
        &mut app,
        |w| w.resource::<ThermoclineObservation>().count > 0,
        40 * HZ,
    )
    .expect("crossing");
    let attack = ThermoclineFxTuning::default().static_burst.attack_s;
    let peak = (f64::from(attack) * FIXED_TICK_HZ).round() as usize;
    let mut seen = Vec::new();
    let mut shot = None;
    for i in 0..(0.7 * FIXED_TICK_HZ) as usize {
        let p = crt_params(&mut app);
        seen.push((p.noise_intensity, p.flicker_intensity));
        if i + 2 == peak {
            // The readback lags two ticks: this shows the peak.
            app.world_mut().insert_resource(ScreenshotCapture::Once);
        }
        step_fixed(&mut app, 1);
        if shot.is_none() {
            shot = app.world().resource::<LatestScreenshot>().0.clone();
        }
    }
    Some((seen, shot.expect("a screenshot of the burst")))
}

/// The static burst in the composite's uniform: it rises above the scope's
/// noise floor, never past the cap, never touches flicker, and is gone by
/// `duration_s`; with `video.static` 0 the uniform never changes. The peak
/// frames go to the test tmp dir for eyeballing.
#[test]
#[ignore = "needs a GPU adapter (PINGER_GPU_TESTS=1)"]
fn gpu_the_static_burst_is_capped_and_follows_the_setting() {
    let Some((full, shot)) = gpu_burst(1.0) else {
        eprintln!(
            "gpu_the_static_burst_is_capped_and_follows_the_setting: no GPU adapter; skipped"
        );
        return;
    };
    let (none, calm) = gpu_burst(0.0).expect("adapter");
    let crt = pinger::crt::CrtTuning::default();
    let b = ThermoclineFxTuning::default().static_burst;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (name, s) in [("static-burst.png", &shot), ("static-burst-off.png", &calm)] {
        std::fs::write(dir.join(name), s.to_png().expect("png")).expect("write");
        eprintln!("frame: {}", dir.join(name).display());
    }

    let max = full.iter().map(|p| p.0).fold(0.0, f32::max);
    assert!(
        max > crt.noise_intensity + 0.5 * b.noise,
        "the burst shows: {max}"
    );
    assert!(max <= b.noise_cap + 1e-6, "capped: {max}");
    assert!(
        full.iter().all(|p| p.1 == crt.flicker_intensity),
        "flicker untouched"
    );
    let end = (f64::from(b.duration_s) * FIXED_TICK_HZ).ceil() as usize + 1;
    assert!(
        full[end..].iter().all(|p| p.0 == crt.noise_intensity),
        "over by duration_s"
    );
    assert!(
        none.iter()
            .all(|p| *p == (crt.noise_intensity, crt.flicker_intensity)),
        "video.static 0: no burst"
    );
    // On screen: more speckle (mean brightness up a little), nothing strobes.
    let mean = |s: &pinger::perception::ScreenshotObservation| {
        let (w, h) = (s.size.x, s.size.y);
        let mut sum = 0u64;
        for y in 0..h {
            for x in 0..w {
                sum += u64::from(s.pixel(x, y).expect("in frame")[1]);
            }
        }
        sum as f64 / f64::from(w * h) / 255.0
    };
    let (lit, dark) = (mean(&shot), mean(&calm));
    assert!(lit > dark, "static adds speckle: {lit} vs {dark}");
    assert!(lit - dark < 0.1, "gently: mean green +{:.3}", lit - dark);
}

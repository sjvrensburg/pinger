//! P3-10: the sub's hydrophone, driven headlessly (`headless-cpu`) through
//! `build_app` and `PendingCommands`, read through the fair agent
//! observation. There are no creatures yet, so world sounds are injected by
//! a test system that writes `SoundEmitted` before the sounds-in-flight store
//! records them (the way creature producers will).
//!
//! Covers: masking by own noise (running dark reveals a contact full
//! throttle hides), the arrival delay at two sound speeds, the scrubber as a
//! `self` cue that ends when switched off, the `heard` event, determinism and
//! replay, and the fair observation (no origin or range).

use bevy::prelude::*;
use pinger::AppState;
use pinger::LaunchOptions;
use pinger::acoustics::{AcousticsSystems, SoundsInFlight, tick_at_or_after};
use pinger::agent::events::{AgentEvents, collect_events};
use pinger::agent::observe::observation;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::command::PendingCommands;
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::emission::SoundEmitted;
use pinger::perception::HearingState;
use pinger::runtime::RuntimeMode;
use pinger::sim::SimTick;
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger_acoustics::timing::WaveTiming;
use pinger_agent_protocol::{
    Channel, GameEventKind, HeardCue, HearingReadout, ObsConfig, PilotAction, PilotCommand,
    PingKind, SoundBand, UiCommand,
};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind, TrenchPos};

/// Sounds to inject: (fixed tick, offset from the sub's position at that
/// tick in metres east / north / down, kind, level, band).
#[derive(Resource, Default)]
struct Inject(Vec<(u64, Vec3, EmissionKind, f32, Band)>);

/// Where each injected sound really started (the test's oracle).
#[derive(Resource, Default)]
struct Injected(Vec<(u64, TrenchPos)>);

fn inject(
    tick: Res<SimTick>,
    plan: Res<Inject>,
    subs: Query<&Vessel>,
    mut out: MessageWriter<SoundEmitted>,
    mut log: ResMut<Injected>,
) {
    let Ok(sub) = subs.single() else {
        return;
    };
    for &(t, off, kind, level, band) in plan.0.iter().filter(|p| p.0 == tick.0) {
        let p = sub.state.pos;
        let pos = TrenchPos::new(p.x + off.x, p.y + off.y, p.z + off.z);
        out.write(SoundEmitted(Emission {
            kind,
            pos,
            t: (t - 1) as f64 / FIXED_TICK_HZ,
            source_level_db: level,
            band,
            duration_s: 0.3,
            directivity: None,
        }));
        log.0.push((t, pos));
    }
}

fn launch(seed: u64, dive: bool) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed,
        dive,
        ..Default::default()
    });
    // These tests place their own sounds. The buoy's beacon sounds from the
    // start of a dive (Q301) and is heard from the test sector's spawn, so
    // it is switched off here.
    pinger::tuning::apply_tunable_text(
        app.world_mut(),
        "recorders",
        "(buoy_beacon: (level_db: 0.0, band: High, duration_s: 0.3, period_s: 2.5))",
    )
    .expect("recorders override");
    app.init_resource::<Inject>()
        .init_resource::<Injected>()
        .init_resource::<AgentEvents>()
        .add_systems(FixedUpdate, inject.before(AcousticsSystems::Record))
        .add_systems(FixedLast, collect_events);
    app
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

fn enter(app: &mut App) {
    run_until(app, in_dive, 10).expect("dive entered");
    step_fixed(app, 1);
}

fn pilot(app: &mut App, cmd: PilotCommand) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(cmd);
}

fn dark() -> PilotCommand {
    PilotCommand {
        scrubber: false,
        heater: false,
        thrusters: false,
        ..Default::default()
    }
}

fn heard(app: &App) -> HearingReadout {
    observation(app.world(), Channel::Fair, &ObsConfig::default())
        .heard
        .expect("a hearing readout in a dive")
}

fn all(r: &HearingReadout) -> impl Iterator<Item = &HeardCue> {
    r.active.iter().chain(&r.recent)
}

fn world_cues(app: &App) -> Vec<HeardCue> {
    all(&heard(app)).filter(|c| !c.is_self).cloned().collect()
}

/// Schedule a sound `off` from the sub `ticks_ahead` ticks from now.
fn schedule(app: &mut App, ticks_ahead: u64, off: Vec3, kind: EmissionKind, level: f32) -> u64 {
    let at = sim_tick(app) + ticks_ahead;
    app.world_mut()
        .resource_mut::<Inject>()
        .0
        .push((at, off, kind, level, Band::Low));
    at
}

/// 30 m north of the spawn (chamber A's centre, radius 45 m): open water
/// all the way, so 30.3 dB of loss (20 log 30 + 0.025 · 30) and no
/// occlusion or thermocline.
const NORTH_30: Vec3 = Vec3::new(0.0, 30.0, 0.0);

#[test]
fn running_dark_reveals_a_contact_that_full_throttle_masks() {
    // A 110 dB impact 30 m away arrives at ~79.7 dB. Needed: 68 dB dark
    // (ambient 62 + 6), ~91 dB at full throttle (thrusters 125 - 40 isolation).
    let run = |cmd: PilotCommand| {
        let mut app = launch(1, true);
        enter(&mut app);
        pilot(&mut app, cmd);
        step_fixed(&mut app, 30);
        schedule(&mut app, 1, NORTH_30, EmissionKind::Impact, 110.0);
        step_fixed(&mut app, 60);
        world_cues(&app)
    };
    let quiet = run(dark());
    assert_eq!(quiet.len(), 1, "heard running dark: {quiet:?}");
    let c = &quiet[0];
    assert_eq!(c.signature_id, "impact");
    assert_eq!(c.band, SoundBand::Low);
    assert!((79..=81).contains(&c.level_db), "{c:?}");
    assert!((16..=19).contains(&c.snr_db), "{c:?}");
    assert!(!c.is_self);
    let b = c.bearing_deg.expect("a bearing");
    assert!(b <= 10 || b >= 350, "north: {b}");

    let idle = run(PilotCommand::default());
    assert_eq!(
        idle.len(),
        1,
        "idle (everything on, no throttle) still hears it"
    );

    let loud = run(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    assert!(loud.is_empty(), "masked at full throttle: {loud:?}");
}

#[test]
fn a_cue_arrives_after_the_travel_time_at_two_sound_speeds() {
    for speed in [90.0f32, 60.0] {
        let mut app = launch(2, true);
        enter(&mut app);
        app.world_mut()
            .resource_mut::<Tuned<WaveTiming>>()
            .sound_speed_mps = speed;
        pilot(&mut app, dark());
        step_fixed(&mut app, 5);
        let at = schedule(&mut app, 1, NORTH_30, EmissionKind::Impact, 120.0);
        step_fixed(&mut app, 1);
        let origin = app.world().resource::<Injected>().0[0].1;
        let mut q = app.world_mut().query::<&Vessel>();
        let sub = q.single(app.world()).expect("sub").state.pos;
        let r =
            ((origin.x - sub.x).powi(2) + (origin.y - sub.y).powi(2) + (origin.z - sub.z).powi(2))
                .sqrt();
        let t_emit = (at - 1) as f64 / FIXED_TICK_HZ;
        let want = ((t_emit + f64::from(r) / f64::from(speed)) * FIXED_TICK_HZ).ceil() as u64;
        assert_eq!(want, tick_at_or_after(t_emit + f64::from(r / speed)));
        while sim_tick(&app) < want - 1 {
            step_fixed(&mut app, 1);
            assert!(
                world_cues(&app).is_empty(),
                "{speed}: early at {}",
                sim_tick(&app)
            );
        }
        step_fixed(&mut app, 1);
        let cues = world_cues(&app);
        assert_eq!(cues.len(), 1, "{speed}: {cues:?}");
        assert_eq!(cues[0].onset_tick, want, "{speed} m/s over {r} m");
        // 30 m: 20 ticks at 90 m/s, 30 at 60 m/s.
        let delay = want - at;
        assert!(
            delay.abs_diff((r / speed * 60.0).round() as u64) <= 1,
            "{delay}"
        );
    }
}

#[test]
fn the_scrubber_is_a_self_cue_until_switched_off() {
    let mut app = launch(3, true);
    enter(&mut app);
    step_fixed(&mut app, 10);
    let r = heard(&app);
    let own_cues: Vec<&HeardCue> = r.active.iter().filter(|c| c.is_self).collect();
    let sigs: Vec<&str> = own_cues.iter().map(|c| c.signature_id.as_str()).collect();
    assert_eq!(sigs, ["scrubber", "heater", "thrusters"], "{r:?}");
    let scrubber = own_cues[0].clone();
    assert_eq!(scrubber.bearing_deg, None);
    assert!(scrubber.duration_ticks >= 10);
    assert!(world_cues(&app).is_empty(), "nothing else out there");

    pilot(
        &mut app,
        PilotCommand {
            scrubber: false,
            ..Default::default()
        },
    );
    step_fixed(&mut app, 2);
    let r = heard(&app);
    assert!(
        r.active.iter().all(|c| c.signature_id != "scrubber"),
        "{r:?}"
    );
    let ended = r
        .recent
        .iter()
        .find(|c| c.signature_id == "scrubber")
        .expect("in recent");
    assert_eq!(ended.id, scrubber.id);

    // An own ping is a short self cue; no `heard` event for own sounds.
    pilot(
        &mut app,
        PilotCommand {
            actions: vec![PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            }],
            ..Default::default()
        },
    );
    step_fixed(&mut app, 1);
    let r = heard(&app);
    assert!(
        r.active
            .iter()
            .any(|c| c.is_self && c.signature_id == "ping.tick"),
        "{r:?}"
    );
    let events = app.world().resource::<AgentEvents>();
    assert!(
        events
            .all()
            .iter()
            .all(|e| !matches!(e.kind, GameEventKind::Heard { .. })),
        "self cues never fire `heard`"
    );
}

#[test]
fn a_new_world_cue_fires_a_heard_event() {
    let mut app = launch(4, true);
    enter(&mut app);
    pilot(&mut app, dark());
    step_fixed(&mut app, 2);
    schedule(
        &mut app,
        1,
        Vec3::new(30.0, 0.0, -20.0),
        EmissionKind::Impact,
        120.0,
    );
    step_fixed(&mut app, 60);
    let cue = world_cues(&app).remove(0);
    let events: Vec<_> = app
        .world()
        .resource::<AgentEvents>()
        .all()
        .iter()
        .filter(|e| matches!(e.kind, GameEventKind::Heard { .. }))
        .cloned()
        .collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].tick, cue.onset_tick);
    let GameEventKind::Heard {
        cue_id,
        signature_id,
        bearing_deg,
        elevation,
    } = &events[0].kind
    else {
        unreachable!()
    };
    assert_eq!(*cue_id, cue.id);
    assert_eq!(signature_id, "impact");
    assert_eq!(*bearing_deg, cue.bearing_deg);
    // 20 m up over 30 m: 34° above the horizontal.
    assert_eq!(*elevation, pinger_agent_protocol::CueElevation::Above);
    let b = bearing_deg.expect("bearing");
    assert!((80..=100).contains(&b), "east: {b}");
}

/// A scripted dive: throttle, a scrubber toggle, own pings, injected world
/// sounds.
fn scripted(app: &mut App) {
    enter(app);
    for (i, off) in [
        NORTH_30,
        Vec3::new(-25.0, 10.0, 8.0),
        Vec3::new(5.0, -35.0, -3.0),
    ]
    .into_iter()
    .enumerate()
    {
        schedule(app, 20 + 50 * i as u64, off, EmissionKind::Impact, 125.0);
    }
    pilot(
        app,
        PilotCommand {
            throttle: 0.4,
            actions: vec![PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            }],
            ..Default::default()
        },
    );
    step_fixed(app, 60);
    pilot(app, dark());
    step_fixed(app, 90);
    pilot(
        app,
        PilotCommand {
            actions: vec![PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: None,
            }],
            ..Default::default()
        },
    );
    step_fixed(app, 90);
}

#[test]
fn hearing_is_deterministic_and_replays() {
    let mut a = launch(7, true);
    scripted(&mut a);
    let mut b = launch(7, true);
    scripted(&mut b);
    let ra = heard(&a);
    assert!(world_cues(&a).len() >= 2, "{ra:?}");
    assert_eq!(ra, heard(&b));
    assert_eq!(
        a.world().resource::<HearingState>(),
        b.world().resource::<HearingState>()
    );
    assert_eq!(
        a.world().resource::<SoundsInFlight>(),
        b.world().resource::<SoundsInFlight>()
    );
    let ca = a.world().resource::<WorldChecksum>().history().to_vec();
    assert_eq!(ca, b.world().resource::<WorldChecksum>().history().to_vec());

    // Another seed: other bearing jitter, same cues otherwise.
    let mut c = launch(8, true);
    scripted(&mut c);
    let strip = |r: &HearingReadout| {
        all(r)
            .map(|c| (c.id, c.signature_id.clone(), c.level_db, c.onset_tick))
            .collect::<Vec<_>>()
    };
    assert_eq!(strip(&heard(&c)), strip(&ra));

    // A replay of the recording (with the same injector: sounds are not
    // commands) reproduces the checksums and the cues.
    let rec = recording(a.world());
    let mut replay = launch(7, false);
    let plan = a.world().resource::<Inject>().0.clone();
    replay.world_mut().resource_mut::<Inject>().0 = plan;
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    assert_eq!(
        rec.first_divergence(replay.world().resource::<WorldChecksum>().history()),
        None
    );
    assert_eq!(heard(&replay), ra);
}

#[test]
fn hearing_is_in_the_checksum() {
    let run = |jitter: f32| {
        let mut app = launch(1, true);
        enter(&mut app);
        app.world_mut()
            .resource_mut::<Tuned<pinger::perception::HydrophoneTuning>>()
            .bearing_jitter_deg = jitter;
        pilot(&mut app, dark());
        schedule(&mut app, 1, NORTH_30, EmissionKind::Impact, 120.0);
        let now = sim_tick(&app);
        step_fixed(&mut app, 120 - now);
        app.world().resource::<WorldChecksum>().history().to_vec()
    };
    assert_eq!(run(7.5), run(7.5));
    assert_ne!(run(7.5), run(60.0), "bearings are hashed");
}

#[test]
fn a_fair_observation_carries_heard_and_never_an_origin_or_range() {
    let mut s =
        AgentSession::new(SessionConfig::new(SessionMode::HeadlessCpu, 5)).expect("session");
    s.act(UiCommand::Select { id: "dive".into() });
    s.step(3);
    s.act(PilotCommand {
        actions: vec![PilotAction::Ping {
            kind: PingKind::Sweep,
            aim_deg: None,
        }],
        ..Default::default()
    });
    s.step(5);
    let obs = s.observe();
    let readout = obs.heard.as_ref().expect("heard in a dive");
    assert!(
        readout
            .active
            .iter()
            .any(|c| c.signature_id == "scrubber" && c.is_self)
    );
    let json = serde_json::to_value(&obs).expect("json");
    let heard = json.get("heard").expect("a `heard` key");
    let text = heard.to_string();
    for key in [
        "origin", "range", "distance", "pos", "x_m", "y_m", "z_m", "east_m", "north_m", "depth_m",
    ] {
        assert!(!text.contains(&format!("\"{key}")), "`{key}` in {text}");
    }
    for c in heard["active"].as_array().expect("active") {
        let keys: Vec<&String> = c.as_object().expect("object").keys().collect();
        for k in &keys {
            assert!(
                [
                    "id",
                    "signature_id",
                    "band",
                    "level_db",
                    "snr_db",
                    "bearing_deg",
                    "elevation",
                    // What an ear hears as dullness (P5-03, open question Q113).
                    "muffle_db",
                    // Drawn dashed in a layer's tint on the scope: it crossed a thermocline (Q237).
                    "across_layer",
                    "onset_tick",
                    "duration_ticks",
                    "is_self"
                ]
                .contains(&k.as_str()),
                "unexpected key {k}"
            );
        }
    }
    // Outside a dive there is nothing to hear.
    let s = AgentSession::new(SessionConfig::new(SessionMode::HeadlessCpu, 5)).expect("session");
    assert!(s.observe().heard.is_none());
}

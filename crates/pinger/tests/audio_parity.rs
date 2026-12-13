//! P5-10: audio/perception parity (ADR 0008). A scripted dive runs with the
//! real audio plugin on the offline backend (the headless sim plus the
//! windowed game's audio, rendered tick by tick: windowed-equivalent, no
//! device), and every voice started (cue id, tick, bus) is compared with
//! the `HeardCue` stream of the same run:
//!
//! * **hydrophone bus ↔ world cues, 1:1**: every non-self cue gets exactly
//!   one hydrophone voice and every hydrophone voice is a non-self cue,
//!   started within ±1 tick of the cue's arrival (onset) tick;
//! * **hull bus ↔ self cues, 1:1**, for the self cues the emitters voice
//!   (own pings, the decoy launch thunk, impacts). The sub's machinery is
//!   P5-02's hull foley, compared with its self cues when that lands (see
//!   the P5-10 note in `docs/plan/phase-5-audio.md`); here those cues get no
//!   cue voice (no double play);
//! * every voice got a sampler in its pool on its start tick, and the
//!   hydrophone bus is audible while contacts play;
//! * continuous cues loop until their cue ends, and then stop;
//! * audio never feeds back: the checksums equal those of the same run
//!   without the audio plugin.
//!
//! The dive (`test_sector`, the P3-07 decoy encounter plus a Latcher): the
//! sub idles in chamber B with a Listener resting 40–52 m away and a
//! Latcher just below; it pings a Pulse and throws a clatter charge, then
//! pings a Sweep and a Tick. The Latcher attaches (scrape), the Listener
//! comes (presence), the charge clicks.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use std::collections::BTreeMap;
use std::time::Duration;

use ai_scenario::*;
use bevy::prelude::*;
use bevy_seedling::node::DiffRate;
use bevy_seedling::pool::Sampler;
use pinger::AppState;
use pinger::LaunchOptions;
use pinger::audio::{
    BusKind, OfflineAudio, PingerAudioPlugin, VoiceLog, VoiceOf, cue_voice::is_hull_foley,
};
use pinger::command::PendingCommands;
use pinger::determinism::WorldChecksum;
use pinger::perception::{HeardCue, HearingState};
use pinger::runtime::{RuntimeMode, build_app, prepare_manual};
use pinger::sim::SimTick;
use pinger::testing::run_until;
use pinger::tuning::{Tunable, apply_tunable_text};
use pinger::vessel::{DiveStart, DiveTuning};
use pinger_agent_protocol::{Checkpoint, PilotAction, PingKind};
use pinger_core::TrenchPos;
use pinger_trench::shared_test_sector;

/// Ticks per second.
const HZ: u64 = 60;

/// How long the dive runs, seconds.
const DIVE_S: u64 = 20;

/// How long the with/without-audio comparison runs, seconds.
const FEEDBACK_S: u64 = 20;

/// Every cue, as first heard (onset tick).
#[derive(Resource, Default, Debug, Clone)]
struct CueLog(Vec<HeardCue>);

/// Last tick each cue was active (continuous cues end then).
#[derive(Resource, Default, Debug, Clone)]
struct CueLast(BTreeMap<u64, u64>);

fn log_cues(
    tick: Res<SimTick>,
    hearing: Option<Res<HearingState>>,
    mut log: ResMut<CueLog>,
    mut last: ResMut<CueLast>,
) {
    let Some(h) = hearing else { return };
    log.0.extend(h.started_on(tick.0).copied());
    for c in h.active() {
        last.0.insert(c.id, tick.0);
    }
}

/// Samplers assigned: (player entity, tick).
#[derive(Resource, Default, Debug, Clone)]
struct Assigned(Vec<(Entity, u64)>);

fn on_assigned(add: On<Add<Sampler>>, tick: Res<SimTick>, mut log: ResMut<Assigned>) {
    log.0.push((add.entity, tick.0));
}

/// Peak of the rendered output while each tick ran.
#[derive(Resource, Default, Debug, Clone)]
struct Peaks(Vec<(u64, f32)>);

/// The dive's start: the P3-07 encounter's geometry for `seed` (chamber B).
#[derive(Debug, Clone, Copy)]
struct Setup {
    sub: TrenchPos,
    heading_deg: f32,
    listener: TrenchPos,
    latcher: TrenchPos,
}

fn setup() -> Setup {
    let s = shared_test_sector();
    let b = &s.chambers[1];
    let sub = TrenchPos::new(b.centre.x - 15.0, b.centre.y - 5.0, b.floor_m - 10.0);
    let bearing: f32 = 90.0;
    let r = bearing.to_radians();
    let d = 46.0;
    Setup {
        sub,
        heading_deg: 40.0,
        listener: TrenchPos::new(sub.x + d * r.sin(), sub.y + d * r.cos(), 3080.0),
        latcher: TrenchPos::new(sub.x, sub.y + 6.0, b.floor_m - 1.5),
    }
}

fn creatures(st: &Setup) -> pinger::ai::CreatureTuning {
    use pinger::ai::{CreatureTuning, SpawnPoint, Species};
    CreatureTuning {
        spawn: true,
        spawns: vec![
            SpawnPoint {
                species: Species::Latcher,
                at: st.latcher,
                patrol: Vec::new(),
            },
            SpawnPoint {
                species: Species::Listener,
                at: st.listener,
                patrol: Vec::new(),
            },
        ],
        ..CreatureTuning::default()
    }
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

/// The scripted dive, with the audio plugin (offline) or without.
fn dive(seed: u64, audio: bool, secs: u64) -> App {
    let st = setup();
    let mut app = build_app(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed,
        dive: true,
        ..Default::default()
    });
    if audio {
        app.add_plugins(AssetPlugin::default())
            .add_plugins(PingerAudioPlugin::offline())
            // Diff ECS → audio every update (the offline clock moves only as we render).
            .insert_resource(DiffRate(Duration::ZERO))
            .init_resource::<VoiceLog>()
            .init_resource::<Assigned>()
            .init_resource::<Peaks>()
            .add_observer(on_assigned);
    }
    prepare_manual(&mut app);
    Scenario::prepare(&mut app, &creatures(&st));
    let text = ron::to_string(&DiveTuning {
        start: Some(DiveStart {
            at: st.sub,
            heading_deg: st.heading_deg,
        }),
        ..Default::default()
    })
    .expect("dive RON");
    apply_tunable_text(app.world_mut(), DiveTuning::NAME, &text).expect("dive.ron");
    app.init_resource::<CueLog>()
        .init_resource::<CueLast>()
        .add_systems(FixedPostUpdate, log_cues);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(idle());
    run_until(&mut app, in_dive, 10).expect("dive entered");

    let mut s = Scenario { app };
    let ping = |kind| {
        Some(PilotAction::Ping {
            kind,
            aim_deg: None,
        })
    };
    // The capacitor holds one Pulse (8 s to refill): Pulse, Tick, then Sweep.
    let script: [(u64, Option<PilotAction>); 4] = [
        (HZ, ping(PingKind::Pulse)),
        (HZ, Some(PilotAction::Decoy)),
        (3 * HZ, ping(PingKind::Tick)),
        (12 * HZ, ping(PingKind::Sweep)),
    ];
    let mut next = 0;
    while s.tick() < secs * HZ {
        while next < script.len() && script[next].0 == s.tick() {
            if let Some(a) = script[next].1 {
                s.act(a);
            }
            next += 1;
        }
        s.step(1);
        if audio {
            render_tick(&mut s.app);
        }
    }
    s.app
}

/// Render one tick of audio (as a device would while the frame runs).
fn render_tick(app: &mut App) {
    let tick = app.world().resource::<SimTick>().0;
    let Some(offline) = app.world().get_resource::<OfflineAudio>() else {
        return;
    };
    let frames = offline.sample_rate() as usize / HZ as usize;
    let out = offline.render(frames);
    let peak = out.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
    app.world_mut().resource_mut::<Peaks>().0.push((tick, peak));
}

fn checksums(app: &App) -> Vec<Checkpoint> {
    app.world().resource::<WorldChecksum>().history().to_vec()
}

#[test]
fn every_voice_is_a_heard_cue_and_every_cue_is_heard() {
    let app = dive(1, true, DIVE_S);
    let w = app.world();
    let cues = &w.resource::<CueLog>().0;
    let last = &w.resource::<CueLast>().0;
    let voices = &w.resource::<VoiceLog>().0;

    // The dive has what it must: pings, a scrape, the presence, clicks.
    let mut summary: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
    for c in cues {
        let e = summary.entry(c.signature_id).or_insert((0, c.onset_tick));
        e.0 += 1;
    }
    println!(
        "cues (count, first onset tick): {summary:?}; voices: {}",
        voices.len()
    );
    for (sig, want_self) in [
        ("ping.pulse", true),
        ("ping.sweep", true),
        ("ping.tick", true),
        ("clatter.launch", true),
        ("latcher.scrape", false),
        ("listener.presence", false),
        ("clatter.click", false),
    ] {
        assert!(
            cues.iter()
                .any(|c| c.signature_id == sig && c.is_self == want_self),
            "no {sig} cue in the dive: {summary:?}"
        );
    }

    // Each cue id once in the stream.
    let mut ids: Vec<u64> = cues.iter().map(|c| c.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), cues.len(), "a cue started twice");

    // 1:1, both ways, per bus, within ±1 tick of the arrival.
    let by_cue: BTreeMap<u64, &HeardCue> = cues.iter().map(|c| (c.id, c)).collect();
    let mut voiced: BTreeMap<u64, usize> = BTreeMap::new();
    for v in voices {
        let cue = by_cue
            .get(&v.cue_id)
            .unwrap_or_else(|| panic!("voice {v:?} has no heard cue"));
        *voiced.entry(v.cue_id).or_default() += 1;
        let want = if cue.is_self {
            BusKind::Hull
        } else {
            BusKind::Hydrophone
        };
        assert_eq!(v.bus, want, "{cue:?}");
        assert!(
            v.tick.abs_diff(cue.onset_tick) <= 1,
            "voice at {} for a cue heard at {}: {cue:?}",
            v.tick,
            cue.onset_tick
        );
    }
    for c in cues {
        let n = voiced.get(&c.id).copied().unwrap_or(0);
        let want = usize::from(!(c.is_self && is_hull_foley(c.signature_id)));
        assert_eq!(n, want, "{c:?} has {n} voices");
    }
    let world = cues.iter().filter(|c| !c.is_self).count();
    let hydro = voices
        .iter()
        .filter(|v| v.bus == BusKind::Hydrophone)
        .count();
    assert_eq!(hydro, world, "hydrophone voices vs world cues");

    // Every voice got its sampler on its start tick.
    let assigned: BTreeMap<Entity, u64> = w.resource::<Assigned>().0.iter().copied().collect();
    for v in voices {
        assert_eq!(
            assigned.get(&v.entity),
            Some(&v.tick),
            "voice {v:?} got no sampler that tick"
        );
    }

    // Continuous cues loop until their cue ends, then stop: no voice of an
    // ended continuous cue is left.
    for v in voices.iter().filter(|v| v.looping) {
        let end = last[&v.cue_id];
        assert!(end >= v.tick);
    }
    let tick = w.resource::<SimTick>().0;
    let hearing = w.resource::<HearingState>();
    let mut playing = app.world().try_query::<&VoiceOf>().expect("voices");
    for tag in playing.iter(app.world()) {
        let looping = voices.iter().any(|v| v.cue_id == tag.cue.id && v.looping);
        if looping {
            assert!(
                hearing.active().any(|c| c.id == tag.cue.id),
                "a loop outlived its cue (tick {tick}): {:?}",
                tag.cue
            );
        }
    }

    // The hydrophone bus is heard while contacts play.
    let peaks = &w.resource::<Peaks>().0;
    let loud = |from: u64, to: u64| {
        peaks
            .iter()
            .filter(|(t, _)| (from..=to).contains(t))
            .fold(0.0_f32, |m, (_, p)| m.max(*p))
    };
    for v in voices
        .iter()
        .filter(|v| v.bus == BusKind::Hydrophone)
        .take(20)
    {
        assert!(loud(v.tick, v.tick + 10) > 1e-4, "silent after voice {v:?}");
    }
}

#[test]
fn audio_never_feeds_back_into_the_sim() {
    let with = dive(2, true, FEEDBACK_S);
    let without = dive(2, false, FEEDBACK_S);
    let (a, b) = (checksums(&with), checksums(&without));
    assert!(!a.is_empty());
    assert_eq!(a, b, "audio changed the simulation");
}

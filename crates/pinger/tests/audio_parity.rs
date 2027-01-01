//! P5-10: audio/perception parity (ADR 0008). A scripted dive runs with the
//! real audio plugin on the offline backend (the headless sim plus the
//! windowed game's audio, rendered tick by tick: windowed-equivalent, no
//! device), every sampler started is recorded (cue id, tick, pool), and the
//! starts are compared with the `HeardCue` stream of the same run:
//!
//! * **hydrophone bus ↔ world cues, 1:1**: every non-self cue gets exactly
//!   one hydrophone sampler and every hydrophone sampler is a non-self cue,
//!   started within ±1 tick of the cue's arrival (onset) tick (the later
//!   calls of a train of calls come on top);
//! * **no self cue reaches the hydrophone bus**, and the emitters start
//!   nothing on the hull bus;
//! * **hull bus ↔ self cues, 1:1**: P5-02's hull foley gives every self cue
//!   exactly one `FoleyVoice { sound, cue_id }` sampler in the hull pool,
//!   within ±1 tick (open questions Q116, Q118). Both sides use the same
//!   check, [`assert_one_to_one`], over the tag a sampler carries
//!   ([`CueTagged`], recorded by [`on_start`]);
//! * every voice got a sampler in its pool on its start tick, and the
//!   hydrophone bus is audible while contacts play;
//! * continuous cues loop until their cue ends, and then stop;
//! * a train of calls (the Listener's warning) is one cue, and every call of it
//!   that is heard sounds, so the knocking lasts as long as the warning;
//! * while a voice plays, its direction, level and muffling are the cue's as
//!   heard now, not as it began (a call of a train stays where it came from);
//! * audio never feeds back: the checksums equal those of the same run
//!   without the audio plugin.
//!
//! The dive (`test_sector`, the P3-07 decoy encounter plus a Latcher): the
//! sub idles in chamber B with a Listener resting 46 m away and a Latcher
//! just below; it pings a ping and throws a clatter charge, then pings a
//! Tick and a Sweep. The Latcher attaches (scrape), the Listener comes
//! (presence), the charge clicks.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;
use std::time::Duration;

use ai_scenario::*;
use bevy::prelude::*;
use bevy_seedling::node::DiffRate;
use bevy_seedling::pool::Sampler;
use bevy_seedling::prelude::{HrtfNode, SampleEffects, VolumeNode};
use pinger::AppState;
use pinger::LaunchOptions;
use pinger::ai::{CreatureTuning, SpawnPoint, Species};
use pinger::audio::cue_voice::cue_pulses;
use pinger::audio::{
    CueAudioTuning, CueVoice, FoleyVoice, HullPool, HydrophonePool, OfflineAudio,
    PingerAudioPlugin, Sound, VoiceLog, VoiceOf,
};
use pinger::command::PendingCommands;
use pinger::determinism::WorldChecksum;
use pinger::perception::{HeardCue, HearingState, HudState};
use pinger::runtime::{RuntimeMode, build_app, prepare_manual};
use pinger::sim::SimTick;
use pinger::testing::run_until;
use pinger::tuning::{Tunable, Tuned, apply_tunable_text};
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

/// A sampler entity's tag naming the cue it plays: the emitters' [`VoiceOf`]
/// now, P5-02's `FoleyVoice` on the hull bus.
trait CueTagged: Component {
    /// The cue it voices; `None` for a hook with no cue (the leak hiss).
    fn cue_id(&self) -> Option<u64>;
}

impl CueTagged for VoiceOf {
    fn cue_id(&self) -> Option<u64> {
        Some(self.cue.id)
    }
}

impl CueTagged for FoleyVoice {
    fn cue_id(&self) -> Option<u64> {
        self.cue_id
    }
}

/// Which pool a sampler was started in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pool {
    Hull,
    Hydrophone,
    Other,
}

/// One sampler started.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Start {
    entity: Entity,
    cue_id: u64,
    tick: u64,
    pool: Pool,
}

/// Every sampler tagged `T` started so far.
#[derive(Resource, Debug, Clone)]
struct Starts<T>(Vec<Start>, PhantomData<T>);

impl<T> Default for Starts<T> {
    fn default() -> Self {
        Self(Vec::new(), PhantomData)
    }
}

/// Record every sampler tagged `T` as it is spawned.
fn on_start<T: CueTagged>(
    add: On<Add<T>>,
    tags: Query<(&T, Has<HullPool>, Has<HydrophonePool>)>,
    tick: Res<SimTick>,
    mut log: ResMut<Starts<T>>,
) {
    let Ok((tag, hull, hydro)) = tags.get(add.entity) else {
        return;
    };
    let Some(cue_id) = tag.cue_id() else {
        return;
    };
    let pool = match (hull, hydro) {
        (true, false) => Pool::Hull,
        (false, true) => Pool::Hydrophone,
        _ => Pool::Other,
    };
    log.0.push(Start {
        entity: add.entity,
        cue_id,
        tick: tick.0,
        pool,
    });
}

/// `starts` and `cues` pair 1:1 by cue id, each start in `pool` within ±1
/// tick of its cue's onset (arrival) tick.
fn assert_one_to_one<'a>(
    label: &str,
    starts: &[Start],
    cues: impl IntoIterator<Item = &'a HeardCue>,
    pool: Pool,
) {
    let cues: BTreeMap<u64, &HeardCue> = cues.into_iter().map(|c| (c.id, c)).collect();
    let mut started: BTreeMap<u64, usize> = BTreeMap::new();
    for s in starts {
        let cue = cues
            .get(&s.cue_id)
            .unwrap_or_else(|| panic!("{label}: sampler {s:?} plays no such cue"));
        *started.entry(s.cue_id).or_default() += 1;
        assert_eq!(s.pool, pool, "{label}: {s:?} for {cue:?}");
        assert!(
            s.tick.abs_diff(cue.onset_tick) <= 1,
            "{label}: started at {} for a cue heard at {}: {cue:?}",
            s.tick,
            cue.onset_tick
        );
    }
    for c in cues.values() {
        let n = started.get(&c.id).copied().unwrap_or(0);
        assert_eq!(n, 1, "{label}: {c:?} has {n} samplers");
    }
}

/// Peak of the rendered output while each tick ran.
#[derive(Resource, Default, Debug, Clone)]
struct Peaks(Vec<(u64, f32)>);

/// The voices in play compared with their cues, every tick.
#[derive(Resource, Default, Debug, Clone)]
struct Following {
    /// Direction and level each voice began with.
    began: BTreeMap<u64, (Vec3, f32)>,
    /// Checks of a voice whose cue has moved since: more than 5° or 1 dB.
    moved: u32,
    /// Those that did not follow: cue id, wanted, played.
    wrong: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn check_following(
    hearing: Option<Res<HearingState>>,
    hud: Option<Res<HudState>>,
    tuning: Res<Tuned<CueAudioTuning>>,
    voices: Query<(&VoiceOf, &SampleEffects)>,
    volumes: Query<&VolumeNode>,
    hrtfs: Query<&HrtfNode>,
    mut f: ResMut<Following>,
) {
    let (Some(hearing), Some(hud)) = (hearing, hud) else {
        return;
    };
    // (A call of a train stays the call it was.)
    for (tag, effects) in voices.iter().filter(|(tag, _)| !tag.pulse) {
        let Some(cue) = hearing.active().find(|c| c.id == tag.cue.id) else {
            continue;
        };
        let Some(want) = CueVoice::of(cue, f32::from(hud.heading_deg), &tuning) else {
            continue;
        };
        let volume = effects.iter().find_map(|e| volumes.get(e).ok());
        let hrtf = effects.iter().find_map(|e| hrtfs.get(e).ok());
        let (Some(volume), Some(hrtf)) = (volume, hrtf) else {
            continue;
        };
        let (dir, db) = *f
            .began
            .entry(cue.id)
            .or_insert((want.direction, want.gain_db));
        let away = |d: Vec3, g: f32| {
            want.direction.angle_between(d) > 0.087 || (want.gain_db - g).abs() > 1.0
        };
        if away(dir, db) {
            f.moved += 1;
            if away(hrtf.offset, volume.volume.decibels()) {
                let played = (hrtf.offset, volume.volume.decibels());
                f.wrong.push(format!(
                    "{:?} {}: {:?} {:.1} dB, played {played:?}",
                    want.sound, cue.id, want.direction, want.gain_db
                ));
            }
        }
    }
}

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

fn creatures(st: &Setup) -> CreatureTuning {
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
        ..CreatureTuning::default().no_prey()
    }
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

/// A dive from `at` among `creatures`, entered, with the audio plugin
/// (offline) or without.
fn enter(seed: u64, audio: bool, at: DiveStart, creatures: &CreatureTuning) -> Scenario {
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
            .init_resource::<Following>()
            .add_systems(FixedLast, check_following)
            .init_resource::<Starts<VoiceOf>>()
            .init_resource::<Starts<FoleyVoice>>()
            .add_observer(on_assigned)
            .add_observer(on_start::<VoiceOf>)
            .add_observer(on_start::<FoleyVoice>);
    }
    prepare_manual(&mut app);
    Scenario::prepare(&mut app, creatures);
    let text = ron::to_string(&DiveTuning {
        start: Some(at),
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
    Scenario { app }
}

/// The scripted dive, with the audio plugin (offline) or without.
fn dive(seed: u64, audio: bool, secs: u64) -> App {
    let st = setup();
    let start = DiveStart {
        at: st.sub,
        heading_deg: st.heading_deg,
    };
    let mut s = enter(seed, audio, start, &creatures(&st));
    let ping = |kind| {
        Some(PilotAction::Ping {
            kind,
            aim_deg: None,
        })
    };
    // A Sweep, a Tick, then a Sweep again.
    let script: [(u64, Option<PilotAction>); 4] = [
        (HZ, ping(PingKind::Sweep)),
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

    // The hydrophone bus: world cues, 1:1, within ±1 tick of the arrival,
    // but for the later calls of a train, which only a train of calls has
    // (`every_call_of_a_train_sounds` counts them).
    let starts = &w.resource::<Starts<VoiceOf>>().0;
    let tuning = w.resource::<Tuned<CueAudioTuning>>();
    let mut voiced = BTreeSet::new();
    let (first, later): (Vec<Start>, Vec<Start>) =
        starts.iter().partition(|s| voiced.insert(s.cue_id));
    for l in &later {
        let cue = cues.iter().find(|c| c.id == l.cue_id).expect("its cue");
        assert!(cue_pulses(cue, tuning), "a second voice for {cue:?}");
        assert!(l.tick > cue.onset_tick && l.tick <= last[&cue.id]);
    }
    println!("{} later calls of trains", later.len());
    assert_one_to_one(
        "hydrophone",
        &first,
        cues.iter().filter(|c| !c.is_self),
        Pool::Hydrophone,
    );
    assert_eq!(starts.len(), voices.len());
    // No self cue reaches it, and the emitters start nothing on the hull bus
    // (self cues are the hull foley's).
    let self_ids: Vec<u64> = cues.iter().filter(|c| c.is_self).map(|c| c.id).collect();
    assert!(!self_ids.is_empty());
    assert!(starts.iter().all(|s| !self_ids.contains(&s.cue_id)));
    assert!(starts.iter().all(|s| s.pool != Pool::Hull));

    // The hull bus: self cues, 1:1, the hull foley's (P5-02, Q118).
    let foley = &w.resource::<Starts<FoleyVoice>>().0;
    assert_one_to_one("hull", foley, cues.iter().filter(|c| c.is_self), Pool::Hull);

    // Every voice got its sampler on its start tick.
    let assigned: BTreeMap<Entity, u64> = w.resource::<Assigned>().0.iter().copied().collect();
    for s in starts {
        assert_eq!(
            assigned.get(&s.entity),
            Some(&s.tick),
            "voice {s:?} got no sampler that tick"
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
    for v in voices.iter().take(20) {
        assert!(loud(v.tick, v.tick + 10) > 1e-4, "silent after voice {v:?}");
    }
}

/// The creatures come closer and pass while they are heard: the voice goes
/// with them (up to Q345 it kept the direction and level it began with).
#[test]
fn a_voice_in_play_follows_its_cue() {
    let app = dive(1, true, DIVE_S);
    let f = app.world().resource::<Following>();
    assert!(f.moved > 60, "the script moves nothing: {}", f.moved);
    assert!(
        f.wrong.is_empty(),
        "{} of {} did not follow, first {:?}",
        f.wrong.len(),
        f.moved,
        f.wrong.first()
    );
}

/// The Listener warns the sub off: it knocks every few seconds until the
/// warning is over. Its knocks are one cue from first to last; the pilot
/// hears each run of them, so the silence after the last one means something.
#[test]
fn every_call_of_a_train_sounds() {
    const SIG: &str = "listener.warning";
    let st = setup();
    let start = DiveStart {
        at: st.sub,
        heading_deg: st.heading_deg,
    };
    let mut s = enter(1, true, start, &creatures(&st));
    // The ticks on which the hydrophone heard a knock.
    let mut heard: Vec<u64> = Vec::new();
    while s.tick() < 40 * HZ {
        if s.tick() == HZ {
            s.act(PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: None,
            });
        }
        s.step(1);
        render_tick(&mut s.app);
        let tick = s.tick();
        let hearing = s.app.world().resource::<HearingState>();
        heard.extend(
            hearing
                .active()
                .filter(|c| c.signature_id == SIG && c.last_tick() == tick)
                .map(|_| tick),
        );
    }
    let w = s.app.world();
    let cues = w.resource::<CueLog>().0.iter();
    let cues = cues.filter(|c| c.signature_id == SIG).count();
    let voices: Vec<u64> = w
        .resource::<VoiceLog>()
        .0
        .iter()
        .filter(|v| v.sound == Sound::ListenerWarning)
        .map(|v| v.tick)
        .collect();
    assert_eq!(voices, heard, "a voice for every call, on its tick");
    assert!(
        heard.len() > 3 * cues.max(1),
        "{} calls in {cues} cues",
        heard.len()
    );
    // Every one of them got its sampler.
    let assigned: BTreeMap<Entity, u64> = w.resource::<Assigned>().0.iter().copied().collect();
    for v in &w.resource::<VoiceLog>().0 {
        assert_eq!(assigned.get(&v.entity), Some(&v.tick), "{v:?}");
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

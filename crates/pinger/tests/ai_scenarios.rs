//! P3-09: the headless AI scenario suite. Scripted `PilotCommand`s on
//! `test_sector` with fixed seeds, the full game headless (`headless-cpu`,
//! the acoustic ledger only, no GPU), assertions on creature state over
//! time, through the harness `support/ai_scenario.rs`.
//!
//! # The suite
//! One file per species, plus this one for what spans them and for the gaps
//! P3-09 filled:
//!
//! | File | What |
//! |---|---|
//! | `ai_latcher.rs` | P3-05: attach, the three detach paths, the scrape heard, the fix not the sub, a Listener roused by the scrape, determinism and replay, fairness, `perf_latcher` |
//! | `ai_listener.rs` | P3-06: the thermocline drop and its control (`ai_listener_drop_sweep`, 50 seeds), the body follows, the chimney only, its presence heard, one hit per strike, the end of the dive, determinism and replay, fairness |
//! | `listener_body.rs` | P3-06a: the acoustic void, the ghost outline and sounder blip, contact and cooldown, `gpu_` parity, `perf_` |
//! | `ai_scenarios.rs` (this) | P3-04 at game level for both species (no ground truth; the origin, not the sub), the Listener's patrol → investigate → lose interest → patrol, the Latcher's ears, the Q64 regression |
//! | `ai_clatter.rs` | P3-07 clatter charges (separate branch) |
//!
//! The coverage table against the P3-04..P3-07 acceptance criteria is in
//! `docs/plan/phase-3-acoustic-ai.md` (P3-09). Every scenario here takes
//! well under 2 s of wall time in release.
//!
//! # Running
//! `cargo test --release -p pinger --test ai_scenarios --test ai_latcher
//! --test ai_listener --test listener_body`; add `-- --ignored ai_` for the
//! sweeps.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use ai_scenario::*;
use pinger::ai::creature::{clear_goal, obstruction};
use pinger::ai::{CreatureTuning, SpawnPoint, Species};
use pinger::tuning::{Tunable, Tuned};
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::{Band, EmissionKind, TrenchPos};
use pinger_fauna::{Brain, BrainState, FaunaTuning, Heard};
use pinger_trench::shared_test_sector;

/// Ticks per second.
const HZ: u64 = 60;

fn dist(a: TrenchPos, b: TrenchPos) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

fn ping(kind: PingKind) -> PilotAction {
    PilotAction::Ping {
        kind,
        aim_deg: None,
    }
}

fn fauna(s: &Scenario) -> FaunaTuning {
    s.app.world().resource::<Tuned<FaunaTuning>>().0.clone()
}

/// Include P6-14's bounded probe and final pause in the withdrawal deadline.
fn listener_linger_limit_s(brain: &pinger_fauna::BrainTuning) -> f32 {
    brain.aftermath.map_or_else(
        || brain.linger_s * (1.0 + brain.linger_jitter),
        |a| a.pause_s * (1.0 + a.pause_jitter) + a.probe_s + a.settle_s,
    )
}

/// The state labels creature `id` goes through until `done` holds or `max`
/// ticks pass; `None` if it never held.
fn states_until(
    s: &mut Scenario,
    id: u32,
    mut done: impl FnMut(&Scenario) -> bool,
    max: u64,
) -> Option<Vec<&'static str>> {
    let mut states: Vec<&'static str> = Vec::new();
    s.run_until(
        |s| {
            let label = s.creature(id).brain.state().label();
            if states.last() != Some(&label) {
                states.push(label);
            }
            done(s)
        },
        max,
    )
    .map(|_| states)
}

// --- P3-04 at game level: Heard events and time only ------------------------

/// "No creature reads the player's position directly": a sub that makes no
/// sound is not there for them, however close. A Latcher and a Listener rest
/// 15 m and 25 m from a dark, still sub in chamber A for 20 s: neither
/// stirs, neither gains interest, nothing happens.
#[test]
fn a_silent_sub_beside_both_species_is_never_noticed() {
    let s0 = spawn();
    let latcher = TrenchPos::new(s0.x, s0.y + 12.0, s0.z + 9.0);
    let listener = TrenchPos::new(s0.x - 18.0, s0.y - 17.0, s0.z);
    let tuning = CreatureTuning {
        spawn: true,
        spawns: vec![
            SpawnPoint {
                species: Species::Latcher,
                at: latcher,
                patrol: Vec::new(),
            },
            SpawnPoint {
                species: Species::Listener,
                at: listener,
                patrol: Vec::new(),
            },
        ],
        ..CreatureTuning::default().no_prey()
    };
    let mut s = Scenario::new_with(9, &tuning, dark());
    for _ in 0..20 * HZ {
        s.step(1);
        for c in s.creatures() {
            assert_eq!(c.brain.state(), BrainState::Idle, "{:?}", c.species);
            assert_eq!(c.brain.memory().interest, 0.0, "{:?}", c.species);
            assert!(c.brain.memory().last_heard.is_none(), "{:?}", c.species);
        }
    }
    assert!(
        s.range(1) < 16.0 && s.range(2) < 26.0,
        "they were that close"
    );
    assert_eq!(s.creature(1).body.pos, latcher, "the Latcher never moved");
    assert_eq!(s.creature(2).body.pos, listener, "the Listener never moved");
    assert!(s.events().is_empty() && s.contacts().is_empty());
}

/// "Investigates the origin, not the sub" (P3-04), and the Listener's
/// routine (P3-06: patrol → investigate on `Heard` → lose interest after `T`
/// seconds without one → patrol). A Listener patrols chamber B; a dark sub
/// in B pings once, then is somewhere else entirely (moved to chamber A,
/// silent). One ping is worth a look, not a hunt: it goes to where the ping
/// came from, listens there `T` seconds, gives up and resumes its patrol.
#[test]
fn a_listener_investigates_the_ping_not_the_sub_then_resumes_patrol() {
    let b = shared_test_sector().chambers[1].centre;
    let field = &shared_test_sector().volume;
    let tuning = listener_at(b, &["B shelf gallery", "chimney B-C a"]);
    let ping_at = TrenchPos::new(b.x - 25.0, b.y - 20.0, b.z + 10.0);
    assert!(obstruction(field, ping_at, tuning.listener.extent()).is_none());
    let mut s = Scenario::new_with(3, &tuning, dark());
    no_knock(&mut s);
    assert!(matches!(
        s.creature(1).brain.state(),
        BrainState::Patrol { .. }
    ));
    s.step(2 * HZ);
    s.place_sub(ping_at);
    s.step(1);
    // A Sweep aimed at the Listener (the sub faces north; the Listener is
    // 51 degrees to starboard). An omni Pulse did this until Q258.
    s.act(PilotAction::Ping {
        kind: PingKind::Sweep,
        aim_deg: Some(51.0),
    });
    s.step(1);
    let pinged_from = s.sub().state.pos;
    // The sub is elsewhere now, dark and still, far out of earshot.
    s.place_sub(spawn());
    let brain = fauna(&s).listener.brain;
    let investigating =
        |s: &Scenario| matches!(s.creature(1).brain.state(), BrainState::Investigate { .. });
    s.run_until(investigating, 3 * HZ)
        .expect("the ping is worth a look");
    let BrainState::Investigate { target } = s.creature(1).brain.state() else {
        unreachable!()
    };
    println!("pinged from {pinged_from:?}, target {target:?}");
    assert!(dist(target, pinged_from) < 10.0, "the target is the ping");
    let sub = s.sub().state.pos;
    assert!(dist(target, sub) > 150.0, "not the sub");

    // It goes there, listens T seconds, gives up.
    let mut closest = f32::INFINITY;
    let mut since_close = None;
    let states = states_until(
        &mut s,
        1,
        |s| {
            let c = s.creature(1);
            closest = closest.min(dist(c.body.pos, target));
            assert!(dist(c.body.pos, sub) > 150.0, "never near the sub");
            if closest <= brain.arrive_radius_m + 0.5 && since_close.is_none() {
                since_close = Some(s.tick());
            }
            c.brain.state() == BrainState::LoseInterest
        },
        90 * HZ,
    )
    .expect("it gives up");
    println!("{states:?}, closest {closest:.1} m");
    assert_eq!(states, ["investigate", "lose_interest"], "a look, no hunt");
    assert!(closest <= brain.arrive_radius_m + 0.5, "it got there");
    let listened = (s.tick() - since_close.expect("arrived")) as f32 / HZ as f32;
    assert!(
        listened >= brain.lose_interest_after_s - 0.5,
        "it listened there before giving up: {listened} s"
    );

    // Back to its routine.
    let linger = listener_linger_limit_s(&brain);
    s.run_until(
        |s| {
            let c = s.creature(1);
            assert!(
                dist(c.body.pos, sub) > 150.0,
                "the probe also ignores the hidden sub"
            );
            matches!(c.brain.state(), BrainState::Patrol { .. })
        },
        ((linger + 1.0) * HZ as f32) as u64,
    )
    .expect("it resumes its patrol");
    assert!(s.events().is_empty() && s.contacts().is_empty());
}

// --- P3-05: the Latcher's ears ----------------------------------------------

/// The Latcher "hears only continuous hull vibration within about 60 m"
/// (P3-05): pings 19 m away leave it cold, and so does an idling sub 77 m
/// away (the same idling draws it from 19 m: `ai_latcher.rs`).
#[test]
fn a_latcher_hears_only_hull_vibration_and_only_within_60_m() {
    let range = fauna_range();
    // Pings, the sub otherwise dark, 19 m away.
    let mut s = Scenario::new_with(5, &latcher_near_spawn(0.0, 12.0, 15.0), dark());
    assert!((s.range(1) - 19.2).abs() < 0.1);
    for kind in [PingKind::Sweep, PingKind::Tick, PingKind::Sweep] {
        s.act(ping(kind));
        s.step(2 * HZ);
    }
    s.step(3 * HZ);
    let c = s.creature(1);
    assert_eq!(c.brain.state(), BrainState::Idle);
    assert_eq!(
        c.brain.memory().interest,
        0.0,
        "pings are not hull vibration"
    );

    // Idling, 77 m away down the A-B tunnel.
    let far = TrenchPos::new(175.0, 295.5, 3053.0);
    let mut s = Scenario::new(5, &latcher_at(far));
    assert!(s.range(1) > range + 15.0, "{}", s.range(1));
    for _ in 0..20 * HZ {
        s.step(1);
        let c = s.creature(1);
        assert_eq!(c.brain.state(), BrainState::Idle);
        assert_eq!(c.brain.memory().interest, 0.0, "out of its range");
    }
    assert_eq!(s.creature(1).body.pos, far);
}

/// The Latcher's hearing range in force, metres.
fn fauna_range() -> f32 {
    FaunaTuning::default()
        .latcher
        .perception
        .max_range_m
        .expect("the Latcher's ears have a range")
}

// --- Q64(b): a target in rock -----------------------------------------------

/// A flood heard as if from 8 m inside the rock beside the B–C chimney,
/// below the thermocline (open question Q64(b): an estimate through the
/// chimney wall), straight into a resting Listener's brain.
fn flood_in_rock() -> Heard {
    Heard {
        emission_kind: EmissionKind::Flood,
        band: Band::Mid,
        origin_estimate: TrenchPos::new(328.0, 335.0, 3104.0),
        sigma_m: 4.0,
        level_db: 90.0,
        snr_db: 30.0,
        t_arrival_s: 0.0,
        duration_s: 2.0,
    }
}

/// Q64(b) regression: an investigation whose target lies in rock beside the
/// chimney. The body can only press against the chimney wall, 14 m short of
/// it; before the fix it pressed there for the rest of the dive. Stalled
/// counts as holding now: it listens `T` seconds there, gives up, and goes
/// home, never inside rock.
#[test]
fn q64_an_investigation_of_a_sound_in_rock_beside_the_chimney_ends() {
    let home = TrenchPos::new(305.0, 350.0, 3080.0);
    let tuning = listener_at(home, &[]);
    let extent = tuning.listener.extent();
    let field = &shared_test_sector().volume;
    let target = flood_in_rock().origin_estimate;
    assert!(obstruction(field, target, 0.0).is_some(), "in rock");
    assert_eq!(
        clear_goal(field, target, extent),
        None,
        "too deep in rock for the shortcut to bring it out"
    );
    let mut s = Scenario::new_with(1, &tuning, dark());
    no_knock(&mut s);
    // A test of where the body can go, not of how much it takes to stir
    // the Listener: one heard flood must start the investigation, so pin
    // the investigate threshold P3-06 had (the shipped 0.4 is Q223).
    s.app
        .world_mut()
        .resource_mut::<Tuned<FaunaTuning>>()
        .0
        .listener
        .brain
        .investigate_interest = 0.2;
    let brain = fauna(&s).listener.brain;
    s.step(HZ);
    s.hear(1, flood_in_rock());
    assert_eq!(
        s.creature(1).brain.state(),
        BrainState::Investigate { target }
    );

    let start = s.tick();
    let mut deepest = 0.0f32;
    let states = states_until(
        &mut s,
        1,
        |s| {
            let p = s.creature(1).body.pos;
            assert!(obstruction(field, p, extent).is_none(), "in rock: {p:?}");
            assert!(dist(p, target) > brain.arrive_radius_m, "never there");
            deepest = deepest.max(p.z);
            s.creature(1).brain.state() == BrainState::LoseInterest
        },
        75 * HZ,
    )
    .expect("it gives up on a target it cannot reach");
    let took = (s.tick() - start) as f32 / HZ as f32;
    println!("gave up after {took:.1} s, {states:?}, down to {deepest:.1} m");
    assert_eq!(states, ["investigate", "lose_interest"]);
    assert!(deepest > 3100.0, "it went down the chimney to look");
    assert!(
        took > 2.0 * brain.lose_interest_after_s,
        "listened: {took} s"
    );

    // Home again: out of the chimney, resting where it started.
    let linger = listener_linger_limit_s(&brain);
    s.run_until(
        |s| {
            let c = s.creature(1);
            assert!(
                obstruction(field, c.body.pos, extent).is_none(),
                "probe stays out of rock"
            );
            c.brain.state() == BrainState::Idle && c.intent.waypoint.is_none()
        },
        ((linger + 40.0) * HZ as f32) as u64,
    )
    .expect("it goes home");
    let p = s.creature(1).body.pos;
    assert!(dist(p, home) <= brain.arrive_radius_m, "home: {p:?}");
    assert!(p.z < 3095.0, "out of the chimney: {p:?}");
}

/// A Listener that does not knock first (Q316): these scenarios are about
/// where an investigation goes, and a sound within its knocking distance
/// would otherwise end in a knock instead of a look. Put in force through
/// the tunables, so a recording carries it.
fn no_knock(s: &mut Scenario) {
    let w = s.app.world_mut();
    let mut fauna = w.resource::<Tuned<FaunaTuning>>().0.clone();
    fauna.listener.brain.warn_before_strike_m = None;
    let text = ron::to_string(&fauna).expect("RON");
    pinger::tuning::apply_tunable_text(w, FaunaTuning::NAME, &text).expect("fauna");
}

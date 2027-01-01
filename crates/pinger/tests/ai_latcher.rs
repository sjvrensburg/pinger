//! P3-05 (and the game side of P3-03): the Latcher in the game, driven
//! headlessly (`headless-cpu`, the ledger only) by scripted `PilotCommand`s
//! on `test_sector` with fixed seeds, through the scenario harness
//! `support/ai_scenario.rs` (which P3-09's suite extends).
//!
//! Covers: an idling sub near the silt basin draws the Latcher and it
//! attaches; a dark, still sub is never approached; the three detach paths
//! (dark and still for 8 s, a damaging scrape on rock, the debug
//! deterrent); the pilot hears the scrape as a contact (`latcher.scrape`,
//! not `self`); the Latcher goes where it heard the sub, not where the sub
//! went after going dark; an attached Latcher raises a Listener's interest;
//! determinism, replay and the checksum; fair observations carry nothing
//! of the creatures. `perf_latcher` (ignored) measures the cost.

#[path = "support/ai_scenario.rs"]
mod ai_scenario;

use ai_scenario::*;
use pinger::acoustics::SoundsInFlight;
use pinger::agent::observe::observation;
use pinger::ai::{
    Creature, CreatureEventKind, CreatureTuning, DETERRENT_SELECT_ID, SpawnPoint, Species,
    TEST_SECTOR_LATCHER_HOME,
};
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::testing::step_fixed;
use pinger_agent_protocol::{Channel, HeardCue, ObsConfig, PilotAction, PilotCommand, UiCommand};
use pinger_core::{EmissionKind, TrenchPos};
use pinger_fauna::{Brain, BrainState, FaunaTuning};

/// Ticks per second.
const HZ: u64 = 60;

/// A Latcher 12 m north of and 15 m below the spawn (19 m away), on
/// chamber A's floor side: an idling sub is heard there.
fn near() -> CreatureTuning {
    latcher_near_spawn(0.0, 12.0, 15.0)
}

fn dist(a: TrenchPos, b: TrenchPos) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// Idle until the Latcher attaches; the ticks it took.
fn attach(s: &mut Scenario) -> u64 {
    s.pilot(idle());
    s.run_until(|s| s.creature(1).attached.is_some(), 60 * HZ)
        .expect("the Latcher attaches within a minute")
}

fn released(s: &Scenario) -> Option<u64> {
    s.events()
        .iter()
        .find(|e| e.kind == CreatureEventKind::Released)
        .map(|e| e.tick)
}

fn scrape_cues(s: &Scenario) -> Vec<HeardCue> {
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    let heard = obs.heard.expect("a hearing readout in a dive");
    heard
        .active
        .iter()
        .chain(&heard.recent)
        .filter(|c| c.signature_id == "latcher.scrape")
        .cloned()
        .collect()
}

#[test]
fn a_sub_idling_near_the_silt_basin_draws_the_latcher_and_it_attaches() {
    // The shipped spawn list: one Latcher in chamber C's silt bed.
    let mut s = Scenario::new(5, &CreatureTuning::default().no_prey());
    let c = s.creature(1);
    assert_eq!(c.species, Species::Latcher);
    assert_eq!(c.body.pos, TEST_SECTOR_LATCHER_HOME);
    assert_eq!(c.brain.state(), BrainState::Idle);
    // The sub idles over the basin, 26 m from the Latcher.
    let over = TrenchPos::new(315.0, 310.0, 3140.0);
    assert!((dist(over, TEST_SECTOR_LATCHER_HOME) - 25.6).abs() < 0.1);
    s.place_sub(over);
    s.pilot(idle());
    let mut states = Vec::new();
    let mut top_speed = 0.0f32;
    let took = s
        .run_until(
            |s| {
                let c = s.creature(1);
                top_speed = top_speed.max(c.body.speed());
                let label = c.brain.state().label();
                if states.last() != Some(&label) {
                    states.push(label);
                }
                c.attached.is_some()
            },
            60 * HZ,
        )
        .expect("attached within a minute");
    println!("attached after {:.1} s via {states:?}", took as f32 / 60.0);
    assert!(took < 45 * HZ, "{took}");
    assert!(top_speed <= 1.5 + 1e-3, "slow: {top_speed} m/s");
    assert!(top_speed > 1.0, "it hunted at speed: {top_speed}");
    assert!(states.contains(&"hunt"), "{states:?}");
    assert_eq!(
        s.events().first().map(|e| e.kind),
        Some(CreatureEventKind::Attached)
    );
    // Attached, it rides the hull as the sub turns, scraping every tick,
    // and holds on while the sub keeps running.
    s.pilot(PilotCommand { yaw: 1.0, ..idle() });
    for _ in 0..20 * HZ {
        s.step(1);
        assert!(s.creature(1).attached.is_some(), "holds on while it hums");
        assert!(s.range(1) < 3.2, "on the hull: {}", s.range(1));
        let tick = s.tick();
        let scrapes = s
            .app
            .world()
            .resource::<SoundsInFlight>()
            .emitted_on(tick)
            .filter(|x| x.emission.kind == EmissionKind::LatcherScrape)
            .count();
        assert_eq!(scrapes, 1, "one scrape per tick");
    }
    assert!(s.sub().state.heading.abs() > 0.5, "the sub turned");
}

#[test]
fn a_dark_still_sub_is_never_approached() {
    let mut s = Scenario::new_with(5, &near(), dark());
    let home = s.creature(1).body.pos;
    for _ in 0..60 {
        s.step(HZ);
        let c = s.creature(1);
        assert_eq!(c.brain.state(), BrainState::Idle, "never stirs");
        assert_eq!(c.body.pos, home, "never moves");
        assert_eq!(c.brain.memory().interest, 0.0);
    }
    assert!(s.events().is_empty());
    // The same sub idling is found (the control).
    s.pilot(idle());
    attach(&mut s);
}

#[test]
fn detach_a_dark_and_still_for_eight_seconds() {
    let mut s = Scenario::new(5, &near());
    attach(&mut s);
    // Idling, it holds on.
    s.step(10 * HZ);
    assert!(s.creature(1).attached.is_some());
    s.pilot(dark());
    let dark_at = s.tick() + 1;
    s.run_until(|s| released(s).is_some(), 20 * HZ)
        .expect("lets go");
    let held = released(&s).expect("released") + 1 - dark_at;
    assert!(s.sub().state.vel.length() < 0.1, "the sub was still");
    assert!(
        (8 * HZ - 2..=8 * HZ + 2).contains(&held),
        "8 s dark and still: {held} ticks"
    );
    // It recoils and loses interest; a sub that stays dark is left alone.
    s.step(HZ);
    let c = s.creature(1);
    assert!(c.attached.is_none());
    assert_eq!(c.brain.state(), BrainState::LoseInterest);
    for _ in 0..30 {
        s.step(HZ);
        assert!(s.creature(1).attached.is_none());
    }
    assert!(s.range(1) > 4.0, "{}", s.range(1));
    assert_eq!(
        s.events()
            .iter()
            .filter(|e| e.kind == CreatureEventKind::Attached)
            .count(),
        1
    );
}

/// Q309 (the GLM-5.3 dive of 2026-12-21): the sub went dark while the Latcher
/// was on its way, and it arrived more than 8 s later. It used to hold on for
/// the rest of the dive.
#[test]
fn a_latcher_that_reaches_a_sub_already_dark_still_lets_go() {
    let mut s = Scenario::new(5, &near());
    s.pilot(idle());
    s.run_until(
        |s| matches!(s.creature(1).brain.state(), BrainState::Hunt { .. }),
        60 * HZ,
    )
    .expect("it hunts the humming sub");
    s.pilot(dark());
    s.step(10 * HZ);
    assert!(s.creature(1).attached.is_none(), "still on its way");
    assert!(s.creature(1).brain.state().engaged(), "still hunting");
    // It touches the dark hull.
    let hull = s.sub().state.pos;
    {
        let w = s.app.world_mut();
        let mut q = w.query::<&mut Creature>();
        let mut c = q.single_mut(w).expect("one creature");
        c.body.pos = TrenchPos::new(hull.x, hull.y + 2.5, hull.z);
    }
    s.run_until(|s| s.creature(1).attached.is_some(), 2 * HZ)
        .expect("it takes hold");
    let took = s.tick();
    assert_eq!(s.creature(1).brain.state(), BrainState::Attack);
    s.run_until(|s| s.creature(1).attached.is_none(), 12 * HZ)
        .expect("lets go");
    let held = s.tick() - took;
    assert!(
        (8 * HZ - 2..=8 * HZ + 2).contains(&held),
        "8 s dark and still: {held} ticks"
    );
    // ... and leaves the dark sub alone.
    for _ in 0..30 {
        s.step(HZ);
        assert!(s.creature(1).attached.is_none());
    }
}

#[test]
fn detach_b_a_damaging_scrape_on_rock_knocks_it_off_but_a_ram_does_not() {
    // Full ahead, turning gently: the sub meets chamber A's wall at about
    // 45 degrees (2.2 m/s into it, 2.1 m/s along it).
    let mut s = Scenario::new(1, &near());
    attach(&mut s);
    let hull = s.sub().resources.hull_pct;
    s.pilot(PilotCommand {
        throttle: 1.0,
        yaw: 0.1,
        ..idle()
    });
    s.run_until(|s| released(s).is_some(), 40 * HZ)
        .expect("scraped off");
    let sub = s.sub();
    let hit = sub
        .last_events
        .impact
        .expect("released on the tick of a hit");
    let along = pinger::ai::latcher::tangential_speed(sub.state.vel, hit.normal);
    println!(
        "hit {:.2} m/s into the rock, {along:.2} along it, hull {hull:.1} -> {:.1}",
        hit.speed, sub.resources.hull_pct
    );
    assert!(hit.speed > 1.0 && along >= 0.5);
    assert!(sub.resources.hull_pct < hull, "the scrape cost hull");
    assert!(s.creature(1).attached.is_none());

    // Head on (no slide), the hit hurts more but the Latcher holds on.
    let mut s = Scenario::new(1, &near());
    attach(&mut s);
    s.pilot(PilotCommand {
        throttle: 1.0,
        ..idle()
    });
    let hull = s.sub().resources.hull_pct;
    s.run_until(|s| s.sub().last_events.impact.is_some(), 40 * HZ)
        .expect("rams the wall");
    s.step(1);
    assert!(s.sub().resources.hull_pct < hull - 5.0, "a hard ram");
    assert!(s.creature(1).attached.is_some(), "a ram is not a scrape");
}

#[test]
fn detach_c_the_debug_deterrent() {
    let deter = UiCommand::Select {
        id: DETERRENT_SELECT_ID.into(),
    };
    // Ignored unless creatures.ron enables it (the fair game has no deterrent yet).
    let mut off = near();
    off.debug_deterrent = false;
    let mut s = Scenario::new(5, &off);
    attach(&mut s);
    s.ui(deter.clone());
    s.step(HZ);
    assert!(s.creature(1).attached.is_some());

    let mut s = Scenario::new(5, &near());
    attach(&mut s);
    s.ui(deter);
    s.step(1);
    assert_eq!(released(&s), Some(s.tick()), "knocked off that tick");
    let c = s.creature(1);
    assert!(c.attached.is_none());
    assert_eq!(c.brain.state(), BrainState::LoseInterest);
    let r0 = s.range(1);
    s.step(10);
    assert!(s.range(1) > r0 + 0.1, "it recoils: {r0} -> {}", s.range(1));
}

#[test]
fn the_pilot_hears_the_scrape_as_a_contact_on_the_hull() {
    let mut s = Scenario::new(5, &near());
    s.pilot(idle());
    s.step(10 * HZ);
    assert!(scrape_cues(&s).is_empty(), "nothing before it attaches");
    attach(&mut s);
    s.step(HZ);
    let cues = scrape_cues(&s);
    assert_eq!(cues.len(), 1, "{cues:?}");
    let c = &cues[0];
    assert!(!c.is_self, "a contact, not one of the sub's own sounds");
    assert!(c.bearing_deg.is_some(), "it has a bearing");
    assert!(c.snr_db > 20, "{c:?}");
    // It stops with the Latcher (knocked off as the sub goes dark).
    s.ui(UiCommand::Select {
        id: DETERRENT_SELECT_ID.into(),
    });
    s.pilot(dark());
    s.step(HZ);
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    let heard = obs.heard.expect("readout");
    assert!(
        heard
            .active
            .iter()
            .all(|c| c.signature_id != "latcher.scrape"),
        "ended"
    );
    assert!(
        heard
            .recent
            .iter()
            .any(|c| c.signature_id == "latcher.scrape")
    );
}

#[test]
fn it_goes_where_it_heard_the_sub_not_where_the_sub_went() {
    // Its fix of an idling sub is rough (tens of metres, by the seed); this
    // seed's is near enough to reach before it gives up.
    let mut s = Scenario::new(9, &near());
    s.pilot(idle());
    s.run_until(
        |s| matches!(s.creature(1).brain.state(), BrainState::Hunt { .. }),
        20 * HZ,
    )
    .expect("hunts");
    s.step(2 * HZ);
    let heard_at = s.sub().state.pos;
    // Dark, and flood: the sub sinks silently to the chamber floor.
    s.pilot(dark());
    s.act(PilotAction::Flood);
    s.step(HZ / 2);
    let target = match s.creature(1).brain.state() {
        BrainState::Hunt { target } => target,
        other => panic!("still hunting: {other:?}"),
    };
    s.step(20 * HZ);
    let sub = s.sub().state.pos;
    let c = s.creature(1);
    let target_now = match c.brain.state() {
        BrainState::Hunt { target } | BrainState::Investigate { target } => Some(target),
        _ => None,
    };
    println!(
        "heard at {heard_at:?}, sub now {sub:?}, target {target:?}, latcher {:?} {}",
        c.body.pos,
        c.state_label()
    );
    assert!(dist(heard_at, sub) > 10.0, "the sub moved");
    assert!(target_now.is_none_or(|t| t == target), "no new fix");
    assert!(
        dist(target, heard_at) < dist(target, sub),
        "the fix is where it was heard"
    );
    // (As near as its brain calls arrived.)
    let arrived = FaunaTuning::default().latcher.brain.arrive_radius_m;
    assert!(
        dist(c.body.pos, target) < arrived,
        "it went to the fix: {}",
        dist(c.body.pos, target)
    );
    assert!(dist(c.body.pos, sub) > 10.0, "not to the sub");
    assert!(c.attached.is_none() && s.events().is_empty());
}

#[test]
fn an_attached_latcher_raises_a_listeners_interest() {
    // A Listener resting in the A-B tunnel (its middle node), ~110 m from
    // the spawn: too far to hear an idling sub, close enough for the
    // scrape (115 dB).
    let listener_home = TrenchPos::new(205.0, 312.5, 3058.5);
    let with = |latcher: bool, idle_for: u64| {
        let mut t = if latcher {
            near()
        } else {
            CreatureTuning {
                spawns: Vec::new(),
                ..near()
            }
        };
        t.listener.radius_m = 1.0;
        t.spawns.push(SpawnPoint {
            species: Species::Listener,
            at: listener_home,
            patrol: Vec::new(),
        });
        let mut s = Scenario::new(5, &t);
        s.pilot(idle());
        // Scraping for 6 s (or idling as long without a Latcher).
        let ticks = if latcher {
            attach(&mut s)
        } else {
            s.step(idle_for);
            idle_for
        };
        s.step(6 * HZ);
        let id = if latcher { 2 } else { 1 };
        let c = s.creature(id);
        assert_eq!(c.species, Species::Listener);
        (c.brain.memory().interest, c.brain.state(), ticks)
    };
    let (scraped, _, ticks) = with(true, 0);
    let (alone, state, _) = with(false, ticks);
    println!("listener interest {alone} ({state:?}) without, {scraped} with an attached Latcher");
    assert!(alone < 0.05, "an idling sub alone is not heard: {alone}");
    assert!(scraped > alone + 0.3, "{scraped} vs {alone}");
}

/// A scripted run: attach, hum, deterrent, idle, dark.
fn scripted(seed: u64, creatures: &CreatureTuning) -> Scenario {
    let mut s = Scenario::new(seed, creatures);
    s.pilot(idle());
    s.step(25 * HZ);
    s.ui(UiCommand::Select {
        id: DETERRENT_SELECT_ID.into(),
    });
    s.step(5 * HZ);
    s.pilot(dark());
    s.step(5 * HZ);
    s
}

#[test]
fn creatures_are_deterministic_hashed_and_replay() {
    let a = scripted(9, &near());
    let b = scripted(9, &near());
    assert_eq!(a.creatures(), b.creatures(), "same seed and commands");
    assert_eq!(a.checksums(), b.checksums());
    assert!(
        a.events()
            .iter()
            .any(|e| e.kind == CreatureEventKind::Released),
        "the script exercised attach and release: {:?}",
        a.events()
    );
    // The creatures are in the checksum: without them, or with one
    // nudged by a millimetre, the history differs.
    let none = scripted(9, &CreatureTuning::none());
    assert_ne!(a.checksums(), none.checksums());
    let mut nudged = Scenario::new(9, &near());
    nudged.pilot(idle());
    nudged.step(HZ);
    {
        let w = nudged.app.world_mut();
        let mut q = w.query::<&mut pinger::ai::Creature>();
        for mut c in q.iter_mut(w) {
            c.body.pos.x += 0.001;
        }
    }
    nudged.step(HZ);
    let reference = {
        let mut r = Scenario::new(9, &near());
        r.pilot(idle());
        r.step(2 * HZ);
        r
    };
    assert_ne!(
        nudged.checksums().last(),
        reference.checksums().last(),
        "a creature's state changes the checksum"
    );

    // A recording replays bit for bit, creatures included (their tunables
    // travel in the header).
    let rec = recording(a.app.world());
    assert!(rec.header.tunables.contains_key("creatures"));
    let mut replay = pinger::testing::headless_app_with(&pinger::LaunchOptions {
        mode: pinger::RuntimeMode::HeadlessCpu,
        seed: 9,
        ..Default::default()
    });
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    assert_eq!(
        rec.first_divergence(replay.world().resource::<WorldChecksum>().history()),
        None
    );
    let replayed = Scenario { app: replay };
    assert_eq!(replayed.creatures(), a.creatures());
}

#[test]
fn fair_observations_carry_nothing_of_the_creatures() {
    // An unheard Latcher (its silt bed, a dark sub in chamber A) leaves the
    // fair observation byte for byte what a creature-free dive gives.
    let run = |creatures: &CreatureTuning| {
        let mut s = Scenario::new_with(3, creatures, dark());
        s.step(10 * HZ);
        let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
        serde_json::to_string(&obs).expect("json")
    };
    assert_eq!(
        run(&CreatureTuning::default()),
        run(&CreatureTuning::none())
    );

    // Attached and scraping: the pilot hears it, and that is all.
    let mut s = Scenario::new(5, &near());
    attach(&mut s);
    s.step(HZ);
    let obs = observation(s.app.world(), Channel::Fair, &ObsConfig::default());
    let json = serde_json::to_string(&obs).expect("json");
    assert!(json.contains("latcher.scrape"));
    let without_cue = json.replace("latcher.scrape", "");
    for word in [
        "creature",
        "latcher",
        "listener",
        "species",
        "brain",
        "interest",
        "hunt",
        "investigate",
        "attached",
        "\"attack\"",
    ] {
        assert!(!without_cue.contains(word), "{word} leaked: {json}");
    }
    let c = s.creature(1);
    for v in [c.body.pos.x, c.body.pos.y, c.body.pos.z] {
        assert!(
            !json.contains(&v.to_string()),
            "a creature coordinate leaked"
        );
    }
}

/// Release-mode cost of the creature systems: `cargo test --release -p
/// pinger --test ai_latcher -- --ignored perf_latcher --nocapture`.
#[test]
#[ignore = "timing; run in release"]
fn perf_latcher() {
    use pinger::acoustics::{Arrival, acoustic_env};
    use pinger::ai::perception::{HearingContext, hear};
    use pinger::ai::{creature, species_tuning};
    use pinger::trench::CurrentSector;
    use pinger::tuning::Tuned;
    use pinger_acoustics::ledger::{Ledger, LedgerTuning};
    use pinger_acoustics::timing::WaveTiming;
    use pinger_fauna::{BrainInputs, FaunaTuning, OwnState, Touch};
    use std::time::Instant;

    // Whole ticks, creatures on and off (the wave and everything else
    // included), from the same idling script.
    let per_tick = |creatures: &CreatureTuning| {
        let mut s = Scenario::new(5, creatures);
        s.pilot(idle());
        s.step(10 * HZ);
        let t0 = Instant::now();
        s.step(30 * HZ);
        t0.elapsed().as_secs_f64() * 1e6 / (30 * HZ) as f64
    };
    // Interleaved, best of three (the machine is shared).
    let (mut on, mut off) = (f64::INFINITY, f64::INFINITY);
    for _ in 0..3 {
        on = on.min(per_tick(&near()));
        off = off.min(per_tick(&CreatureTuning::none()));
    }
    println!("whole tick: {on:.1} µs with a Latcher, {off:.1} µs without");

    // The creature work alone (hear + brain + shortcut + steer): hunting
    // (moving, ~15 m of line of water to check) and attached.
    for label in ["hunting", "attached"] {
        let mut s = Scenario::new(5, &near());
        s.pilot(idle());
        if label == "hunting" {
            s.run_until(
                |s| {
                    let c = s.creature(1);
                    matches!(c.brain.state(), BrainState::Hunt { .. })
                        && c.intent.waypoint.is_some()
                        && s.range(1) < 16.0
                },
                60 * HZ,
            )
            .expect("hunting");
        } else {
            attach(&mut s);
        }
        let w = s.app.world();
        let c0 = s.creature(1);
        let fauna = w.resource::<Tuned<FaunaTuning>>();
        let species = species_tuning(fauna, c0.species);
        let ledger_t = w.resource::<Tuned<LedgerTuning>>();
        let ledger = Ledger::new(ledger_t);
        let timing = w.resource::<Tuned<WaveTiming>>().0;
        let sector = w.resource::<CurrentSector>();
        let env = acoustic_env(Some(sector), timing);
        let sounds = w.resource::<SoundsInFlight>();
        let nav = &w.resource::<pinger::ai::CreatureNav>().0;
        let body = *w.resource::<Tuned<CreatureTuning>>().body(Species::Latcher);
        let tick = s.tick();
        let ctx = HearingContext {
            tick: tick + 1,
            seed: pinger_core::Seed(5),
            sounds,
            env: &env,
            ledger: &ledger,
            default_listener: &ledger_t.default_listener,
        };
        let (mut arrivals, mut heard): (Vec<Arrival>, _) = (Vec::new(), Vec::new());
        let n = 2000;
        let t0 = Instant::now();
        let mut total = 0usize;
        for _ in 0..n {
            let mut c = c0.clone();
            hear(&mut c, species, &ctx, &mut arrivals, &mut heard);
            total += heard.len();
            let mut rng = pinger_fauna::creature_rng(ctx.seed, "bench", 1, tick);
            let intent = c.brain.tick(
                &BrainInputs {
                    time_s: tick as f64 / 60.0,
                    own: OwnState { pos: c.body.pos },
                    heard: &heard,
                    touch: Touch::None,
                    nav,
                    tuning: &species.brain,
                },
                1.0 / 60.0,
                &mut rng,
            );
            let intent = creature::local_shortcut(
                &intent,
                creature::brain_goal(&c.brain),
                c.body.pos,
                body.radius_m,
                &*sector.volume,
            );
            creature::steer(&mut c.body, &intent, &body, &*sector.volume, 1.0 / 60.0);
            std::hint::black_box(&c);
        }
        let us = t0.elapsed().as_secs_f64() * 1e6 / n as f64;
        println!(
            "{label}: {us:.2} µs per creature per tick ({} sounds in flight, {} heard)",
            sounds.len(),
            total / n
        );
    }
}

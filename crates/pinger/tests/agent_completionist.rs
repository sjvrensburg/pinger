//! P4-11, the phase-4 agent gate in small: the oracle `completionist` bot
//! (`pinger_bots`) dives generated sectors through the game binary
//! (`pinger --agent stdio --headless cpu`, one process per dive, several at
//! once), recovers all three recorders and extracts. The full gate is the
//! batch, `trenchgen --batch 100 --playability` (results in
//! `docs/plan/phase-4-procgen.md`); this runs a handful of accepted seeds.
//!
//! * `agent_completionist_generated_seeds`: the first accepted seeds from 0
//!   (`COMPLETIONIST_SEEDS=N` changes the count, default 4) all complete
//!   without creatures (the generator's half: routes, reach, resources).
//! * `agent_completionist_sneaks_past_the_creatures`: seeds it completes with
//!   the generated creatures on (the batch's creature-on rate is far below the
//!   gate, Q134; these pin the stealth that works).
//! * `agent_completionist_is_deterministic`: the same seed twice is the same
//!   dive (same final checksum, same findings), and its `.pingrec` replays
//!   through `pinger --replay`.
//!
//! Gated (`#[ignore]`, `agent_` prefix): `PINGER_AGENT_TESTS=1 scripts/check.sh`
//! runs it. By hand:
//! `cargo test --release -p pinger --test agent_completionist -- --ignored --nocapture`.

use std::path::{Path, PathBuf};
use std::process::Command;

use pinger_bots::playability::{DiveResult, DiveSpec, play};
use pinger_core::Seed;
use pinger_procgen::GenConfig;

/// Sector index of every dive here.
const SECTOR: u32 = 0;

/// Seeds the completionist finishes with the creatures on (from the P4-11
/// batch, and again from the P4-12 batch after the placement rules changed
/// their sectors, `docs/plan/phase-4-procgen.md`). Re-pinned in P6-12: with
/// the prey swarms, seed 5's Listener lingers by a swarm on the way to the
/// last recorder and the bot stalls there, alive; `trenchgen --seed 0
/// --batch 24 --playability` completes seeds 7, 10, 15, 17 and 22 (5 of 15
/// accepted). Re-pinned in Q315 (new caves), with this test's air: of the 15
/// accepted seeds of 0..30 it completes 2, 3, 5, 13, 18, 24, 25, 27, 28 and 29.
/// Re-pinned in Q334: without the heater (Q333) the bot is elsewhere at the
/// same tick, and 18 stalls behind a Latcher; of 2..15 it completes 2, 3, 5,
/// 11 and 13, and 5 and 2 are the quickest.
const SNEAK_SEEDS: [u64; 2] = [2, 5];

fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-completionist");
    std::fs::create_dir_all(&dir).expect("out dir");
    dir
}

/// The game's `procgen.ron` (what a dive generates with).
fn gen_config() -> GenConfig {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning/procgen.ron");
    GenConfig::load(&path).expect("assets/tuning/procgen.ron")
}

/// The first `n` seeds from `from` whose sector 0 the generator accepts.
fn accepted_seeds(from: u64, n: usize) -> Vec<u64> {
    let cfg = gen_config();
    (from..)
        .filter(|&s| pinger_procgen::generate(Seed(s), SECTOR, &cfg).is_ok())
        .take(n)
        .collect()
}

fn dive(seed: u64, creatures: bool, replay: Option<PathBuf>) -> DiveResult {
    let mut spec = DiveSpec::new(env!("CARGO_BIN_EXE_pinger"), seed, SECTOR);
    if !creatures {
        spec = spec.without_creatures();
    }
    spec.replay = replay;
    // The old air budget (80 min of O2, a scrubber that keeps up): this test
    // is about sneaking past the creatures, and the oracle completionist
    // sneaks slowly (about 20 game minutes), which the Q284 air clock is
    // meant to punish (seed 7 ran out of O2 with 2 of 3 recorders).
    spec.tunables.insert(
        "resources".into(),
        "(o2_use_pct_per_min: 1.25, co2_production_pct_per_min: 0.75, scrubber_removal_pct_per_min: 2.0)".into(),
    );
    play(&spec)
}

/// Dives `seeds` at once.
fn dives(seeds: &[u64], creatures: bool) -> Vec<DiveResult> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = seeds
            .iter()
            .map(|&seed| {
                let replay = out_dir().join(format!("seed{seed}_creatures_{creatures}.pingrec"));
                scope.spawn(move || dive(seed, creatures, Some(replay)))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("dive thread"))
            .collect()
    })
}

fn assert_completed(results: &[DiveResult]) {
    for r in results {
        println!("{}", describe(r));
    }
    for r in results {
        assert!(r.completed(), "{}", describe(r));
        let s = &r.stats;
        assert_eq!((s.recovered, s.recorders_total), (3, 3));
        // The bot never pings: it does not need to.
        assert_eq!(r.report.pings_requested.total(), 0, "{}", r.report);
        assert!(
            s.battery_end_pct > 10.0 && s.o2_end_pct > 10.0,
            "{}",
            describe(r)
        );
    }
}

fn describe(r: &DiveResult) -> String {
    let s = &r.stats;
    format!(
        "seed {}: completed {} ({}/{}), {:.0} game s in {:.0} wall s, battery {:.0} % (min {:.0}), \
         O2 {:.0} % (min {:.0}), hull {:.0} %, closest creature {:?}, {} impacts, {} re-plans, \
         cause {:?}; {}; log {:?}",
        r.seed,
        r.completed(),
        s.recovered,
        s.recorders_total,
        r.report.game_s,
        r.report.wall_s,
        s.battery_end_pct,
        s.battery_min_pct,
        s.o2_end_pct,
        s.o2_min_pct,
        s.hull_end_pct,
        s.closest_creature,
        s.impacts,
        s.replans,
        r.failure_cause(),
        r.report,
        s.log
    )
}

#[test]
#[ignore = "whole dives: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_completionist_generated_seeds() {
    let n = std::env::var("COMPLETIONIST_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    assert_completed(&dives(&accepted_seeds(0, n), false));
}

#[test]
#[ignore = "whole dives: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_completionist_sneaks_past_the_creatures() {
    let results = dives(&SNEAK_SEEDS, true);
    assert_completed(&results);
    for r in &results {
        assert!(r.stats.closest_creature.is_some(), "{}", describe(r));
    }
}

#[test]
#[ignore = "whole dives: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_completionist_is_deterministic() {
    // Creatures on: their brains are part of the dive.
    let seed = accepted_seeds(0, 1)[0];
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| dive(seed, true, Some(out_dir().join("det_a.pingrec"))));
        let b = scope.spawn(|| dive(seed, true, Some(out_dir().join("det_b.pingrec"))));
        (a.join().expect("dive a"), b.join().expect("dive b"))
    });
    println!("{}", describe(&a));
    assert!(a.checksum.is_some(), "{}", describe(&a));
    assert_eq!(a.checksum, b.checksum, "same seed, same dive");
    assert_eq!(a.completed(), b.completed());
    assert_eq!(a.report.game_s, b.report.game_s);
    assert_eq!(a.stats.log, b.stats.log);
    assert_eq!(a.stats.closest_creature, b.stats.closest_creature);
    assert_eq!(a.stats.battery_end_pct, b.stats.battery_end_pct);

    // The replay re-runs it.
    let path = a.report.replay_path.as_deref().expect("a replay");
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--headless", "cpu", "--replay", path])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn pinger");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("replay ok"), "{stdout}");
}

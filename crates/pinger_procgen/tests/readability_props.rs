//! P4-07 acceptance over generated seeds: every chamber gets readability
//! numbers in `GeneratedSector.metrics`, a seed is rejected exactly when a
//! chamber fails a threshold, and the phase target (≥ 70 % of seeds
//! accepted) holds.
//!
//! `READABILITY_SWEEP_SEEDS=N` widens the sweep (run it with `--release`;
//! the gate uses 8 seeds). The tuning batch is `trenchgen --batch` (P4-08):
//! seeds 0–199 (2026-12-13, after the ramp-water fix of Q98): 198 accepted
//! (99 %), 2 rejected for recorder spacing, none for readability (before
//! it: 181, with 17 rejected for readability; Q99).

use std::time::Instant;

use pinger_core::Seed;
use pinger_procgen::readability::{self, ReadabilityAcoustics};
use pinger_procgen::{GenConfig, GenError, generate};

fn sweep_seeds() -> u64 {
    std::env::var("READABILITY_SWEEP_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8)
}

#[test]
fn every_chamber_is_measured_and_failures_reject() {
    // Not about the threat dial (its own tests are in `threat.rs`): keep
    // whatever placement it finds.
    let mut cfg = GenConfig::default();
    cfg.threat.reject = false;
    let mut measure_only = cfg.clone();
    measure_only.readability.reject = false;
    let n = sweep_seeds();
    let mut accepted = 0u64;
    let mut placed = 0u64;
    for seed in 0..n {
        let s = match generate(Seed(seed), 0, &measure_only) {
            Ok(s) => s,
            Err(
                GenError::RecorderPlacement
                | GenError::RecorderDepth
                | GenError::PatrolObjectives
                | GenError::LongContract
                | GenError::HiddenSite,
            ) => continue,
            Err(e) => panic!("seed {seed}: {e}"),
        };
        placed += 1;
        let r = &s.metrics.readability;
        assert_eq!(r.chambers.len(), s.graph.chambers.len(), "seed {seed}");
        for (i, c) in r.chambers.iter().enumerate() {
            assert_eq!(c.chamber as usize, i);
            assert_eq!(c.depth_m, s.graph.chambers[i].centre.z);
            assert!(
                c.wall_cells > 20 && c.water_cells > c.wall_cells,
                "seed {seed}: {c:?}"
            );
            for v in [c.coverage, c.survey_coverage, c.sweep_coverage] {
                assert!((0.0..=1.0).contains(&v), "seed {seed}: {c:?}");
            }
            assert!(c.coverage >= c.survey_coverage.max(c.sweep_coverage));
            assert!(
                c.clutter.is_finite() && c.clutter > 0.0,
                "seed {seed}: {c:?}"
            );
            assert!(
                (c.dead_zones == 0) == (c.longest_dead_arc_m < cfg.readability.dead_zone_arc_m),
                "seed {seed}: {c:?}"
            );
        }
        // Rejecting changes nothing but the verdict.
        let verdict = readability::check(&cfg.readability, r);
        match generate(Seed(seed), 0, &cfg) {
            Ok(t) => {
                assert!(verdict.is_ok(), "seed {seed}");
                assert_eq!(t, s, "seed {seed}");
                accepted += 1;
            }
            Err(e) => assert_eq!(Err(e), verdict, "seed {seed}"),
        }
    }
    // Of the seeds placement accepts (P4-12 rejects more before this stage).
    println!("{accepted} of {n} seeds accepted ({placed} placed)");
    assert!(
        accepted * 100 >= placed * 70,
        "only {accepted} of {placed} accepted"
    );
}

/// The P4-07 budget: the check takes at most 6 s per band in `--release`.
/// `cargo test --release -p pinger_procgen --test readability_props -- --ignored perf_ --nocapture`
#[test]
#[ignore = "timing; run with --release"]
fn perf_readability_band() {
    let mut cfg = GenConfig::default();
    cfg.readability.enabled = false;
    let ac = ReadabilityAcoustics::default();
    let (mut worst, mut total, mut bands) = (0.0f64, 0.0f64, 0u32);
    for seed in 0..8u64 {
        let Ok(s) = generate(Seed(seed), 0, &cfg) else {
            continue;
        };
        let started = Instant::now();
        let m = readability::measure(
            &GenConfig::default().readability,
            &ac,
            &s.graph,
            &s.carving.clefts,
            &s.volume,
        );
        let t = started.elapsed().as_secs_f64();
        std::hint::black_box(m);
        worst = worst.max(t);
        total += t;
        bands += 1;
    }
    println!(
        "readability: mean {:.3} s, worst {:.3} s over {bands} bands ({} rayon threads)",
        total / f64::from(bands.max(1)),
        worst,
        rayon::current_num_threads()
    );
    assert!(worst <= 6.0, "the readability check took {worst:.2} s");
}

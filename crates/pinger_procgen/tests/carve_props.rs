//! P4-03 acceptance: the carved volume connects the entry to every chamber,
//! every passage keeps its clearance, the output does not depend on rayon's
//! thread count, and carving a band fits its time budget.
//!
//! `CARVE_SWEEP_SEEDS=N` widens the reachability and clearance sweep (run it
//! with `--release`; the gate uses 12 seeds).

use std::collections::VecDeque;
use std::time::Instant;

use pinger_core::Seed;
use pinger_core::units::{SLICE_SPACING_M, SOLID_DENSITY_THRESHOLD};
use pinger_procgen::{
    GenConfig, GenError, GeneratedSector, build_graph, carve, generate, path_clearance, stage_seed,
};
use pinger_trench::TrenchSectorVolume;

fn sweep_seeds() -> u64 {
    std::env::var("CARVE_SWEEP_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12)
}

/// A plain breadth-first flood fill over the stored volume (6-connected,
/// x / y / slice), independent of the generator's own.
fn reachable(v: &TrenchSectorVolume, start: (i32, i32, i32)) -> Vec<bool> {
    reachable_around(v, start, &|_, _, _| false)
}

/// The same with the cells `plugged` picks filled in.
fn reachable_around(
    v: &TrenchSectorVolume,
    start: (i32, i32, i32),
    plugged: &dyn Fn(i32, i32, i32) -> bool,
) -> Vec<bool> {
    let (w, h, n) = (v.width() as i32, v.height() as i32, v.slice_count() as i32);
    let index = |x: i32, y: i32, s: i32| ((s * h + y) * w + x) as usize;
    let water = |x: i32, y: i32, s: i32| v.get(x, y, s).density_f32() < SOLID_DENSITY_THRESHOLD;
    let mut seen = vec![false; (w * h * n) as usize];
    let mut queue = VecDeque::new();
    if water(start.0, start.1, start.2) {
        seen[index(start.0, start.1, start.2)] = true;
        queue.push_back(start);
    }
    while let Some((x, y, s)) = queue.pop_front() {
        for (dx, dy, ds) in [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ] {
            let (a, b, c) = (x + dx, y + dy, s + ds);
            if v.contains(a, b, c) && !seen[index(a, b, c)] && water(a, b, c) && !plugged(a, b, c) {
                seen[index(a, b, c)] = true;
                queue.push_back((a, b, c));
            }
        }
    }
    seen
}

fn cell_of(v: &TrenchSectorVolume, p: pinger_core::TrenchPos) -> (i32, i32, i32) {
    (
        p.x.floor() as i32,
        p.y.floor() as i32,
        ((p.z - v.z_origin()) / SLICE_SPACING_M).round() as i32,
    )
}

fn check_reachability(s: &GeneratedSector) -> Result<(), String> {
    let v = &s.volume;
    let g = &s.graph;
    let seen = reachable(v, cell_of(v, g.chambers[g.entry].centre));
    let (w, h) = (v.width() as i32, v.height() as i32);
    for (i, c) in g.chambers.iter().enumerate() {
        let (x, y, sl) = cell_of(v, c.centre);
        if !seen[((sl * h + y) * w + x) as usize] {
            return Err(format!("chamber {i} at {:?} not reached", c.centre));
        }
    }
    // With sealing on, every open cell is reachable: no hidden bubbles.
    let open = seen.iter().filter(|&&r| r).count() as u64;
    if open != s.metrics.carve.open_cells {
        return Err(format!(
            "flood fill reached {open} cells, metrics say {} open",
            s.metrics.carve.open_cells
        ));
    }
    Ok(())
}

fn check_clearance(s: &GeneratedSector, cfg: &GenConfig) -> Result<(), String> {
    let horizontal = cfg.carve.min_horizontal_clearance_m;
    for path in &s.carving.paths {
        let c = path_clearance(&s.volume, path, 1.0);
        let p = &s.graph.passages[path.passage];
        if c.vertical_m < p.guaranteed_clearance_m(cfg) {
            return Err(format!(
                "{:?} {}-{}: {:.2} m vertical at {:?}",
                p.kind, p.from, p.to, c.vertical_m, c.vertical_at
            ));
        }
        if c.horizontal_m < horizontal {
            return Err(format!(
                "{:?} {}-{}: {:.2} m across at {:?}",
                p.kind, p.from, p.to, c.horizontal_m, c.horizontal_at
            ));
        }
    }
    Ok(())
}

#[test]
fn entry_reaches_every_chamber_and_passages_keep_their_clearance() {
    // Not about the threat dial (its own tests are in `threat.rs`): keep
    // whatever placement it finds.
    let mut cfg = GenConfig::default();
    cfg.threat.reject = false;
    let mut worst = (f32::INFINITY, f32::INFINITY);
    let mut placed = 0;
    for seed in 0..sweep_seeds() {
        // A seed placement rejects (a later stage, P4-12) carved fine.
        let s = match generate(Seed(seed), 0, &cfg) {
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
        check_reachability(&s).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        check_clearance(&s, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        let m = &s.metrics.carve;
        worst.0 = worst.0.min(m.min_vertical_clearance_m);
        worst.1 = worst.1.min(m.min_horizontal_clearance_m);
        assert!(
            m.open_fraction > 0.005 && m.open_fraction < 0.2,
            "seed {seed}: {m:?}"
        );
    }
    println!(
        "{placed} of {} seeds placed: narrowest passage {:.1} m vertical, {:.1} m across",
        sweep_seeds(),
        worst.0,
        worst.1
    );
    assert!(placed * 2 >= sweep_seeds(), "only {placed} seeds placed");
}

#[test]
fn paths_join_the_chambers_of_their_passages() {
    let cfg = GenConfig::default();
    let s = generate(Seed(2), 0, &cfg).expect("generate");
    assert_eq!(s.carving.paths.len(), s.graph.passages.len());
    assert_eq!(
        s.carving.core_radius_m,
        0.5 * cfg.passages.min_clearance_m + cfg.carve.core_margin_m
    );
    for (i, (path, p)) in s.carving.paths.iter().zip(&s.graph.passages).enumerate() {
        assert_eq!(path.passage, i);
        assert_eq!(path.points.first(), Some(&s.graph.chambers[p.from].centre));
        assert_eq!(path.points.last(), Some(&s.graph.chambers[p.to].centre));
        assert_eq!(path.points.len(), path.radii_m.len());
        assert!(path.points.contains(&p.a) && path.points.contains(&p.b));
        assert!(path.radii_m.iter().all(|&r| r >= p.radius_m));
        assert!(path.length_m() >= p.length_m());
    }
}

#[test]
fn carving_does_not_depend_on_the_thread_count() {
    let cfg = GenConfig::default();
    for seed in [5u64, 77] {
        let graph = build_graph(stage_seed(Seed(seed), 0, "graph"), &cfg).expect("graph");
        let carve_seed = stage_seed(Seed(seed), 0, "carve");
        let run = |threads: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .expect("thread pool")
                .install(|| carve(carve_seed, &cfg, &graph).expect("carve"))
        };
        let (one, eight) = (run(1), run(8));
        assert_eq!(one.0, eight.0, "seed {seed}: volumes differ");
        assert_eq!(one.1, eight.1, "seed {seed}: carvings differ");
        assert_eq!(one.2, eight.2, "seed {seed}: metrics differ");
    }
}

#[test]
fn carving_follows_the_config() {
    let mut cfg = GenConfig::default();
    let graph = build_graph(stage_seed(Seed(3), 0, "graph"), &cfg).expect("graph");
    let seed = stage_seed(Seed(3), 0, "carve");
    let (noisy, _, m) = carve(seed, &cfg, &graph).expect("default");
    assert!(m.ca_flips > 0, "the cellular automata did something");
    cfg.carve.noise.clear();
    cfg.carve.warp_m = 0.0;
    cfg.carve.ca_passes = 0;
    let (smooth, _, m) = carve(seed, &cfg, &graph).expect("no noise");
    assert_eq!(m.ca_flips, 0);
    assert_ne!(noisy, smooth);
    cfg.validate().expect("still valid");
}

/// Q315: every character has its wrong turns, and they are wrong: with its
/// mouth plugged, nearly every spur is cut off from the cave.
#[test]
fn spurs_are_there_and_nearly_all_are_blind() {
    let base = GenConfig::default();
    let (mut blind, mut all) = (0, 0);
    for character in &base.characters {
        let cfg = base.with_character(character);
        let mut here = 0;
        let mut caves = 0;
        for seed in 0..4 {
            let Ok(graph) = build_graph(stage_seed(Seed(seed), 0, "graph"), &cfg) else {
                continue;
            };
            let (v, carving, _) =
                carve(stage_seed(Seed(seed), 0, "carve"), &cfg, &graph).expect("carve");
            caves += 1;
            here += carving.spurs.len();
            assert!(carving.spurs.len() <= cfg.spurs.count.max as usize);
            let entry = cell_of(&v, graph.chambers[graph.entry].centre);
            let (w, h) = (v.width() as i32, v.height() as i32);
            let whole = reachable(&v, entry);
            for spur in &carving.spurs {
                let tip = cell_of(&v, *spur.points.last().expect("points"));
                let at = ((tip.2 * h + tip.1) * w + tip.0) as usize;
                assert!(whole[at], "seed {seed}: a spur's end is sealed off");
                // A wall across it half way along.
                let mid = spur.points[spur.points.len() / 2];
                let plug = |x: i32, y: i32, s: i32| {
                    let z = v.z_origin() + s as f32 * SLICE_SPACING_M;
                    let (dx, dy) = (x as f32 + 0.5 - mid.x, y as f32 + 0.5 - mid.y);
                    dx.hypot(dy).hypot(z - mid.z) < 20.0
                };
                all += 1;
                if !reachable_around(&v, entry, &plug)[at] {
                    blind += 1;
                }
            }
        }
        assert!(
            here >= caves * cfg.spurs.count.min as usize / 2,
            "{}: {here} spurs in {caves} caves",
            character.name
        );
    }
    println!("{blind} of {all} spurs are blind");
    assert!(
        blind * 10 >= all * 8,
        "only {blind} of {all} spurs are blind"
    );
}

/// The P4-03 budget: carving one band takes at most 3 s in `--release`.
/// `cargo test --release -p pinger_procgen --test carve_props -- --ignored perf_ --nocapture`
#[test]
#[ignore = "timing; run with --release"]
fn perf_carve_band() {
    let cfg = GenConfig::default();
    let mut worst = 0.0f64;
    let mut total = 0.0f64;
    let seeds = 8u64;
    for seed in 0..seeds {
        let graph = build_graph(stage_seed(Seed(seed), 0, "graph"), &cfg).expect("graph");
        let started = Instant::now();
        let (v, _, _) = carve(stage_seed(Seed(seed), 0, "carve"), &cfg, &graph).expect("carve");
        let t = started.elapsed().as_secs_f64();
        std::hint::black_box(v);
        worst = worst.max(t);
        total += t;
    }
    println!(
        "carve: mean {:.3} s, worst {:.3} s over {seeds} seeds ({} rayon threads)",
        total / seeds as f64,
        worst,
        rayon::current_num_threads()
    );
    assert!(worst <= 3.0, "carving took {worst:.2} s");
}

//! `cargo trenchgen --seed <u64> [--sector <n>] [--config <path>] [--out <dir>]
//! [--slices <a..b>] [--graph <out.svg>] [--png <dir>] [--batch <K>] [--worst <M>]
//! [--playability [--jobs <N>] [--game <pinger>] [--trace <S>] [--no-creatures]]`
//! or `cargo trenchgen --heatmap <summary.json> [--out <dir>]`
//!
//! Development CLI for the generator (P4-08).
//!
//! **One seed** (default): prints the stage seeds, the time each part took, a
//! summary with every chamber's readability, and whether the seed is
//! accepted. A seed rejected only for readability is still dumped, so you can
//! see why. `--out DIR` writes `metrics.json`, `graph.dot`, `graph.svg`, the
//! PNG images of [`write_pngs`] and `readability_cNN.png` per chamber
//! ([`dump::readability_raster`]); `--slices a..b` writes `slice_NN.png` for
//! slices `a` to `b - 1` instead of the chamber and placement depths.
//! `--graph` and `--png` write just the SVG or just the PNG images.
//!
//! **Batch** (`--batch K`): seeds `seed .. seed + K`, one after the other.
//! Prints the acceptance rate, the rejection reasons, the distribution of
//! every readability metric (per chamber and per seed) and of the times.
//! With `--out DIR` it writes `batch.json` (one record per seed) and images
//! of the `--worst M` (default 4) chambers by coverage, clutter and longest
//! dead run.
//!
//! **Playability** (`--playability`, P4-11, with `--batch K` or one seed):
//! every accepted seed is dived by the oracle `completionist` bot
//! (`pinger_bots::playability`): the game binary (`--game`, default `pinger`
//! next to this executable: `cargo build --release -p pinger` first) runs
//! headless-cpu as an agent server, one process per dive, `--jobs N` at once
//! (default: half the cores). Prints a table per seed (completed?, game and
//! wall time, battery and O2 at the end and lowest, hull, the closest
//! creature, impacts, re-plans, the failure cause), the completion rate
//! against the phase-4 gate (>= 95 %) and every failing seed: a seed even
//! the oracle cannot finish is a generator bug. With `--out DIR` it writes
//! `playability.json` (with each dive's log; `--trace S` adds every
//! creature's state to it every S game seconds) and each dive's `.pingrec`. `--config` reaches the
//! game as its `procgen` tunables override. Exits 1 when the gate is missed.
//!
//! **Heatmap** (`--heatmap SUMMARY.json`, P6-05): draws every dive of a
//! playtest telemetry summary (`pinger --headless cpu --replay FILE
//! --summary SUMMARY.json`) over its sector, rebuilt from the summary: an
//! overview with the dwell heat, track, pings and chambers, and each slice
//! the track passes through (`pinger_procgen::heatmap`). Into `--out DIR`
//! (default: next to the summary, `<name>_heatmap/`).

#[path = "trenchgen/heatmap.rs"]
mod heatmap;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use pinger_bots::playability::{DiveResult, DiveSpec, play};
use pinger_core::Seed;
use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M};
use pinger_procgen::dump::{Raster, SectionAxis};
use pinger_procgen::readability::{self, ChamberReadability};
use pinger_procgen::{
    GenConfig, GenError, GeneratedSector, PassageKind, ReadabilityAcoustics, STAGES, SectorMetrics,
    dump, generate, stage_seed,
};
use serde::Serialize;

const USAGE: &str = "usage: trenchgen --seed <u64> [--sector <n>] [--config <procgen.ron>] \
[--out <dir>] [--slices <a..b>] [--graph <out.svg>] [--png <dir>] [--batch <K>] [--worst <M>] \
[--playability [--jobs <N>] [--game <pinger>] [--trace <S>] [--no-creatures]]
       trenchgen --heatmap <summary.json> [--out <dir>]";

/// The phase-4 agent gate: the completionist finishes this share of the
/// accepted seeds.
const PLAYABILITY_GATE: f64 = 0.95;

struct Args {
    seed: u64,
    sector: u32,
    config: Option<PathBuf>,
    graph_out: Option<PathBuf>,
    png_out: Option<PathBuf>,
    out: Option<PathBuf>,
    slices: Option<(u32, u32)>,
    batch: Option<u64>,
    worst: usize,
    playability: bool,
    jobs: Option<usize>,
    game: Option<PathBuf>,
    trace: Option<f64>,
    no_creatures: bool,
    heatmap: Option<PathBuf>,
}

fn main() {
    let mut a = Args {
        seed: 0,
        sector: 0,
        config: None,
        graph_out: None,
        png_out: None,
        out: None,
        slices: None,
        batch: None,
        worst: 4,
        playability: false,
        jobs: None,
        game: None,
        trace: None,
        no_creatures: false,
        heatmap: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" => a.seed = parse_next(&mut args, "--seed"),
            "--sector" => a.sector = parse_next(&mut args, "--sector"),
            "--config" => a.config = Some(parse_next(&mut args, "--config")),
            "--graph" => a.graph_out = Some(parse_next(&mut args, "--graph")),
            "--png" => a.png_out = Some(parse_next(&mut args, "--png")),
            "--out" => a.out = Some(parse_next(&mut args, "--out")),
            "--slices" => {
                let v: String = parse_next(&mut args, "--slices");
                a.slices = Some(parse_range(&v).unwrap_or_else(|| {
                    eprintln!("--slices: expected a..b, got {v:?}");
                    std::process::exit(2);
                }));
            }
            "--batch" => a.batch = Some(parse_next(&mut args, "--batch")),
            "--worst" => a.worst = parse_next(&mut args, "--worst"),
            "--playability" => a.playability = true,
            "--jobs" => a.jobs = Some(parse_next(&mut args, "--jobs")),
            "--game" => a.game = Some(parse_next(&mut args, "--game")),
            "--trace" => a.trace = Some(parse_next(&mut args, "--trace")),
            "--no-creatures" => a.no_creatures = true,
            "--heatmap" => a.heatmap = Some(parse_next(&mut args, "--heatmap")),
            "--" => {} // tolerate `cargo trenchgen -- --seed N`
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            other => {
                eprintln!("unknown argument: {other} (try --help)");
                std::process::exit(2);
            }
        }
    }
    if let Some(summary) = &a.heatmap {
        return heatmap::run(summary, a.out.as_deref());
    }
    let cfg = load_config(a.config.as_deref());
    match (a.playability, a.batch) {
        (true, k) => playability(&a, &cfg, k.unwrap_or(1)),
        (false, Some(k)) => batch(&a, &cfg, k),
        (false, None) => single(&a, &cfg),
    }
}

fn load_config(path: Option<&Path>) -> GenConfig {
    match path {
        Some(path) => GenConfig::load(path).unwrap_or_else(|e| fail(&e.to_string())),
        None => {
            // `.cargo/config.toml` points BEVY_ASSET_ROOT at the workspace root.
            let root = std::env::var_os("BEVY_ASSET_ROOT").map(PathBuf::from);
            let path = root.unwrap_or_default().join("assets/tuning/procgen.ron");
            if path.exists() {
                GenConfig::load(&path).unwrap_or_else(|e| fail(&e.to_string()))
            } else {
                eprintln!("{} not found; using built-in defaults", path.display());
                GenConfig::default()
            }
        }
    }
}

/// One generated seed: the sector (unless a stage before readability
/// rejected it), the verdict and the times.
struct Outcome {
    sector: Option<GeneratedSector>,
    /// `None`: accepted.
    rejection: Option<GenError>,
    total_s: f64,
    readability_s: f64,
}

/// [`generate`], split so the readability check is timed on its own and a
/// seed it rejects still yields its sector. Identical to `generate`: the
/// check is the last stage and its metrics are slotted in unchanged.
fn run(cfg: &GenConfig, campaign: Seed, sector: u32) -> Outcome {
    let started = Instant::now();
    let mut quick = cfg.clone();
    quick.readability.enabled = false;
    quick.readability.reject = false;
    let generated = match generate(campaign, sector, &quick) {
        Ok(s) => s,
        Err(e) => {
            return Outcome {
                sector: None,
                rejection: Some(e),
                total_s: started.elapsed().as_secs_f64(),
                readability_s: 0.0,
            };
        }
    };
    let mut generated = generated;
    let read_started = Instant::now();
    let metrics = readability::measure(
        &cfg.readability,
        &ReadabilityAcoustics::default(),
        &generated.graph,
        &generated.carving.clefts,
        &generated.volume,
    );
    let readability_s = read_started.elapsed().as_secs_f64();
    let rejection = if cfg.readability.reject {
        readability::check(&cfg.readability, &metrics).err()
    } else {
        None
    };
    generated.metrics.readability = metrics;
    Outcome {
        sector: Some(generated),
        rejection,
        total_s: started.elapsed().as_secs_f64(),
        readability_s,
    }
}

/// `metrics.json` and the records of `batch.json`.
#[derive(Serialize)]
struct Record<'a> {
    campaign: u64,
    sector: u32,
    accepted: bool,
    rejection: Option<String>,
    generation_s: f64,
    readability_s: f64,
    metrics: Option<&'a SectorMetrics>,
}

impl<'a> Record<'a> {
    fn of(campaign: u64, sector: u32, o: &'a Outcome) -> Self {
        Self {
            campaign,
            sector,
            accepted: o.rejection.is_none(),
            rejection: o.rejection.as_ref().map(|e| e.to_string()),
            generation_s: o.total_s,
            readability_s: o.readability_s,
            metrics: o.sector.as_ref().map(|s| &s.metrics),
        }
    }
}

fn single(a: &Args, cfg: &GenConfig) {
    let campaign = Seed(a.seed);
    println!("trenchgen: campaign seed {}, sector {}", a.seed, a.sector);
    for stage in STAGES {
        println!(
            "  {stage:<12} {:#018x}",
            stage_seed(campaign, a.sector, stage).0
        );
    }
    let o = run(cfg, campaign, a.sector);
    println!(
        "  generated in {:.2} s (readability check {:.2} s)",
        o.total_s, o.readability_s
    );
    let Some(generated) = &o.sector else {
        fail(&o.rejection.map_or("no sector".into(), |e| e.to_string()));
    };
    print!("{}", dump::summary(generated));
    match &o.rejection {
        None => println!("ACCEPTED"),
        Some(e) => println!("REJECTED: {e}"),
    }
    if let Some(path) = &a.graph_out {
        write_file(path, dump::graph_svg(generated, &cfg.band).as_bytes());
        println!("graph written to {}", path.display());
    }
    if let Some(dir) = &a.png_out {
        write_pngs(generated, dir, None)
            .unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
        println!("images written to {}", dir.display());
    }
    if let Some(dir) = &a.out {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
        let record = Record::of(a.seed, a.sector, &o);
        let json = serde_json::to_string_pretty(&record).unwrap_or_else(|e| fail(&e.to_string()));
        write_file(&dir.join("metrics.json"), json.as_bytes());
        write_file(
            &dir.join("graph.dot"),
            dump::graph_dot(generated).as_bytes(),
        );
        write_file(
            &dir.join("graph.svg"),
            dump::graph_svg(generated, &cfg.band).as_bytes(),
        );
        write_pngs(generated, dir, a.slices)
            .unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
        for c in 0..generated.graph.chambers.len() {
            let name = format!("readability_c{c:02}.png");
            save_readability(cfg, generated, c, &dir.join(name))
                .unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
        }
        println!(
            "metrics.json, graph.dot, graph.svg and images written to {}",
            dir.display()
        );
    }
}

fn batch(a: &Args, cfg: &GenConfig, k: u64) {
    println!(
        "trenchgen: batch of {k} seeds from {}, sector {}",
        a.seed, a.sector
    );
    let started = Instant::now();
    let mut outcomes = Vec::new();
    for seed in a.seed..a.seed + k {
        let o = run(cfg, Seed(seed), a.sector);
        let verdict = o
            .rejection
            .as_ref()
            .map_or("accepted".to_string(), |e| format!("REJECTED: {e}"));
        println!(
            "  seed {seed}: {:.2} s (readability {:.2} s) {verdict}",
            o.total_s, o.readability_s
        );
        outcomes.push((seed, o));
    }
    let wall = started.elapsed().as_secs_f64();
    let accepted = outcomes
        .iter()
        .filter(|(_, o)| o.rejection.is_none())
        .count();
    println!(
        "\naccepted {accepted} of {k} ({:.1} %) in {wall:.1} s",
        100.0 * accepted as f64 / k.max(1) as f64
    );
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for (_, o) in &outcomes {
        if let Some(e) = &o.rejection {
            *reasons.entry(reason(e)).or_default() += 1;
        }
    }
    for (r, n) in &reasons {
        println!("  rejected for {r}: {n}");
    }
    let rcfg = &cfg.readability;
    let mut chambers: Vec<(u64, &ChamberReadability)> = Vec::new();
    for (seed, o) in &outcomes {
        if let Some(s) = &o.sector {
            chambers.extend(s.metrics.readability.chambers.iter().map(|c| (*seed, c)));
        }
    }
    let failing = chambers
        .iter()
        .filter(|(_, c)| c.failure(rcfg).is_some())
        .count();
    println!(
        "\n{} chambers measured, {failing} outside the thresholds \
         (coverage >= {}, clutter <= {}, dead zones <= {} of >= {} m, lit return {})",
        chambers.len(),
        rcfg.min_coverage,
        rcfg.max_clutter,
        rcfg.max_dead_zones,
        rcfg.dead_zone_arc_m,
        rcfg.lit_return
    );
    println!(
        "  {:<26} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "per chamber", "min", "p1", "p5", "p10", "p50", "p90", "max"
    );
    let field = |name: &str, f: &dyn Fn(&ChamberReadability) -> f32| {
        let v: Vec<f64> = chambers.iter().map(|(_, c)| f64::from(f(c))).collect();
        print_dist(name, v);
    };
    field("coverage", &|c| c.coverage);
    field("survey coverage", &|c| c.survey_coverage);
    field("sweep coverage", &|c| c.sweep_coverage);
    field("clutter", &|c| c.clutter);
    field("dead zones", &|c| c.dead_zones as f32);
    field("longest dead run, m", &|c| c.longest_dead_arc_m);
    field("wall cells", &|c| c.wall_cells as f32);
    println!(
        "  {:<26} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "per seed", "min", "p1", "p5", "p10", "p50", "p90", "max"
    );
    let per_seed = |name: &str, f: &dyn Fn(&SectorMetrics) -> f64| {
        let v: Vec<f64> = outcomes
            .iter()
            .filter_map(|(_, o)| o.sector.as_ref())
            .map(|s| f(&s.metrics))
            .collect();
        print_dist(name, v);
    };
    let chambers_of = |m: &SectorMetrics| m.readability.chambers.clone();
    per_seed("worst coverage", &|m| {
        chambers_of(m)
            .iter()
            .map(|c| f64::from(c.coverage))
            .fold(f64::INFINITY, f64::min)
    });
    per_seed("worst clutter", &|m| {
        chambers_of(m)
            .iter()
            .map(|c| f64::from(c.clutter))
            .fold(0.0, f64::max)
    });
    per_seed("most dead zones", &|m| {
        chambers_of(m)
            .iter()
            .map(|c| f64::from(c.dead_zones))
            .fold(0.0, f64::max)
    });
    let times = |f: &dyn Fn(&Outcome) -> f64| -> Vec<f64> {
        outcomes
            .iter()
            .filter(|(_, o)| o.sector.is_some())
            .map(|(_, o)| f(o))
            .collect()
    };
    print_dist("generation, s", times(&|o| o.total_s));
    print_dist("readability check, s", times(&|o| o.readability_s));

    if let Some(dir) = &a.out {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
        let records: Vec<Record> = outcomes
            .iter()
            .map(|(seed, o)| Record::of(*seed, a.sector, o))
            .collect();
        let json = serde_json::to_string_pretty(&records).unwrap_or_else(|e| fail(&e.to_string()));
        write_file(&dir.join("batch.json"), json.as_bytes());
        let worst = |name: &str, key: &dyn Fn(&ChamberReadability) -> f32| {
            let mut sorted = chambers.clone();
            sorted.sort_by(|x, y| key(y.1).total_cmp(&key(x.1)));
            for (seed, c) in sorted.iter().take(a.worst) {
                let Some(sector) = outcomes
                    .iter()
                    .find(|(s, _)| s == seed)
                    .and_then(|(_, o)| o.sector.as_ref())
                else {
                    continue;
                };
                let file = format!("worst_{name}_seed{seed}_c{:02}.png", c.chamber);
                save_readability(cfg, sector, c.chamber as usize, &dir.join(&file))
                    .unwrap_or_else(|e| fail(&format!("{file}: {e}")));
                println!(
                    "  {file}: coverage {:.0} %, clutter {:.2}, {} dead zones (longest {:.0} m)",
                    100.0 * c.coverage,
                    c.clutter,
                    c.dead_zones,
                    c.longest_dead_arc_m
                );
            }
        };
        worst("coverage", &|c| -c.coverage);
        worst("clutter", &|c| c.clutter);
        worst("dead_run", &|c| c.longest_dead_arc_m);
        println!("batch.json and images written to {}", dir.display());
    }
}

/// One seed of a playability batch.
#[derive(Serialize)]
struct PlayRow {
    campaign: u64,
    sector: u32,
    /// `None`: accepted.
    rejection: Option<String>,
    completed: bool,
    failure: Option<String>,
    game_s: f64,
    wall_s: f64,
    recovered: u32,
    recorders: u32,
    battery_end_pct: f64,
    battery_min_pct: f64,
    o2_end_pct: f64,
    o2_min_pct: f64,
    hull_end_pct: f64,
    closest_creature_m: Option<f32>,
    closest_creature: Option<String>,
    impacts: u32,
    replans: u32,
    hides: u32,
    dark_s: f64,
    latched: u32,
    checksum: Option<String>,
    replay: Option<String>,
    log: Vec<String>,
}

impl PlayRow {
    fn rejected(campaign: u64, sector: u32, reason: String) -> Self {
        Self {
            campaign,
            sector,
            rejection: Some(reason),
            completed: false,
            failure: None,
            game_s: 0.0,
            wall_s: 0.0,
            recovered: 0,
            recorders: 0,
            battery_end_pct: 0.0,
            battery_min_pct: 0.0,
            o2_end_pct: 0.0,
            o2_min_pct: 0.0,
            hull_end_pct: 0.0,
            closest_creature_m: None,
            closest_creature: None,
            impacts: 0,
            replans: 0,
            hides: 0,
            dark_s: 0.0,
            latched: 0,
            checksum: None,
            replay: None,
            log: Vec::new(),
        }
    }

    fn dived(r: &DiveResult, sector: &GeneratedSector) -> Self {
        let s = &r.stats;
        let mut failure = r.failure_cause();
        // The game must have dived this very sector (no fallback).
        let sites: Vec<[f32; 3]> = sector
            .placements
            .recorders
            .iter()
            .map(|p| [p.at.x, p.at.y, p.at.z])
            .collect();
        let near = |a: &[f32; 3], b: &[f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
        let same = s.recorder_sites.len() == sites.len()
            && s.recorder_sites.iter().zip(&sites).all(|(a, b)| near(a, b));
        if r.spawn_error.is_none() && !same {
            failure = Some(format!(
                "the game dived another sector (recorders {:?}, generator {:?})",
                s.recorder_sites, sites
            ));
        }
        Self {
            campaign: r.seed,
            sector: r.sector,
            rejection: None,
            completed: failure.is_none() && r.completed(),
            failure,
            game_s: r.report.game_s,
            wall_s: r.report.wall_s,
            recovered: s.recovered,
            recorders: s.recorders_total,
            battery_end_pct: s.battery_end_pct,
            battery_min_pct: s.battery_min_pct,
            o2_end_pct: s.o2_end_pct,
            o2_min_pct: s.o2_min_pct,
            hull_end_pct: s.hull_end_pct,
            closest_creature_m: s.closest_creature.as_ref().map(|c| c.0),
            closest_creature: s.closest_creature.as_ref().map(|c| c.1.clone()),
            impacts: s.impacts,
            replans: s.replans,
            hides: s.hides,
            dark_s: s.dark_s,
            latched: s.latched,
            checksum: r.checksum.clone(),
            replay: r.report.replay_path.clone(),
            log: s.log.clone(),
        }
    }
}

/// The pinger binary next to this executable.
fn default_game() -> PathBuf {
    let name = format!("pinger{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

fn playability(a: &Args, cfg: &GenConfig, k: u64) {
    let game = a.game.clone().unwrap_or_else(default_game);
    if !game.exists() {
        fail(&format!(
            "{} not found: build it (cargo build --release -p pinger) or pass --game",
            game.display()
        ));
    }
    let mut tunables = BTreeMap::new();
    if let Some(path) = &a.config {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
        tunables.insert("procgen".to_string(), text);
    }
    if a.no_creatures {
        tunables.insert(
            "creatures".to_string(),
            pinger_bots::playability::NO_CREATURES.to_string(),
        );
    }
    if let Some(dir) = &a.out {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
    }
    let jobs = a
        .jobs
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get() / 2)
                .unwrap_or(1)
        })
        .max(1);
    println!(
        "trenchgen: playability of {k} seeds from {}, sector {}: completionist, {jobs} games at once ({})",
        a.seed,
        a.sector,
        game.display()
    );
    let started = Instant::now();
    let seeds: Vec<u64> = (a.seed..a.seed + k).collect();
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<PlayRow>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(seeds.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&seed) = seeds.get(i) else { break };
                    let o = run(cfg, Seed(seed), a.sector);
                    let row = match (&o.rejection, &o.sector) {
                        (Some(e), _) => PlayRow::rejected(seed, a.sector, reason(e)),
                        (None, None) => PlayRow::rejected(seed, a.sector, "no sector".into()),
                        (None, Some(sector)) => {
                            let mut spec = DiveSpec::new(&game, seed, a.sector);
                            spec.tunables = tunables.clone();
                            spec.bot.trace_every_s = a.trace;
                            spec.replay = a.out.as_ref().map(|d| {
                                d.join(format!(
                                    "completionist_seed{seed}_sector{}.pingrec",
                                    a.sector
                                ))
                            });
                            PlayRow::dived(&play(&spec), sector)
                        }
                    };
                    println!("  {}", play_line(&row));
                    rows.lock()
                        .expect("no worker panics holding the lock")
                        .push(row);
                }
            });
        }
    });
    let wall = started.elapsed().as_secs_f64();
    let mut rows = rows
        .into_inner()
        .expect("no worker panicked holding the lock");
    rows.sort_by_key(|r| r.campaign);

    println!("\nper seed (sorted):");
    println!(
        "  {:>8} {:<10} {:>7} {:>7} {:>13} {:>13} {:>6} {:>16} {:>4} {:>4} {:>4}  cause",
        "seed",
        "result",
        "game s",
        "wall s",
        "battery end/min",
        "O2 end/min",
        "hull",
        "closest creature",
        "hits",
        "repl",
        "hide"
    );
    for r in &rows {
        println!("  {}", play_line(r));
    }
    let dived: Vec<&PlayRow> = rows.iter().filter(|r| r.rejection.is_none()).collect();
    let done = dived.iter().filter(|r| r.completed).count();
    let rate = done as f64 / dived.len().max(1) as f64;
    let pct = |f: &dyn Fn(&PlayRow) -> f64| -> Vec<f64> {
        dived.iter().filter(|r| r.completed).map(|r| f(r)).collect()
    };
    println!(
        "\naccepted {} of {k} seeds; the completionist completed {done} of {} ({:.1} %) in {wall:.0} s wall ({jobs} at once)",
        dived.len(),
        dived.len(),
        100.0 * rate
    );
    println!(
        "  {:<26} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "completed dives", "min", "p1", "p5", "p10", "p50", "p90", "max"
    );
    print_dist("game time, s", pct(&|r| r.game_s));
    print_dist("wall time, s", pct(&|r| r.wall_s));
    print_dist("battery at the end, %", pct(&|r| r.battery_end_pct));
    print_dist("O2 at the end, %", pct(&|r| r.o2_end_pct));
    print_dist("hull at the end, %", pct(&|r| r.hull_end_pct));
    print_dist(
        "closest creature, m",
        pct(&|r| r.closest_creature_m.map_or(f64::INFINITY, f64::from)),
    );
    let failed: Vec<&&PlayRow> = dived.iter().filter(|r| !r.completed).collect();
    if failed.is_empty() {
        println!("no failures");
    } else {
        println!(
            "\n{} seeds the oracle could not finish (generator bugs until shown otherwise):",
            failed.len()
        );
        for r in failed {
            println!(
                "  seed {} sector {}: {}{}",
                r.campaign,
                r.sector,
                r.failure.as_deref().unwrap_or("?"),
                r.replay
                    .as_deref()
                    .map_or(String::new(), |p| format!(" (replay {p})"))
            );
            if let Some(last) = r.log.last() {
                println!("      last: {last}");
            }
        }
    }
    let met = rate >= PLAYABILITY_GATE && !dived.is_empty();
    println!(
        "phase-4 agent gate (completionist >= {:.0} % of accepted seeds): {}",
        100.0 * PLAYABILITY_GATE,
        if met { "MET" } else { "NOT MET" }
    );
    if let Some(dir) = &a.out {
        let json = serde_json::to_string_pretty(&rows).unwrap_or_else(|e| fail(&e.to_string()));
        write_file(&dir.join("playability.json"), json.as_bytes());
        println!("playability.json and replays written to {}", dir.display());
    }
    if !met {
        std::process::exit(1);
    }
}

/// One row of the playability table.
fn play_line(r: &PlayRow) -> String {
    if let Some(why) = &r.rejection {
        return format!("{:>8} {:<10} {why}", r.campaign, "rejected");
    }
    let result = if r.completed {
        "completed".to_string()
    } else {
        format!("FAILED {}/{}", r.recovered, r.recorders)
    };
    let closest = match (&r.closest_creature_m, &r.closest_creature) {
        (Some(d), Some(k)) => format!("{d:.0} m {k}"),
        _ => "-".into(),
    };
    format!(
        "{:>8} {:<10} {:>7.0} {:>7.0} {:>6.0}/{:<6.0} {:>6.0}/{:<6.0} {:>6.0} {:>16} {:>4} {:>4} {:>4}  {}",
        r.campaign,
        result,
        r.game_s,
        r.wall_s,
        r.battery_end_pct,
        r.battery_min_pct,
        r.o2_end_pct,
        r.o2_min_pct,
        r.hull_end_pct,
        closest,
        r.impacts,
        r.replans,
        r.hides,
        r.failure.as_deref().unwrap_or("")
    )
}

/// A rejection reason without its numbers, for tallying.
fn reason(e: &GenError) -> String {
    match e {
        GenError::Unreadable { metric, .. } => format!("readability ({metric})"),
        GenError::MaterialProportion { material, .. } => {
            format!("material proportion ({material})")
        }
        GenError::ChimneyPlacement { .. } => "chimney placement".into(),
        GenError::ChamberPlacement { .. } => "chamber placement".into(),
        GenError::Unreachable { .. } => "unreachable chamber".into(),
        GenError::ThermoclinePlacement { .. } => "thermocline placement".into(),
        GenError::ListenerPatrol { .. } => "Listener patrol".into(),
        other => other.to_string(),
    }
}

fn print_dist(name: &str, mut v: Vec<f64>) {
    if v.is_empty() {
        println!("  {name:<26} (none)");
        return;
    }
    v.sort_by(f64::total_cmp);
    let q = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
    println!(
        "  {name:<26} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3}",
        v[0],
        q(0.01),
        q(0.05),
        q(0.10),
        q(0.5),
        q(0.9),
        v[v.len() - 1]
    );
}

fn save_readability(
    cfg: &GenConfig,
    sector: &GeneratedSector,
    chamber: usize,
    path: &Path,
) -> Result<(), String> {
    let view = readability::chamber_view(
        &cfg.readability,
        &ReadabilityAcoustics::default(),
        &sector.graph,
        &sector.carving.clefts,
        &sector.volume,
        chamber,
    );
    let reach = cfg.readability.boundary_reach * sector.graph.chambers[chamber].radius_m;
    save_png(
        path,
        &dump::readability_raster(&view, reach / CELL_SIZE_M, 3),
    )
}

fn save_png(path: &Path, r: &Raster) -> Result<(), String> {
    image::save_buffer(
        path,
        &r.rgb,
        r.width,
        r.height,
        image::ExtendedColorType::Rgb8,
    )
    .map_err(|e| format!("{}: {e}", path.display()))
}

/// Into `dir`: `placements.png` (plan of the whole band: materials, nav
/// graph, Listener patrol, spawn, recorders, buoy, creatures; see
/// `dump::placement_raster`), `atlas.png` (every slice, half size, shallowest
/// top left), `slice_NN.png` at each chamber's centre depth and at each
/// placement's depth (or at every slice of `slices`, `a..b`), with the
/// placements within 5 m of the slice marked, and vertical sections (1 px
/// per metre, thermoclines dashed blue) along x through the entry and along x
/// and y through every chimney. Solid cells are coloured by material (rock
/// grey, silt sand, vents red, metal cyan).
fn write_pngs(
    sector: &GeneratedSector,
    dir: &Path,
    slices: Option<(u32, u32)>,
) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let v = &sector.volume;
    let save = |name: &str, r: &Raster| save_png(&dir.join(name), r);
    save("placements.png", &dump::placement_raster(sector))?;
    save("atlas.png", &dump::slice_atlas(v, 2, 8))?;
    let pl = &sector.placements;
    let list: Vec<u32> = match slices {
        Some((a, b)) => (a..b.min(v.slice_count())).collect(),
        None => {
            let mut depths: Vec<f32> = sector.graph.chambers.iter().map(|c| c.centre.z).collect();
            depths.extend([pl.spawn.at.z, pl.extraction.at.z]);
            depths.extend(pl.recorders.iter().map(|r| r.at.z));
            depths.extend(pl.creatures.iter().map(|c| c.home.at.z));
            let mut list: Vec<u32> = depths
                .iter()
                .map(|z| ((z - v.z_origin()) / SLICE_SPACING_M).round() as u32)
                .collect();
            list.sort_unstable();
            list.dedup();
            list
        }
    };
    for s in list {
        let mut r = dump::slice_raster(v, s);
        let z = v.slice_depth(s);
        dump::mark_placements(&mut r, sector, |p| (p.z - z).abs() <= SLICE_SPACING_M);
        save(&format!("slice_{s:02}.png"), &r)?;
    }
    let t = &sector.thermoclines;
    let entry = sector.graph.chambers[sector.graph.entry].centre;
    let mut sections = vec![(SectionAxis::AlongX, entry.y)];
    for p in sector
        .graph
        .passages
        .iter()
        .filter(|p| p.kind == PassageKind::Chimney)
    {
        let mid = (p.a.xy() + p.b.xy()) * 0.5;
        sections.push((SectionAxis::AlongX, mid.y));
        sections.push((SectionAxis::AlongY, mid.x));
    }
    for (axis, at) in sections {
        let name = match axis {
            SectionAxis::AlongX => format!("section_x_at_y{at:03.0}.png"),
            SectionAxis::AlongY => format!("section_y_at_x{at:03.0}.png"),
        };
        save(&name, &dump::section_raster(v, axis, at, t))?;
    }
    Ok(())
}

fn write_file(path: &Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
}

/// `a..b` (slice indices).
fn parse_range(v: &str) -> Option<(u32, u32)> {
    let (a, b) = v.split_once("..")?;
    let (a, b) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a < b).then_some((a, b))
}

fn fail(msg: &str) -> ! {
    eprintln!("trenchgen: {msg}");
    std::process::exit(1);
}

fn parse_next<T: std::str::FromStr>(args: &mut impl Iterator<Item = String>, flag: &str) -> T {
    let Some(v) = args.next() else {
        eprintln!("{flag} needs a value");
        std::process::exit(2);
    };
    v.parse().unwrap_or_else(|_| {
        eprintln!("{flag}: cannot parse {v:?}");
        std::process::exit(2);
    })
}

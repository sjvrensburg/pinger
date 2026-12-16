//! `mapscore [--seeds A..=B] [--retries N] [--sector I] [--config procgen.ron] [--json]`: the map scores
//! (`pinger_procgen::mapscore`, open question Q241) of the hand-built test
//! sector and of sector 0 of each campaign seed, one row each (TSV, or JSON
//! lines with `--json`). A seed the generator rejects prints `rejected`;
//! with `--retries 8` the row is the sector the game dives for that seed
//! (the first accepted attempt, `pinger_procgen::chart::accepted`).
//!
//! Run from the repository root (reads `assets/tuning/procgen.ron`):
//! `cargo run --release -p pinger_procgen --bin mapscore -- --seeds 1..=50`.

use std::path::PathBuf;
use std::process::exit;

use pinger_core::Seed;
use pinger_procgen::chart::accepted;
use pinger_procgen::mapscore::{MapScores, ScoreConfig, score_generated, score_test_sector};
use pinger_procgen::{GenConfig, generate};
use rayon::prelude::*;

fn fail(msg: &str) -> ! {
    eprintln!("mapscore: {msg}");
    exit(2)
}

fn row(label: &str, s: &MapScores) -> String {
    let payoff = s
        .quiet_payoff
        .map_or_else(|| "-".to_string(), |p| format!("{p:.2}"));
    format!(
        "{label}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{payoff}\t{:.2}\t{:.2}\t{:.2}\t{}\t{}\t{}\t{:.1}\t{:.1}\t{:.1}\t{}/{}",
        s.fast.length_m,
        s.fast.time_s,
        s.fast.exposure_s,
        s.quiet_direct.exposure_s,
        s.quiet.exposure_s,
        s.quiet.time_s,
        s.fast.unheard_share,
        s.quiet.unheard_share,
        s.quiet.below_rating_share,
        s.transits,
        s.hidden_exits,
        s.shaft_exits,
        s.mean_exit_depth_change_m,
        s.max_exit_depth_change_m,
        s.entry_exit_depth_change_m,
        s.beacon_legs,
        s.legs,
    )
}

fn main() {
    let mut seeds = 1..=10u64;
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut retries = 0u32;
    let mut index = 0u32;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seeds" => {
                let v = args.next().unwrap_or_else(|| fail("--seeds needs A..=B"));
                let (lo, hi) = v
                    .split_once("..=")
                    .unwrap_or_else(|| fail("--seeds: expected A..=B"));
                let parse = |t: &str| {
                    t.parse::<u64>()
                        .unwrap_or_else(|_| fail("--seeds: not a number"))
                };
                seeds = parse(lo)..=parse(hi);
            }
            "--config" => {
                config = Some(PathBuf::from(
                    args.next().unwrap_or_else(|| fail("--config needs a path")),
                ));
            }
            "--json" => json = true,
            "--retries" => {
                retries = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| fail("--retries needs a number"));
            }
            "--sector" => {
                index = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| fail("--sector needs a sector index"));
            }
            "--" => {}
            "-h" | "--help" => {
                println!(
                    "mapscore [--seeds A..=B] [--retries N] [--sector I] [--config procgen.ron] [--json]\n\
                     --sector I: sector index I of each campaign (default 0; Q245).\n\
                     --retries N: score the sector the game dives for the seed (the first of\n\
                     N + 1 attempts the generator accepts; the game's default is 8). Default 0:\n\
                     the seed itself, or `rejected`."
                );
                return;
            }
            other => fail(&format!("unknown argument {other:?}")),
        }
    }
    let path = config.unwrap_or_else(|| PathBuf::from("assets/tuning/procgen.ron"));
    let gen_cfg = GenConfig::load(&path).unwrap_or_else(|e| fail(&e.to_string()));
    let cfg = ScoreConfig::default();
    let print = |label: &str, s: Option<MapScores>| match s {
        Some(s) if json => println!(
            "{{\"sector\":\"{label}\",\"scores\":{}}}",
            serde_json::to_string(&s).unwrap_or_else(|e| fail(&e.to_string()))
        ),
        Some(s) => println!("{}", row(label, &s)),
        None => println!("{label}\tunscored"),
    };
    if !json {
        println!(
            "sector\tfast_m\tfast_s\tfast_heard_s\tquiet_direct_heard_s\tquiet_heard_s\tquiet_s\tpayoff\tfast_unheard\tquiet_unheard\tquiet_below_rating\ttransits\thidden_exits\tshaft_exits\tmean_dz\tmax_dz\tentry_dz\tbeacons"
        );
    }
    print(
        "test",
        score_test_sector(pinger_trench::shared_test_sector(), &cfg),
    );
    let seeds: Vec<u64> = seeds.collect();
    let rows: Vec<(u64, Result<Option<MapScores>, String>)> = seeds
        .par_iter()
        .map(|&seed| {
            let scored = if retries == 0 {
                generate(Seed(seed), index, &gen_cfg)
                    .map(|sector| score_generated(&sector, &cfg))
                    .map_err(|e| e.to_string())
            } else {
                match accepted(Seed(seed), index, &gen_cfg, retries) {
                    Ok(Some((sector, _))) => Ok(score_generated(&sector, &cfg)),
                    Ok(None) => Err(format!("every one of {} attempts", retries + 1)),
                    Err(e) => Err(e.to_string()),
                }
            };
            (seed, scored)
        })
        .collect();
    for (seed, scored) in rows {
        match scored {
            Ok(s) => print(&format!("gen-{seed}"), s),
            Err(e) => println!("gen-{seed}\trejected\t{e}"),
        }
    }
}

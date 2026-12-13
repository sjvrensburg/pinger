//! `cargo trenchgen --seed <u64> [--sector <n>] [--config <path>] [--graph <out.svg>]`
//!
//! Development CLI for the generator. Generates one sector, prints its stage
//! seeds and a summary of the macro graph, and with `--graph` writes the graph
//! as an SVG (plan view and side view). P4-08 grows it to dump slice PNG images,
//! `graph.dot` and readability metrics as JSON, and to batch over many seeds.

use std::path::PathBuf;

use pinger_core::Seed;
use pinger_procgen::{GenConfig, STAGES, dump, generate, stage_seed};

const USAGE: &str =
    "usage: trenchgen --seed <u64> [--sector <n>] [--config <procgen.ron>] [--graph <out.svg>]";

fn main() {
    let mut seed = 0u64;
    let mut sector = 0u32;
    let mut config: Option<PathBuf> = None;
    let mut graph_out: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" => seed = parse_next(&mut args, "--seed"),
            "--sector" => sector = parse_next(&mut args, "--sector"),
            "--config" => config = Some(parse_next(&mut args, "--config")),
            "--graph" => graph_out = Some(parse_next(&mut args, "--graph")),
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

    let cfg = match config {
        Some(path) => GenConfig::load(&path).unwrap_or_else(|e| fail(&e.to_string())),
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
    };

    let campaign = Seed(seed);
    println!("trenchgen: campaign seed {seed}, sector {sector}");
    for stage in STAGES {
        println!(
            "  {stage:<12} {:#018x}",
            stage_seed(campaign, sector, stage).0
        );
    }
    let generated = generate(campaign, sector, &cfg).unwrap_or_else(|e| fail(&e.to_string()));
    print!("{}", dump::summary(&generated));
    if let Some(path) = graph_out {
        std::fs::write(&path, dump::graph_svg(&generated, &cfg.band))
            .unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
        println!("graph written to {}", path.display());
    }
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

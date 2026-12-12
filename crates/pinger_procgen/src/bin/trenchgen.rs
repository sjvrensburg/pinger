//! `cargo trenchgen --seed <u64> [--sector <n>]`
//!
//! Development CLI for the generator. Phase 4 (P4-08) grows it to dump slice
//! PNG images, the macro graph as DOT and readability metrics as JSON, and to batch
//! over many seeds. For now it only prints the derived stage seeds.

use pinger_core::Seed;
use pinger_procgen::stage_seed;

fn main() {
    let mut seed = 0u64;
    let mut sector = 0u32;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" => seed = parse_next(&mut args, "--seed"),
            "--sector" => sector = parse_next(&mut args, "--sector"),
            "--" => {} // tolerate `cargo trenchgen -- --seed N`
            "-h" | "--help" => {
                println!("usage: trenchgen --seed <u64> [--sector <n>]");
                return;
            }
            other => {
                eprintln!("unknown argument: {other} (try --help)");
                std::process::exit(2);
            }
        }
    }
    let campaign = Seed(seed);
    println!("trenchgen: campaign seed {seed}, sector {sector}");
    for stage in [
        "graph",
        "carve",
        "materials",
        "thermal",
        "placement",
        "readability",
    ] {
        println!(
            "  {stage:<12} {:#018x}",
            stage_seed(campaign, sector, stage).0
        );
    }
    println!("(generation not implemented yet: see docs/plan/phase-4-procgen.md)");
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

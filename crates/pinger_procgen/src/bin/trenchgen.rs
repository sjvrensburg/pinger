//! `cargo trenchgen --seed <u64> [--sector <n>] [--config <path>] [--graph <out.svg>] [--png <dir>]`
//!
//! Development CLI for the generator. Generates one sector, prints its stage
//! seeds, the time it took and a summary, with `--graph` writes the graph as
//! an SVG (plan view and side view), and with `--png` writes PNG images of the
//! carved volume (see [`write_pngs`]). P4-08 grows it to `graph.dot`,
//! readability metrics as JSON and batches over many seeds.

use std::path::{Path, PathBuf};
use std::time::Instant;

use pinger_core::Seed;
use pinger_core::units::SLICE_SPACING_M;
use pinger_procgen::dump::{Raster, SectionAxis};
use pinger_procgen::{GenConfig, GeneratedSector, PassageKind, STAGES, dump, generate, stage_seed};

const USAGE: &str = "usage: trenchgen --seed <u64> [--sector <n>] [--config <procgen.ron>] \
[--graph <out.svg>] [--png <dir>]";

fn main() {
    let mut seed = 0u64;
    let mut sector = 0u32;
    let mut config: Option<PathBuf> = None;
    let mut graph_out: Option<PathBuf> = None;
    let mut png_out: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" => seed = parse_next(&mut args, "--seed"),
            "--sector" => sector = parse_next(&mut args, "--sector"),
            "--config" => config = Some(parse_next(&mut args, "--config")),
            "--graph" => graph_out = Some(parse_next(&mut args, "--graph")),
            "--png" => png_out = Some(parse_next(&mut args, "--png")),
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
    let started = Instant::now();
    let generated = generate(campaign, sector, &cfg).unwrap_or_else(|e| fail(&e.to_string()));
    println!("  generated in {:.2} s", started.elapsed().as_secs_f64());
    print!("{}", dump::summary(&generated));
    if let Some(path) = graph_out {
        std::fs::write(&path, dump::graph_svg(&generated, &cfg.band))
            .unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
        println!("graph written to {}", path.display());
    }
    if let Some(dir) = png_out {
        write_pngs(&generated, &dir).unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
        println!("images written to {}", dir.display());
    }
}

/// Into `dir`: `placements.png` (plan of the whole band: materials, nav
/// graph, Listener patrol, spawn, recorders, buoy, creatures; see
/// `dump::placement_raster`), `atlas.png` (every slice, half size, shallowest
/// top left), `slice_NN.png` at each chamber's centre depth and at each
/// placement's depth (placements within 5 m of the slice marked), and
/// vertical sections (1 px per metre, thermoclines dashed blue) along x
/// through the entry and along x and y through every chimney. Solid cells are
/// coloured by material (rock grey, silt sand, vents red, metal cyan).
fn write_pngs(sector: &GeneratedSector, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let v = &sector.volume;
    let save = |name: &str, r: &Raster| {
        image::save_buffer(
            dir.join(name),
            &r.rgb,
            r.width,
            r.height,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("{name}: {e}"))
    };
    save("placements.png", &dump::placement_raster(sector))?;
    save("atlas.png", &dump::slice_atlas(v, 2, 8))?;
    let pl = &sector.placements;
    let mut depths: Vec<f32> = sector.graph.chambers.iter().map(|c| c.centre.z).collect();
    depths.extend([pl.spawn.at.z, pl.extraction.at.z]);
    depths.extend(pl.recorders.iter().map(|r| r.at.z));
    depths.extend(pl.creatures.iter().map(|c| c.home.at.z));
    let mut slices: Vec<u32> = depths
        .iter()
        .map(|z| ((z - v.z_origin()) / SLICE_SPACING_M).round() as u32)
        .collect();
    slices.sort_unstable();
    slices.dedup();
    for s in slices {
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

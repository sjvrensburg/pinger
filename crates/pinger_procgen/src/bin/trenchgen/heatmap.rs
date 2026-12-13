//! `trenchgen --heatmap SUMMARY.json [--out DIR]` (P6-05): every dive of a
//! playtest telemetry summary drawn over its sector
//! ([`pinger_procgen::heatmap`]).

use std::path::{Path, PathBuf};

use pinger_agent_protocol::telemetry::TelemetrySummary;
use pinger_procgen::heatmap::{dive_images, sector_volume};

use super::{fail, save_png};

/// Draw `summary`'s dives into `out` (default `<summary>_heatmap/` next to
/// it). Prints one line per image; exits 1 on an error.
pub fn run(summary: &Path, out: Option<&Path>) {
    let s = TelemetrySummary::load(summary)
        .unwrap_or_else(|e| fail(&format!("{}: {e}", summary.display())));
    let dir = out.map_or_else(|| default_dir(summary), Path::to_path_buf);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| fail(&format!("{}: {e}", dir.display())));
    if s.dives.is_empty() {
        println!("{}: no dives", summary.display());
        return;
    }
    let mut written = 0;
    for dive in &s.dives {
        let sector = sector_volume(&dive.sector)
            .unwrap_or_else(|e| fail(&format!("dive {}: {e}", dive.index)));
        for (name, raster) in dive_images(dive, sector.volume()) {
            let path = dir.join(&name);
            save_png(&path, &raster).unwrap_or_else(|e| fail(&e));
            println!("{}", path.display());
            written += 1;
        }
        let lr = &dive.lost_rooms;
        println!(
            "dive {}: {:?}, {} s, {} pings, {} chambers visited, {} lost ({:.0} %{})",
            dive.index,
            dive.outcome,
            dive.ticks() / 60,
            dive.pings.len(),
            lr.chambers_visited,
            lr.lost,
            100.0 * lr.share,
            if lr.over_share {
                ", over the share"
            } else {
                ""
            }
        );
    }
    println!("heatmap: {written} images in {}", dir.display());
}

/// `<dir>/<stem>_heatmap` next to the summary.
fn default_dir(summary: &Path) -> PathBuf {
    let stem = summary
        .file_stem()
        .map_or_else(|| "summary".into(), |s| s.to_string_lossy().into_owned());
    summary
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{stem}_heatmap"))
}

//! Human-readable dumps of a generated sector for `trenchgen` (P4-02/P4-03
//! subset of P4-08): a text summary, an SVG of the macro graph, and raw RGB
//! rasters of slices and vertical sections (the binary encodes them as PNG).

use std::fmt::Write as _;

use pinger_core::units::{SLICE_SPACING_M, SOLID_DENSITY_THRESHOLD};
use pinger_core::{Cell, DensityField, TrenchPos};
use pinger_trench::{Thermocline, TrenchSectorVolume};

use crate::config::BandConfig;
use crate::graph::PassageKind;
use crate::output::GeneratedSector;

/// A text summary: chambers, passages, thermoclines and graph metrics.
pub fn summary(sector: &GeneratedSector) -> String {
    let g = &sector.graph;
    let m = &sector.metrics.graph;
    let mut s = String::new();
    let _ = writeln!(
        s,
        "sector {} of campaign {}: {} chambers, {} tunnels, {} chimneys, {} loops, {} bridges, {} components",
        sector.sector,
        sector.campaign.0,
        m.chambers,
        m.tunnels,
        m.chimneys,
        m.loops,
        m.bridges,
        m.components
    );
    let _ = writeln!(
        s,
        "  passages {:.0} m in total, narrowest {:.1} m across",
        m.passage_length_m, m.min_clearance_m
    );
    for t in &sector.thermoclines {
        let across: Vec<String> = g
            .chimneys_across(t.depth_m)
            .map(|p| format!("{}-{}", p.from, p.to))
            .collect();
        let _ = writeln!(
            s,
            "  thermocline {:.1} m (loss {:.2}), chimneys across: {}",
            t.depth_m,
            t.energy_loss,
            across.join(" ")
        );
    }
    let c = &sector.metrics.carve;
    let _ = writeln!(
        s,
        "  carved: {} open cells ({:.1} %), {} CA flips, {} sealed; passage clearance >= {:.1} m vertical, {:.1} m across",
        c.open_cells,
        100.0 * c.open_fraction,
        c.ca_flips,
        c.sealed_cells,
        c.min_vertical_clearance_m,
        c.min_horizontal_clearance_m
    );
    for ch in &sector.sofar {
        let _ = writeln!(s, "  SOFAR channel {:.1}-{:.1} m", ch.top_m, ch.bottom_m);
    }
    let _ = writeln!(
        s,
        "  Listener-capable chambers (B8): {:?}",
        sector.metrics.thermal.listener_chambers
    );
    for (i, c) in g.chambers.iter().enumerate() {
        let _ = writeln!(
            s,
            "  chamber {i}{}: ({:.0}, {:.0}) {:.0} m, r {:.0}, open {:.0}-{:.0} m, {} passages",
            if i == g.entry { " (entry)" } else { "" },
            c.centre.x,
            c.centre.y,
            c.centre.z,
            c.radius_m,
            c.top_m(),
            c.bottom_m(),
            g.degree(i)
        );
    }
    for p in &g.passages {
        let _ = writeln!(
            s,
            "  {:?} {}-{}: {:.0} m long, drops {:.0} m over {:.0} m, {:.1} m across",
            p.kind,
            p.from,
            p.to,
            p.length_m(),
            p.drop_m(),
            p.run_m(),
            p.clearance_m()
        );
    }
    s
}

/// Plan view scale, pixels per metre.
const PLAN_PX_PER_M: f32 = 0.75;
/// Side view vertical scale, pixels per metre (exaggerated 2x).
const SIDE_PX_PER_M: f32 = 1.5;
const PAD: f32 = 20.0;

/// An SVG with the plan view (x east, y north up) above a side view (x east,
/// depth down, exaggerated 2x). Chambers are circles/ellipses, the entry
/// green; tunnels grey, chimneys orange, drawn as wide as they are open;
/// thermoclines dashed blue.
pub fn graph_svg(sector: &GeneratedSector, band: &BandConfig) -> String {
    let g = &sector.graph;
    let w = band.width_m() * PLAN_PX_PER_M;
    let plan_h = band.height_m() * PLAN_PX_PER_M;
    let side_h = (band.bottom_m() - band.top_m) * SIDE_PX_PER_M;
    let side_top = PAD + plan_h + PAD;
    let px = |x: f32| PAD + x * PLAN_PX_PER_M;
    let py = |y: f32| PAD + plan_h - y * PLAN_PX_PER_M;
    let pz = |z: f32| side_top + (z - band.top_m) * SIDE_PX_PER_M;
    let colour = |k: PassageKind| match k {
        PassageKind::Tunnel => "#888888",
        PassageKind::Chimney => "#e08020",
    };

    let mut s = String::new();
    let _ = writeln!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{:.0}" height="{:.0}" font-family="monospace" font-size="11">"#,
        w + 2.0 * PAD,
        side_top + side_h + PAD
    );
    let _ = writeln!(s, r##"<rect width="100%" height="100%" fill="#101418"/>"##);
    for (top, h) in [(PAD, plan_h), (side_top, side_h)] {
        let _ = writeln!(
            s,
            r##"<rect x="{PAD}" y="{top:.1}" width="{w:.1}" height="{h:.1}" fill="#2a2a2a" stroke="#555"/>"##
        );
    }
    for t in &sector.thermoclines {
        let y = pz(t.depth_m);
        let _ = writeln!(
            s,
            r##"<line x1="{PAD}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="#4080ff" stroke-dasharray="6 4"/>"##,
            PAD + w
        );
    }
    // Passages under chambers, both views.
    for p in &g.passages {
        let width = p.clearance_m() * PLAN_PX_PER_M;
        let c = colour(p.kind);
        let _ = writeln!(
            s,
            r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{c}" stroke-width="{width:.1}" stroke-linecap="round" opacity="0.8"/>"#,
            px(p.a.x),
            py(p.a.y),
            px(p.b.x),
            py(p.b.y)
        );
        let _ = writeln!(
            s,
            r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{c}" stroke-width="{width:.1}" stroke-linecap="round" opacity="0.8"/>"#,
            px(p.a.x),
            pz(p.a.z),
            px(p.b.x),
            pz(p.b.z)
        );
    }
    for (i, c) in g.chambers.iter().enumerate() {
        let fill = if i == g.entry { "#30a050" } else { "#3a5a70" };
        let _ = writeln!(
            s,
            r##"<circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="{fill}" fill-opacity="0.7" stroke="#cde"/>"##,
            px(c.centre.x),
            py(c.centre.y),
            c.radius_m * PLAN_PX_PER_M
        );
        let _ = writeln!(
            s,
            r##"<ellipse cx="{:.1}" cy="{:.1}" rx="{:.1}" ry="{:.1}" fill="{fill}" fill-opacity="0.7" stroke="#cde"/>"##,
            px(c.centre.x),
            pz(c.centre.z),
            c.radius_m * PLAN_PX_PER_M,
            c.half_height_m * SIDE_PX_PER_M
        );
        for y in [py(c.centre.y), pz(c.centre.z)] {
            let _ = writeln!(
                s,
                r##"<text x="{:.1}" y="{:.1}" fill="#fff" text-anchor="middle" dominant-baseline="middle">{i}</text>"##,
                px(c.centre.x),
                y
            );
        }
    }
    let _ = writeln!(
        s,
        r##"<text x="{PAD}" y="{:.1}" fill="#ccc">seed {} sector {}: plan (top), side x/depth (bottom, depth x2)</text>"##,
        PAD - 6.0,
        sector.campaign.0,
        sector.sector
    );
    s.push_str("</svg>\n");
    s
}

/// An RGB image, 8 bits per channel, row-major, top row first.
#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    /// Width, pixels.
    pub width: u32,
    /// Height, pixels.
    pub height: u32,
    /// `width * height * 3` bytes.
    pub rgb: Vec<u8>,
}

impl Raster {
    fn new(width: u32, height: u32, fill: [u8; 3]) -> Self {
        Self {
            width,
            height,
            rgb: fill.repeat((width * height) as usize),
        }
    }

    fn put(&mut self, x: u32, y: u32, c: [u8; 3]) {
        if x < self.width && y < self.height {
            let i = 3 * (y * self.width + x) as usize;
            self.rgb[i..i + 3].copy_from_slice(&c);
        }
    }

    /// The pixel at (`x`, `y`).
    pub fn get(&self, x: u32, y: u32) -> [u8; 3] {
        let i = 3 * (y * self.width + x) as usize;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }
}

const BACKGROUND: [u8; 3] = [40, 10, 40];
const THERMOCLINE: [u8; 3] = [60, 130, 255];

/// Colour for a density: water near black-blue (the wall ramp's water side a
/// little lighter), rock grey (lighter near the wall).
fn shade(density: f32) -> [u8; 3] {
    if density < SOLID_DENSITY_THRESHOLD {
        let t = density / SOLID_DENSITY_THRESHOLD;
        [8, (20.0 + 40.0 * t) as u8, (32.0 + 50.0 * t) as u8]
    } else {
        let v = (200.0 - 110.0 * (density - 0.5) / 0.5) as u8;
        [v, v, v.saturating_sub(10)]
    }
}

fn cell_shade(c: Cell) -> [u8; 3] {
    shade(c.density_f32())
}

/// Plan view of one slice, 1 px per cell, north up.
pub fn slice_raster(volume: &TrenchSectorVolume, slice: u32) -> Raster {
    let (w, h) = (volume.width(), volume.height());
    let mut r = Raster::new(w, h, BACKGROUND);
    let mut row = vec![Cell::WATER; w as usize];
    for y in 0..h {
        volume.read_row(0, y as i32, slice as i32, &mut row);
        for (x, c) in row.iter().enumerate() {
            r.put(x as u32, h - 1 - y, cell_shade(*c));
        }
    }
    r
}

/// Every slice side by side, `cols` per row, each shrunk by `shrink`
/// (nearest cell), shallowest top left, with a 4 px gap.
pub fn slice_atlas(volume: &TrenchSectorVolume, shrink: u32, cols: u32) -> Raster {
    let shrink = shrink.max(1);
    let cols = cols.max(1);
    let (tw, th) = (volume.width() / shrink, volume.height() / shrink);
    let n = volume.slice_count();
    let rows = n.div_ceil(cols);
    let gap = 4;
    let mut r = Raster::new(cols * (tw + gap) + gap, rows * (th + gap) + gap, BACKGROUND);
    for s in 0..n {
        let (ox, oy) = (gap + (s % cols) * (tw + gap), gap + (s / cols) * (th + gap));
        for py in 0..th {
            let y = volume.height() - 1 - py * shrink;
            for px in 0..tw {
                let c = volume.get((px * shrink) as i32, y as i32, s as i32);
                r.put(ox + px, oy + py, cell_shade(c));
            }
        }
    }
    r
}

/// Which way a vertical section runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionAxis {
    /// West to east at a fixed y.
    AlongX,
    /// South to north at a fixed x.
    AlongY,
}

/// A vertical section through the interpolated density field, 1 px per
/// metre both ways, from one slice spacing above the band to one below,
/// depth down. Thermoclines are blue lines.
pub fn section_raster(
    volume: &TrenchSectorVolume,
    axis: SectionAxis,
    at_m: f32,
    thermoclines: &[Thermocline],
) -> Raster {
    let len = match axis {
        SectionAxis::AlongX => volume.width(),
        SectionAxis::AlongY => volume.height(),
    };
    let z0 = volume.z_origin() - SLICE_SPACING_M;
    let depth = (volume.z_bottom() - volume.z_origin() + 2.0 * SLICE_SPACING_M) as u32;
    let mut r = Raster::new(len, depth, BACKGROUND);
    for py in 0..depth {
        let z = z0 + py as f32 + 0.5;
        for px in 0..len {
            let u = px as f32 + 0.5;
            let p = match axis {
                SectionAxis::AlongX => TrenchPos::new(u, at_m, z),
                SectionAxis::AlongY => TrenchPos::new(at_m, u, z),
            };
            r.put(px, py, shade(volume.density(p)));
        }
    }
    for t in thermoclines {
        let py = (t.depth_m - z0).floor();
        if py >= 0.0 {
            for px in (0..len).filter(|x| x % 6 < 4) {
                r.put(px, py as u32, THERMOCLINE);
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GenConfig, generate};
    use pinger_core::Seed;

    #[test]
    fn dumps_mention_every_chamber_and_passage() {
        let cfg = GenConfig::default();
        let sector = generate(Seed(3), 0, &cfg).expect("generate");
        let svg = graph_svg(&sector, &cfg.band);
        let n = sector.graph.chambers.len();
        assert!(svg.starts_with("<svg"));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert_eq!(svg.matches("<circle").count(), n);
        assert_eq!(svg.matches("<ellipse").count(), n);
        assert_eq!(
            svg.matches("<line").count(),
            2 * sector.graph.passages.len() + sector.thermoclines.len()
        );
        let text = summary(&sector);
        assert_eq!(text.matches("  chamber ").count(), n);
        assert!(text.contains("(entry)"));
        assert!(text.contains("carved: "));
    }

    #[test]
    fn rasters_show_water_where_the_volume_is_open() {
        let cfg = GenConfig::default();
        let sector = generate(Seed(3), 0, &cfg).expect("generate");
        let v = &sector.volume;
        let entry = sector.graph.chambers[sector.graph.entry].centre;
        let slice = ((entry.z - v.z_origin()) / SLICE_SPACING_M).round() as u32;
        let plan = slice_raster(v, slice);
        assert_eq!((plan.width, plan.height), (v.width(), v.height()));
        let (x, y) = (entry.x as u32, v.height() - 1 - entry.y as u32);
        assert_eq!(plan.get(x, y), shade(0.0), "entry centre is open water");
        assert_eq!(plan.get(0, 0), shade(1.0), "the corner is rock");
        let atlas = slice_atlas(v, 4, 8);
        assert_eq!(atlas.width, 8 * (160 + 4) + 4);
        assert_eq!(atlas.rgb.len(), (atlas.width * atlas.height * 3) as usize);
        let side = section_raster(v, SectionAxis::AlongX, entry.y, &sector.thermoclines);
        let row = (entry.z - (v.z_origin() - SLICE_SPACING_M)) as u32;
        assert_eq!(side.get(entry.x as u32, row), shade(0.0));
        let t = (sector.thermoclines[0].depth_m - (v.z_origin() - SLICE_SPACING_M)) as u32;
        assert_eq!(side.get(0, t), THERMOCLINE);
    }
}

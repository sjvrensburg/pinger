//! Human-readable dumps of a generated sector for `trenchgen` (P4-02..P4-06
//! subset of P4-08): a text summary, an SVG of the macro graph, and raw RGB
//! rasters of slices, vertical sections and a plan of the placements (the
//! binary encodes them as PNG). Solid cells are coloured by material: rock
//! grey, silt sand, vents red, metal cyan.

use std::fmt::Write as _;

use pinger_core::units::{SLICE_SPACING_M, SOLID_DENSITY_THRESHOLD};
use pinger_core::{Cell, DensityField, MaterialId, TrenchPos};
use pinger_trench::{Thermocline, TrenchSectorVolume};

use crate::config::BandConfig;
use crate::graph::PassageKind;
use crate::nav::LinkKind;
use crate::output::GeneratedSector;
use crate::placement::CreatureKind;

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
    let room = |c: &crate::Chamber| match c.room {
        crate::Room::Cavern => "cavern",
        crate::Room::Rift { .. } => "rift",
        crate::Room::Low => "low",
        crate::Room::Hall => "hall",
    };
    let rooms: Vec<&str> = g.chambers.iter().map(room).collect();
    let _ = writeln!(
        s,
        "  character {}: {} squeezes, {} galleries, {} spurs, {} clefts; rooms {}",
        sector.metrics.character,
        m.squeezes,
        m.galleries,
        sector.carving.spurs.len(),
        sector.carving.clefts.len(),
        rooms.join(" ")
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
    let mm = &sector.metrics.materials;
    let _ = writeln!(
        s,
        "  materials: {} surface cells: silt {:.1} %, vents {:.2} % ({} fault lines), metal {:.2} %, rock {:.1} %",
        mm.surface_cells,
        100.0 * mm.fraction(mm.silt_cells),
        100.0 * mm.fraction(mm.vent_cells),
        mm.fault_lines,
        100.0 * mm.fraction(mm.metal_cells),
        100.0 * mm.fraction(mm.rock_cells())
    );
    let pl = &sector.placements;
    let pm = &sector.metrics.placement;
    let at = |p: TrenchPos| format!("({:.0}, {:.0}, {:.1} m)", p.x, p.y, p.z);
    let _ = writeln!(s, "  spawn {} in chamber {}", at(pl.spawn.at), g.entry);
    for (k, r) in pl.recorders.iter().enumerate() {
        let _ = writeln!(
            s,
            "  recorder {k} {} in chamber {}",
            at(r.at),
            r.chamber.map_or("-".into(), |c| c.to_string())
        );
    }
    let _ = writeln!(
        s,
        "  recorders >= {:.0} m apart by path, {} below the thermocline ({} valid sets)",
        pm.recorder_min_path_m, pm.recorders_below_thermocline, pm.recorder_choices
    );
    let _ = writeln!(
        s,
        "  extraction buoy {} ({}), {:.1} m above the thermocline",
        at(pl.extraction.at),
        pl.extraction
            .chamber
            .map_or("in the chimney shaft".into(), |c| format!("chamber {c}")),
        pm.buoy_above_thermocline_m
    );
    for c in pl.creatures.iter().chain(&pl.swarms) {
        let _ = writeln!(
            s,
            "  {:?} home {} territory {:?} patrol [{}]",
            c.kind,
            at(c.home.at),
            c.territory,
            c.patrol.join(", ")
        );
    }
    let _ = writeln!(
        s,
        "  Latcher basin {:.0} % silt ({} basins); Listener patrol {} chambers, {} ({} choices)",
        100.0 * pm.latcher_silt_coverage,
        pm.silt_basins,
        pm.patrol_chambers,
        if pm.patrol_is_loop {
            "loop"
        } else {
            "out and back"
        },
        pm.patrol_choices
    );
    let _ = writeln!(
        s,
        "  nav graph: {} nodes, {} links, narrowest link {:.1} m",
        sector.nav.nodes.len(),
        sector.nav.links.len(),
        sector
            .nav
            .links
            .iter()
            .map(|l| l.clearance_m)
            .fold(f32::INFINITY, f32::min)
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
        if let Some(r) = sector.metrics.readability.chambers.get(i) {
            let _ = writeln!(
                s,
                "    readability: coverage {:.0} % (survey {:.0} %, sweeps {:.0} %) of {} wall cells, \
                 clutter {:.2}, {} dead zones (longest unlit run {:.0} m)",
                100.0 * r.coverage,
                100.0 * r.survey_coverage,
                100.0 * r.sweep_coverage,
                r.wall_cells,
                r.clutter,
                r.dead_zones,
                r.longest_dead_arc_m
            );
        }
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
    pub(crate) fn new(width: u32, height: u32, fill: [u8; 3]) -> Self {
        Self {
            width,
            height,
            rgb: fill.repeat((width * height) as usize),
        }
    }

    pub(crate) fn put(&mut self, x: u32, y: u32, c: [u8; 3]) {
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

/// Solid colours per material (at full density); rock is [`shade`]'s grey.
const SILT: [u8; 3] = [196, 160, 96];
const VENT: [u8; 3] = [230, 60, 40];
const METAL: [u8; 3] = [60, 220, 230];

/// Colour for a stored cell: [`shade`] for water and rock, the material's
/// colour (darker deeper into the wall) for silt, vents and metal.
fn cell_shade(c: Cell) -> [u8; 3] {
    let d = c.density_f32();
    let tint = match c.material_id() {
        Some(MaterialId::Silt) => SILT,
        Some(MaterialId::Vent) => VENT,
        Some(MaterialId::Metal) => METAL,
        _ => return shade(d),
    };
    if d < SOLID_DENSITY_THRESHOLD {
        return shade(d);
    }
    let k = 1.0 - 0.4 * (d - 0.5) / 0.5;
    tint.map(|v| (f32::from(v) * k) as u8)
}

impl Raster {
    /// A line from `a` to `b` (pixels), `width` pixels wide.
    pub(crate) fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: [u8; 3]) {
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let n = (len * 2.0).ceil().max(1.0) as u32;
        for k in 0..=n {
            let t = k as f32 / n as f32;
            self.disc(
                (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t),
                width * 0.5,
                c,
            );
        }
    }

    /// A filled disc of radius `r` pixels at `p`.
    pub(crate) fn disc(&mut self, p: (f32, f32), r: f32, c: [u8; 3]) {
        let r = r.max(0.5);
        for y in (p.1 - r).floor() as i64..=(p.1 + r).ceil() as i64 {
            for x in (p.0 - r).floor() as i64..=(p.0 + r).ceil() as i64 {
                let (dx, dy) = (x as f32 + 0.5 - p.0, y as f32 + 0.5 - p.1);
                if dx * dx + dy * dy <= r * r && x >= 0 && y >= 0 {
                    self.put(x as u32, y as u32, c);
                }
            }
        }
    }

    /// A ring of radius `r` pixels at `p`.
    pub(crate) fn ring(&mut self, p: (f32, f32), r: f32, width: f32, c: [u8; 3]) {
        let n = (r * 8.0).ceil().max(8.0) as u32;
        for k in 0..n {
            let a = std::f32::consts::TAU * k as f32 / n as f32;
            self.disc((p.0 + r * a.cos(), p.1 + r * a.sin()), width * 0.5, c);
        }
    }
}

/// Marker colours of [`placement_raster`].
const SPAWN: [u8; 3] = [60, 230, 90];
const BUOY: [u8; 3] = [255, 220, 40];
const RECORDER: [u8; 3] = [255, 255, 255];
const LATCHER: [u8; 3] = [200, 80, 255];
const SILTBACK: [u8; 3] = [170, 120, 60];
const LISTENER: [u8; 3] = [255, 60, 120];
const NAV: [u8; 3] = [90, 110, 130];

/// Plan view of the whole band with the placements, 1 px per cell, north
/// up. Each column shows a vent anywhere in it red, else the floor under its
/// deepest open water (silt sand, metal cyan, rock as open water: blue,
/// lighter the more slices are open), else rock. Over that: the nav graph (grey), the Listener's
/// patrol (pink, its home a pink ring), the Latcher (violet ring), the
/// recorders (white rings), the extraction buoy (yellow ring), the spawn
/// (green ring), the fault lines (thin red).
pub fn placement_raster(sector: &GeneratedSector) -> Raster {
    let v = &sector.volume;
    let (w, h, n) = (v.width(), v.height(), v.slice_count());
    let mut open = vec![0u8; (w * h) as usize];
    let mut vent = vec![false; (w * h) as usize];
    // The material just under the deepest open water: what you would see
    // looking straight down.
    let mut bottom = vec![MaterialId::Rock; (w * h) as usize];
    let mut pending = vec![false; (w * h) as usize];
    let mut row = vec![Cell::WATER; w as usize];
    for s in 0..n {
        for y in 0..h {
            v.read_row(0, y as i32, s as i32, &mut row);
            for (x, c) in row.iter().enumerate() {
                let i = y as usize * w as usize + x;
                let m = c.material_id().unwrap_or(MaterialId::Rock);
                vent[i] |= m == MaterialId::Vent;
                if c.density_f32() < SOLID_DENSITY_THRESHOLD {
                    open[i] = open[i].saturating_add(1);
                    pending[i] = true;
                } else if pending[i] {
                    bottom[i] = m;
                    pending[i] = false;
                }
            }
        }
    }
    let mut r = Raster::new(w, h, BACKGROUND);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let c = if vent[i] {
                VENT
            } else if open[i] == 0 {
                shade(1.0)
            } else {
                match bottom[i] {
                    MaterialId::Silt => SILT,
                    MaterialId::Metal => METAL,
                    _ => {
                        let t = (f32::from(open[i]) / 8.0).min(1.0);
                        [10, (30.0 + 50.0 * t) as u8, (50.0 + 90.0 * t) as u8]
                    }
                }
            };
            r.put(x, h - 1 - y, c);
        }
    }
    let px = |p: TrenchPos| (p.x, h as f32 - p.y);
    for line in &sector.faults.lines {
        for pair in line.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            r.line(
                (a.x, h as f32 - a.y),
                (b.x, h as f32 - b.y),
                1.0,
                [150, 40, 30],
            );
        }
    }
    let nav = &sector.nav;
    for l in &nav.links {
        let (a, b) = (nav.nodes[l.a as usize].pos, nav.nodes[l.b as usize].pos);
        let width = if l.kind == LinkKind::Chimney {
            3.0
        } else {
            1.5
        };
        r.line(px(a), px(b), width, NAV);
    }
    if let Some(listener) = sector.placements.creature(CreatureKind::Listener) {
        let ids: Vec<u32> = listener
            .patrol
            .iter()
            .filter_map(|name| nav.find(name))
            .collect();
        let graph = nav.listener_nav_graph();
        for (k, &a) in ids.iter().enumerate() {
            let b = ids[(k + 1) % ids.len()];
            if let Some(path) = graph.path(pinger_fauna::NodeId(a), pinger_fauna::NodeId(b)) {
                for pair in path.nodes.windows(2) {
                    let (p, q) = (
                        nav.nodes[pair[0].0 as usize].pos,
                        nav.nodes[pair[1].0 as usize].pos,
                    );
                    r.line(px(p), px(q), 4.0, LISTENER);
                }
            }
        }
    }
    mark_placements(&mut r, sector, |_| true);
    r
}

/// Draw the placement markers of [`placement_raster`] on a plan-view raster
/// (1 px per cell, north up), only those at points `show` accepts (e.g.
/// near a slice's depth).
pub fn mark_placements(r: &mut Raster, sector: &GeneratedSector, show: impl Fn(TrenchPos) -> bool) {
    let h = r.height as f32;
    let px = |p: TrenchPos| (p.x, h - p.y);
    let pl = &sector.placements;
    let mut mark = |p: TrenchPos, ring: f32, dot: f32, c: [u8; 3]| {
        if show(p) {
            r.ring(px(p), ring, 3.0, c);
            if dot > 0.0 {
                r.disc(px(p), dot, c);
            }
        }
    };
    if let Some(listener) = pl.creature(CreatureKind::Listener) {
        mark(listener.home.at, 12.0, 0.0, LISTENER);
    }
    if let Some(latcher) = pl.creature(CreatureKind::Latcher) {
        mark(latcher.home.at, 8.0, 2.5, LATCHER);
    }
    for c in &pl.creatures {
        if c.kind == CreatureKind::Siltback {
            mark(c.home.at, 6.0, 2.5, SILTBACK);
        }
    }
    for rec in &pl.recorders {
        mark(rec.at, 7.0, 2.0, RECORDER);
    }
    mark(pl.extraction.at, 9.0, 3.0, BUOY);
    mark(pl.spawn.at, 9.0, 3.0, SPAWN);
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
/// depth down, solid coloured by material. Thermoclines are blue lines.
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
            let d = volume.density(p);
            let c = if d < SOLID_DENSITY_THRESHOLD {
                shade(d)
            } else {
                match crate::placement::material_at(volume, p) {
                    MaterialId::Silt => SILT,
                    MaterialId::Vent => VENT,
                    MaterialId::Metal => METAL,
                    _ => shade(d),
                }
            };
            r.put(px, py, c);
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

/// Colours of [`readability_raster`].
const LIT_WALL: [u8; 3] = [90, 255, 110];
const UNLIT_WALL: [u8; 3] = [255, 170, 40];
const DEAD_WALL: [u8; 3] = [255, 40, 255];
const REACH: [u8; 3] = [120, 60, 140];

/// One chamber's readability check (P4-07), `scale` px per cell, north up:
/// rock and materials as in [`slice_raster`], water outside the chamber dark
/// blue, the chamber's water green by the brightest envelope any ping left
/// (log scale, 1e-3 to 1), wall cells bright green when lit, orange when
/// never lit, magenta in a dead zone; the source white, the reach disc violet.
pub fn readability_raster(
    view: &crate::readability::ChamberView,
    reach_cells: f32,
    scale: u32,
) -> Raster {
    use crate::readability::WallState;
    let (n, k) = (view.n, scale.max(1));
    let mut r = Raster::new(n * k, n * k, BACKGROUND);
    for y in 0..n {
        for x in 0..n {
            let l = (y * n + x) as usize;
            let c = view.cells[l];
            let colour = match view.walls[l] {
                WallState::Lit => LIT_WALL,
                WallState::Unlit => UNLIT_WALL,
                WallState::Dead => DEAD_WALL,
                WallState::None if view.water[l] => {
                    let t = ((view.envelope[l].max(1e-6).log10() + 3.0) / 3.0).clamp(0.0, 1.0);
                    [10, (25.0 + 170.0 * t) as u8, (30.0 + 40.0 * t) as u8]
                }
                WallState::None => cell_shade(c),
            };
            for dy in 0..k {
                for dx in 0..k {
                    r.put(x * k + dx, (n - 1 - y) * k + dy, colour);
                }
            }
        }
    }
    let (sx, sy) = view.source;
    let centre = (
        (sx as f32 + 0.5) * k as f32,
        (n as f32 - 0.5 - sy as f32) * k as f32,
    );
    r.ring(centre, reach_cells * k as f32, 1.0, REACH);
    r.disc(centre, 1.5 * k as f32, [255, 255, 255]);
    r
}

/// The macro graph in Graphviz `dot` (undirected): chambers with their
/// centre, radius and readability, passages with kind, length and width.
pub fn graph_dot(sector: &GeneratedSector) -> String {
    let g = &sector.graph;
    let mut s = String::new();
    let _ = writeln!(s, "graph sector_{}_{} {{", sector.campaign.0, sector.sector);
    let _ = writeln!(s, "  node [shape=ellipse, fontname=\"monospace\"];");
    for (i, c) in g.chambers.iter().enumerate() {
        let read = sector
            .metrics
            .readability
            .chambers
            .get(i)
            .map_or(String::new(), |r| {
                format!(
                    "\\ncov {:.0} % clutter {:.2} dead {}",
                    100.0 * r.coverage,
                    r.clutter,
                    r.dead_zones
                )
            });
        let _ = writeln!(
            s,
            "  c{i} [label=\"{i}{}\\n({:.0}, {:.0}, {:.0} m) r {:.0}{read}\"{}];",
            if i == g.entry { " entry" } else { "" },
            c.centre.x,
            c.centre.y,
            c.centre.z,
            c.radius_m,
            if i == g.entry { ", style=bold" } else { "" }
        );
    }
    for p in &g.passages {
        let chimney = p.kind == PassageKind::Chimney;
        let _ = writeln!(
            s,
            "  c{} -- c{} [label=\"{} {:.0} m, {:.0} m wide\"{}];",
            p.from,
            p.to,
            if chimney { "chimney" } else { "tunnel" },
            p.length_m(),
            p.clearance_m(),
            if chimney { ", style=dashed" } else { "" }
        );
    }
    s.push_str("}\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GenConfig, generate};
    use pinger_core::Seed;

    #[test]
    fn dumps_mention_every_chamber_and_passage() {
        let cfg = GenConfig::default();
        let sector = generate(Seed(2), 0, &cfg).expect("generate");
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
    fn graph_dot_lists_chambers_and_passages_with_readability() {
        let sector = generate(Seed(2), 0, &GenConfig::default()).expect("generate");
        let dot = graph_dot(&sector);
        let n = sector.graph.chambers.len();
        assert!(dot.starts_with("graph sector_2_0 {"));
        assert!(dot.trim_end().ends_with('}'));
        assert_eq!(
            dot.matches(" [label=\"").count(),
            n + sector.graph.passages.len()
        );
        assert_eq!(dot.matches(" -- ").count(), sector.graph.passages.len());
        assert_eq!(dot.matches("cov ").count(), n);
        assert_eq!(dot.matches("style=bold").count(), 1);
        let text = summary(&sector);
        assert_eq!(text.matches("readability: coverage").count(), n);
    }

    #[test]
    fn readability_raster_colours_the_walls() {
        let cfg = GenConfig::default();
        let sector = generate(Seed(2), 0, &cfg).expect("generate");
        let view = crate::readability::chamber_view(
            &cfg.readability,
            &crate::ReadabilityAcoustics::default(),
            &sector.graph,
            &sector.carving.clefts,
            &sector.volume,
            0,
        );
        let r = readability_raster(&view, 40.0, 2);
        assert_eq!((r.width, r.height), (2 * view.n, 2 * view.n));
        let lit = (0..view.n * view.n)
            .filter(|&l| view.walls[l as usize] == crate::readability::WallState::Lit)
            .count();
        assert!(lit > 0);
        let pixels = (0..r.height)
            .flat_map(|y| (0..r.width).map(move |x| (x, y)))
            .filter(|&(x, y)| r.get(x, y) == LIT_WALL)
            .count();
        // Every lit wall cell is 2 x 2 bright green pixels, less what the reach
        // ring and the source mark cover.
        assert!(
            pixels <= 4 * lit && pixels > 3 * lit,
            "{pixels} px for {lit} lit cells"
        );
    }

    #[test]
    fn rasters_show_water_where_the_volume_is_open() {
        let cfg = GenConfig::default();
        let sector = generate(Seed(2), 0, &cfg).expect("generate");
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

    #[test]
    fn placement_plan_marks_the_placements_and_colours_materials() {
        let cfg = GenConfig::default();
        let sector = generate(Seed(2), 0, &cfg).expect("generate");
        let plan = placement_raster(&sector);
        let v = &sector.volume;
        assert_eq!((plan.width, plan.height), (v.width(), v.height()));
        let pixel = |p: TrenchPos| plan.get(p.x as u32, (v.height() as f32 - p.y) as u32);
        assert_eq!(pixel(sector.placements.spawn.at), SPAWN);
        assert_eq!(pixel(sector.placements.extraction.at), BUOY);
        for r in &sector.placements.recorders {
            assert_eq!(pixel(r.at), RECORDER);
        }
        // Painted cells take their material's colour.
        let full = |m: MaterialId| Cell {
            material: m as u8,
            density: 255,
        };
        assert_eq!(cell_shade(full(MaterialId::Rock)), shade(1.0));
        assert_ne!(cell_shade(full(MaterialId::Silt)), shade(1.0));
        assert_eq!(cell_shade(Cell::WATER), shade(0.0));
        let text = summary(&sector);
        assert!(text.contains("materials: ") && text.contains("Listener home"));
    }
}

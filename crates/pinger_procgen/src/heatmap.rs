//! Playtest heatmaps (P6-05): a dive's telemetry summary
//! ([`pinger_agent_protocol::telemetry`]) drawn over the sector it was dived
//! in, for `trenchgen --heatmap SUMMARY.json`.
//!
//! Per dive:
//! * `diveNN_overview.png`: a plan of the whole sector (columns shaded by
//!   how much of them is open water), the **dwell heat** (time spent per
//!   8 m square, yellow to red, log scale), the chambers (rings: red if the
//!   lost-rooms metric flags it, grey otherwise), the true track coloured by
//!   depth (cyan shallow to violet deep), pings (Tick white dot, Sweep
//!   yellow, Pulse orange ring), hull impacts (red), recorders (white ring,
//!   filled when recovered), the start (green) and the end (red if lost,
//!   yellow otherwise).
//! * `diveNN_slice_SS.png`: every slice the track passes through, with the
//!   rest of the track dim and the part at that slice's depth (within half
//!   the slice spacing) bright, and the pings fired there.
//!
//! One pixel per cell, north up, like the other `trenchgen` images.
//! The sector is rebuilt from the summary ([`sector_volume`]): the test
//! sector, or `generate(seed, index, procgen)` checked against the recorded
//! content hash.

use pinger_agent_protocol::PingKind;
use pinger_agent_protocol::telemetry::{DiveTelemetry, DiveTelemetryOutcome, SectorRef};
use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M, SOLID_DENSITY_THRESHOLD};
use pinger_core::{Cell, Seed};
use pinger_trench::{TrenchSectorVolume, shared_test_sector};

use crate::config::GenConfig;
use crate::dump::{Raster, slice_raster};
use crate::generate;

/// Side of a dwell-heat square, metres.
pub const DWELL_CELL_M: f32 = 8.0;

/// A rebuilt sector: the test sector is shared, a generated one owned.
pub enum HeatmapSector {
    /// The hand-built test sector.
    Test(&'static TrenchSectorVolume),
    /// A generated sector, rebuilt.
    Generated(Box<TrenchSectorVolume>),
}

impl HeatmapSector {
    /// The volume.
    pub fn volume(&self) -> &TrenchSectorVolume {
        match self {
            Self::Test(v) => v,
            Self::Generated(v) => v,
        }
    }
}

/// Rebuild the sector a dive was in. A generated sector whose content hash
/// differs from the recorded one is an error (a different generator).
pub fn sector_volume(sector: &SectorRef) -> Result<HeatmapSector, String> {
    match sector {
        SectorRef::Test | SectorRef::Fallback { .. } => {
            Ok(HeatmapSector::Test(&shared_test_sector().volume))
        }
        SectorRef::Generated {
            index,
            seed,
            content_hash,
            procgen,
            ..
        } => {
            let cfg = GenConfig::from_ron(procgen).map_err(|e| format!("procgen: {e}"))?;
            let s = generate(Seed(*seed), *index, &cfg)
                .map_err(|e| format!("cannot rebuild sector {index} (seed {seed:#x}): {e}"))?;
            if s.content_hash() != *content_hash {
                return Err(format!(
                    "rebuilt sector {index} (seed {seed:#x}) differs from the dived one \
                     (content hash {:#x}, recorded {content_hash:#x}): another generator version?",
                    s.content_hash()
                ));
            }
            Ok(HeatmapSector::Generated(Box::new(s.volume)))
        }
    }
}

/// The images of one dive over `volume`: `(file name, raster)`.
pub fn dive_images(dive: &DiveTelemetry, volume: &TrenchSectorVolume) -> Vec<(String, Raster)> {
    let mut out = vec![(
        format!("dive{:02}_overview.png", dive.index),
        overview(dive, volume),
    )];
    for s in visited_slices(dive, volume) {
        out.push((
            format!("dive{:02}_slice_{s:02}.png", dive.index),
            slice_image(dive, volume, s),
        ));
    }
    out
}

/// Slice indices the track passes through, ascending.
pub fn visited_slices(dive: &DiveTelemetry, volume: &TrenchSectorVolume) -> Vec<u32> {
    let mut list: Vec<u32> = dive
        .samples
        .iter()
        .filter_map(|s| slice_of(volume, s.depth))
        .collect();
    list.sort_unstable();
    list.dedup();
    list
}

fn slice_of(volume: &TrenchSectorVolume, depth: f32) -> Option<u32> {
    let s = ((depth - volume.z_origin()) / SLICE_SPACING_M).round();
    (s >= 0.0 && s < volume.slice_count() as f32).then_some(s as u32)
}

const TRACK_SHALLOW: [f32; 3] = [60.0, 230.0, 255.0];
const TRACK_DEEP: [f32; 3] = [200.0, 70.0, 255.0];
const TRACK_DIM: [u8; 3] = [70, 70, 90];
const START: [u8; 3] = [60, 230, 90];
const END_LOST: [u8; 3] = [255, 40, 40];
const END_OTHER: [u8; 3] = [255, 220, 40];
const IMPACT: [u8; 3] = [255, 60, 60];
const RECORDER: [u8; 3] = [255, 255, 255];
const CHAMBER: [u8; 3] = [130, 130, 130];
const CHAMBER_LOST: [u8; 3] = [255, 70, 70];

fn ping_colour(kind: PingKind) -> [u8; 3] {
    match kind {
        PingKind::Tick => [255, 255, 255],
        PingKind::Sweep => [255, 230, 60],
        PingKind::Pulse => [255, 140, 30],
    }
}

/// Pixel of world metres `(x, y)` on a raster of height `h` (north up).
fn px(h: u32, x: f32, y: f32) -> (f32, f32) {
    (x / CELL_SIZE_M, h as f32 - y / CELL_SIZE_M)
}

/// The track colour at `depth`, between the sector's top and bottom.
fn depth_colour(volume: &TrenchSectorVolume, depth: f32) -> [u8; 3] {
    let top = volume.z_origin();
    let span = (volume.slice_count().max(2) - 1) as f32 * SLICE_SPACING_M;
    let t = ((depth - top) / span).clamp(0.0, 1.0);
    let mut c = [0u8; 3];
    for k in 0..3 {
        c[k] = (TRACK_SHALLOW[k] + (TRACK_DEEP[k] - TRACK_SHALLOW[k]) * t) as u8;
    }
    c
}

/// Plan of the sector: each column shaded by how many of its slices are
/// open water (rock dark grey).
fn plan(volume: &TrenchSectorVolume) -> Raster {
    let (w, h, n) = (volume.width(), volume.height(), volume.slice_count());
    let mut open = vec![0u16; (w * h) as usize];
    let mut row = vec![Cell::WATER; w as usize];
    for s in 0..n {
        for y in 0..h {
            volume.read_row(0, y as i32, s as i32, &mut row);
            for (x, c) in row.iter().enumerate() {
                if c.density_f32() < SOLID_DENSITY_THRESHOLD {
                    open[y as usize * w as usize + x] += 1;
                }
            }
        }
    }
    let mut r = Raster::new(w, h, [40, 40, 40]);
    for y in 0..h {
        for x in 0..w {
            let o = open[(y * w + x) as usize];
            if o > 0 {
                let t = (f32::from(o) / 8.0).min(1.0);
                r.put(
                    x,
                    h - 1 - y,
                    [10, (25.0 + 40.0 * t) as u8, (45.0 + 80.0 * t) as u8],
                );
            }
        }
    }
    r
}

/// Blend the dwell heat (ticks per [`DWELL_CELL_M`] square, from the
/// samples) over `r`.
fn dwell_heat(r: &mut Raster, dive: &DiveTelemetry) {
    let cell = (DWELL_CELL_M / CELL_SIZE_M).max(1.0) as u32;
    let (gw, gh) = (r.width.div_ceil(cell), r.height.div_ceil(cell));
    let mut grid = vec![0u64; (gw * gh) as usize];
    for s in &dive.samples {
        let (x, y) = px(r.height, s.pos[0], s.pos[1]);
        if x < 0.0 || y < 0.0 {
            continue;
        }
        let (gx, gy) = (x as u32 / cell, y as u32 / cell);
        if gx < gw && gy < gh {
            grid[(gy * gw + gx) as usize] += dive.sample_every_ticks.max(1);
        }
    }
    let max = grid.iter().copied().max().unwrap_or(0);
    if max == 0 {
        return;
    }
    let norm = (1.0 + max as f64).ln();
    for gy in 0..gh {
        for gx in 0..gw {
            let n = grid[(gy * gw + gx) as usize];
            if n == 0 {
                continue;
            }
            let t = ((1.0 + n as f64).ln() / norm) as f32;
            let heat = [255.0, 230.0 * (1.0 - t), 40.0 * (1.0 - t)];
            let alpha = 0.35 + 0.5 * t;
            for y in gy * cell..((gy + 1) * cell).min(r.height) {
                for x in gx * cell..((gx + 1) * cell).min(r.width) {
                    let c = r.get(x, y);
                    let mut out = [0u8; 3];
                    for k in 0..3 {
                        out[k] = (f32::from(c[k]) * (1.0 - alpha) + heat[k] * alpha) as u8;
                    }
                    r.put(x, y, out);
                }
            }
        }
    }
}

/// The whole-sector overview. See the [module docs](self).
pub fn overview(dive: &DiveTelemetry, volume: &TrenchSectorVolume) -> Raster {
    let mut r = plan(volume);
    let h = r.height;
    dwell_heat(&mut r, dive);
    for c in &dive.chambers {
        let lost = dive
            .lost_rooms
            .rooms
            .iter()
            .any(|v| v.chamber == c.id && v.lost());
        let colour = if lost { CHAMBER_LOST } else { CHAMBER };
        r.ring(
            px(h, c.centre[0], c.centre[1]),
            c.radius_m / CELL_SIZE_M,
            if lost { 3.0 } else { 1.5 },
            colour,
        );
    }
    for pair in dive.samples.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let c = depth_colour(volume, 0.5 * (a.depth + b.depth));
        r.line(px(h, a.pos[0], a.pos[1]), px(h, b.pos[0], b.pos[1]), 1.2, c);
    }
    marks(&mut r, dive, |_| true);
    r
}

/// One slice with the track at its depth. See the [module docs](self).
pub fn slice_image(dive: &DiveTelemetry, volume: &TrenchSectorVolume, slice: u32) -> Raster {
    let mut r = slice_raster(volume, slice);
    let h = r.height;
    let z = volume.slice_depth(slice);
    let near = |d: f32| (d - z).abs() <= 0.5 * SLICE_SPACING_M;
    for pair in dive.samples.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        r.line(
            px(h, a.pos[0], a.pos[1]),
            px(h, b.pos[0], b.pos[1]),
            1.0,
            TRACK_DIM,
        );
    }
    for pair in dive.samples.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if near(a.depth) || near(b.depth) {
            r.line(
                px(h, a.pos[0], a.pos[1]),
                px(h, b.pos[0], b.pos[1]),
                2.5,
                depth_colour(volume, z),
            );
        }
    }
    marks(&mut r, dive, near);
    r
}

/// Pings, impacts, recorders, start and end, those at depths `show`
/// accepts.
fn marks(r: &mut Raster, dive: &DiveTelemetry, show: impl Fn(f32) -> bool) {
    let h = r.height;
    for rec in &dive.recorders {
        if show(rec.pos[2]) {
            let p = px(h, rec.pos[0], rec.pos[1]);
            r.ring(p, 6.0, 2.0, RECORDER);
            if rec.recovered_tick.is_some() {
                r.disc(p, 3.5, RECORDER);
            }
        }
    }
    for hit in dive.impacts.iter().filter(|i| show(i.depth)) {
        r.disc(px(h, hit.pos[0], hit.pos[1]), 2.5, IMPACT);
    }
    for ping in dive.pings.iter().filter(|p| show(p.depth)) {
        let p = px(h, ping.pos[0], ping.pos[1]);
        let c = ping_colour(ping.kind);
        match ping.kind {
            PingKind::Tick => r.disc(p, 1.5, c),
            PingKind::Sweep => r.disc(p, 2.5, c),
            PingKind::Pulse => r.ring(p, 5.0, 2.0, c),
        }
    }
    if let Some(first) = dive.samples.first()
        && show(first.depth)
    {
        r.ring(px(h, first.pos[0], first.pos[1]), 7.0, 3.0, START);
    }
    if let Some(last) = dive.samples.last()
        && show(last.depth)
    {
        let c = if dive.outcome == DiveTelemetryOutcome::Lost {
            END_LOST
        } else {
            END_OTHER
        };
        r.ring(px(h, last.pos[0], last.pos[1]), 7.0, 3.0, c);
        r.disc(px(h, last.pos[0], last.pos[1]), 2.0, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::telemetry::{
        ChamberTracker, LostRoomsRule, PingRecord, TrackSample, lost_rooms,
    };

    /// A dive in the test sector: from chamber A's centre 30 m east, then
    /// down 10 m, with a Pulse at the start.
    fn dive() -> DiveTelemetry {
        let s = shared_test_sector();
        let a = s.chambers[0].centre;
        let mut tracker = ChamberTracker::new(Vec::new(), 4.0);
        let samples: Vec<TrackSample> = (0..=40)
            .map(|k| {
                let t = k as f32 / 40.0;
                let pos = [a.x + 30.0 * t, a.y];
                let depth = a.z + 10.0 * t;
                tracker.update(k * 30, [pos[0], pos[1], depth]);
                TrackSample {
                    tick: k * 30,
                    pos,
                    depth,
                    chamber: Some(0),
                }
            })
            .collect();
        let mut d = DiveTelemetry {
            index: 3,
            start_tick: 0,
            end_tick: 1200,
            outcome: DiveTelemetryOutcome::Lost,
            death_cause: None,
            debrief: None,
            sector: SectorRef::Test,
            chambers: Vec::new(),
            sample_every_ticks: 30,
            samples,
            pings: vec![PingRecord {
                tick: 1,
                kind: PingKind::Pulse,
                pos: [a.x, a.y],
                depth: a.z,
                chamber: Some(0),
            }],
            dry_clicks: vec![],
            impacts: vec![],
            recorders: vec![],
            extracted_tick: None,
            visits: tracker.finish(1201),
            chamber_time: vec![],
            passage_ticks: 0,
            creatures: vec![],
            progress: vec![],
            lost_rooms: lost_rooms(&[], &[], &LostRoomsRule::default()),
            thermoclines_m: Vec::new(),
            cues: Vec::new(),
            listener_triggers: Vec::new(),
            resources: None,
        };
        d.derive(&LostRoomsRule::default());
        d
    }

    #[test]
    fn images_of_a_test_sector_dive() {
        let d = dive();
        let sector = sector_volume(&d.sector).expect("test sector");
        let v = sector.volume();
        let images = dive_images(&d, v);
        let names: Vec<&str> = images.iter().map(|(n, _)| n.as_str()).collect();
        // 3040 → 3050 m: slices 8, 9 and 10 (5 m apart from 3000 m).
        assert_eq!(
            names,
            [
                "dive03_overview.png",
                "dive03_slice_08.png",
                "dive03_slice_09.png",
                "dive03_slice_10.png"
            ]
        );
        for (_, r) in &images {
            assert_eq!((r.width, r.height), (v.width(), v.height()));
        }
        // The start ring is drawn, and the track is on the overview.
        let a = shared_test_sector().chambers[0].centre;
        let (x, y) = px(v.height(), a.x + 15.0, a.y);
        let c = images[0].1.get(x as u32, y as u32);
        assert_ne!(c, plan(v).get(x as u32, y as u32), "track drawn: {c:?}");
        let overview = &images[0].1;
        let green = overview.rgb.chunks(3).filter(|p| *p == START).count();
        assert!(green > 20, "start ring: {green} px");
        // Deterministic.
        assert_eq!(dive_images(&d, v), images);
    }
}

//! Headless readability check (P4-07, open questions Q97–Q99): can the
//! player read a chamber with sonar?
//!
//! For each chamber the slice at its centre depth is sampled exactly as the
//! game samples its active window ([`pinger_trench::sample_window`]), cropped
//! to a square around the chamber, and the game's own CPU wave solver
//! ([`WaveGrid::step`], the canonical serial one) runs the game's own pings
//! from the centre: one omni survey ping and
//! [`ReadabilityConfig::sweep_headings`] Sweeps (north, east, south, west by
//! default), each on a fresh field, with
//! the game's ping, material, solver, timing and phosphor tunables
//! ([`ReadabilityAcoustics`], the defaults of `assets/tuning/*.ron`).
//!
//! **The survey ping** is the long-range omni wavelet
//! [`PingSpec::SURVEY`]: the sub's Pulse until Q258 dropped it. The check
//! still fires it, so the sectors a seed generates did not change with
//! Q258; what it measures is no longer something the pilot can do with one
//! ping (open question Q258).
//!
//! **Scale factor: 1.** The check runs on the game's 1 m cells at the game's
//! Courant number; the plan allowed 2 m cells for speed, but a band takes
//! well under a second at 1 m (Q97), and a coarser grid would change what is
//! being measured (wavelengths in cells, wall calibration, dispersion).
//!
//! # What is measured
//!
//! * **The chamber's water** is the water reachable (4-connected) from the
//!   centre within [`ReadabilityConfig::boundary_reach`] chamber radii, plan
//!   view (1.3 by default: the lobes reach 1.25 radii, and a passage's
//!   walls enter only its mouth, 0.3 radii deep). Its **walls** are its
//!   water cells with a solid 4-neighbour: the
//!   cells the phosphor lights as a wall outline (`phosphor_cell`'s "near
//!   wall").
//! * **Coverage**: the share of wall cells that are *lit*: the brightest
//!   envelope any of the pings left there, times the phosphor's `edge_gain`
//!   and the best reflection among the cell's solid 4-neighbours (the
//!   phosphor's wall return), reaches [`ReadabilityConfig::lit_return`].
//!   The envelope is the max of `|p|` over the whole run, so a wall lit only
//!   by a reflection counts, as on the scope.
//! * **Dead zones**: runs of never-lit wall cells (8-connected) at least
//!   [`ReadabilityConfig::dead_zone_arc_m`] long. A run's length is the
//!   summed length of the links between its cells (1 m along an axis,
//!   √2 m on a diagonal; a diagonal link is skipped where an axis path
//!   joins the same two cells) plus one cell.
//! * **Clutter** (survey ping only): over the chamber's water, the energy (`Σ p²`)
//!   that arrives within [`ReadabilityConfig::late_window_m`] of travel after
//!   each cell's direct arrival, over the energy of the direct arrival
//!   itself (the wavelet's support plus [`ReadabilityConfig::direct_slack_m`]
//!   either side of the straight-line arrival time). A chamber that rings
//!   long and loud after the ping scores high.
//!
//! # Determinism
//!
//! No randomness. Each (chamber, ping) run is a pure function of the volume
//! and the config, run with the serial solver; rayon only spreads the runs
//! over threads and `collect` keeps their order, so the result does not
//! depend on the thread count. Energies are summed in `f64` in a fixed order.

use std::collections::VecDeque;
use std::fmt;

use glam::Vec2;
use pinger_acoustics::fdtd::{FdtdParams, WaveGrid};
use pinger_acoustics::gpu::{is_solid, solid_density_min};
use pinger_acoustics::phosphor::PhosphorTuning;
use pinger_acoustics::timing::WaveTiming;
use pinger_acoustics::waveform::{
    PingKind, PingSchedule, PingSpec, PingTuning, RICKER_HALF_WIDTH_SIGMAS, ricker_sigma,
};
use pinger_core::units::CELL_SIZE_M;
use pinger_core::{Cell, CellCoord, MaterialPalette, StableHasher, TrenchPos};
use pinger_trench::{TrenchSectorVolume, sample_window};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::clefts::Cleft;
use crate::config::ReadabilityConfig;
use crate::graph::MacroGraph;
use crate::output::GenError;

/// The game's acoustic tunables the check runs with. The defaults are the
/// shipped `pings.ron`, `materials.ron`, `fdtd.ron`, `wave.ron` and
/// `phosphor.ron` (the game crate's tests pin each to its default).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReadabilityAcoustics {
    /// Ping sources (the Sweep array; the survey ping takes the omni slot).
    pub pings: PingTuning,
    /// Wall reflections, water absorption.
    pub palette: MaterialPalette,
    /// Sponge and wall calibration.
    pub fdtd: FdtdParams,
    /// Courant number (the sound speed itself does not matter here).
    pub timing: WaveTiming,
    /// `edge_gain`: how bright a wall return is on the scope.
    pub phosphor: PhosphorTuning,
}

/// Readability of every chamber of a sector, in chamber order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReadabilityMetrics {
    /// One entry per chamber (empty when the check is disabled).
    pub chambers: Vec<ChamberReadability>,
}

/// Readability of one chamber, seen from its centre.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChamberReadability {
    /// Index into `MacroGraph::chambers`.
    pub chamber: u32,
    /// The depth sampled (the chamber's centre), metres.
    pub depth_m: f32,
    /// Side of the cropped window, cells (1 m).
    pub window_cells: u32,
    /// Water cells of the chamber.
    pub water_cells: u32,
    /// Wall cells of the chamber.
    pub wall_cells: u32,
    /// Share of wall cells lit by any ping.
    pub coverage: f32,
    /// Share lit by the survey ping alone.
    #[serde(alias = "pulse_coverage")]
    pub survey_coverage: f32,
    /// Share lit by the Sweeps alone.
    pub sweep_coverage: f32,
    /// Late over direct energy of the survey ping.
    pub clutter: f32,
    /// Never-lit wall runs at least `dead_zone_arc_m` long.
    pub dead_zones: u32,
    /// The longest never-lit wall run, metres (0: every wall cell lit).
    pub longest_dead_arc_m: f32,
}

/// Which threshold a chamber failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReadabilityFailure {
    /// Too little of the wall lit (`min_coverage`).
    Coverage,
    /// Too much late energy (`max_clutter`).
    Clutter,
    /// Too many dead zones (`max_dead_zones`).
    DeadZones,
}

impl fmt::Display for ReadabilityFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Coverage => "coverage",
            Self::Clutter => "clutter",
            Self::DeadZones => "dead zones",
        })
    }
}

impl ChamberReadability {
    /// The first threshold this chamber fails, in the order coverage,
    /// clutter, dead zones, with the failing value.
    pub fn failure(&self, cfg: &ReadabilityConfig) -> Option<(ReadabilityFailure, f32)> {
        if self.coverage.is_nan() || self.coverage < cfg.min_coverage {
            Some((ReadabilityFailure::Coverage, self.coverage))
        } else if self.clutter.is_nan() || self.clutter > cfg.max_clutter {
            Some((ReadabilityFailure::Clutter, self.clutter))
        } else if self.dead_zones > cfg.max_dead_zones {
            Some((ReadabilityFailure::DeadZones, self.dead_zones as f32))
        } else {
            None
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        for v in [
            self.chamber,
            self.window_cells,
            self.water_cells,
            self.wall_cells,
            self.dead_zones,
        ] {
            h.write_u64(u64::from(v));
        }
        for v in [
            self.depth_m,
            self.coverage,
            self.survey_coverage,
            self.sweep_coverage,
            self.clutter,
            self.longest_dead_arc_m,
        ] {
            h.write_f32(v);
        }
    }
}

impl ReadabilityMetrics {
    /// Feed every number into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.chambers.len() as u64);
        for c in &self.chambers {
            c.hash_into(h);
        }
    }
}

/// Reject the sector if any chamber falls outside the thresholds: the first
/// failing chamber (in chamber order) and its first failing metric.
pub fn check(cfg: &ReadabilityConfig, metrics: &ReadabilityMetrics) -> Result<(), GenError> {
    for c in &metrics.chambers {
        if let Some((metric, value)) = c.failure(cfg) {
            return Err(GenError::Unreadable {
                chamber: c.chamber as usize,
                metric,
                value,
            });
        }
    }
    Ok(())
}

/// Measure every chamber (empty when `cfg.enabled` is off). Rayon over the
/// (chamber, ping) runs; the result does not depend on the thread count.
pub fn measure(
    cfg: &ReadabilityConfig,
    acoustics: &ReadabilityAcoustics,
    graph: &MacroGraph,
    clefts: &[Cleft],
    volume: &TrenchSectorVolume,
) -> ReadabilityMetrics {
    if !cfg.enabled {
        return ReadabilityMetrics::default();
    }
    let windows: Vec<ChamberWindow> = (0..graph.chambers.len())
        .into_par_iter()
        .map(|i| ChamberWindow::new(i, graph, clefts, cfg, acoustics, volume))
        .collect();
    let shots = shots(cfg);
    let jobs: Vec<(usize, Shot)> = (0..windows.len())
        .flat_map(|w| shots.iter().map(move |s| (w, *s)))
        .collect();
    let runs: Vec<PingRun> = jobs
        .par_iter()
        .map(|(w, shot)| windows[*w].run(*shot, cfg, acoustics))
        .collect();
    let chambers = windows
        .iter()
        .zip(runs.chunks(shots.len()))
        .map(|(w, runs)| w.evaluate(runs, cfg, acoustics).metrics)
        .collect();
    ReadabilityMetrics { chambers }
}

/// What a wall cell of [`ChamberView`] shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallState {
    /// Not a wall cell of the chamber.
    None,
    /// Lit by some ping.
    Lit,
    /// Never lit, in a run shorter than `dead_zone_arc_m`.
    Unlit,
    /// Never lit, in a dead zone.
    Dead,
}

/// One chamber's check in full, for images (`trenchgen --out`). Arrays are
/// `n × n` in logical row-major order (`y` outer, north up = growing `y`),
/// world cell `origin + (x, y)`.
#[derive(Debug, Clone)]
pub struct ChamberView {
    /// The metrics, as [`measure`] reports them.
    pub metrics: ChamberReadability,
    /// Window side, cells.
    pub n: u32,
    /// World cell of logical (0, 0).
    pub origin: CellCoord,
    /// The sampled slice.
    pub cells: Vec<Cell>,
    /// Brightest envelope of any ping.
    pub envelope: Vec<f32>,
    /// The chamber's water.
    pub water: Vec<bool>,
    /// Wall cells and whether they were lit.
    pub walls: Vec<WallState>,
    /// Where the pings were fired, logical cell.
    pub source: (u32, u32),
}

/// Run the check on one chamber and keep everything (slow path for images).
///
/// # Panics
/// If `chamber` is not a chamber of `graph`.
pub fn chamber_view(
    cfg: &ReadabilityConfig,
    acoustics: &ReadabilityAcoustics,
    graph: &MacroGraph,
    clefts: &[Cleft],
    volume: &TrenchSectorVolume,
    chamber: usize,
) -> ChamberView {
    let w = ChamberWindow::new(chamber, graph, clefts, cfg, acoustics, volume);
    let runs: Vec<PingRun> = shots(cfg)
        .par_iter()
        .map(|s| w.run(*s, cfg, acoustics))
        .collect();
    let eval = w.evaluate(&runs, cfg, acoustics);
    let len = w.solid.len();
    let mut envelope = vec![0.0f32; len];
    for r in &runs {
        for (l, e) in envelope.iter_mut().enumerate() {
            *e = e.max(r.envelope[w.storage[l]]);
        }
    }
    let mut water = vec![false; len];
    for &l in &w.region {
        water[l as usize] = true;
    }
    let mut walls = vec![WallState::None; len];
    for (k, &r) in w.walls.iter().enumerate() {
        walls[w.region[r as usize] as usize] = eval.wall_states[k];
    }
    ChamberView {
        metrics: eval.metrics,
        n: w.n,
        origin: w.origin,
        cells: w.storage.iter().map(|&s| w.cells[s]).collect(),
        envelope,
        water,
        walls,
        source: w.source_cell,
    }
}

/// One ping of the check.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shot {
    kind: ShotKind,
    heading: Vec2,
}

/// What a shot fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShotKind {
    /// The omni survey wavelet ([`PingSpec::SURVEY`]).
    Survey,
    /// The sub's Sweep.
    Sweep,
}

/// The survey ping, then the Sweeps clockwise from north.
fn shots(cfg: &ReadabilityConfig) -> Vec<Shot> {
    let mut v = vec![Shot {
        kind: ShotKind::Survey,
        heading: Vec2::Y,
    }];
    let k = cfg.sweep_headings;
    v.extend((0..k).map(|i| {
        let a = std::f32::consts::TAU * i as f32 / k as f32;
        Shot {
            kind: ShotKind::Sweep,
            // Exact axes where a heading falls on one (the default four).
            heading: match (4 * i) % k {
                0 => [Vec2::Y, Vec2::X, Vec2::NEG_Y, Vec2::NEG_X][(4 * i / k) as usize % 4],
                _ => Vec2::new(a.sin(), a.cos()),
            },
        }
    }));
    v
}

/// Output of one ping run.
struct PingRun {
    kind: ShotKind,
    /// Envelope over the whole run, storage order.
    envelope: Vec<f32>,
    /// Survey ping only: direct and late energy over the chamber's water.
    direct: f64,
    late: f64,
}

struct Evaluation {
    metrics: ChamberReadability,
    /// Per wall cell (order of `ChamberWindow::walls`).
    wall_states: Vec<WallState>,
}

/// A chamber's cropped window and the cells the metrics look at.
struct ChamberWindow {
    chamber: usize,
    depth_m: f32,
    n: u32,
    origin: CellCoord,
    /// The sampled slice, toroidal order (as the solver stores it).
    cells: Vec<Cell>,
    /// Logical index → storage index.
    storage: Vec<usize>,
    /// Logical: solid per the solver's rule.
    solid: Vec<bool>,
    /// Where the pings are fired, metres, and its logical cell.
    source: Vec2,
    source_cell: (u32, u32),
    /// The chamber's water, logical indices in row-major order.
    region: Vec<u32>,
    /// Straight-line distance from the source per region cell, metres.
    distance_m: Vec<f32>,
    /// Indices into `region` of the wall cells, in order.
    walls: Vec<u32>,
    /// Best reflection among each wall cell's solid 4-neighbours.
    wall_reflection: Vec<f32>,
}

impl ChamberWindow {
    fn new(
        index: usize,
        graph: &MacroGraph,
        clefts: &[Cleft],
        cfg: &ReadabilityConfig,
        acoustics: &ReadabilityAcoustics,
        volume: &TrenchSectorVolume,
    ) -> Self {
        let (fdtd, palette) = (&acoustics.fdtd, &acoustics.palette);
        let chamber = &graph.chambers[index];
        let reach_m = cfg.boundary_reach * chamber.radius_m;
        let half = ((reach_m + cfg.window_margin_m) / CELL_SIZE_M).ceil() as i32
            + fdtd.sponge_width as i32
            + 1;
        let n = (2 * half).max(8) as u32;
        let centre = Vec2::new(chamber.centre.x, chamber.centre.y);
        let c0 = CellCoord::from_world(centre);
        let origin = CellCoord::new(c0.0.x - half, c0.0.y - half);
        let cells = sample_window(volume, origin, n, chamber.centre.z);
        let nu = n as usize;
        let storage: Vec<usize> = (0..nu * nu)
            .map(|l| {
                let (x, y) = ((l % nu) as i32, (l / nu) as i32);
                CellCoord::new(origin.0.x + x, origin.0.y + y).toroidal_index(n)
            })
            .collect();
        let solid_min = solid_density_min();
        let solid: Vec<bool> = storage
            .iter()
            .map(|&s| is_solid(cells[s], solid_min))
            .collect();
        let at = |x: i32, y: i32| y as usize * nu + x as usize;
        let cell_centre = |x: i32, y: i32| {
            Vec2::new((origin.0.x + x) as f32 + 0.5, (origin.0.y + y) as f32 + 0.5) * CELL_SIZE_M
        };
        // A cleft is dark on purpose (Q353): it is no part of the room's outline.
        let inside = |x: i32, y: i32| {
            let p = cell_centre(x, y);
            p.distance(centre) <= reach_m
                && !clefts
                    .iter()
                    .any(|c| c.holds(TrenchPos::new(p.x, p.y, chamber.centre.z)))
        };
        // The source: the centre cell, or the nearest water cell within the
        // chamber's protected core if carving left the centre solid.
        let (mut sx, mut sy) = (half, half);
        if solid[at(sx, sy)] {
            let max_r = (0.5 * chamber.radius_m / CELL_SIZE_M).ceil() as i32;
            let found = (1..=max_r).find_map(|r| {
                let mut best: Option<(i32, i32, i32)> = None;
                for y in half - r..=half + r {
                    for x in half - r..=half + r {
                        let d2 = (x - half).pow(2) + (y - half).pow(2);
                        if d2 <= r * r && !solid[at(x, y)] && best.is_none_or(|b| d2 < b.2) {
                            best = Some((x, y, d2));
                        }
                    }
                }
                best
            });
            if let Some((x, y, _)) = found {
                (sx, sy) = (x, y);
            }
        }
        let source = if (sx, sy) == (half, half) {
            centre
        } else {
            cell_centre(sx, sy)
        };
        // Flood the chamber's water from the source.
        let mut in_region = vec![false; nu * nu];
        let mut queue = VecDeque::new();
        if !solid[at(sx, sy)] {
            in_region[at(sx, sy)] = true;
            queue.push_back((sx, sy));
        }
        while let Some((x, y)) = queue.pop_front() {
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (a, b) = (x + dx, y + dy);
                if a < 1 || b < 1 || a >= n as i32 - 1 || b >= n as i32 - 1 {
                    continue;
                }
                let i = at(a, b);
                if !in_region[i] && !solid[i] && inside(a, b) {
                    in_region[i] = true;
                    queue.push_back((a, b));
                }
            }
        }
        let mut region = Vec::new();
        let mut distance_m = Vec::new();
        let mut walls = Vec::new();
        let mut wall_reflection = Vec::new();
        for y in 0..n as i32 {
            for x in 0..n as i32 {
                if !in_region[at(x, y)] {
                    continue;
                }
                let k = region.len() as u32;
                region.push(at(x, y) as u32);
                distance_m.push(cell_centre(x, y).distance(source));
                let mut best: Option<f32> = None;
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let j = at(x + dx, y + dy);
                    if solid[j] {
                        let r = cells[storage[j]]
                            .material_id()
                            .map_or(0.0, |m| palette.get(m).reflection);
                        best = Some(best.map_or(r, |b: f32| b.max(r)));
                    }
                }
                if let Some(r) = best {
                    walls.push(k);
                    wall_reflection.push(r);
                }
            }
        }
        Self {
            chamber: index,
            depth_m: chamber.centre.z,
            n,
            origin,
            cells,
            storage,
            solid,
            source,
            source_cell: (sx as u32, sy as u32),
            region,
            distance_m,
            walls,
            wall_reflection,
        }
    }

    /// Fire one ping from the source on a fresh field and run it out.
    fn run(&self, shot: Shot, cfg: &ReadabilityConfig, ac: &ReadabilityAcoustics) -> PingRun {
        let timing = ac.timing;
        let n = self.n;
        let mut grid = WaveGrid::with_world(n, self.origin, &ac.palette, ac.fdtd, &|c| {
            self.cells[c.toroidal_index(n)]
        });
        let ping = match shot.kind {
            ShotKind::Survey => PingSchedule::new(
                &ac.pings.with_omni(PingSpec::SURVEY),
                PingKind::Tick,
                self.source,
                shot.heading,
                0,
            ),
            ShotKind::Sweep => {
                PingSchedule::new(&ac.pings, PingKind::Sweep, self.source, shot.heading, 0)
            }
        };
        let samples = ping.samples(&timing);
        // Metres the front travels per substep.
        let per_step = f64::from(timing.courant * CELL_SIZE_M);
        let centre = ping.centre_substep(&timing);
        let far = f64::from(self.distance_m.iter().fold(0.0f32, |a, &d| a.max(d)));
        let clutter = shot.kind == ShotKind::Survey;
        let half_direct = RICKER_HALF_WIDTH_SIGMAS
            * ricker_sigma(f64::from(ping.spec().f_peak(&timing)))
            + f64::from(cfg.direct_slack_m) / per_step;
        let late_steps = f64::from(cfg.late_window_m) / per_step;
        let mut tail = f64::from(cfg.listen_m) / per_step;
        if clutter {
            tail = tail.max(half_direct + late_steps);
        }
        let end = ((centre + far / per_step + tail).ceil() as u64).max(samples.len() as u64);
        // Per region cell: last substep of the direct arrival, last of the late window.
        let windows: Vec<(u64, u64)> = if clutter {
            self.distance_m
                .iter()
                .map(|&d| {
                    let arrive = centre + f64::from(d) / per_step + half_direct;
                    let a = arrive.floor().max(0.0);
                    (a as u64, (arrive + late_steps).floor().max(a) as u64)
                })
                .collect()
        } else {
            Vec::new()
        };
        let (mut direct, mut late) = (0.0f64, 0.0f64);
        for s in 0..end {
            let emitters = samples.get(s as usize).map_or(&[][..], |(_, e)| &e[..]);
            grid.step(&timing, emitters);
            if clutter {
                let p = grid.p();
                for (k, &l) in self.region.iter().enumerate() {
                    let (d_end, l_end) = windows[k];
                    if s > l_end {
                        continue;
                    }
                    let v = f64::from(p[self.storage[l as usize]]);
                    if s <= d_end {
                        direct += v * v;
                    } else {
                        late += v * v;
                    }
                }
            }
        }
        PingRun {
            kind: shot.kind,
            envelope: grid.envelope().to_vec(),
            direct,
            late,
        }
    }

    fn evaluate(
        &self,
        runs: &[PingRun],
        cfg: &ReadabilityConfig,
        ac: &ReadabilityAcoustics,
    ) -> Evaluation {
        let gain = ac.phosphor.edge_gain;
        let lit_by = |kinds: &[ShotKind]| -> Vec<bool> {
            self.walls
                .iter()
                .zip(&self.wall_reflection)
                .map(|(&k, &r)| {
                    let s = self.storage[self.region[k as usize] as usize];
                    let env = runs
                        .iter()
                        .filter(|run| kinds.contains(&run.kind))
                        .fold(0.0f32, |a, run| a.max(run.envelope[s]));
                    env * gain * r >= cfg.lit_return
                })
                .collect()
        };
        let lit = lit_by(&[ShotKind::Survey, ShotKind::Sweep]);
        let share = |v: &[bool]| {
            if v.is_empty() {
                0.0
            } else {
                v.iter().filter(|&&b| b).count() as f32 / v.len() as f32
            }
        };
        let survey = runs.iter().find(|r| r.kind == ShotKind::Survey);
        let clutter = survey.map_or(0.0, |p| {
            if p.direct > 0.0 {
                (p.late / p.direct) as f32
            } else {
                f32::INFINITY
            }
        });
        let (wall_states, dead_zones, longest) = self.dead_zones(&lit, cfg.dead_zone_arc_m);
        Evaluation {
            metrics: ChamberReadability {
                chamber: self.chamber as u32,
                depth_m: self.depth_m,
                window_cells: self.n,
                water_cells: self.region.len() as u32,
                wall_cells: self.walls.len() as u32,
                coverage: share(&lit),
                survey_coverage: share(&lit_by(&[ShotKind::Survey])),
                sweep_coverage: share(&lit_by(&[ShotKind::Sweep])),
                clutter,
                dead_zones,
                longest_dead_arc_m: longest,
            },
            wall_states,
        }
    }

    /// Group the unlit wall cells into 8-connected runs; measure each.
    fn dead_zones(&self, lit: &[bool], arc_m: f32) -> (Vec<WallState>, u32, f32) {
        let nu = self.n as usize;
        // Logical index → wall number, for unlit wall cells only.
        let mut unlit = vec![u32::MAX; nu * nu];
        for (w, &k) in self.walls.iter().enumerate() {
            if !lit[w] {
                unlit[self.region[k as usize] as usize] = w as u32;
            }
        }
        let is_unlit = |x: usize, y: usize| unlit[y * nu + x] != u32::MAX;
        let mut states: Vec<WallState> = lit
            .iter()
            .map(|&l| if l { WallState::Lit } else { WallState::Unlit })
            .collect();
        let mut seen = vec![false; self.walls.len()];
        let (mut count, mut longest) = (0u32, 0.0f32);
        for start in 0..self.walls.len() {
            if lit[start] || seen[start] {
                continue;
            }
            seen[start] = true;
            let mut members = vec![start];
            let mut next = 0;
            let mut length = CELL_SIZE_M;
            while next < members.len() {
                let l = self.region[self.walls[members[next]] as usize] as usize;
                next += 1;
                let (x, y) = (l % nu, l / nu);
                for (dx, dy) in [
                    (-1i32, -1i32),
                    (0, -1),
                    (1, -1),
                    (-1, 0),
                    (1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ] {
                    // Wall cells never touch the window edge (the region stays
                    // one cell inside it), so the neighbours exist.
                    let (a, b) = ((x as i32 + dx) as usize, (y as i32 + dy) as usize);
                    let w = unlit[b * nu + a];
                    if w == u32::MAX {
                        continue;
                    }
                    // Each link once: from the cell with the smaller index.
                    let counted = (b * nu + a) > l;
                    if counted {
                        if dx == 0 || dy == 0 {
                            length += CELL_SIZE_M;
                        } else if !is_unlit(a, y) && !is_unlit(x, b) {
                            length += std::f32::consts::SQRT_2 * CELL_SIZE_M;
                        }
                    }
                    if !seen[w as usize] {
                        seen[w as usize] = true;
                        members.push(w as usize);
                    }
                }
            }
            longest = longest.max(length);
            if length >= arc_m {
                count += 1;
                for m in members {
                    states[m] = WallState::Dead;
                }
            }
        }
        (states, count, longest)
    }
}

#[cfg(test)]
mod tests;

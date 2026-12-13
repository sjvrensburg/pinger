//! The acoustic material pass (P4-04): silt floors, vent faults and metal
//! wreckage on the carved walls. Everything else stays rock.
//!
//! # Surface cells
//! Only **surface cells** change: stored cells with some density
//! (`density > 0`) that have a 6-neighbour (x, y or slice) that is not fully
//! solid. That is the wall ramp plus the first fully solid layer behind it,
//! which is what slice interpolation reads a wall's material from (the densest
//! of two slices wins, `pinger_trench::lerp_cell`). The interior of the rock
//! stays rock. A surface cell's outward normal is minus its density gradient
//! (central differences over the stored cells: 1 m across, 5 m between
//! slices); a cell whose gradient is zero keeps its rock.
//!
//! * **Silt** goes on floors: the surface faces up (rock below) and tilts at
//!   most `silt_max_slope_deg` from horizontal.
//! * **Vents** go on walls (tilted at least `vent_min_slope_deg`) within
//!   `fault_half_width_m` (horizontally) of one of 1–2 **fault lines**: plan-view
//!   curves through a random point near a non-entry chamber's centre, at a
//!   random heading, wandering sideways by up to `fault_wander_m` with 1D
//!   gradient noise. A fault is a vertical curtain: it marks every wall it
//!   crosses at every depth. No vent is ever painted inside the
//!   [`EntryZone`], the box every cell of the spawn chamber's carving lies in.
//! * **Metal** is painted later, by [`paint_wrecks`], around the wreckage
//!   sites that placement (P4-06) puts beside each recorder: small clusters of
//!   surface cells within a piece's radius horizontally and one slice spacing
//!   vertically. No new rock is added, so carving's clearance and
//!   reachability still hold.
//!
//! [`MaterialMetrics`] counts surface cells per material; [`check_proportions`]
//! rejects a seed whose fractions leave the configured ranges.
//!
//! # Determinism
//! The fault lines come from the stage's `ChaCha8Rng`, drawn serially. The
//! slices are classified on rayon, each a pure function of the decoded volume
//! and its index, and the changes are applied in slice order.

use glam::{Vec2, Vec3};
use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M};
use pinger_core::{Cell, MaterialId, Seed, TrenchPos};
use pinger_trench::{TrenchSectorVolume, WALL_RAMP_M};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::config::{GenConfig, MaterialConfig};
use crate::graph::{Draw, MacroGraph};
use crate::noise::GradientNoise;
use crate::output::GenError;

/// Surface cells per material, and the fault lines that placed the vents.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialMetrics {
    /// Surface cells (see the [module docs](self)).
    pub surface_cells: u64,
    /// Surface cells that are silt.
    pub silt_cells: u64,
    /// Surface cells that are vents.
    pub vent_cells: u64,
    /// Surface cells that are metal (wreckage).
    pub metal_cells: u64,
    /// Fault lines drawn.
    pub fault_lines: u32,
}

impl MaterialMetrics {
    /// Surface cells that stayed rock.
    pub fn rock_cells(&self) -> u64 {
        self.surface_cells - self.silt_cells - self.vent_cells - self.metal_cells
    }

    /// `cells` as a fraction of the surface cells.
    pub fn fraction(&self, cells: u64) -> f32 {
        if self.surface_cells == 0 {
            0.0
        } else {
            (cells as f64 / self.surface_cells as f64) as f32
        }
    }

    fn count(&mut self, id: MaterialId, delta: i64) {
        let slot = match id {
            MaterialId::Silt => &mut self.silt_cells,
            MaterialId::Vent => &mut self.vent_cells,
            MaterialId::Metal => &mut self.metal_cells,
            _ => return,
        };
        *slot = slot.saturating_add_signed(delta);
    }
}

/// A box around the spawn (entry) chamber that holds every cell its carving
/// can have touched: its ellipsoid and lobes (`lobe_reach` radii), sheared by
/// `lean_m + bend_m`, warped by `warp_m`, moved by the noise, plus the wall
/// ramp and `spawn_vent_margin_m`. No vent is painted inside it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EntryZone {
    /// The entry chamber's centre (plan view), metres.
    pub centre: Vec2,
    /// Horizontal reach, metres.
    pub radius_m: f32,
    /// Shallowest depth, metres.
    pub top_m: f32,
    /// Deepest depth, metres.
    pub bottom_m: f32,
}

impl EntryZone {
    /// The zone of `graph`'s entry chamber.
    pub fn of(cfg: &GenConfig, graph: &MacroGraph) -> Self {
        let c = &cfg.carve;
        let e = &graph.chambers[graph.entry];
        let reach = c.noise_bound_m() + WALL_RAMP_M + cfg.materials.spawn_vent_margin_m;
        Self {
            centre: e.centre.xy(),
            radius_m: e.radius_m * c.lobe_reach + c.lean_m + c.bend_m + c.warp_m + reach,
            top_m: e.top_m() - reach,
            bottom_m: e.bottom_m() + reach,
        }
    }

    /// Whether `p` lies inside.
    pub fn contains(&self, p: TrenchPos) -> bool {
        (self.top_m..=self.bottom_m).contains(&p.z)
            && p.xy().distance_squared(self.centre) <= self.radius_m * self.radius_m
    }
}

/// A fault line in plan view: a polyline, sampled every half width.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaultLine {
    /// The chamber it was anchored on.
    pub anchor_chamber: usize,
    /// Points along it (x, y), metres.
    pub points: Vec<Vec2>,
}

/// The vents' fault lines, for dumps and tests.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Faults {
    /// One per fault.
    pub lines: Vec<FaultLine>,
    /// Half width of the band of vents along each, metres.
    pub half_width_m: f32,
}

/// Paint silt and vents onto `volume`'s surface cells (see the
/// [module docs](self)). Returns the counts and the fault lines; the caller
/// adds wreckage ([`paint_wrecks`]) and then checks the proportions
/// ([`check_proportions`]).
pub fn paint_materials(
    seed: Seed,
    cfg: &GenConfig,
    graph: &MacroGraph,
    volume: &mut TrenchSectorVolume,
) -> (MaterialMetrics, Faults) {
    let m = &cfg.materials;
    let zone = EntryZone::of(cfg, graph);
    let faults = draw_faults(seed, m, graph, &zone, volume.width(), volume.height());
    let mask = fault_mask(&faults, volume.width(), volume.height());
    let rules = SurfaceRules {
        silt_nz: m.silt_max_slope_deg.to_radians().cos(),
        vent_nz: m.vent_min_slope_deg.to_radians().cos(),
        vent_mask: &mask,
        no_vents: zone,
    };
    let mut metrics = paint_surface(volume, &rules);
    metrics.fault_lines = faults.lines.len() as u32;
    (metrics, faults)
}

/// What [`paint_surface`] paints where.
struct SurfaceRules<'a> {
    /// Silt where the normal's downward component is at least this.
    silt_nz: f32,
    /// Vents where its vertical component is at most this (in magnitude) ...
    vent_nz: f32,
    /// ... on a plan-view cell of the fault mask ...
    vent_mask: &'a [bool],
    /// ... outside this zone.
    no_vents: EntryZone,
}

/// Classify every surface cell (rayon over slices) and paint silt and vents.
fn paint_surface(volume: &mut TrenchSectorVolume, rules: &SurfaceRules) -> MaterialMetrics {
    let dense = Dense::decode(volume);
    let per_slice: Vec<(u64, Vec<(u32, MaterialId)>)> = (0..dense.n)
        .into_par_iter()
        .map(|s| {
            let z = volume.slice_depth(s);
            let mut surface = 0u64;
            let mut changes = Vec::new();
            for y in 0..dense.h {
                for x in 0..dense.w {
                    let Some(g) = dense.surface_gradient(x, y, s) else {
                        continue;
                    };
                    surface += 1;
                    let len = g.length();
                    if len <= 0.0 {
                        continue;
                    }
                    // The gradient points into rock: +z means rock below (a floor).
                    let nz = g.z / len;
                    let i = y * dense.w + x;
                    if nz >= rules.silt_nz {
                        changes.push((i, MaterialId::Silt));
                    } else if nz.abs() <= rules.vent_nz && rules.vent_mask[i as usize] {
                        let at = TrenchPos::new(x as f32 + 0.5, y as f32 + 0.5, z);
                        if !rules.no_vents.contains(at) {
                            changes.push((i, MaterialId::Vent));
                        }
                    }
                }
            }
            (surface, changes)
        })
        .collect();

    let mut metrics = MaterialMetrics::default();
    for (s, (surface, changes)) in per_slice.into_iter().enumerate() {
        metrics.surface_cells += surface;
        for (i, id) in changes {
            let (x, y) = ((i % dense.w) as i32, (i / dense.w) as i32);
            let cell = dense.get(x, y, s as i32);
            set_material(volume, x, y, s as i32, cell, id);
            metrics.count(id, 1);
        }
    }
    metrics
}

/// A cluster of metal debris (P4-06 places it beside a recorder).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wreck {
    /// Index into `Placements::recorders` of the recorder it lies beside.
    pub recorder: usize,
    /// Debris pieces: a point on the rock surface and the radius painted.
    pub pieces: Vec<WreckPiece>,
}

/// One debris piece of a [`Wreck`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WreckPiece {
    /// Where it lies (on the floor), metres.
    pub at: TrenchPos,
    /// Surface cells within this horizontal distance (and one slice spacing
    /// vertically) become metal, metres.
    pub radius_m: f32,
}

/// Paint every surface cell within a wreck piece's radius metal, updating
/// `metrics`. Returns the cells painted.
pub fn paint_wrecks(
    volume: &mut TrenchSectorVolume,
    wrecks: &[Wreck],
    metrics: &mut MaterialMetrics,
) -> u64 {
    let mut painted = 0;
    for piece in wrecks.iter().flat_map(|w| &w.pieces) {
        let r = piece.radius_m;
        // Within one slice spacing vertically, so the cluster always reaches
        // the slices on both sides of the surface it lies on.
        let dz = SLICE_SPACING_M;
        let s0 = ((piece.at.z - dz - volume.z_origin()) / SLICE_SPACING_M).floor() as i32;
        let s1 = ((piece.at.z + dz - volume.z_origin()) / SLICE_SPACING_M).ceil() as i32;
        let (x0, x1) = (
            (piece.at.x - r).floor() as i32,
            (piece.at.x + r).ceil() as i32,
        );
        let (y0, y1) = (
            (piece.at.y - r).floor() as i32,
            (piece.at.y + r).ceil() as i32,
        );
        for s in s0.max(0)..=s1.min(volume.slice_count() as i32 - 1) {
            let z = volume.slice_depth(s as u32);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (ox, oy) = (x as f32 + 0.5 - piece.at.x, y as f32 + 0.5 - piece.at.y);
                    if ox * ox + oy * oy > r * r
                        || (z - piece.at.z).abs() > dz
                        || !volume.contains(x, y, s)
                        || !is_surface(volume, x, y, s)
                    {
                        continue;
                    }
                    let cell = volume.get(x, y, s);
                    let old = cell.material_id().unwrap_or(MaterialId::Rock);
                    if old == MaterialId::Metal {
                        continue;
                    }
                    set_material(volume, x, y, s, cell, MaterialId::Metal);
                    metrics.count(old, -1);
                    metrics.count(MaterialId::Metal, 1);
                    painted += 1;
                }
            }
        }
    }
    painted
}

/// Reject a sector whose material fractions leave the configured ranges.
pub fn check_proportions(m: &MaterialConfig, metrics: &MaterialMetrics) -> Result<(), GenError> {
    for (material, cells, range) in [
        ("silt", metrics.silt_cells, m.silt_fraction),
        ("vent", metrics.vent_cells, m.vent_fraction),
        ("metal", metrics.metal_cells, m.metal_fraction),
        ("rock", metrics.rock_cells(), m.rock_fraction),
    ] {
        let fraction = metrics.fraction(cells);
        if !range.contains(fraction) {
            return Err(GenError::MaterialProportion {
                material: material.to_string(),
                fraction,
            });
        }
    }
    Ok(())
}

/// Whether the stored cell (x, y, slice) is a surface cell.
pub fn is_surface(volume: &TrenchSectorVolume, x: i32, y: i32, s: i32) -> bool {
    volume.get(x, y, s).density > 0
        && NEIGHBOURS
            .iter()
            .any(|&(dx, dy, ds)| volume.get(x + dx, y + dy, s + ds).density < 255)
}

const NEIGHBOURS: [(i32, i32, i32); 6] = [
    (1, 0, 0),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
    (0, 0, 1),
    (0, 0, -1),
];

fn set_material(
    volume: &mut TrenchSectorVolume,
    x: i32,
    y: i32,
    s: i32,
    cell: Cell,
    id: MaterialId,
) {
    let painted = Cell {
        material: id as u8,
        density: cell.density,
    };
    volume
        .set(x, y, s, painted)
        .expect("painted cells come from inside the volume");
}

/// Draw the fault lines: each through a point near a chamber that lies
/// outside the entry zone (any non-entry chamber if none does).
fn draw_faults(
    seed: Seed,
    m: &MaterialConfig,
    graph: &MacroGraph,
    zone: &EntryZone,
    width: u32,
    height: u32,
) -> Faults {
    let mut draw = Draw::new(seed);
    let outside: Vec<usize> = (0..graph.chambers.len())
        .filter(|&i| i != graph.entry && !zone.contains(graph.chambers[i].centre))
        .collect();
    let anchors: Vec<usize> = if outside.is_empty() {
        (0..graph.chambers.len())
            .filter(|&i| i != graph.entry)
            .collect()
    } else {
        outside
    };
    let count = draw.count(m.fault_lines);
    let mut lines = Vec::new();
    if anchors.is_empty() {
        return Faults {
            lines,
            half_width_m: m.fault_half_width_m,
        };
    }
    let reach = Vec2::new(width as f32, height as f32).length() * CELL_SIZE_M;
    let step = m.fault_half_width_m;
    for _ in 0..count {
        let anchor_chamber = anchors[draw.index(anchors.len())];
        let c = &graph.chambers[anchor_chamber];
        let anchor =
            c.centre.xy() + draw.direction() * (m.fault_anchor_offset * c.radius_m * draw.unit());
        let heading = draw.direction();
        let across = heading.perp();
        let noise = GradientNoise::new(&mut draw);
        let phase = Vec2::new(draw.unit(), draw.unit()) * 256.0;
        let n = (reach / step).ceil() as i32;
        let points = (-n..=n)
            .map(|k| {
                let t = k as f32 * step;
                let wander =
                    noise.sample(Vec3::new(t / m.fault_wavelength_m + phase.x, phase.y, 0.5));
                anchor + heading * t + across * (m.fault_wander_m * wander)
            })
            .collect();
        lines.push(FaultLine {
            anchor_chamber,
            points,
        });
    }
    Faults {
        lines,
        half_width_m: m.fault_half_width_m,
    }
}

/// Per plan-view cell: within the half width of a fault line's points.
/// Points are a half width apart, so the band is continuous.
fn fault_mask(faults: &Faults, width: u32, height: u32) -> Vec<bool> {
    let (w, h) = (width as i32, height as i32);
    let mut mask = vec![false; (width * height) as usize];
    let r = faults.half_width_m;
    for p in faults.lines.iter().flat_map(|l| &l.points) {
        let (x0, x1) = ((p.x - r).floor() as i32, (p.x + r).ceil() as i32);
        let (y0, y1) = ((p.y - r).floor() as i32, (p.y + r).ceil() as i32);
        for y in y0.max(0)..=y1.min(h - 1) {
            for x in x0.max(0)..=x1.min(w - 1) {
                let c = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                if c.distance_squared(*p) <= r * r {
                    mask[(y * w + x) as usize] = true;
                }
            }
        }
    }
    mask
}

/// The volume decoded into one dense array, slice-major.
struct Dense {
    w: u32,
    h: u32,
    n: u32,
    cells: Vec<Cell>,
}

impl Dense {
    fn decode(volume: &TrenchSectorVolume) -> Self {
        let (w, h, n) = (volume.width(), volume.height(), volume.slice_count());
        let mut cells = vec![TrenchSectorVolume::OUTSIDE; (w * h * n) as usize];
        for (r, row) in cells.chunks_mut(w as usize).enumerate() {
            let (y, s) = (r as u32 % h, r as u32 / h);
            volume.read_row(0, y as i32, s as i32, row);
        }
        Self { w, h, n, cells }
    }

    fn get(&self, x: i32, y: i32, s: i32) -> Cell {
        if x < 0 || y < 0 || s < 0 || x >= self.w as i32 || y >= self.h as i32 || s >= self.n as i32
        {
            return TrenchSectorVolume::OUTSIDE;
        }
        self.cells[((s as u32 * self.h + y as u32) * self.w + x as u32) as usize]
    }

    /// The density gradient (1/m, pointing into rock) of a surface cell,
    /// `None` for any other cell.
    fn surface_gradient(&self, x: u32, y: u32, s: u32) -> Option<Vec3> {
        let (x, y, s) = (x as i32, y as i32, s as i32);
        if self.get(x, y, s).density == 0 {
            return None;
        }
        let d = |dx: i32, dy: i32, ds: i32| self.get(x + dx, y + dy, s + ds).density;
        if NEIGHBOURS.iter().all(|&(dx, dy, ds)| d(dx, dy, ds) == 255) {
            return None;
        }
        let f = |dx: i32, dy: i32, ds: i32| f32::from(d(dx, dy, ds)) / 255.0;
        Some(Vec3::new(
            (f(1, 0, 0) - f(-1, 0, 0)) / (2.0 * CELL_SIZE_M),
            (f(0, 1, 0) - f(0, -1, 0)) / (2.0 * CELL_SIZE_M),
            (f(0, 0, 1) - f(0, 0, -1)) / (2.0 * SLICE_SPACING_M),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat floor at depth 3020 m with a vertical wall at x = 20.
    fn floor_and_wall() -> TrenchSectorVolume {
        let mut v = TrenchSectorVolume::solid(40, 40, 10, 3000.0);
        for s in 0..10 {
            let z = v.slice_depth(s);
            for y in 0..40 {
                for x in 0..40 {
                    // Signed distance into rock: below the floor, or east of the wall.
                    let d = (z - 3020.0).max(x as f32 + 0.5 - 20.0);
                    v.set(
                        x,
                        y,
                        s as i32,
                        pinger_trench::wall_cell(MaterialId::Rock, d),
                    )
                    .expect("inside");
                }
            }
        }
        v
    }

    #[test]
    fn floors_get_silt_and_faulted_walls_get_vents() {
        let mut v = floor_and_wall();
        let dense = Dense::decode(&v);
        // Deep rock and open water are not surface cells.
        assert!(dense.surface_gradient(5, 5, 9).is_none());
        assert!(dense.surface_gradient(5, 5, 0).is_none());
        // The floor's surface cells point down into rock.
        let g = dense
            .surface_gradient(5, 5, 4)
            .expect("floor surface at 3020 m");
        assert!(g.z > 0.0 && g.x.abs() < 1e-6, "{g:?}");
        // The wall's point east.
        let g = dense.surface_gradient(20, 5, 1).expect("wall surface");
        assert!(g.x > 0.0 && g.z.abs() < 1e-6, "{g:?}");

        // A fault along the wall's line, x = 20, in the north half only.
        let faults = Faults {
            lines: vec![FaultLine {
                anchor_chamber: 1,
                points: (20..40).map(|y| Vec2::new(20.0, y as f32)).collect(),
            }],
            half_width_m: 2.0,
        };
        let mask = fault_mask(&faults, 40, 40);
        assert!(mask[25 * 40 + 20] && !mask[25 * 40 + 10] && !mask[5 * 40 + 20]);
        let far = EntryZone {
            centre: Vec2::new(-500.0, -500.0),
            radius_m: 1.0,
            top_m: 0.0,
            bottom_m: 1.0,
        };
        let rules = SurfaceRules {
            silt_nz: 25f32.to_radians().cos(),
            vent_nz: 60f32.to_radians().cos(),
            vent_mask: &mask,
            no_vents: far,
        };
        let m = paint_surface(&mut v, &rules);
        let at = |x: i32, y: i32, s: i32| v.get(x, y, s).material_id();
        assert_eq!(at(5, 5, 4), Some(MaterialId::Silt), "floor");
        assert_eq!(at(20, 30, 1), Some(MaterialId::Vent), "faulted wall");
        assert_eq!(at(20, 5, 1), Some(MaterialId::Rock), "wall off the fault");
        assert_eq!(at(5, 5, 9), Some(MaterialId::Rock), "deep rock");
        assert_eq!(v.get(5, 5, 0), Cell::WATER);
        assert!(
            m.silt_cells > 0 && m.vent_cells > 0 && m.surface_cells > m.silt_cells + m.vent_cells
        );

        // The same wall inside the no-vent zone gets none.
        let mut v = floor_and_wall();
        let zone = EntryZone {
            centre: Vec2::new(20.0, 30.0),
            radius_m: 50.0,
            top_m: 2990.0,
            bottom_m: 3100.0,
        };
        let m = paint_surface(
            &mut v,
            &SurfaceRules {
                no_vents: zone,
                ..rules
            },
        );
        assert_eq!(m.vent_cells, 0);
        assert!(m.silt_cells > 0);
    }

    #[test]
    fn wrecks_paint_only_surface_cells_near_the_piece() {
        let mut v = floor_and_wall();
        let mut metrics = MaterialMetrics {
            surface_cells: 1000,
            ..MaterialMetrics::default()
        };
        let wreck = Wreck {
            recorder: 0,
            pieces: vec![WreckPiece {
                at: TrenchPos::new(8.0, 8.0, 3020.0),
                radius_m: 3.0,
            }],
        };
        let n = paint_wrecks(&mut v, &[wreck], &mut metrics);
        assert!(n > 0);
        assert_eq!(metrics.metal_cells, n);
        assert_eq!(v.get(8, 8, 4).material_id(), Some(MaterialId::Metal));
        assert_eq!(v.get(15, 8, 4).material_id(), Some(MaterialId::Rock));
        // Water and deep rock stay as they were.
        assert_eq!(v.get(8, 8, 0), Cell::WATER);
        assert_eq!(v.get(8, 8, 9), TrenchSectorVolume::OUTSIDE);
    }

    #[test]
    fn entry_zone_holds_the_entry_chamber() {
        let cfg = GenConfig::default();
        let graph = crate::build_graph(Seed(4), &cfg).expect("graph");
        let zone = EntryZone::of(&cfg, &graph);
        let e = &graph.chambers[graph.entry];
        assert!(zone.contains(e.centre));
        assert!(zone.radius_m >= e.radius_m * cfg.carve.lobe_reach);
        assert!(zone.top_m < e.top_m() && zone.bottom_m > e.bottom_m());
    }

    #[test]
    fn proportions_outside_the_ranges_are_rejected() {
        let cfg = MaterialConfig::default();
        let ok = MaterialMetrics {
            surface_cells: 1000,
            silt_cells: 200,
            vent_cells: 20,
            metal_cells: 5,
            fault_lines: 1,
        };
        check_proportions(&cfg, &ok).expect("inside the ranges");
        let no_vents = MaterialMetrics {
            vent_cells: 0,
            ..ok.clone()
        };
        assert!(matches!(
            check_proportions(&cfg, &no_vents),
            Err(GenError::MaterialProportion { material, .. }) if material == "vent"
        ));
    }
}

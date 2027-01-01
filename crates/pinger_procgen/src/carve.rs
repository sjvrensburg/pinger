//! Carving (P4-03): the macro graph becomes rock and water.
//!
//! # Shape
//! The water is a signed distance field (negative in water, metres):
//!
//! * **Chambers** are vertical ellipsoids (horizontal radius, half height)
//!   plus `lobes` smaller off-centre ellipsoids inside the same depth range
//!   (irregular footprints, alcoves, shelves). Everything of a chamber shifts
//!   sideways with depth, `lean·u + bend·u²` for `u` from −1 at the ceiling
//!   to +1 at the floor: a sheared, bent chamber whose walls overhang on one
//!   side and slope away on the other (the plan's "offset chamber ellipsoid
//!   centres between slices").
//! * **Passages** follow a wandering centreline ([`PassagePath`]): from the
//!   `from` chamber's centre, through the graph passage's ends `a` and `b`,
//!   to the `to` chamber's centre. Between `a` and `b` it is split into
//!   segments about `wander_segment_m` long whose inner joints move sideways
//!   (and, for tunnels, a little up or down), most in the middle. Each segment
//!   is a tapered capsule; the radius flares towards both mouths and bulges
//!   at random joints.
//! * **Rooms** (Q315): a rift is the same ellipsoid squeezed to a fraction of
//!   its width along a random axis, a low room only a low one, and a hall has
//!   rock pillars subtracted from it, clear of every passage's line.
//! * **Spurs** ([`spurs`](crate::spurs)): blind side passages, tapered
//!   capsules like the passages, some ending in a flat pocket.
//! * The pieces are joined with a smooth union (`blend_m`), sampled through a
//!   horizontal domain warp (`warp_m`, so outlines meander), then fractal
//!   gradient noise ([`CarveConfig::noise`](crate::CarveConfig::noise)) is
//!   added, so walls bulge and recede.
//! * **Protected cores**: every passage segment also has a capsule of radius
//!   `passages.min_clearance_m / 2 + core_margin_m` (squeezes and spurs a
//!   narrower one, from their own clearance) and every chamber its
//!   ellipsoid scaled by `chamber_core`. The field is the minimum of the noisy
//!   field and the cores, so noise never closes a main passage or a chamber's
//!   heart (open question Q78).
//!
//! # Slices
//! Each slice is sampled at its cell centres (only tiles near a primitive;
//! the rest stays rock), then smoothed by `ca_passes` cellular-automata passes
//! on the rock/water classification (Moore neighbourhood; cells near a core
//! never fill). The signed distance becomes density with the test sector's
//! quantised wall ramp ([`wall_cell`], Q14), so generated walls read exactly
//! like hand-built ones and stay in palette tiles.
//!
//! Slices are independent, so they run on rayon; each is a pure function of
//! the plan and its index, and the results are collected in slice order, so
//! the volume does not depend on the thread count.
//!
//! # Reachability
//! A 6-connected flood fill (x, y, slice) from the entry chamber's centre must
//! reach every chamber's centre, or the seed is rejected
//! ([`GenError::Unreachable`]). With `seal_pockets`, water it does not reach
//! (bubbles the noise opened inside rock) is filled with rock.
//!
//! # Clefts
//! Last, the [`clefts`](crate::clefts) (Q353) are cut from the finished walls
//! into what is then known to be solid rock.

use glam::{IVec3, Vec2, Vec3};
use pinger_core::units::{SLICE_SPACING_M, SOLID_DENSITY_THRESHOLD};
use pinger_core::{Cell, DensityField, MaterialId, Seed, TrenchPos};
use pinger_trench::{TILE_SIZE, TrenchSectorVolume, WALL_RAMP_M, wall_cell};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::clefts::{Cleft, Slices, cut_clefts};
use crate::config::GenConfig;
use crate::graph::{Draw, MacroGraph, PassageKind, PassageWidth, Room};
use crate::noise::Fractal;
use crate::output::GenError;
use crate::spurs::{POCKET_FLATNESS, Spur, place_spurs};

/// The carved centreline of one passage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PassagePath {
    /// Index into [`MacroGraph::passages`].
    pub passage: usize,
    /// Joints, from the `from` chamber's centre to the `to` chamber's centre.
    /// The open water around them is at least [`Carving::core_radius_m`]
    /// (less for a squeeze).
    pub points: Vec<TrenchPos>,
    /// Carved radius at each joint, before noise, metres.
    pub radii_m: Vec<f32>,
}

impl PassagePath {
    /// Centreline length, metres.
    pub fn length_m(&self) -> f32 {
        self.points
            .windows(2)
            .map(|w| to_vec(w[0]).distance(to_vec(w[1])))
            .sum()
    }
}

/// What carving decided beyond the volume: the passages' real centrelines
/// (for the nav graph, P4-06) and the guaranteed open radius around them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Carving {
    /// Radius of the protected core around every path that is not a squeeze
    /// (a squeeze's is
    /// [`squeeze_clearance_m`](crate::PassageConfig::squeeze_clearance_m)
    /// / 2 + `core_margin_m`), metres.
    pub core_radius_m: f32,
    /// One per graph passage, in passage order.
    pub paths: Vec<PassagePath>,
    /// Blind side passages (Q315).
    pub spurs: Vec<Spur>,
    /// Cracks the sub fits into and the Listener does not (Q353).
    pub clefts: Vec<Cleft>,
}

/// Numbers about the carved volume.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CarveMetrics {
    /// Water cells (density below the solid threshold) after sealing.
    pub open_cells: u64,
    /// `open_cells` over all cells of the band.
    pub open_fraction: f32,
    /// Cells the cellular automata flipped, over all slices and passes.
    pub ca_flips: u64,
    /// Water cells the entry could not reach, filled with rock.
    pub sealed_cells: u64,
    /// Smallest vertical open run through any passage's centreline, metres.
    pub min_vertical_clearance_m: f32,
    /// Smallest horizontal open run across any passage's centreline, metres.
    pub min_horizontal_clearance_m: f32,
}

/// A signed-distance primitive (negative inside), metres.
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// A vertical ellipsoid whose centre shifts sideways with depth by
    /// `lean·u + bend·u²`, `u = clamp((z − pivot) / shear_h, −1, 1)`.
    /// `radii.x` lies along the horizontal unit vector `axis`.
    Ellipsoid {
        centre: Vec3,
        axis: Vec2,
        radii: Vec3,
        pivot: f32,
        shear_h: f32,
        lean: Vec2,
        bend: Vec2,
    },
    /// Segment `a`–`b`, radius `ra` at `a` to `rb` at `b`.
    Cone { a: Vec3, b: Vec3, ra: f32, rb: f32 },
}

impl Shape {
    fn sdf(&self, p: Vec3) -> f32 {
        match *self {
            Shape::Ellipsoid {
                centre,
                axis,
                radii,
                pivot,
                shear_h,
                lean,
                bend,
            } => {
                let u = ((p.z - pivot) / shear_h).clamp(-1.0, 1.0);
                let off = lean * u + bend * (u * u);
                let q = p - centre - off.extend(0.0);
                let flat = q.truncate();
                let q = Vec3::new(flat.dot(axis), axis.perp_dot(flat), q.z);
                // Inigo Quilez's ellipsoid bound: exact on the surface.
                let k0 = (q / radii).length();
                let k1 = (q / (radii * radii)).length();
                if k1 < 1e-6 {
                    -radii.min_element()
                } else {
                    k0 * (k0 - 1.0) / k1
                }
            }
            Shape::Cone { a, b, ra, rb } => {
                let pa = p - a;
                let ab = b - a;
                let len2 = ab.length_squared();
                let t = if len2 > 1e-9 {
                    (pa.dot(ab) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (pa - ab * t).length() - (ra + (rb - ra) * t)
            }
        }
    }

    /// Axis-aligned bounds of the solid part.
    fn bounds(&self) -> (Vec3, Vec3) {
        match *self {
            Shape::Ellipsoid {
                centre,
                radii,
                lean,
                bend,
                ..
            } => {
                let shift = lean.length() + bend.length();
                let wide = radii.x.max(radii.y) + shift;
                let half = Vec3::new(wide, wide, radii.z);
                (centre - half, centre + half)
            }
            Shape::Cone { a, b, ra, rb } => {
                let r = Vec3::splat(ra.max(rb));
                (a.min(b) - r, a.max(b) + r)
            }
        }
    }
}

/// A shape and the box outside which it cannot change a cell.
#[derive(Debug, Clone, Copy)]
struct Bounded {
    shape: Shape,
    min: Vec3,
    max: Vec3,
}

impl Bounded {
    fn new(shape: Shape, reach: f32) -> Self {
        let (min, max) = shape.bounds();
        Self {
            shape,
            min: min - Vec3::splat(reach),
            max: max + Vec3::splat(reach),
        }
    }

    /// Whether the box meets the cells `x0..x1`, `y0..y1` at depth `z`.
    fn touches(&self, x0: u32, x1: u32, y0: u32, y1: u32, z: f32) -> bool {
        self.min.z <= z
            && z <= self.max.z
            && self.min.x <= x1 as f32
            && x0 as f32 <= self.max.x
            && self.min.y <= y1 as f32
            && y0 as f32 <= self.max.y
    }
}

/// A rock pillar standing in a hall: a vertical column, wider towards the roof
/// and the floor.
#[derive(Debug, Clone, Copy)]
struct Pillar {
    at: Vec2,
    /// Radius at depth `mid`, metres.
    radius_m: f32,
    flare: f32,
    mid: f32,
    half_height: f32,
}

impl Pillar {
    /// Signed distance to it, negative inside the rock.
    fn sdf(&self, p: Vec3) -> f32 {
        let u = ((p.z - self.mid) / self.half_height).clamp(-1.0, 1.0);
        p.truncate().distance(self.at) - self.radius_m * (1.0 + self.flare * u * u)
    }

    /// Whether it can change a cell of `x0..x1`, `y0..y1` at depth `z`.
    fn touches(&self, x0: u32, x1: u32, y0: u32, y1: u32, z: f32, reach: f32) -> bool {
        let r = self.radius_m * (1.0 + self.flare) + reach;
        (z - self.mid).abs() <= self.half_height + reach
            && self.at.x + r >= x0 as f32
            && self.at.x - r <= x1 as f32
            && self.at.y + r >= y0 as f32
            && self.at.y - r <= y1 as f32
    }
}

/// Blend radius where a pillar meets the water round it, metres.
const PILLAR_BLEND_M: f32 = 4.0;

/// Polynomial smooth minimum with blend radius `k` (Quilez).
fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Signed distance a cellular-automata flip leaves in a cell: half a cell
/// across the surface.
const CA_FLIP_M: f32 = 0.5;

/// Everything a slice needs, built once (serially) from the stage seed.
struct Plan<'a> {
    cfg: &'a GenConfig,
    width: u32,
    height: u32,
    noise: Fractal,
    noise_bound: f32,
    /// Warp: lattice scale, offsets of its x and y components, amplitude.
    warp: (Vec3, Vec3, Vec3, f32),
    base: Vec<Bounded>,
    core: Vec<Bounded>,
    /// Rock standing in the halls; `pillar_reach` is how far one shows.
    pillars: Vec<Pillar>,
    pillar_reach: f32,
}

/// One carved slice.
struct SliceOut {
    cells: Vec<Cell>,
    flips: u64,
}

/// Carve the band from the graph. See the [module docs](self).
pub fn carve(
    seed: Seed,
    cfg: &GenConfig,
    graph: &MacroGraph,
) -> Result<(TrenchSectorVolume, Carving, CarveMetrics), GenError> {
    let b = &cfg.band;
    let (plan, mut carving) = Plan::new(seed, cfg, graph);
    let mut slices: Vec<SliceOut> = (0..b.slice_count)
        .into_par_iter()
        .map(|s| plan.slice(s))
        .collect();

    let (w, h) = (b.width_cells as usize, b.height_cells as usize);
    let cell_index = |p: TrenchPos| {
        let x = (p.x.floor() as i64).clamp(0, w as i64 - 1) as usize;
        let y = (p.y.floor() as i64).clamp(0, h as i64 - 1) as usize;
        let s = ((p.z - b.top_m) / SLICE_SPACING_M).round() as i64;
        let s = s.clamp(0, i64::from(b.slice_count) - 1) as usize;
        (s, y * w + x)
    };
    let reached = flood(
        &slices,
        w,
        h,
        cell_index(graph.chambers[graph.entry].centre),
    );
    for (i, c) in graph.chambers.iter().enumerate() {
        let (s, at) = cell_index(c.centre);
        if !reached[s * w * h + at] {
            return Err(GenError::Unreachable { chamber: i });
        }
    }

    let mut sealed = 0u64;
    for (s, slice) in slices.iter_mut().enumerate() {
        let reached = &reached[s * w * h..(s + 1) * w * h];
        for (cell, &r) in slice.cells.iter_mut().zip(reached) {
            if is_water(*cell) && !r && cfg.carve.seal_pockets {
                *cell = TrenchSectorVolume::OUTSIDE;
                sealed += 1;
            }
        }
    }
    carving.clefts = cut_clefts(
        seed.derive("clefts"),
        cfg,
        graph,
        &carving.paths,
        &mut Slices {
            cells: slices.iter_mut().map(|s| s.cells.as_mut_slice()).collect(),
            width: w,
            height: h,
            top_m: b.top_m,
        },
    );
    let open: u64 = slices
        .par_iter()
        .map(|s| s.cells.iter().filter(|&&c| is_water(c)).count() as u64)
        .sum();

    let mut volume =
        TrenchSectorVolume::solid(b.width_cells, b.height_cells, b.slice_count, b.top_m);
    for (s, slice) in slices.iter().enumerate() {
        write_slice(&mut volume, &slice.cells, s as u32);
    }
    volume.compact();

    let mut metrics = CarveMetrics {
        open_cells: open,
        open_fraction: open as f32 / (w * h * slices.len()) as f32,
        ca_flips: slices.iter().map(|s| s.flips).sum(),
        sealed_cells: sealed,
        min_vertical_clearance_m: f32::INFINITY,
        min_horizontal_clearance_m: f32::INFINITY,
    };
    for path in &carving.paths {
        let c = path_clearance(&volume, path, CLEARANCE_STEP_M);
        metrics.min_vertical_clearance_m = metrics.min_vertical_clearance_m.min(c.vertical_m);
        metrics.min_horizontal_clearance_m = metrics.min_horizontal_clearance_m.min(c.horizontal_m);
    }
    Ok((volume, carving, metrics))
}

impl<'a> Plan<'a> {
    /// Draws, in order: the noise permutation and octave offsets; each
    /// chamber's lean, bend and lobes; each passage's mouth flares and
    /// joints; the halls' pillars; the spurs.
    fn new(seed: Seed, cfg: &'a GenConfig, graph: &MacroGraph) -> (Self, Carving) {
        let c = &cfg.carve;
        let band = &cfg.band;
        let mut draw = Draw::new(seed);
        let noise = Fractal::new(&mut draw, &c.noise, c.noise_vertical_stretch);
        let noise_bound = c.noise_bound_m();
        let k = 1.0 / c.warp_wavelength_m;
        let warp = (
            Vec3::new(k, k, k / c.noise_vertical_stretch),
            Vec3::new(draw.unit(), draw.unit(), draw.unit()) * 256.0,
            Vec3::new(draw.unit(), draw.unit(), draw.unit()) * 256.0,
            c.warp_m,
        );
        let core_r = 0.5 * cfg.passages.min_clearance_m + c.core_margin_m;
        // A base shape farther than this from a cell cannot make it anything
        // but solid rock (the smooth union lowers the nearer of two shapes
        // within `blend_m` of each other by at most a quarter of it); a core
        // farther than this cannot protect it.
        let base_reach = noise_bound + 1.1 * c.warp_m + WALL_RAMP_M + 1.25 * c.blend_m + 1.0;
        let core_reach = WALL_RAMP_M.max(c.ca_protect_m) + 1.0;

        let mut base = Vec::new();
        let mut core = Vec::new();
        for ch in &graph.chambers {
            let lean = draw.direction() * (c.lean_m * draw.unit());
            let bend = draw.direction() * (c.bend_m * draw.unit());
            let centre = to_vec(ch.centre);
            let (r, h) = (ch.radius_m, ch.half_height_m);
            let (axis, aspect) = match ch.room {
                Room::Rift { axis, aspect } => (axis, aspect),
                _ => (Vec2::X, 1.0),
            };
            let ellipsoid = |at: Vec3, radii: Vec3| Shape::Ellipsoid {
                centre: at,
                axis,
                radii,
                pivot: centre.z,
                shear_h: h,
                lean,
                bend,
            };
            let radii = Vec3::new(r, aspect * r, h);
            base.push(Bounded::new(ellipsoid(centre, radii), base_reach));
            core.push(Bounded::new(
                ellipsoid(centre, radii * c.chamber_core),
                core_reach,
            ));
            for _ in 0..draw.count(c.lobes) {
                let f = draw.span(c.lobe_radius);
                let fh = draw.span(c.lobe_half_height);
                let mut dir = draw.direction();
                if let Room::Rift { axis, .. } = ch.room {
                    // Along the cleft: more length, not a rounder room.
                    let end = if dir.dot(axis) < 0.0 { -axis } else { axis };
                    dir = (end + dir * 0.4).normalize();
                }
                let out = (c.lobe_reach - f) * r * (0.5 + 0.5 * draw.unit());
                // Inside the chamber's depth range: top and floor stay put.
                let dz = (1.0 - fh) * h * draw.signed();
                let at = centre + (dir * out).extend(dz);
                base.push(Bounded::new(
                    ellipsoid(at, Vec3::new(f * r, f * aspect * r, fh * h)),
                    base_reach,
                ));
            }
        }

        let lo = Vec3::new(
            core_r + 2.0,
            core_r + 2.0,
            band.top_m + band.roof_margin_m + core_r,
        );
        let hi = Vec3::new(
            band.width_m() - core_r - 2.0,
            band.height_m() - core_r - 2.0,
            band.bottom_m() - band.roof_margin_m - core_r,
        );
        let mut paths = Vec::with_capacity(graph.passages.len());
        for (index, p) in graph.passages.iter().enumerate() {
            let (a, bb) = (to_vec(p.a), to_vec(p.b));
            let r = p.radius_m;
            let core_r = 0.5 * p.guaranteed_clearance_m(cfg) + c.core_margin_m;
            // A squeeze stays tight all the way: no flare, no bulges.
            let loose = if p.width == PassageWidth::Squeeze {
                0.0
            } else {
                1.0
            };
            let ra = r * (1.0 + loose * c.mouth_flare * draw.unit());
            let rb = r * (1.0 + loose * c.mouth_flare * draw.unit());
            let radius_at = |t: f32| r + (ra - r) * (1.0 - t) * (1.0 - t) + (rb - r) * t * t;
            let run = (bb - a).truncate();
            let across = if run.length() > 1e-3 {
                Some(run.perp().normalize())
            } else {
                None
            };
            let (side_m, up_m) = match p.kind {
                PassageKind::Tunnel => (c.wander_m, c.wander_vertical_m),
                PassageKind::Chimney => (c.chimney_wander_m, 0.0),
            };
            let n = (a.distance(bb) / c.wander_segment_m).ceil().max(1.0) as u32;
            let mut points = vec![to_vec(graph.chambers[p.from].centre)];
            let mut radii = vec![ra];
            if a != points[0] {
                points.push(a);
                radii.push(ra);
            }
            for k in 1..n {
                let t = k as f32 / n as f32;
                let envelope = (std::f32::consts::PI * t).sin();
                let side = match across {
                    Some(d) => d,
                    None => draw.direction(),
                };
                let sway = side * (side_m * envelope * draw.signed());
                let rise = up_m * envelope * draw.signed();
                let q = a.lerp(bb, t) + sway.extend(rise);
                points.push(q.clamp(lo, hi));
                radii.push(radius_at(t) * (1.0 + loose * c.bulge * draw.unit()));
            }
            points.push(bb);
            radii.push(rb);
            let to_centre = to_vec(graph.chambers[p.to].centre);
            if bb != to_centre {
                points.push(to_centre);
                radii.push(rb);
            }
            for k in 0..points.len() - 1 {
                let (a, b) = (points[k], points[k + 1]);
                base.push(Bounded::new(
                    Shape::Cone {
                        a,
                        b,
                        ra: radii[k],
                        rb: radii[k + 1],
                    },
                    base_reach,
                ));
                core.push(Bounded::new(
                    Shape::Cone {
                        a,
                        b,
                        ra: core_r,
                        rb: core_r,
                    },
                    core_reach,
                ));
            }
            paths.push(PassagePath {
                passage: index,
                points: points.iter().map(|&v| from_vec(v)).collect(),
                radii_m: radii,
            });
        }

        let mut pillars: Vec<Pillar> = Vec::new();
        for ch in graph.chambers.iter().filter(|ch| ch.room == Room::Hall) {
            for _ in 0..draw.count(c.pillars) {
                let pillar = Pillar {
                    at: ch.centre.xy()
                        + draw.direction() * (ch.radius_m * (0.3 + 0.55 * draw.unit())),
                    radius_m: draw.span(c.pillar_radius_m),
                    flare: c.pillar_flare,
                    mid: ch.centre.z,
                    half_height: ch.half_height_m,
                };
                // Not in the way of a passage, nor merged with another pillar.
                let clear = paths.iter().all(|path| {
                    path.points.windows(2).all(|w| {
                        let (a, b) = (to_vec(w[0]).truncate(), to_vec(w[1]).truncate());
                        let ab = b - a;
                        let t = (pillar.at - a).dot(ab) / ab.length_squared().max(1e-9);
                        pillar.at.distance(a + ab * t.clamp(0.0, 1.0))
                            > core_r + pillar.radius_m + 2.0
                    })
                }) && pillars
                    .iter()
                    .all(|o| o.at.distance(pillar.at) > o.radius_m + pillar.radius_m + 8.0);
                if clear {
                    pillars.push(pillar);
                }
            }
        }

        let spurs = place_spurs(&mut draw, cfg, graph, &paths, (lo, hi));
        let spur_core_r = 0.5 * cfg.spurs.min_clearance_m + c.core_margin_m;
        for spur in &spurs {
            for k in 0..spur.points.len() - 1 {
                let (a, b) = (to_vec(spur.points[k]), to_vec(spur.points[k + 1]));
                let cone = |ra: f32, rb: f32| Shape::Cone { a, b, ra, rb };
                base.push(Bounded::new(
                    cone(spur.radii_m[k], spur.radii_m[k + 1]),
                    base_reach,
                ));
                core.push(Bounded::new(cone(spur_core_r, spur_core_r), core_reach));
            }
            if spur.pocket_radius_m > 0.0 {
                let r = spur.pocket_radius_m;
                let centre = to_vec(spur.points[spur.points.len() - 1]);
                base.push(Bounded::new(
                    Shape::Ellipsoid {
                        centre,
                        axis: Vec2::X,
                        radii: Vec3::new(r, r, POCKET_FLATNESS * r),
                        pivot: centre.z,
                        shear_h: r,
                        lean: Vec2::ZERO,
                        bend: Vec2::ZERO,
                    },
                    base_reach,
                ));
            }
        }
        let plan = Self {
            cfg,
            width: band.width_cells,
            height: band.height_cells,
            noise,
            noise_bound,
            warp,
            base,
            core,
            pillars,
            pillar_reach: base_reach,
        };
        let carving = Carving {
            core_radius_m: core_r,
            paths,
            spurs,
            clefts: Vec::new(),
        };
        (plan, carving)
    }

    /// The horizontal domain-warp offset at `p`, metres.
    fn warp_at(&self, p: Vec3) -> Vec3 {
        let (scale, ox, oy, amplitude) = self.warp;
        if amplitude <= 0.0 {
            return Vec3::ZERO;
        }
        let u = p * scale;
        Vec3::new(
            amplitude * self.noise.raw(u + ox),
            amplitude * self.noise.raw(u + oy),
            0.0,
        )
    }

    /// Sample, smooth and quantise slice `s`.
    fn slice(&self, s: u32) -> SliceOut {
        let c = &self.cfg.carve;
        let z = self.cfg.band.top_m + s as f32 * SLICE_SPACING_M;
        let (w, h) = (self.width, self.height);
        let mut sdf = vec![f32::INFINITY; (w * h) as usize];
        let mut protect = vec![false; (w * h) as usize];
        // Cells sampled: (x0, y0, x1, y1), exclusive ends.
        let mut active: Option<(u32, u32, u32, u32)> = None;
        let mut near_base: Vec<Shape> = Vec::new();
        let mut near_core: Vec<Shape> = Vec::new();
        let mut near_pillars: Vec<Pillar> = Vec::new();
        for y0 in (0..h).step_by(TILE_SIZE as usize) {
            let y1 = (y0 + TILE_SIZE).min(h);
            for x0 in (0..w).step_by(TILE_SIZE as usize) {
                let x1 = (x0 + TILE_SIZE).min(w);
                near_base.clear();
                near_base.extend(
                    self.base
                        .iter()
                        .filter(|b| b.touches(x0, x1, y0, y1, z))
                        .map(|b| b.shape),
                );
                near_pillars.clear();
                near_pillars.extend(
                    self.pillars
                        .iter()
                        .filter(|p| p.touches(x0, x1, y0, y1, z, self.pillar_reach)),
                );
                near_core.clear();
                near_core.extend(
                    self.core
                        .iter()
                        .filter(|b| b.touches(x0, x1, y0, y1, z))
                        .map(|b| b.shape),
                );
                if near_base.is_empty() && near_core.is_empty() {
                    continue;
                }
                active = Some(match active {
                    None => (x0, y0, x1, y1),
                    Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
                });
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z);
                        let mut d = f32::INFINITY;
                        if !near_base.is_empty() {
                            let q = p + self.warp_at(p);
                            for shape in &near_base {
                                d = smin(d, shape.sdf(q), c.blend_m);
                            }
                            for pillar in &near_pillars {
                                d = -smin(-d, pillar.sdf(q), PILLAR_BLEND_M);
                            }
                        }
                        let mut core = f32::INFINITY;
                        for shape in &near_core {
                            core = core.min(shape.sdf(p));
                        }
                        if d - self.noise_bound < WALL_RAMP_M {
                            d += self.noise.sample(p);
                        }
                        let i = (y * w + x) as usize;
                        sdf[i] = d.min(core);
                        protect[i] = core <= c.ca_protect_m;
                    }
                }
            }
        }
        let flips = match active {
            Some(area) => smooth(&mut sdf, &protect, w, h, area, c),
            None => 0,
        };
        let cells = sdf
            .iter()
            .map(|&d| {
                if d >= WALL_RAMP_M {
                    TrenchSectorVolume::OUTSIDE
                } else {
                    wall_cell(MaterialId::Rock, d)
                }
            })
            .collect();
        SliceOut { cells, flips }
    }
}

/// Cellular-automata smoothing of one slice's rock/water classification
/// inside `area` (grown by a cell): a water cell with at least `ca_fill_at`
/// rock neighbours (of 8; outside the sector counts as rock) fills unless
/// protected, a rock cell with at most `ca_clear_at` clears. Flipped cells get
/// a signed distance of half a cell across the surface. Returns the flips.
fn smooth(
    sdf: &mut [f32],
    protect: &[bool],
    w: u32,
    h: u32,
    area: (u32, u32, u32, u32),
    c: &crate::CarveConfig,
) -> u64 {
    let (x0, y0) = (area.0.saturating_sub(1), area.1.saturating_sub(1));
    let (x1, y1) = ((area.2 + 1).min(w), (area.3 + 1).min(h));
    let (wi, hi) = (w as i32, h as i32);
    let original: Vec<bool> = sdf.iter().map(|&d| d >= 0.0).collect();
    let mut solid = original.clone();
    let mut next = original.clone();
    for _ in 0..c.ca_passes {
        for y in y0..y1 {
            for x in x0..x1 {
                let mut n = 0u32;
                for (dx, dy) in [
                    (-1, -1),
                    (0, -1),
                    (1, -1),
                    (-1, 0),
                    (1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ] {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    let rock =
                        nx < 0 || ny < 0 || nx >= wi || ny >= hi || solid[(ny * wi + nx) as usize];
                    n += u32::from(rock);
                }
                let i = (y * w + x) as usize;
                next[i] = if solid[i] {
                    n > c.ca_clear_at
                } else {
                    n >= c.ca_fill_at && !protect[i]
                };
            }
        }
        std::mem::swap(&mut solid, &mut next);
    }
    let mut flips = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) as usize;
            if solid[i] != original[i] {
                flips += 1;
                sdf[i] = if solid[i] { CA_FLIP_M } else { -CA_FLIP_M };
            }
        }
    }
    flips
}

/// Whether a cell reads as water (below the solid threshold).
pub(crate) fn is_water(c: Cell) -> bool {
    c.density_f32() < SOLID_DENSITY_THRESHOLD
}

/// 6-connected flood fill of water cells from `(slice, index in slice)`.
/// Returns a flag per cell, slice-major.
fn flood(slices: &[SliceOut], w: usize, h: usize, start: (usize, usize)) -> Vec<bool> {
    let per = w * h;
    let mut reached = vec![false; per * slices.len()];
    let water = |i: usize| is_water(slices[i / per].cells[i % per]);
    let first = start.0 * per + start.1;
    if !water(first) {
        return reached;
    }
    reached[first] = true;
    let mut stack = vec![first];
    while let Some(i) = stack.pop() {
        let (s, at) = (i / per, i % per);
        let (x, y) = (at % w, at / w);
        let mut visit = |j: usize, stack: &mut Vec<usize>| {
            if !reached[j] && water(j) {
                reached[j] = true;
                stack.push(j);
            }
        };
        if x > 0 {
            visit(i - 1, &mut stack);
        }
        if x + 1 < w {
            visit(i + 1, &mut stack);
        }
        if y > 0 {
            visit(i - w, &mut stack);
        }
        if y + 1 < h {
            visit(i + w, &mut stack);
        }
        if s > 0 {
            visit(i - per, &mut stack);
        }
        if s + 1 < slices.len() {
            visit(i + per, &mut stack);
        }
    }
    reached
}

/// Write a dense slice into a solid-rock volume in as few `fill_box` calls as
/// its tiles and runs allow (rock is skipped).
fn write_slice(volume: &mut TrenchSectorVolume, cells: &[Cell], slice: u32) {
    let rock = TrenchSectorVolume::OUTSIDE;
    let (w, h) = (volume.width(), volume.height());
    let s = slice as i32;
    for y0 in (0..h).step_by(TILE_SIZE as usize) {
        let y1 = (y0 + TILE_SIZE).min(h);
        for x0 in (0..w).step_by(TILE_SIZE as usize) {
            let x1 = (x0 + TILE_SIZE).min(w);
            let row = |y: u32| &cells[(y * w + x0) as usize..(y * w + x1) as usize];
            let first = cells[(y0 * w + x0) as usize];
            if (y0..y1).all(|y| row(y).iter().all(|&c| c == first)) {
                if first != rock {
                    volume.fill_box(
                        IVec3::new(x0 as i32, y0 as i32, s),
                        IVec3::new(x1 as i32, y1 as i32, s + 1),
                        first,
                    );
                }
                continue;
            }
            for y in y0..y1 {
                let row = row(y);
                let mut start = 0;
                while start < row.len() {
                    let c = row[start];
                    let end = row[start..]
                        .iter()
                        .position(|&o| o != c)
                        .map_or(row.len(), |n| start + n);
                    if c != rock {
                        volume.fill_box(
                            IVec3::new((x0 as usize + start) as i32, y as i32, s),
                            IVec3::new((x0 as usize + end) as i32, y as i32 + 1, s + 1),
                            c,
                        );
                    }
                    start = end;
                }
            }
        }
    }
}

/// Step between clearance samples along a path, metres.
pub const CLEARANCE_STEP_M: f32 = 2.0;
/// Step of the clearance march, metres.
const MARCH_STEP_M: f32 = 0.25;
/// Longest clearance march in one direction, metres.
const MARCH_LIMIT_M: f32 = 250.0;

/// The tightest open runs measured through a passage's centreline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clearance {
    /// Smallest vertical open run (ceiling to floor) through a sample, metres.
    pub vertical_m: f32,
    /// Where it was measured.
    pub vertical_at: TrenchPos,
    /// Smallest horizontal open run across the passage through a sample
    /// (perpendicular to its run; for vertical segments the smaller of the
    /// x and y runs), metres.
    pub horizontal_m: f32,
    /// Where it was measured.
    pub horizontal_at: TrenchPos,
}

/// Measure [`Clearance`] every `step_m` along `path` in `field` (solid at or
/// above [`SOLID_DENSITY_THRESHOLD`]). A sample inside rock measures 0.
pub fn path_clearance(field: &impl DensityField, path: &PassagePath, step_m: f32) -> Clearance {
    let mut out = Clearance {
        vertical_m: f32::INFINITY,
        vertical_at: path.points[0],
        horizontal_m: f32::INFINITY,
        horizontal_at: path.points[0],
    };
    let run = |p: Vec3, dir: Vec3| {
        let mut t = 0.0;
        while t < MARCH_LIMIT_M && !field.is_solid(from_vec(p + dir * (t + MARCH_STEP_M))) {
            t += MARCH_STEP_M;
        }
        t
    };
    let across = |p: Vec3, dir: Vec3| {
        if field.is_solid(from_vec(p)) {
            0.0
        } else {
            run(p, dir) + run(p, -dir)
        }
    };
    for seg in path.points.windows(2) {
        let (a, b) = (to_vec(seg[0]), to_vec(seg[1]));
        let len = a.distance(b);
        let flat = (b - a).truncate();
        let dirs: Vec<Vec3> = if flat.length() > 0.05 * len.max(1e-3) {
            vec![flat.perp().normalize().extend(0.0)]
        } else {
            vec![Vec3::X, Vec3::Y]
        };
        let n = (len / step_m).ceil().max(1.0) as u32;
        for k in 0..=n {
            let p = a.lerp(b, k as f32 / n as f32);
            let v = across(p, Vec3::Z);
            if v < out.vertical_m {
                out.vertical_m = v;
                out.vertical_at = from_vec(p);
            }
            for &d in &dirs {
                let hz = across(p, d);
                if hz < out.horizontal_m {
                    out.horizontal_m = hz;
                    out.horizontal_at = from_vec(p);
                }
            }
        }
    }
    out
}

pub(crate) fn to_vec(p: TrenchPos) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

pub(crate) fn from_vec(v: Vec3) -> TrenchPos {
    TrenchPos::new(v.x, v.y, v.z)
}

#[cfg(test)]
mod tests;

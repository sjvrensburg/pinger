//! Clefts (Q353): the crannies the sub fits into and the Listener does not.
//!
//! A cleft is a crack in the wall of a room or a tunnel: narrow, high enough
//! that the depth is easy to hold, bent once, and blind. The squeezes and the [`spurs`](crate::spurs) come from
//! the plan of the cave; the clefts come last, once the noise, the warp and the
//! smoothing have put the walls where they are, and are cut from the *real*
//! wall into rock that was looked at cell by cell:
//!
//! 1. The passages' centrelines (not the squeezes') are sampled every
//!    `sample_m`. A sample is *served* when the mouth of a cleft or of a
//!    squeeze is at most `reach_m` away: along its own passage and across to
//!    the wall, or straight through open water.
//! 2. For a sample that is not, places up to `reach_m` further on are tried
//!    first (one cleft then serves both sides of its mouth), `attempts`
//!    directions each: march to the wall, and keep the cleft if everything
//!    within `rock_m` of it is rock, its mouth excepted. Where nothing
//!    fits, the gap stays.
//! 3. The kept cleft is cut into the slices at once, so the next one sees it.
//!
//! The Listener's body needs 6 m of water on every side, along x and along y
//! (`creatures.ron`), so a slot narrower than about 8.5 m keeps
//! it out whichever way it runs. Its jaw still reaches in from the mouth; the
//! bend and the depth are there for that.
//!
//! Like the spurs, clefts are in the navigation graph, so Moss can lead a sub
//! out of one, but not in the Listener's, and no chart or survey shows them.

use glam::{Vec2, Vec3};
use pinger_core::units::SLICE_SPACING_M;
use pinger_core::{Cell, MaterialId, Seed, TrenchPos};
use pinger_trench::{WALL_RAMP_M, wall_cell};
use serde::{Deserialize, Serialize};

use crate::carve::{PassagePath, from_vec, is_water, to_vec};
use crate::config::GenConfig;
use crate::graph::{Draw, MacroGraph, PassageWidth};

/// A blind crack in a wall. All its points are at one depth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cleft {
    /// The passage (index into [`MacroGraph::passages`]) it was cut from; the
    /// root may lie in one of the rooms that passage joins.
    pub passage: usize,
    /// On that passage's centreline, in open water.
    pub root: TrenchPos,
    /// Where the wall was: the mouth.
    pub mouth: TrenchPos,
    /// The bend.
    pub elbow: TrenchPos,
    /// The blind end.
    pub end: TrenchPos,
    /// Half its width, metres.
    pub radius_m: f32,
    /// Half its height before the rounded roof and floor, metres.
    pub half_height_m: f32,
}

impl Cleft {
    /// From the mouth to the blind end, metres.
    pub fn depth_m(&self) -> f32 {
        to_vec(self.mouth).distance(to_vec(self.elbow))
            + to_vec(self.elbow).distance(to_vec(self.end))
    }

    /// Whether `p` lies in the crack behind its mouth, the walls included.
    pub(crate) fn holds(&self, p: TrenchPos) -> bool {
        let slot = Slot {
            points: [self.mouth, self.elbow, self.end].map(|q| to_vec(q).truncate()),
            z: self.mouth.z,
            half_height_m: self.half_height_m,
            radius_m: self.radius_m,
        };
        slot.sdf(to_vec(p)) <= 1.0
    }
}

/// Step of the march to the wall, metres.
const MARCH_M: f32 = 0.5;
/// The cut starts this far before the wall, metres: no lip is left.
const LEAD_IN_M: f32 = 4.0;
/// Rock is asked for behind a line across the crack this far past the wall,
/// metres: nearer the mouth the wall itself is in the margin, and it is rarely
/// flat. The Listener's centre gets no further in than this either.
const MOUTH_M: f32 = 6.0;
/// Joints of the cut stay this far inside the band's sides, metres.
const SIDE_MARGIN_M: f32 = 4.0;

/// The carved slices as one dense field, looked up at the nearest slice.
pub(crate) struct Slices<'a> {
    /// One dense slice after another, from the top.
    pub cells: Vec<&'a mut [Cell]>,
    pub width: usize,
    pub height: usize,
    pub top_m: f32,
}

impl Slices<'_> {
    /// Whether `p` is water; outside the band is rock.
    fn is_water(&self, p: Vec3) -> bool {
        let (x, y) = (p.x.floor(), p.y.floor());
        let s = ((p.z - self.top_m) / SLICE_SPACING_M).round();
        x >= 0.0
            && y >= 0.0
            && s >= 0.0
            && (x as usize) < self.width
            && (y as usize) < self.height
            && (s as usize) < self.cells.len()
            && is_water(self.cells[s as usize][y as usize * self.width + x as usize])
    }

    /// Open water all the way from `a` to `b`, every metre.
    fn open_line(&self, a: Vec3, b: Vec3) -> bool {
        let n = a.distance(b).ceil().max(1.0) as u32;
        (0..=n).all(|i| self.is_water(a.lerp(b, i as f32 / n as f32)))
    }

    /// Every cell within `reach` of `slot`: its slice, its index in it and its
    /// signed distance to the slot.
    fn near(&self, slot: &Slot, reach: f32) -> Vec<(usize, usize, f32)> {
        let mut out = Vec::new();
        let r = slot.radius_m + reach;
        let (lo, hi) = (slot.min() - r, slot.max() + r);
        let (x0, y0) = (
            lo.x.floor().max(0.0) as usize,
            lo.y.floor().max(0.0) as usize,
        );
        let x1 = (hi.x.ceil().max(0.0) as usize).min(self.width);
        let y1 = (hi.y.ceil().max(0.0) as usize).min(self.height);
        for s in 0..self.cells.len() {
            let z = self.top_m + s as f32 * SLICE_SPACING_M;
            if (z - slot.z).abs() > slot.half_height_m + r {
                continue;
            }
            for y in y0..y1 {
                for x in x0..x1 {
                    let d = slot.sdf(Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z));
                    if d <= reach {
                        out.push((s, y * self.width + x, d));
                    }
                }
            }
        }
        out
    }
}

/// A bent vertical slot with rounded edges: `points` at depth `z`.
struct Slot {
    points: [Vec2; 3],
    z: f32,
    half_height_m: f32,
    radius_m: f32,
}

impl Slot {
    fn min(&self) -> Vec2 {
        self.points[0].min(self.points[1]).min(self.points[2])
    }

    fn max(&self) -> Vec2 {
        self.points[0].max(self.points[1]).max(self.points[2])
    }

    fn sdf(&self, p: Vec3) -> f32 {
        let flat = self
            .points
            .windows(2)
            .map(|w| {
                let ab = w[1] - w[0];
                let t = (p.truncate() - w[0]).dot(ab) / ab.length_squared().max(1e-9);
                p.truncate().distance(w[0] + ab * t.clamp(0.0, 1.0))
            })
            .fold(f32::INFINITY, f32::min);
        let up = ((p.z - self.z).abs() - self.half_height_m).max(0.0);
        flat.hypot(up) - self.radius_m
    }
}

/// A point of a passage's centreline.
struct Sample {
    path: usize,
    /// Metres from the start of its path.
    along_m: f32,
    at: Vec3,
}

/// A way out of the Listener's reach.
struct Refuge {
    path: usize,
    along_m: f32,
    /// From the centreline to the mouth, metres.
    across_m: f32,
    mouth: Vec3,
}

/// Cut the clefts into `slices`. See the [module docs](self).
pub(crate) fn cut_clefts(
    seed: Seed,
    cfg: &GenConfig,
    graph: &MacroGraph,
    paths: &[PassagePath],
    slices: &mut Slices<'_>,
) -> Vec<Cleft> {
    let c = &cfg.clefts;
    let mut clefts = Vec::new();
    if c.max == 0 {
        return clefts;
    }
    let mut draw = Draw::new(seed);
    let wide = |path: &&PassagePath| graph.passages[path.passage].width != PassageWidth::Squeeze;
    let samples: Vec<Sample> = paths
        .iter()
        .filter(wide)
        .flat_map(|path| sample(path, c.sample_m))
        .collect();
    // A squeeze's own mouths serve too. Its centreline is no sample's path.
    let mut refuges: Vec<Refuge> = paths
        .iter()
        .filter(|path| !wide(path))
        .flat_map(|path| {
            let p = &graph.passages[path.passage];
            [p.a, p.b].map(|at| Refuge {
                path: path.passage,
                along_m: 0.0,
                across_m: 0.0,
                mouth: to_vec(at),
            })
        })
        .collect();
    let ahead = (c.reach_m / c.sample_m).floor() as usize;
    for i in 0..samples.len() {
        if clefts.len() >= c.max as usize {
            break;
        }
        let here = &samples[i];
        let served = refuges.iter().any(|r| {
            (r.path == here.path && (r.along_m - here.along_m).abs() + r.across_m <= c.reach_m)
                || (r.mouth.distance(here.at) <= c.reach_m && slices.open_line(r.mouth, here.at))
        });
        if served {
            continue;
        }
        let found = (0..=ahead).rev().find_map(|k| {
            let root = samples.get(i + k).filter(|s| s.path == here.path)?;
            let left_m = c.reach_m - (root.along_m - here.along_m);
            (0..c.attempts).find_map(|_| try_cleft(&mut draw, cfg, slices, root, left_m))
        });
        if let Some((cleft, refuge)) = found {
            refuges.push(refuge);
            clefts.push(cleft);
        }
    }
    clefts
}

/// The centreline of `path` every `step_m`, its ends included.
fn sample(path: &PassagePath, step_m: f32) -> Vec<Sample> {
    let n = (path.length_m() / step_m).ceil().max(1.0) as u32;
    let length = path.length_m();
    let points: Vec<Vec3> = path.points.iter().map(|&p| to_vec(p)).collect();
    (0..=n)
        .map(|k| {
            let along_m = length * k as f32 / n as f32;
            let mut left = along_m;
            let mut at = points[points.len() - 1];
            for w in points.windows(2) {
                let len = w[0].distance(w[1]);
                if left <= len {
                    at = w[0].lerp(w[1], left / len.max(1e-6));
                    break;
                }
                left -= len;
            }
            Sample {
                path: path.passage,
                along_m,
                at,
            }
        })
        .collect()
}

/// Draw one cleft from `root` with its mouth at most `left_m` away, and cut it
/// if the rock is there.
fn try_cleft(
    draw: &mut Draw,
    cfg: &GenConfig,
    slices: &mut Slices<'_>,
    root: &Sample,
    left_m: f32,
) -> Option<(Cleft, Refuge)> {
    let c = &cfg.clefts;
    // Always the same draws, whatever is refused below.
    let dir = draw.direction();
    let radius_m = draw.span(c.radius_m);
    let depth_m = draw.span(c.depth_m);
    let elbow_m = draw.span(c.elbow_m);
    let turn = draw.span(c.bend_deg).to_radians();
    let turn = if draw.unit() < 0.5 { turn } else { -turn };

    let top = slices.top_m;
    let z = top + ((root.at.z - top) / SLICE_SPACING_M).round() * SLICE_SPACING_M;
    let high = c.half_height_m + radius_m;
    let keep = high + c.rock_m;
    if z - keep < cfg.band.top_m + cfg.band.roof_margin_m
        || z + keep > cfg.band.bottom_m() - cfg.band.roof_margin_m
    {
        return None;
    }
    // One side of every thermocline, wherever in its slot that ends up.
    if cfg
        .thermoclines
        .iter()
        .any(|t| z + high > t.depth_m.min && z - high < t.depth_m.max)
    {
        return None;
    }
    let from = root.at.truncate();
    let at = |flat: Vec2| flat.extend(z);
    let mut wall_m = 0.0;
    while slices.is_water(at(from + dir * wall_m)) {
        wall_m += MARCH_M;
        if wall_m > left_m {
            return None;
        }
    }
    if wall_m <= LEAD_IN_M {
        return None;
    }
    let mouth = from + dir * wall_m;
    let elbow = mouth + dir * elbow_m;
    let end = elbow + Vec2::from_angle(turn).rotate(dir) * (depth_m - elbow_m);
    let side = SIDE_MARGIN_M + radius_m + c.rock_m;
    let far = Vec2::new(cfg.band.width_m(), cfg.band.height_m()) - side;
    if [elbow, end]
        .iter()
        .any(|p| p.min_element() < side || p.cmpgt(far).any())
    {
        return None;
    }
    let slot = |first: Vec2, radius_m: f32| Slot {
        points: [first, elbow, end],
        z,
        half_height_m: c.half_height_m,
        radius_m,
    };
    // Rock all round, but for the mouth.
    let solid = slices
        .near(&slot(mouth, radius_m), c.rock_m)
        .iter()
        .all(|&(s, i, _)| {
            let cell = Vec2::new((i % slices.width) as f32, (i / slices.width) as f32) + 0.5;
            (cell - mouth).dot(dir) < MOUTH_M || !is_water(slices.cells[s][i])
        });
    if !solid {
        return None;
    }
    for (s, i, d) in slices.near(&slot(mouth - dir * LEAD_IN_M, radius_m), WALL_RAMP_M) {
        let cell = wall_cell(MaterialId::Rock, d);
        if cell.density < slices.cells[s][i].density {
            slices.cells[s][i] = cell;
        }
    }
    let cleft = Cleft {
        passage: root.path,
        root: from_vec(root.at),
        mouth: from_vec(at(mouth)),
        elbow: from_vec(at(elbow)),
        end: from_vec(at(end)),
        radius_m,
        half_height_m: c.half_height_m,
    };
    let refuge = Refuge {
        path: root.path,
        along_m: root.along_m,
        across_m: wall_m,
        mouth: at(mouth),
    };
    Some((cleft, refuge))
}

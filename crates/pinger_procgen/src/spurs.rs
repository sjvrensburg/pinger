//! Spurs (Q315): the wrong turns.
//!
//! The macro graph has no dead ends on purpose (see [`graph`](mod@crate::graph)),
//! so a pilot who follows its passages can never go wrong for long. Spurs are
//! blind side passages added while carving, once the passages' real
//! centrelines are known. One leaves a passage at an inner joint (a fork) or a
//! chamber through its wall, wanders for 50–130 m, narrows, and ends in rock or
//! in a small pocket. Its mouth is as wide as a tunnel's: only the scope or
//! Moss tells them apart.
//!
//! A spur is kept only if it stays in the band, on one side of every
//! thermocline slot, and `min_rock_m` clear of every chamber, passage and
//! other spur (less near its own root, where they have to meet). The noise can
//! still wear through that rock here and there; `tests/spurs.rs` checks that
//! nearly all of them are blind.
//!
//! Spurs are in the navigation graph, so Moss can lead a lost sub out of one,
//! but not in the Listener's: it does not fit.

use glam::{Vec2, Vec3};
use pinger_core::TrenchPos;
use serde::{Deserialize, Serialize};

use crate::carve::PassagePath;
use crate::config::GenConfig;
use crate::graph::{Draw, MacroGraph, PassageKind, segment_cuts};

/// Where a spur leaves the main cave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpurRoot {
    /// From a chamber's centre, through its wall.
    Chamber(usize),
    /// From an inner joint of a passage's carved centreline.
    Passage {
        /// Index into [`MacroGraph::passages`].
        passage: usize,
        /// Index into [`PassagePath::points`].
        joint: usize,
    },
}

/// A blind side passage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spur {
    /// Where it starts.
    pub root: SpurRoot,
    /// Joints, from the root's own point to the blind end.
    pub points: Vec<TrenchPos>,
    /// Carved radius at each joint, before noise, metres.
    pub radii_m: Vec<f32>,
    /// Radius of the pocket it ends in (0: none), metres.
    pub pocket_radius_m: f32,
}

/// A pocket is this much lower than it is wide.
pub(crate) const POCKET_FLATNESS: f32 = 0.6;
/// Distance between the points checked along a spur, metres.
const CHECK_STEP_M: f32 = 4.0;
/// Near its root a spur need only be this many metres from its root's own
/// openings per metre flown: it has to leave them somewhere.
const PART_RATE: f32 = 0.5;

/// A tapered piece of open water another spur must keep away from.
struct Opening {
    a: Vec3,
    b: Vec3,
    radius_m: f32,
    /// The passage it belongs to (`None`: a spur).
    passage: Option<usize>,
}

/// Place the spurs of a carved graph. `lo`..`hi` bounds every joint.
pub(crate) fn place_spurs(
    draw: &mut Draw,
    cfg: &GenConfig,
    graph: &MacroGraph,
    paths: &[PassagePath],
    (lo, hi): (Vec3, Vec3),
) -> Vec<Spur> {
    let c = &cfg.spurs;
    let mut openings: Vec<Opening> = Vec::new();
    for path in paths {
        openings.extend(pieces(&path.points, &path.radii_m, Some(path.passage)));
    }
    // Inner joints of tunnels that lie outside both chambers.
    let mut forks: Vec<(usize, usize)> = Vec::new();
    for path in paths {
        let p = &graph.passages[path.passage];
        if p.kind != PassageKind::Tunnel {
            continue;
        }
        for joint in 1..path.points.len() - 1 {
            let at = path.points[joint];
            let outside = [p.from, p.to].iter().all(|&i| {
                !segment_cuts(&graph.chambers[i], cfg.passages.tunnel_radius_m.max, at, at)
            });
            if outside {
                forks.push((path.passage, joint));
            }
        }
    }

    let mut spurs = Vec::new();
    for _ in 0..draw.count(c.count) {
        for _ in 0..c.attempts {
            let fork = !forks.is_empty() && draw.unit() < c.from_passage;
            let root = if fork {
                let (passage, joint) = forks[draw.index(forks.len())];
                SpurRoot::Passage { passage, joint }
            } else {
                SpurRoot::Chamber(draw.index(graph.chambers.len()))
            };
            let spur = grow(draw, cfg, graph, paths, root);
            if fits(cfg, graph, &openings, &spur, lo, hi) {
                openings.extend(pieces(&spur.points, &spur.radii_m, None));
                spurs.push(spur);
                break;
            }
        }
    }
    spurs
}

fn pieces<'a>(
    points: &'a [TrenchPos],
    radii: &'a [f32],
    passage: Option<usize>,
) -> impl Iterator<Item = Opening> + 'a {
    points
        .windows(2)
        .zip(radii.windows(2))
        .map(move |(p, r)| Opening {
            a: to_vec(p[0]),
            b: to_vec(p[1]),
            radius_m: r[0].max(r[1]),
            passage,
        })
}

/// A random spur from `root`, not yet checked against anything.
fn grow(
    draw: &mut Draw,
    cfg: &GenConfig,
    graph: &MacroGraph,
    paths: &[PassagePath],
    root: SpurRoot,
) -> Spur {
    let c = &cfg.spurs;
    let mut length = draw.span(c.length_m);
    let (start, mut dir) = match root {
        SpurRoot::Chamber(i) => {
            let ch = &graph.chambers[i];
            // The part inside the chamber is not part of its length.
            length += ch.radius_m;
            (to_vec(ch.centre), draw.direction())
        }
        SpurRoot::Passage { passage, joint } => {
            let points = &paths[passage].points;
            let along = (to_vec(points[joint + 1]) - to_vec(points[joint - 1])).truncate();
            let along = along.try_normalize().unwrap_or(Vec2::X);
            let side = if draw.unit() < 0.5 { 1.0 } else { -1.0 };
            let dir = along.perp() * side + along * (0.7 * draw.signed());
            (to_vec(points[joint]), dir.normalize())
        }
    };
    let n = (length / c.segment_m).ceil().max(2.0) as u32;
    let step = length / n as f32;
    let (mouth, end) = (draw.span(c.mouth_radius_m), draw.span(c.end_radius_m));
    let mut at = start;
    let mut points = vec![from_vec(at)];
    let mut radii = vec![mouth];
    for k in 1..=n {
        if k > 1 {
            dir = (dir + dir.perp() * (c.turn * draw.signed())).normalize();
        }
        at += (dir * step).extend(c.slope * step * draw.signed());
        points.push(from_vec(at));
        radii.push(mouth + (end - mouth) * k as f32 / n as f32);
    }
    let pocket_radius_m = if draw.unit() < c.pocket {
        draw.span(c.pocket_radius_m)
    } else {
        0.0
    };
    Spur {
        root,
        points,
        radii_m: radii,
        pocket_radius_m,
    }
}

/// Whether `spur` keeps its rock. See the [module docs](self).
fn fits(
    cfg: &GenConfig,
    graph: &MacroGraph,
    openings: &[Opening],
    spur: &Spur,
    lo: Vec3,
    hi: Vec3,
) -> bool {
    let rock = cfg.spurs.min_rock_m;
    let root_z = spur.points[0].z;
    let own_chamber = match spur.root {
        SpurRoot::Chamber(i) => Some(i),
        SpurRoot::Passage { .. } => None,
    };
    let own = |o: &Opening| match (spur.root, o.passage) {
        (SpurRoot::Passage { passage, .. }, Some(k)) => k == passage,
        (SpurRoot::Chamber(i), Some(k)) => graph.passages[k].from == i || graph.passages[k].to == i,
        (_, None) => false,
    };
    let same_layer = |z: f32| {
        cfg.thermoclines.iter().all(|t| {
            (z < t.depth_m.min && root_z < t.depth_m.min)
                || (z > t.depth_m.max && root_z > t.depth_m.max)
        })
    };
    let last = spur.points.len() - 1;
    let mut flown = 0.0;
    for k in 0..last {
        let (a, b) = (to_vec(spur.points[k]), to_vec(spur.points[k + 1]));
        let pocket = if k + 1 == last {
            spur.pocket_radius_m
        } else {
            0.0
        };
        if b.cmplt(lo + pocket).any() || b.cmpgt(hi - pocket).any() || !same_layer(b.z) {
            return false;
        }
        let radius = spur.radii_m[k].max(spur.radii_m[k + 1]);
        let cut = graph.chambers.iter().enumerate().any(|(i, c)| {
            Some(i) != own_chamber
                && (segment_cuts(c, radius + rock, spur.points[k], spur.points[k + 1])
                    || (pocket > 0.0
                        && segment_cuts(c, pocket + rock, spur.points[last], spur.points[last])))
        });
        if cut {
            return false;
        }
        let length = a.distance(b);
        let steps = (length / CHECK_STEP_M).ceil().max(1.0) as u32;
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            let p = a.lerp(b, t);
            let r = if s == steps {
                radius.max(pocket)
            } else {
                radius
            };
            let clear = openings.iter().all(|o| {
                let need = r + o.radius_m + rock;
                let need = if own(o) {
                    need.min(PART_RATE * (flown + t * length))
                } else {
                    need
                };
                to_segment(p, o.a, o.b) >= need
            });
            if !clear {
                return false;
            }
        }
        flown += length;
    }
    // The blind end is well outside the chamber it left.
    own_chamber.is_none_or(|i| {
        let end = spur.points[last];
        !segment_cuts(
            &graph.chambers[i],
            spur.pocket_radius_m.max(spur.radii_m[last]) + rock,
            end,
            end,
        )
    })
}

/// Distance from `p` to the segment `a`–`b`.
fn to_segment(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 1e-9 {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

fn to_vec(p: TrenchPos) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn from_vec(v: Vec3) -> TrenchPos {
    TrenchPos::new(v.x, v.y, v.z)
}

//! A survey of a sector as the support ship charts it (Q324): its rooms and
//! main passages, and a low-poly wireframe of their walls.
//!
//! The [`Survey`] says which rooms and passages are charted; whoever makes it
//! leaves out what the chart does not know (the blind side passages). The
//! [`Wireframe`] is measured from the real rock: around each room and along
//! each passage, rays run outward from the middle until they hit rock. A ray
//! that finds none within reach has gone down an opening, so its corner is
//! bridged from its neighbours. That keeps every wall closed and gives **no
//! hint of an uncharted opening**.
//!
//! [`Shell::slice`] cuts the walls with a level plane: the outline the scope
//! would draw at that depth, less the openings.
//!
//! Positions are world metres, `z` the depth, positive down.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};
use pinger_core::{DensityField, TrenchPos};

/// Rays advance by this much, metres.
const RAY_STEP_M: f32 = 0.5;
/// Rings of a room lie at these fractions of the way from its middle to its
/// ceiling and floor.
const ROOM_LEVELS: [f32; 2] = [0.45, 0.85];

/// A charted room.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurveyRoom {
    /// A point in open water in its middle.
    pub centre: TrenchPos,
    /// Horizontal radius, metres.
    pub radius_m: f32,
    /// Depth of its ceiling, metres.
    pub top_m: f32,
    /// Depth of its floor, metres.
    pub bottom_m: f32,
}

impl SurveyRoom {
    /// Whether `p` is in the ellipsoid the room fills, grown by `scale`.
    fn holds(&self, p: Vec3, scale: f32) -> bool {
        let half = 0.5 * (self.bottom_m - self.top_m);
        let mid = 0.5 * (self.bottom_m + self.top_m);
        if self.radius_m <= 0.0 || half <= 0.0 {
            return false;
        }
        let d = Vec3::new(
            (p.x - self.centre.x) / self.radius_m,
            (p.y - self.centre.y) / self.radius_m,
            (p.z - mid) / half,
        );
        d.length() < scale
    }

    /// The horizontal distance between `p` and the room's middle, in its
    /// radii, and the vertical one in its half heights: the larger of both.
    /// Below 1 `p` is in the room's bounding cylinder.
    pub fn nearness(&self, p: TrenchPos) -> f32 {
        let half = (0.5 * (self.bottom_m - self.top_m)).max(1.0);
        let mid = 0.5 * (self.bottom_m + self.top_m);
        let r = (p.x - self.centre.x).hypot(p.y - self.centre.y) / self.radius_m.max(1.0);
        r.max((p.z - mid).abs() / half)
    }
}

/// A charted passage between two rooms.
#[derive(Debug, Clone, PartialEq)]
pub struct SurveyPassage {
    /// Index into [`Survey::rooms`] of the room it starts in.
    pub from: usize,
    /// Index into [`Survey::rooms`] of the room it ends in.
    pub to: usize,
    /// Its centreline, from room to room.
    pub path: Vec<TrenchPos>,
    /// Its radius, metres (the mean along it).
    pub radius_m: f32,
}

/// The charted part of a sector.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Survey {
    /// Rooms.
    pub rooms: Vec<SurveyRoom>,
    /// Main passages.
    pub passages: Vec<SurveyPassage>,
}

impl Survey {
    /// The room `p` is in, or the nearest one ([`SurveyRoom::nearness`]).
    pub fn room_at(&self, p: TrenchPos) -> Option<usize> {
        (0..self.rooms.len()).min_by(|&a, &b| {
            self.rooms[a]
                .nearness(p)
                .total_cmp(&self.rooms[b].nearness(p))
        })
    }
}

/// How finely a [`Wireframe`] is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireDetail {
    /// Corners of a room's rings (at least 3).
    pub room_corners: usize,
    /// Corners of a passage's rings (at least 3).
    pub passage_corners: usize,
    /// Distance between a passage's rings, metres.
    pub passage_step_m: f32,
    /// A ray that meets no rock within this many radii went down an opening.
    pub reach: f32,
}

impl Default for WireDetail {
    fn default() -> Self {
        Self {
            room_corners: 12,
            passage_corners: 6,
            passage_step_m: 18.0,
            reach: 1.35,
        }
    }
}

/// The walls of one room or passage: closed rings joined corner to corner.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shell {
    /// Rings of equally many corners, top to bottom or end to end.
    pub rings: Vec<Vec<Vec3>>,
    /// The points that close a room above its first and below its last ring;
    /// a passage is open at its ends.
    pub caps: Option<[Vec3; 2]>,
}

impl Shell {
    /// Its lines, each once.
    pub fn edges(&self) -> Vec<[Vec3; 2]> {
        let mut out = Vec::new();
        for ring in &self.rings {
            out.extend((0..ring.len()).map(|k| [ring[k], ring[(k + 1) % ring.len()]]));
        }
        for w in self.rings.windows(2) {
            out.extend(w[0].iter().zip(&w[1]).map(|(&a, &b)| [a, b]));
        }
        if let (Some([top, bottom]), Some(first), Some(last)) =
            (self.caps, self.rings.first(), self.rings.last())
        {
            out.extend(first.iter().map(|&c| [top, c]));
            out.extend(last.iter().map(|&c| [bottom, c]));
        }
        out
    }

    /// Its faces as triangles.
    fn triangles(&self) -> Vec<[Vec3; 3]> {
        let mut out = Vec::new();
        for w in self.rings.windows(2) {
            let n = w[0].len();
            for k in 0..n {
                let j = (k + 1) % n;
                out.push([w[0][k], w[0][j], w[1][k]]);
                out.push([w[0][j], w[1][j], w[1][k]]);
            }
        }
        if let (Some([top, bottom]), Some(first), Some(last)) =
            (self.caps, self.rings.first(), self.rings.last())
        {
            for (cap, ring) in [(top, first), (bottom, last)] {
                let n = ring.len();
                out.extend((0..n).map(|k| [cap, ring[k], ring[(k + 1) % n]]));
            }
        }
        out
    }

    /// Where a level plane at `depth_m` cuts the walls, as line pieces.
    pub fn slice(&self, depth_m: f32) -> Vec<[Vec3; 2]> {
        let cut = |a: Vec3, b: Vec3| {
            ((a.z < depth_m) != (b.z < depth_m)).then(|| {
                let p = a.lerp(b, (depth_m - a.z) / (b.z - a.z));
                Vec3::new(p.x, p.y, depth_m)
            })
        };
        self.triangles()
            .into_iter()
            .filter_map(|[a, b, c]| {
                let mut cuts = [cut(a, b), cut(b, c), cut(c, a)].into_iter().flatten();
                Some([cuts.next()?, cuts.next()?])
            })
            .collect()
    }
}

/// The walls of a [`Survey`], in its order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wireframe {
    /// One per room.
    pub rooms: Vec<Shell>,
    /// One per passage: the part between its two rooms.
    pub passages: Vec<Shell>,
}

impl Wireframe {
    /// Measure `survey`'s walls in `rock`. The same input always gives the
    /// same wireframe.
    pub fn measure(survey: &Survey, rock: &dyn DensityField, detail: &WireDetail) -> Self {
        Self {
            rooms: survey
                .rooms
                .iter()
                .map(|r| room_shell(r, rock, detail))
                .collect(),
            passages: survey
                .passages
                .iter()
                .map(|p| passage_shell(survey, p, rock, detail))
                .collect(),
        }
    }

    /// Every shell, rooms first.
    pub fn shells(&self) -> impl Iterator<Item = &Shell> {
        self.rooms.iter().chain(&self.passages)
    }

    /// The least and greatest corner of its bounding box; `None` when empty.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.shells()
            .flat_map(|s| {
                s.rings
                    .iter()
                    .flatten()
                    .copied()
                    .chain(s.caps.into_iter().flatten())
            })
            .fold(None, |acc, p| {
                Some(acc.map_or((p, p), |(lo, hi): (Vec3, Vec3)| (lo.min(p), hi.max(p))))
            })
    }

    /// A circle over the ground that holds every ring (nearly the smallest),
    /// as its middle and radius, metres; `None` when empty.
    pub fn girth(&self) -> Option<(Vec2, f32)> {
        let points: Vec<Vec2> = self
            .shells()
            .flat_map(|s| s.rings.iter().flatten())
            .map(|p| p.truncate())
            .collect();
        let mut middle = *points.first()?;
        let farthest = |m: Vec2| {
            points
                .iter()
                .copied()
                .max_by(|a, b| a.distance(m).total_cmp(&b.distance(m)))
                .unwrap_or(m)
        };
        // Ever smaller steps toward the farthest point (Badoiu and Clarkson).
        for i in 2..200 {
            middle += (farthest(middle) - middle) / i as f32;
        }
        Some((middle, farthest(middle).distance(middle)))
    }
}

fn to_vec(p: TrenchPos) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn solid(rock: &dyn DensityField, p: Vec3) -> bool {
    rock.is_solid(TrenchPos::new(p.x, p.y, p.z))
}

/// How far from `from` along the unit vector `dir` the rock is; `None` when
/// there is none within `reach_m`.
fn distance_to_rock(rock: &dyn DensityField, from: Vec3, dir: Vec3, reach_m: f32) -> Option<f32> {
    let steps = (reach_m / RAY_STEP_M).ceil() as usize;
    (0..=steps)
        .map(|i| i as f32 * RAY_STEP_M)
        .find(|&d| solid(rock, from + dir * d))
}

/// Fill the corners whose ray went down an opening from the nearest ones on
/// either side; all of them open gives `fallback`.
fn bridge(hits: &[Option<f32>], fallback: f32) -> Vec<f32> {
    let n = hits.len();
    let nearest = |k: usize, step: usize| {
        (1..n).find_map(|i| hits[(k + i * step) % n].map(|d| (i as f32, d)))
    };
    (0..n)
        .map(|k| {
            hits[k].unwrap_or_else(|| match (nearest(k, 1), nearest(k, n - 1)) {
                (Some((i, a)), Some((j, b))) => (a * j + b * i) / (i + j),
                _ => fallback,
            })
        })
        .collect()
}

/// A ring around `at` in the plane of the unit vectors `u` and `v`.
fn ring(
    rock: &dyn DensityField,
    at: Vec3,
    (u, v): (Vec3, Vec3),
    corners: usize,
    radius_m: f32,
    reach: f32,
) -> Vec<Vec3> {
    let n = corners.max(3);
    let dirs: Vec<Vec3> = (0..n)
        .map(|k| {
            let (s, c) = (TAU * k as f32 / n as f32).sin_cos();
            u * c + v * s
        })
        .collect();
    let hits: Vec<Option<f32>> = dirs
        .iter()
        .map(|&d| distance_to_rock(rock, at, d, radius_m * reach))
        .collect();
    bridge(&hits, radius_m)
        .into_iter()
        .zip(dirs)
        .map(|(r, d)| at + d * r)
        .collect()
}

fn mean(points: &[Vec3]) -> Vec3 {
    points.iter().sum::<Vec3>() / points.len().max(1) as f32
}

fn room_shell(room: &SurveyRoom, rock: &dyn DensityField, detail: &WireDetail) -> Shell {
    let centre = to_vec(room.centre);
    let level = |at: Vec3| {
        ring(
            rock,
            at,
            (Vec3::X, Vec3::Y),
            detail.room_corners,
            room.radius_m,
            detail.reach,
        )
    };
    let middle = level(centre);
    // From the middle to `end_m`: rings around the middle of the one before,
    // since a room may lean; then the point that closes it.
    let half = |dir: f32, end_m: f32| {
        let charted = (end_m - centre.z).abs().max(RAY_STEP_M);
        let height = distance_to_rock(rock, centre, Vec3::Z * dir, charted * detail.reach)
            .unwrap_or(charted)
            .max(RAY_STEP_M);
        let mut axis = mean(&middle);
        let mut rings = Vec::new();
        for f in ROOM_LEVELS {
            let at = Vec3::new(axis.x, axis.y, centre.z + dir * f * height);
            if solid(rock, at) {
                break;
            }
            let r = level(at);
            axis = mean(&r);
            rings.push(r);
        }
        (rings, Vec3::new(axis.x, axis.y, centre.z + dir * height))
    };
    let (up, top) = half(-1.0, room.top_m);
    let (down, bottom) = half(1.0, room.bottom_m);
    let mut rings: Vec<Vec<Vec3>> = up.into_iter().rev().collect();
    rings.push(middle);
    rings.extend(down);
    Shell {
        rings,
        caps: Some([top, bottom]),
    }
}

/// Points every `step_m` along `path`, both ends included.
fn along(path: &[TrenchPos], step_m: f32) -> Vec<Vec3> {
    let points: Vec<Vec3> = path.iter().map(|&p| to_vec(p)).collect();
    let length: f32 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    if points.len() < 2 || length <= 0.0 {
        return points;
    }
    let n = (length / step_m.max(1.0)).ceil().max(1.0) as usize;
    let at = |mut s: f32| {
        for w in points.windows(2) {
            let l = w[0].distance(w[1]);
            if s <= l && l > 0.0 {
                return w[0].lerp(w[1], s / l);
            }
            s -= l;
        }
        points[points.len() - 1]
    };
    (0..=n).map(|i| at(length * i as f32 / n as f32)).collect()
}

fn passage_shell(
    survey: &Survey,
    passage: &SurveyPassage,
    rock: &dyn DensityField,
    detail: &WireDetail,
) -> Shell {
    let points = along(&passage.path, detail.passage_step_m);
    let ends = [passage.from, passage.to].map(|i| survey.rooms.get(i));
    let mut rings = Vec::new();
    // The ring's frame is carried along the way, so its corners do not twist.
    let mut u = Vec3::ZERO;
    for (i, &at) in points.iter().enumerate() {
        let before = points[i.saturating_sub(1)];
        let after = points[(i + 1).min(points.len() - 1)];
        let Some(dir) = (after - before).try_normalize() else {
            continue;
        };
        u = (u - dir * u.dot(dir))
            .try_normalize()
            .unwrap_or_else(|| dir.any_orthonormal_vector());
        // The rooms draw their own walls; and a joint in rock has none.
        if ends.iter().flatten().any(|r| r.holds(at, 0.9)) || solid(rock, at) {
            continue;
        }
        rings.push(ring(
            rock,
            at,
            (u, dir.cross(u)),
            detail.passage_corners,
            passage.radius_m,
            detail.reach.max(1.6),
        ));
    }
    Shell { rings, caps: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_test_sector;

    /// Water where `open` says so, rock elsewhere.
    struct Cave<F: Fn(Vec3) -> bool + Send + Sync>(F);

    impl<F: Fn(Vec3) -> bool + Send + Sync> DensityField for Cave<F> {
        fn density(&self, p: TrenchPos) -> f32 {
            if (self.0)(to_vec(p)) { 0.0 } else { 1.0 }
        }

        fn gradient(&self, _: TrenchPos) -> Vec3 {
            Vec3::ZERO
        }
    }

    const ROOM: SurveyRoom = SurveyRoom {
        centre: TrenchPos::new(0.0, 0.0, 100.0),
        radius_m: 20.0,
        top_m: 90.0,
        bottom_m: 110.0,
    };

    fn in_room(p: Vec3) -> bool {
        ROOM.holds(p, 1.0)
    }

    fn survey_of(rooms: Vec<SurveyRoom>) -> Survey {
        Survey {
            rooms,
            passages: Vec::new(),
        }
    }

    fn test_survey() -> Survey {
        let s = shared_test_sector();
        Survey {
            rooms: s
                .chambers
                .iter()
                .map(|c| SurveyRoom {
                    centre: c.centre,
                    radius_m: c.radius_m,
                    top_m: c.ceiling_m,
                    bottom_m: c.floor_m,
                })
                .collect(),
            passages: s
                .passages()
                .iter()
                .map(|p| SurveyPassage {
                    from: p.from,
                    to: p.to,
                    path: vec![p.a, p.b],
                    radius_m: p.radius_m,
                })
                .collect(),
        }
    }

    #[test]
    fn a_rooms_walls_stand_where_the_rock_begins() {
        let w = Wireframe::measure(
            &survey_of(vec![ROOM]),
            &Cave(in_room),
            &WireDetail::default(),
        );
        let shell = &w.rooms[0];
        assert_eq!(shell.rings.len(), 5);
        for c in shell.rings.iter().flatten() {
            let d = Vec3::new(c.x / 20.0, c.y / 20.0, (c.z - 100.0) / 10.0).length();
            assert!((0.95..1.06).contains(&d), "{c}: {d}");
        }
        let [top, bottom] = shell.caps.expect("closed");
        assert!((top.z - 90.0).abs() <= RAY_STEP_M && (bottom.z - 110.0).abs() <= RAY_STEP_M);
    }

    #[test]
    fn an_opening_the_survey_does_not_chart_leaves_no_mark() {
        // A side passage east, a little wider than the rays are apart.
        let spur = |p: Vec3| p.x > 0.0 && p.x < 80.0 && p.y.hypot(p.z - 100.0) < 6.0;
        let detail = WireDetail::default();
        let survey = survey_of(vec![ROOM]);
        let plain = Wireframe::measure(&survey, &Cave(in_room), &detail);
        let holed = Wireframe::measure(&survey, &Cave(|p| in_room(p) || spur(p)), &detail);
        for (a, b) in plain.rooms[0]
            .rings
            .iter()
            .flatten()
            .zip(holed.rooms[0].rings.iter().flatten())
        {
            assert!(a.distance(*b) < 1.0, "{a} moved to {b}");
        }
    }

    #[test]
    fn a_plane_cuts_a_room_in_one_closed_outline() {
        let w = Wireframe::measure(
            &survey_of(vec![ROOM]),
            &Cave(in_room),
            &WireDetail::default(),
        );
        let shell = &w.rooms[0];
        let cut = shell.slice(103.0);
        assert!(cut.len() >= 12, "{}", cut.len());
        for [a, b] in &cut {
            assert_eq!((a.z, b.z), (103.0, 103.0));
            for p in [a, b] {
                let shared = cut
                    .iter()
                    .flatten()
                    .filter(|q| q.distance(*p) < 1e-3)
                    .count();
                assert!(shared >= 2, "a loose end at {p}");
            }
        }
        let widest = |d: f32| {
            shell
                .slice(d)
                .iter()
                .flatten()
                .map(|p| p.truncate().length())
                .fold(0.0, f32::max)
        };
        assert!(widest(100.5) > widest(107.0));
        assert!(shell.slice(80.0).is_empty() && shell.slice(120.0).is_empty());
    }

    #[test]
    fn the_test_sectors_passages_join_its_rooms() {
        let survey = test_survey();
        let sector = shared_test_sector();
        let w = Wireframe::measure(&survey, &sector.volume, &WireDetail::default());
        assert_eq!((w.rooms.len(), w.passages.len()), (4, 4));
        for (p, shell) in survey.passages.iter().zip(&w.passages) {
            assert!(shell.rings.len() >= 2, "{} -> {}", p.from, p.to);
            assert!(shell.caps.is_none());
            // A ring's corners stand about a radius off its middle, and the
            // rings do not twist: a long edge is about one step.
            for r in &shell.rings {
                let m = mean(r);
                for c in r {
                    assert!((0.4..1.7).contains(&(c.distance(m) / p.radius_m)), "{c}");
                }
            }
            for pair in shell.rings.windows(2) {
                let step = mean(&pair[0]).distance(mean(&pair[1]));
                for (a, b) in pair[0].iter().zip(&pair[1]) {
                    assert!(a.distance(*b) < step + p.radius_m, "twisted");
                }
            }
        }
        let (lo, hi) = w.bounds().expect("not empty");
        assert!(lo.x > 0.0 && hi.x < 512.0 && lo.z > 3000.0 && hi.z < 3300.0);
        let (middle, radius) = w.girth().expect("not empty");
        assert!(
            w.shells()
                .flat_map(|s| s.rings.iter().flatten())
                .all(|p| p.truncate().distance(middle) <= radius)
        );
        let box_radius = 0.5 * (hi - lo).truncate().length();
        assert!(radius <= 1.01 * box_radius, "{radius} of {box_radius}");
        assert_eq!(
            w,
            Wireframe::measure(&survey, &sector.volume, &WireDetail::default())
        );
    }

    #[test]
    fn a_point_belongs_to_the_room_around_it() {
        let survey = test_survey();
        for (i, r) in survey.rooms.iter().enumerate() {
            let near = TrenchPos::new(r.centre.x + 5.0, r.centre.y - 5.0, r.bottom_m - 1.0);
            assert_eq!(survey.room_at(near), Some(i));
        }
        assert_eq!(Survey::default().room_at(TrenchPos::default()), None);
    }

    #[test]
    fn openings_are_bridged_from_both_sides() {
        assert_eq!(
            bridge(&[Some(4.0), None, None, Some(1.0)], 9.0),
            [4.0, 3.0, 2.0, 1.0]
        );
        assert_eq!(bridge(&[None, None, None], 9.0), [9.0; 3]);
        assert_eq!(bridge(&[None, Some(2.0), None], 9.0), [2.0; 3]);
    }
}

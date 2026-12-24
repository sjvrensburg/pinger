//! What a ping draws of the Listener (Q303, Q334): a swimming eel, not the
//! ellipse of its hitbox.
//!
//! The [`Footprint`] ellipse stays what the body *is* for the rules: the hull
//! contact, the sounder's beam and the oracle all read it. The [`Silhouette`]
//! is only what is written into the wave window and the ghost slices, so it
//! is what a ping shows and what the sound vanishes into. It lies along the
//! ellipse:
//!
//! ```text
//!     tail                                                 neck  head
//!              ____                    ____
//!   ~-__   _-=######=-_            _-=#######=--____      __=#####>
//!       -==##/     \###=-__    __-=###/     \#########==#######/
//!                      -=######=-
//!   s = 1                                                     s = 0
//! ```
//!
//! * a **spine** from the nose (`s` 0) to the tip of the tail (`s` 1), a wave
//!   that runs backwards along the whole body and grows towards the tail
//!   ([`SilhouetteTuning::waves`], [`SilhouetteTuning::swing_m`]), bent along
//!   the turn the body is making ([`Pose::bend`]);
//! * a **girth** about the spine: a blunt head, a neck, and a long taper
//!   ([`SilhouetteTuning::girth_m`]).
//!
//! It is much slimmer than the ellipse and its tail swings through most of
//! the ellipse's width, so the hit is not exactly the drawing (the project
//! lead's choice in Q303 and Q305: the hitbox stays).
//!
//! # Swimming
//! The wave runs at `swim_idle_hz + swim_hz_per_mps * speed`: it treads water
//! slowly at rest and works hard in a chase. [`Swim`] is that state, one per
//! body, advanced every [`SilhouetteTuning::pose_step_s`] from how far the
//! body moved and turned ([`Swim::advance`]).
//!
//! # Determinism
//! The swimming advances in `FixedUpdate` from the body's own movement, is
//! hashed with the body, and starts at a phase given by the body's id. The
//! rasters it gives are hashed with the overlay.

use bevy::prelude::*;
use pinger_core::CellCoord;
use pinger_core::units::{CELL_SIZE_M, FIXED_TICK_HZ};
use pinger_trench::window::CellRect;
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

use super::Footprint;

/// How the Listener's body is drawn (`silhouette` in `listener_body.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SilhouetteTuning {
    /// Draw the swimming creature (`false`: the plain footprint ellipse, as
    /// before Q303).
    pub creature: bool,
    /// Half the body's thickness where it is thickest, metres (> 0).
    pub girth_m: f32,
    /// How far the tip of the tail swings to each side, metres (>= 0; 0: a
    /// straight body).
    pub swing_m: f32,
    /// How far the head swings, as a share of the tail (`0..=1`).
    pub head_swing: f32,
    /// Waves along the body at any moment (> 0).
    pub waves: f32,
    /// Waves per second that run down the body at rest (>= 0).
    pub swim_idle_hz: f32,
    /// ... and how many more for each m/s it swims (>= 0).
    pub swim_hz_per_mps: f32,
    /// How far its ends bend towards the inside of a turn at most, metres
    /// (>= 0; 0: it never bends).
    pub bend_m: f32,
    /// The pose is held for this many seconds (>= 0; 0: a new pose every
    /// tick).
    pub pose_step_s: f32,
}

impl Default for SilhouetteTuning {
    fn default() -> Self {
        Self {
            creature: true,
            girth_m: 2.1,
            swing_m: 3.2,
            head_swing: 0.18,
            waves: 1.4,
            swim_idle_hz: 0.25,
            swim_hz_per_mps: 0.09,
            bend_m: 4.0,
            pose_step_s: 0.05,
        }
    }
}

impl SilhouetteTuning {
    /// Reject values the silhouette cannot be drawn with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v, lo, hi) in [
            ("girth_m", self.girth_m, 0.5, 32.0),
            ("swing_m", self.swing_m, 0.0, 32.0),
            ("head_swing", self.head_swing, 0.0, 1.0),
            ("waves", self.waves, 0.1, 8.0),
            ("swim_idle_hz", self.swim_idle_hz, 0.0, 10.0),
            ("swim_hz_per_mps", self.swim_hz_per_mps, 0.0, 10.0),
            ("bend_m", self.bend_m, 0.0, 32.0),
            ("pose_step_s", self.pose_step_s, 0.0, 10.0),
        ] {
            // NaN is in no range.
            if !(lo..=hi).contains(&v) {
                return Err(format!("silhouette.{name} {v} outside {lo}..={hi}"));
            }
        }
        Ok(())
    }

    /// Fixed ticks one pose is held (at least 1).
    pub fn hold_ticks(&self) -> u64 {
        (f64::from(self.pose_step_s) * FIXED_TICK_HZ)
            .round()
            .max(1.0) as u64
    }
}

/// Slowest speed a turn is measured against, m/s: turning on the spot does
/// not curl the body up.
const BEND_MIN_SPEED_MPS: f32 = 1.5;
/// Seconds the body takes to follow a turn.
const BEND_LAG_S: f32 = 0.6;
/// A body that moves further than this in one pose step was put there, it did
/// not swim, metres.
const TELEPORT_M: f32 = 3.0;

/// A body's swimming: hashed gameplay state on its
/// [`ListenerBody`](super::ListenerBody).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Swim {
    /// Phase of the wave running down the body, turns (`0..1`).
    pub phase: f32,
    /// Curvature of the turn it is making, 1/m (positive: to the right).
    pub curvature: f32,
    /// Where it was, and its heading, when the pose last changed.
    pub from: Option<(Vec2, f32)>,
}

impl Swim {
    /// How body `id` starts: bodies are out of step with one another.
    pub fn new(id: u32) -> Self {
        Self {
            // The golden ratio spreads the ids over the cycle.
            phase: (f64::from(id) * 0.618_033_988_749_895).fract() as f32,
            curvature: 0.0,
            from: None,
        }
    }

    /// Swim on: the body is at `pos` with compass `heading` (radians) at
    /// `tick`. Changes nothing between pose steps.
    pub fn advance(&mut self, tick: u64, pos: Vec2, heading: f32, tuning: &SilhouetteTuning) {
        let hold = tuning.hold_ticks();
        if !tick.is_multiple_of(hold) {
            return;
        }
        let dt = (hold as f64 / FIXED_TICK_HZ) as f32;
        let (moved, turned) = self.from.map_or((0.0, 0.0), |(p, h)| {
            let moved = pos.distance(p);
            if moved > TELEPORT_M {
                (0.0, 0.0)
            } else {
                (moved, (heading - h + PI).rem_euclid(TAU) - PI)
            }
        });
        self.from = Some((pos, heading));
        let speed = moved / dt;
        let hz = tuning.swim_idle_hz + tuning.swim_hz_per_mps * speed;
        self.phase = (self.phase + hz * dt).fract();
        let target = turned / dt / speed.max(BEND_MIN_SPEED_MPS);
        self.curvature += (target - self.curvature) * (dt / BEND_LAG_S).min(1.0);
    }
}

/// Where the creature is in its swimming, and its measures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// [`Swim::phase`].
    pub phase: f32,
    /// How far the ends lie to the left of the middle, metres (negative: to
    /// the right).
    pub bend: f32,
    /// The measures.
    pub tuning: SilhouetteTuning,
}

impl Pose {
    /// The pose of a body `2 * half_m` long that swims like `swim`.
    pub fn of(swim: &Swim, half_m: f32, tuning: &SilhouetteTuning) -> Self {
        let ends = -0.5 * swim.curvature * half_m * half_m;
        Self {
            phase: swim.phase,
            bend: ends.clamp(-tuning.bend_m, tuning.bend_m),
            tuning: *tuning,
        }
    }

    /// Where the spine lies `s` of the way from the nose to the tail, metres
    /// to the left of the axis.
    fn spine(&self, s: f32) -> f32 {
        let t = &self.tuning;
        let grow = t.head_swing + (1.0 - t.head_swing) * s.powf(1.4);
        let along = 1.0 - 2.0 * s;
        self.bend * along * along + t.swing_m * grow * (TAU * (t.waves * s - self.phase)).sin()
    }
}

/// The body's half thickness at `s`, as a share of the girth: `(s, share)`,
/// eased between the points.
const PROFILE: [(f32, f32); 6] = [
    (0.0, 0.62),
    (0.07, 1.0),
    (0.17, 0.74),
    (0.36, 0.95),
    (0.70, 0.62),
    (1.0, 0.16),
];

fn profile(s: f32) -> f32 {
    let mut a = PROFILE[0];
    for b in PROFILE {
        if s <= b.0 {
            let t = if b.0 > a.0 {
                (s - a.0) / (b.0 - a.0)
            } else {
                0.0
            };
            return a.1 + (b.1 - a.1) * (t * t * (3.0 - 2.0 * t));
        }
        a = b;
    }
    a.1
}

/// What is drawn of a body: its footprint, or the creature swimming in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Silhouette {
    /// The body's footprint: the frame the creature is drawn in.
    pub footprint: Footprint,
    /// The creature's pose (`None`: the plain ellipse).
    pub pose: Option<Pose>,
}

impl Silhouette {
    /// The plain ellipse of `footprint`.
    pub fn ellipse(footprint: Footprint) -> Self {
        Self {
            footprint,
            pose: None,
        }
    }

    /// Below 0 inside, 0 on the skin, above 0 outside. For the creature:
    /// about the distance to its skin, metres.
    fn field(&self, p: Vec2) -> f32 {
        let fp = &self.footprint;
        let Some(pose) = self.pose else {
            return fp.norm_sq(p) - 1.0;
        };
        let d = p - fp.centre;
        let (x, y) = (d.dot(fp.axis), fp.axis.perp_dot(d));
        let half = fp.semi_major;
        let girth = pose.tuning.girth_m;
        // The spine's ends stay a thickness inside the footprint, so the
        // round nose and the tip touch its ends.
        let (nose, tail) = (half - girth * PROFILE[0].1, half - girth * PROFILE[5].1);
        let length = nose + tail;
        let s = ((nose - x) / length).clamp(0.0, 1.0);
        // The nearest point of the spine is close to the one abeam: measure
        // to the spine's tangent there.
        const DS: f32 = 0.01;
        let (s0, s1) = ((s - DS).max(0.0), (s + DS).min(1.0));
        let slope = (pose.spine(s0) - pose.spine(s1)) / ((s1 - s0) * length);
        let off = y - pose.spine(s);
        let beyond = x - (nose - s * length);
        let across = if beyond == 0.0 {
            off.abs() / (1.0 + slope * slope).sqrt()
        } else {
            off.hypot(beyond)
        };
        across - girth * profile(s)
    }

    /// Whether `p` (world metres) lies inside.
    pub fn contains(&self, p: Vec2) -> bool {
        self.field(p) <= 0.0
    }

    /// Which way the skin nearest `p` faces: a unit vector out of the body.
    pub fn normal(&self, p: Vec2) -> Vec2 {
        const E: f32 = 0.25;
        let slope = |d: Vec2| self.field(p + d) - self.field(p - d);
        Vec2::new(slope(Vec2::new(E, 0.0)), slope(Vec2::new(0.0, E))).normalize_or(Vec2::Y)
    }

    /// Half the side of a square about the centre that holds the whole
    /// shape, metres.
    fn reach_m(&self) -> f32 {
        let aside = self
            .pose
            .map_or(0.0, |p| p.tuning.swing_m + p.bend.abs() + p.tuning.girth_m);
        self.footprint.semi_major.hypot(aside)
    }

    /// Cells of side `scale` metres whose centre lies inside, row-major,
    /// restricted to `clip` (in those cells' coordinates).
    fn raster(&self, scale: f32, clip: CellRect) -> Vec<CellCoord> {
        let c = self.footprint.centre;
        let e = Vec2::splat(self.reach_m());
        let lo = ((c - e) / scale).floor().as_ivec2();
        let hi = ((c + e) / scale).ceil().as_ivec2();
        let mut out = Vec::new();
        for y in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                let cell = CellCoord::new(x, y);
                let centre = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * scale;
                if clip.contains(cell) && self.contains(centre) {
                    out.push(cell);
                }
            }
        }
        out
    }

    /// World cells whose centre lies inside, row-major, restricted to `clip`.
    pub fn cells(&self, clip: CellRect) -> Vec<CellCoord> {
        match self.pose {
            Some(_) => self.raster(CELL_SIZE_M, clip),
            None => self.footprint.cells(clip),
        }
    }

    /// Ghost cells (2 × 2 world cells, ghost coordinates) whose centre lies
    /// inside, row-major, restricted to `clip` (ghost coordinates).
    pub fn ghost_cells(&self, clip: CellRect) -> Vec<CellCoord> {
        match self.pose {
            Some(_) => self.raster(2.0 * CELL_SIZE_M, clip),
            None => self.footprint.ghost_cells(clip),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn footprint() -> Footprint {
        Footprint {
            centre: Vec2::new(100.5, 200.5),
            axis: Vec2::X,
            semi_major: 15.0,
            semi_minor: 6.0,
        }
    }

    fn clip() -> CellRect {
        CellRect::window(CellCoord::new(60, 160), 80)
    }

    /// The creature in phase `phase` (turns), turning with `curvature`.
    fn posed(phase: f32, curvature: f32) -> Silhouette {
        let swim = Swim {
            phase,
            curvature,
            from: None,
        };
        Silhouette {
            footprint: footprint(),
            pose: Some(Pose::of(&swim, 15.0, &SilhouetteTuning::default())),
        }
    }

    /// Print the shape (run with `--nocapture` to look at it).
    fn picture(s: &Silhouette) -> String {
        let cells = s.cells(clip());
        let mut out = String::new();
        for y in (190..212).rev() {
            for x in 82..120 {
                let c = CellCoord::new(x, y);
                out.push(if cells.contains(&c) {
                    '#'
                } else if s.footprint.contains(c.center()) {
                    '.'
                } else {
                    ' '
                });
            }
            out.push('\n');
        }
        out
    }

    /// Middle and thickness (cells) of the body in column `x`.
    fn column(cells: &[CellCoord], x: i32) -> (f32, usize) {
        let ys: Vec<f32> = cells
            .iter()
            .filter(|c| c.0.x == x)
            .map(|c| c.center().y - 200.5)
            .collect();
        assert!(!ys.is_empty(), "the body reaches column {x}");
        (ys.iter().sum::<f32>() / ys.len() as f32, ys.len())
    }

    #[test]
    fn the_tuning_is_valid_and_rejects_nonsense() {
        let t = SilhouetteTuning::default();
        assert_eq!(t.validate(), Ok(()));
        for bad in [
            SilhouetteTuning { waves: 0.0, ..t },
            SilhouetteTuning { swing_m: -1.0, ..t },
            SilhouetteTuning {
                head_swing: 1.5,
                ..t
            },
            SilhouetteTuning {
                girth_m: f32::NAN,
                ..t
            },
            SilhouetteTuning {
                pose_step_s: -1.0,
                ..t
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn without_a_pose_it_is_the_footprint() {
        let s = Silhouette::ellipse(footprint());
        assert_eq!(s.cells(clip()), footprint().cells(clip()));
        let ghost = CellRect::window(CellCoord::new(30, 80), 40);
        assert_eq!(s.ghost_cells(ghost), footprint().ghost_cells(ghost));
        let out = s.normal(Vec2::new(100.5, 206.5));
        assert!(out.distance(Vec2::Y) < 1e-3, "{out}");
    }

    /// An eel: as long as the footprint, slender, one piece, thickest at the
    /// front and thin at the tail, in every phase of its swimming.
    #[test]
    fn the_creature_is_long_and_slender() {
        for k in 0..8 {
            let s = posed(k as f32 / 8.0, 0.0);
            let cells = s.cells(clip());
            eprintln!("phase {k}/8\n{}", picture(&s));
            let ellipse = footprint().cells(clip()).len() as f32;
            let share = cells.len() as f32 / ellipse;
            assert!((0.25..0.5).contains(&share), "phase {k}: {share}");
            let (lo, hi) = cells.iter().fold((i32::MAX, i32::MIN), |(lo, hi), c| {
                (lo.min(c.0.x), hi.max(c.0.x))
            });
            assert!(lo <= 87 && hi >= 113, "phase {k}: x {lo}..{hi}");
            // Nothing far from the hitbox.
            for c in &cells {
                assert!(
                    footprint().grown(3.5).contains(c.center()),
                    "phase {k}: {c:?} is far outside the footprint"
                );
            }
            // Every column from tail to head is filled: no gaps.
            for x in 88..=113 {
                column(&cells, x);
            }
            let (head, tail) = (column(&cells, 112).1, column(&cells, 88).1);
            assert!(
                head >= 3 && tail <= 4,
                "phase {k}: head {head}, tail {tail}"
            );
        }
    }

    /// It swims: a wave runs from the head to the tail and grows on its way.
    #[test]
    fn a_wave_runs_down_the_body_and_grows() {
        let at = |phase: f32, x: i32| column(&posed(phase, 0.0).cells(clip()), x).0;
        let phases: Vec<f32> = (0..32).map(|k| k as f32 / 32.0).collect();
        let swing = |x: i32| {
            phases
                .iter()
                .map(|p| at(*p, x))
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let ((tl, th), (hl, hh)) = (swing(89), swing(111));
        assert!(tl < -2.0 && th > 2.0, "tail from {tl} to {th}");
        assert!(hh - hl < 0.5 * (th - tl), "head from {hl} to {hh}");
        // The crest passes the middle first, then a place nearer the tail.
        let crest = |x: i32| {
            phases
                .iter()
                .copied()
                .max_by(|a, b| at(*a, x).total_cmp(&at(*b, x)))
                .expect("phases")
        };
        let lag = (crest(95) - crest(100)).rem_euclid(1.0);
        assert!((0.1..0.45).contains(&lag), "crest 5 m on after {lag} turns");
    }

    /// It works harder the faster it swims, bends into a turn, holds its pose
    /// between steps, and two bodies are out of step.
    #[test]
    fn it_swims_with_its_speed_and_bends_into_a_turn() {
        let t = SilhouetteTuning::default();
        let hold = t.hold_ticks();
        assert_eq!(hold, 3);
        // Turns of the wave in 2 s at `speed` m/s.
        let turns = |speed: f32, yaw: f32| {
            let mut s = Swim::new(1);
            let (mut sum, mut pos, mut heading) = (0.0, Vec2::ZERO, 0.0f32);
            s.advance(0, pos, heading, &t);
            for tick in 1..=120u64 {
                heading += yaw / 60.0;
                pos += Vec2::new(heading.sin(), heading.cos()) * speed / 60.0;
                let before = s;
                s.advance(tick, pos, heading, &t);
                assert_eq!(before == s, !tick.is_multiple_of(hold), "tick {tick}");
                sum += (s.phase - before.phase).rem_euclid(1.0);
            }
            (sum, s)
        };
        let ((rest, _), (hunt, straight)) = (turns(0.0, 0.0), turns(3.5, 0.0));
        assert!((rest - 0.5).abs() < 0.02, "{rest} waves at rest");
        assert!((hunt - 1.13).abs() < 0.03, "{hunt} waves at 3.5 m/s");
        assert!(straight.curvature.abs() < 1e-4);
        // Turning right: nose and tail lie to the right of the middle.
        let (_, right) = turns(3.0, 0.1);
        let pose = Pose::of(&right, 15.0, &t);
        assert!((-4.0..-2.0).contains(&pose.bend), "{}", pose.bend);
        let spine = |p: &Pose, s: f32| Pose { phase: 0.0, ..*p }.spine(s);
        assert!(spine(&pose, 0.0) < spine(&pose, 0.5) - 2.0);
        // Put somewhere else: no burst of speed.
        let mut s = Swim::new(1);
        s.advance(0, Vec2::ZERO, 0.0, &t);
        let before = s.phase;
        s.advance(hold, Vec2::new(500.0, 0.0), 2.0, &t);
        assert!((s.phase - before).rem_euclid(1.0) < 0.02);
        assert_eq!(s.curvature, 0.0);
        assert_ne!(Swim::new(1).phase, Swim::new(2).phase);
    }

    /// The skin faces away from the spine, and leans with the wave.
    #[test]
    fn the_skin_faces_outwards() {
        let s = posed(0.3, 0.0);
        let cells = s.cells(clip());
        let mut leaning = 0;
        for x in 90..=110 {
            let (mid, _) = column(&cells, x);
            let at = |dy: f32| Vec2::new(x as f32 + 0.5, 200.5 + mid + dy);
            let (up, down) = (s.normal(at(3.0)), s.normal(at(-3.0)));
            assert!(up.y > 0.3 && down.y < -0.3, "column {x}: {up} {down}");
            leaning += u32::from(up.x.abs() > 0.3);
        }
        assert!(leaning >= 5, "{leaning} columns lean");
        assert!(s.normal(Vec2::new(117.0, 200.5)).x > 0.8, "the nose");
    }

    /// Turned with the body: the same cells, rotated a quarter turn.
    #[test]
    fn it_turns_with_the_heading() {
        let mut east = posed(0.6, 0.01);
        east.footprint.centre = Vec2::ZERO;
        let mut north = east;
        north.footprint.axis = Vec2::Y;
        for p in [
            Vec2::new(10.0, 1.9),
            Vec2::new(-12.0, 0.4),
            Vec2::new(3.0, -2.0),
            Vec2::new(14.0, 0.0),
        ] {
            // A quarter turn counter-clockwise takes (x, y) to (-y, x).
            assert_eq!(
                east.contains(p),
                north.contains(Vec2::new(-p.y, p.x)),
                "{p}"
            );
        }
    }
}

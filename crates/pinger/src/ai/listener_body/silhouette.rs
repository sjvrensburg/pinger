//! What a ping draws of the Listener (Q303): a swimming creature, not the
//! ellipse of its hitbox.
//!
//! The [`Footprint`] ellipse stays what the body *is* for the rules: the hull
//! contact, the sounder's beam and the oracle all read it. The [`Silhouette`]
//! is only what is written into the wave window and the ghost slices, so it
//! is what a ping outlines and what the sound vanishes into. It lies along
//! the ellipse, mostly inside it:
//!
//! ```text
//!            tail (whips)          mantle (beats)       lobes
//!   ~~~~----====#########################################==>
//!        ~~~~~-----=======##########################==>
//!   -1                    -0.15        0.22        0.6    0.95   (along the axis, in half lengths)
//! ```
//!
//! * the **mantle**: an ellipse about 0.22 half lengths ahead of the centre,
//!   its flanks swept back like wings (`x + sweep · y²`), which open and
//!   close slowly ([`SilhouetteTuning::beat_period_s`], [`SilhouetteTuning::beat`]);
//! * two **head lobes** reaching forward past the mantle, with a gap between
//!   them;
//! * the **tail**: from just behind the centre to the stern, tapering, its
//!   centre line a wave that travels backwards and grows towards the tip
//!   ([`SilhouetteTuning::swim_period_s`], [`SilhouetteTuning::tail_swing`]).
//!
//! The tail's tip and the lobes reach up to about 3 m past the ellipse and
//! the mantle's flanks behind the head stay up to 2 m inside it: the hit is
//! not exactly the drawing (a note for the project lead in Q303).
//!
//! # Determinism
//! The pose is a function of the fixed tick and the body's id alone
//! ([`Pose::at`]: phases from `tick` in `f64`, held for
//! [`SilhouetteTuning::pose_step_s`] so a body at rest does not rebuild the
//! window every tick). The rasters it gives are hashed with the overlay.

use bevy::prelude::*;
use pinger_core::CellCoord;
use pinger_core::units::{CELL_SIZE_M, FIXED_TICK_HZ};
use pinger_trench::window::CellRect;
use serde::{Deserialize, Serialize};

use super::Footprint;

/// How the Listener's body is drawn (`silhouette` in `listener_body.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SilhouetteTuning {
    /// Draw the swimming creature (`false`: the plain footprint ellipse, as
    /// before Q303).
    pub creature: bool,
    /// Seconds for one wave to run down the tail (> 0).
    pub swim_period_s: f32,
    /// How far the tail's tip swings to each side, in half widths of the
    /// footprint (`0..=1`; 0: a straight tail).
    pub tail_swing: f32,
    /// Seconds for the mantle's flanks to open and close once (> 0).
    pub beat_period_s: f32,
    /// How much narrower the mantle is with its flanks drawn in (`0..=0.5`
    /// of its width; 0: it never moves).
    pub beat: f32,
    /// The pose is held for this many seconds (>= 0; 0: a new pose every
    /// tick).
    pub pose_step_s: f32,
}

impl Default for SilhouetteTuning {
    fn default() -> Self {
        Self {
            creature: true,
            swim_period_s: 2.4,
            tail_swing: 0.45,
            beat_period_s: 5.0,
            beat: 0.14,
            pose_step_s: 0.1,
        }
    }
}

impl SilhouetteTuning {
    /// Reject values the silhouette cannot be drawn with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("silhouette.swim_period_s", self.swim_period_s),
            ("silhouette.beat_period_s", self.beat_period_s),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{name} {v} must be > 0"));
            }
        }
        if !(0.0..=1.0).contains(&self.tail_swing) {
            return Err(format!(
                "silhouette.tail_swing {} outside 0..=1",
                self.tail_swing
            ));
        }
        if !(0.0..=0.5).contains(&self.beat) {
            return Err(format!("silhouette.beat {} outside 0..=0.5", self.beat));
        }
        if !(self.pose_step_s.is_finite() && self.pose_step_s >= 0.0) {
            return Err(format!(
                "silhouette.pose_step_s {} must be >= 0",
                self.pose_step_s
            ));
        }
        Ok(())
    }
}

/// Where the creature is in its swimming: two phases in turns (`0..1`) and
/// how far they move the shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Phase of the wave running down the tail, turns.
    pub swim: f32,
    /// Phase of the mantle's beat, turns.
    pub beat: f32,
    /// [`SilhouetteTuning::tail_swing`].
    pub tail_swing: f32,
    /// [`SilhouetteTuning::beat`].
    pub beat_depth: f32,
}

impl Pose {
    /// The pose of body `id` at fixed tick `tick`. Bodies start out of step
    /// with one another (by id).
    pub fn at(id: u32, tick: u64, tuning: &SilhouetteTuning) -> Self {
        let hold = (f64::from(tuning.pose_step_s) * FIXED_TICK_HZ)
            .round()
            .max(1.0) as u64;
        let t = (tick / hold * hold) as f64 / FIXED_TICK_HZ;
        // The golden ratio spreads the ids over the cycle.
        let offset = f64::from(id) * 0.618_033_988_749_895;
        let phase = |period_s: f32| (t / f64::from(period_s) + offset).fract() as f32;
        Self {
            swim: phase(tuning.swim_period_s),
            beat: phase(tuning.beat_period_s),
            tail_swing: tuning.tail_swing,
            beat_depth: tuning.beat,
        }
    }
}

/// Where the mantle's ellipse is centred, in half lengths ahead of the
/// footprint's centre.
const MANTLE_CENTRE: f32 = 0.22;
/// The mantle's half length, in half lengths of the footprint.
const MANTLE_HALF_LENGTH: f32 = 0.50;
/// The mantle's half width with its flanks spread, in half widths.
const MANTLE_HALF_WIDTH: f32 = 0.97;
/// How far back a flank's tip lies behind the mantle's axis point, in half
/// lengths at one half width out (spread, then drawn in).
const MANTLE_SWEEP: (f32, f32) = (0.16, 0.30);
/// The head lobes: from here ...
const LOBE_FROM: Vec2 = Vec2::new(0.60, 0.27);
/// ... to here (half lengths along, half widths out), ...
const LOBE_TO: Vec2 = Vec2::new(0.95, 0.31);
/// ... this thick, in half widths.
const LOBE_RADIUS: f32 = 0.15;
/// Where the tail leaves the mantle, in half lengths (negative: astern).
const TAIL_ROOT: f32 = -0.15;
/// The tail's half width at its root and at its tip, in half widths.
const TAIL_HALF_WIDTH: (f32, f32) = (0.54, 0.14);
/// Waves along the tail at any moment.
const TAIL_WAVES: f32 = 0.8;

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

    /// Whether `p` (world metres) lies inside.
    pub fn contains(&self, p: Vec2) -> bool {
        let Some(pose) = self.pose else {
            return self.footprint.contains(p);
        };
        let fp = &self.footprint;
        let d = p - fp.centre;
        // Along the axis in half lengths (the head at +1), across it in
        // half widths.
        let x = d.dot(fp.axis) / fp.semi_major;
        let y = fp.axis.perp_dot(d) / fp.semi_minor;
        creature_contains(x, y, fp.semi_major / fp.semi_minor, &pose)
    }

    /// Half the side of a square about the centre that holds the whole
    /// shape, metres.
    fn reach_m(&self) -> f32 {
        // The tail's tip and the lobes pass the ellipse by less than a
        // half width.
        self.footprint.semi_major + self.footprint.semi_minor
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

/// The creature in the footprint's own frame: `x` along the axis in half
/// lengths (head at +1), `y` across in half widths, `aspect` the half length
/// over the half width (so distances can be taken in half widths).
fn creature_contains(x: f32, y: f32, aspect: f32, pose: &Pose) -> bool {
    use std::f32::consts::TAU;
    // The mantle: its flanks draw in and sweep back once per beat.
    let drawn_in = 0.5 - 0.5 * (TAU * pose.beat).cos();
    let half_width = MANTLE_HALF_WIDTH * (1.0 - pose.beat_depth * drawn_in);
    let sweep = MANTLE_SWEEP.0 + (MANTLE_SWEEP.1 - MANTLE_SWEEP.0) * drawn_in;
    let mx = (x + sweep * y * y - MANTLE_CENTRE) / MANTLE_HALF_LENGTH;
    let my = y / half_width;
    if mx * mx + my * my <= 1.0 {
        return true;
    }
    // The head lobes: two capsules, mirrored. Distances in half widths.
    let p = Vec2::new(x * aspect, y.abs());
    let (a, b) = (
        Vec2::new(LOBE_FROM.x * aspect, LOBE_FROM.y),
        Vec2::new(LOBE_TO.x * aspect, LOBE_TO.y),
    );
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
    if (p - (a + ab * t)).length_squared() <= LOBE_RADIUS * LOBE_RADIUS {
        return true;
    }
    // The tail: `s` runs from 0 at its root to 1 at its tip.
    let s = (TAIL_ROOT - x) / (1.0 + TAIL_ROOT);
    if !(0.0..=1.0).contains(&s) {
        return false;
    }
    let half = TAIL_HALF_WIDTH.1 + (TAIL_HALF_WIDTH.0 - TAIL_HALF_WIDTH.1) * (1.0 - s).powf(1.5);
    let centre = pose.tail_swing * s.powf(1.3) * (TAU * (TAIL_WAVES * s - pose.swim)).sin();
    (y - centre).abs() <= half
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

    fn at(tick: u64) -> Silhouette {
        Silhouette {
            footprint: footprint(),
            pose: Some(Pose::at(1, tick, &SilhouetteTuning::default())),
        }
    }

    /// Print the shape (run with `--nocapture` to look at it).
    fn picture(s: &Silhouette) -> String {
        let cells = s.cells(clip());
        let fp = s.footprint;
        let mut out = String::new();
        for y in (190..212).rev() {
            for x in 82..120 {
                let c = CellCoord::new(x, y);
                out.push(if cells.contains(&c) {
                    '#'
                } else if fp.contains(c.center()) {
                    '.'
                } else {
                    ' '
                });
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn the_tuning_is_valid_and_rejects_nonsense() {
        let t = SilhouetteTuning::default();
        assert_eq!(t.validate(), Ok(()));
        for bad in [
            SilhouetteTuning {
                swim_period_s: 0.0,
                ..t
            },
            SilhouetteTuning {
                tail_swing: 1.5,
                ..t
            },
            SilhouetteTuning { beat: 0.6, ..t },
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
    }

    /// The creature fills the footprint from stern to bow, sits on its
    /// centre, and is no ellipse: it has a waist behind the mantle and a
    /// gap between the head lobes.
    #[test]
    fn the_creature_lies_along_the_footprint_and_is_no_ellipse() {
        for tick in [0, 37, 144, 500, 5000] {
            let s = at(tick);
            let cells = s.cells(clip());
            eprintln!("tick {tick}\n{}", picture(&s));
            let fp = footprint();
            let ellipse = fp.cells(clip()).len() as f32;
            let n = cells.len() as f32;
            assert!(
                (0.45..0.85).contains(&(n / ellipse)),
                "tick {tick}: {n} of {ellipse} cells"
            );
            let (lo, hi) = cells.iter().fold((i32::MAX, i32::MIN), |(lo, hi), c| {
                (lo.min(c.0.x), hi.max(c.0.x))
            });
            assert!(lo <= 87 && hi >= 114, "tick {tick}: x {lo}..{hi}");
            let centroid = cells.iter().map(|c| c.center()).sum::<Vec2>() / n;
            assert!(
                centroid.distance(fp.centre) < 2.0,
                "tick {tick}: centroid {centroid}"
            );
            // Nothing far from the hitbox.
            for c in &cells {
                assert!(
                    fp.grown(3.5).contains(c.center()),
                    "tick {tick}: {c:?} is far outside the footprint"
                );
            }
            // The mantle is far wider than the tail.
            let width = |x: i32| cells.iter().filter(|c| c.0.x == x).count();
            let mantle = (98..=106).map(width).max().unwrap_or(0);
            assert!(mantle >= 10, "tick {tick}: mantle {mantle}");
            assert!(
                (1..=4).contains(&width(89)),
                "tick {tick}: tail {}",
                width(89)
            );
            // The gap between the lobes, on the axis just behind their tips.
            assert!(!s.contains(Vec2::new(113.5, 200.5)), "tick {tick}");
            assert!(s.contains(Vec2::new(113.5, 202.3)), "tick {tick}");
            assert!(s.contains(Vec2::new(113.5, 198.7)), "tick {tick}");
        }
    }

    /// It swims: the tail's tip crosses the axis, the mantle beats, and the
    /// pose is held between steps.
    #[test]
    fn the_tail_whips_and_the_mantle_beats() {
        let tip = |tick: u64| -> f32 {
            let cells = at(tick).cells(clip());
            let tail: Vec<f32> = cells
                .iter()
                .filter(|c| c.0.x == 87)
                .map(|c| c.center().y - 200.5)
                .collect();
            assert!(!tail.is_empty(), "tick {tick}: the tail reaches x 87");
            tail.iter().sum::<f32>() / tail.len() as f32
        };
        // One swim period is 144 ticks.
        let tips: Vec<f32> = (0..144).step_by(12).map(tip).collect();
        let (lo, hi) = tips
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        assert!(
            lo < -1.0 && hi > 1.0,
            "tail tip from {lo} to {hi}: {tips:?}"
        );
        // One beat is 300 ticks: spread at its start, drawn in halfway.
        let span = |tick: u64| {
            at(tick)
                .cells(clip())
                .iter()
                .filter(|c| c.0.x == 104)
                .count()
        };
        let offset = |id: u32| (f64::from(id) * 0.618_033_988_749_895).fract();
        // Body 1 starts 0.618 of a beat in: spread again 0.382 beats later.
        let spread = ((1.0 - offset(1)) * 300.0).round() as u64;
        assert!(
            span(spread) > span(spread + 150),
            "{} -> {}",
            span(spread),
            span(spread + 150)
        );
        // Held for 6 ticks (0.1 s), and the same for the same tick.
        assert_eq!(at(60).cells(clip()), at(65).cells(clip()));
        assert_ne!(at(60).cells(clip()), at(72).cells(clip()));
        assert_eq!(at(1234), at(1234));
        // Two bodies are out of step.
        let other = Pose::at(2, 60, &SilhouetteTuning::default());
        assert_ne!(Some(other), at(60).pose);
    }

    /// Turned with the body: the same cells, rotated a quarter turn.
    #[test]
    fn it_turns_with_the_heading() {
        let pose = Some(Pose::at(1, 0, &SilhouetteTuning::default()));
        let east = Silhouette {
            footprint: Footprint {
                centre: Vec2::ZERO,
                axis: Vec2::X,
                semi_major: 15.0,
                semi_minor: 6.0,
            },
            pose,
        };
        let north = Silhouette {
            footprint: Footprint {
                axis: Vec2::Y,
                ..east.footprint
            },
            pose,
        };
        for p in [
            Vec2::new(10.0, 1.9),
            Vec2::new(-12.0, 0.4),
            Vec2::new(3.0, -5.0),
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

//! Playback pacing (pure): how many fixed ticks the viewer runs this frame.
//!
//! The simulation stays tick-driven and deterministic: the viewer only
//! decides *how many* whole fixed ticks one `App::update` runs
//! (`TimeUpdateStrategy::FixedTimesteps(n)`). Wall-clock time drives that
//! decision (presentation pacing), never sim state.
//!
//! * A fixed speed `s` accumulates `dt · 60 · s` ticks per frame and runs the
//!   whole part; a long frame (a stall, an unfocused window) counts as at
//!   most [`MAX_FRAME_DT_S`], so playback never bursts to catch up.
//! * [`Speed::Max`] runs as many ticks as fit in [`MAX_SPEED_BUDGET_S`] of
//!   simulation time per frame, from a running estimate of what one tick
//!   costs ([`Pacer::observe_cost`]).
//! * Seeking forward runs at max speed until the target tick.

use pinger_core::units::FIXED_TICK_HZ;

/// Longest frame the accumulator counts, seconds.
pub const MAX_FRAME_DT_S: f64 = 0.1;
/// Most ticks one frame runs at a fixed speed (16x at 10 fps).
pub const MAX_TICKS_PER_FRAME: u32 = 96;
/// Wall seconds of simulation per frame at [`Speed::Max`] and while seeking.
pub const MAX_SPEED_BUDGET_S: f64 = 0.040;
/// Most ticks one max-speed frame runs.
pub const MAX_SPEED_TICKS: u32 = 2000;
/// Initial per-tick cost estimate, seconds.
const INITIAL_TICK_COST_S: f64 = 0.004;
/// Weight of the newest sample in the cost estimate.
const COST_SMOOTHING: f64 = 0.25;

/// A playback speed: game seconds per wall second, or as fast as possible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub enum Speed {
    /// 0.25x.
    Quarter,
    /// 0.5x.
    Half,
    /// Real time.
    #[default]
    X1,
    /// 2x.
    X2,
    /// 4x.
    X4,
    /// 8x.
    X8,
    /// 16x.
    X16,
    /// As fast as the machine runs the simulation.
    Max,
}

impl Speed {
    /// Every speed, slowest first.
    pub const ALL: [Speed; 8] = [
        Speed::Quarter,
        Speed::Half,
        Speed::X1,
        Speed::X2,
        Speed::X4,
        Speed::X8,
        Speed::X16,
        Speed::Max,
    ];

    /// Game seconds per wall second (`None` for [`Speed::Max`]).
    pub fn factor(self) -> Option<f64> {
        Some(match self {
            Speed::Quarter => 0.25,
            Speed::Half => 0.5,
            Speed::X1 => 1.0,
            Speed::X2 => 2.0,
            Speed::X4 => 4.0,
            Speed::X8 => 8.0,
            Speed::X16 => 16.0,
            Speed::Max => return None,
        })
    }

    /// As on the command line: `0.25`, …, `16`, `max`.
    pub fn label(self) -> &'static str {
        match self {
            Speed::Quarter => "0.25",
            Speed::Half => "0.5",
            Speed::X1 => "1",
            Speed::X2 => "2",
            Speed::X4 => "4",
            Speed::X8 => "8",
            Speed::X16 => "16",
            Speed::Max => "max",
        }
    }

    /// Parse a [`Speed::label`] (`4x` and `4.0` work too).
    pub fn from_label(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("max") {
            return Some(Speed::Max);
        }
        let s = s.trim_end_matches(['x', 'X']);
        let v: f64 = s.parse().ok()?;
        Self::ALL
            .into_iter()
            .find(|sp| sp.factor().is_some_and(|f| (f - v).abs() < 1e-9))
    }

    /// One step faster (saturating at [`Speed::Max`]).
    pub fn faster(self) -> Self {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(2);
        Self::ALL[(i + 1).min(Self::ALL.len() - 1)]
    }

    /// One step slower (saturating at [`Speed::Quarter`]).
    pub fn slower(self) -> Self {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(2);
        Self::ALL[i.saturating_sub(1)]
    }
}

/// The viewer-side tick accumulator. See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct Pacer {
    /// Fractional ticks owed at a fixed speed.
    acc: f64,
    /// Running estimate of one tick's wall cost, seconds.
    tick_cost_s: f64,
}

impl Default for Pacer {
    fn default() -> Self {
        Self {
            acc: 0.0,
            tick_cost_s: INITIAL_TICK_COST_S,
        }
    }
}

impl Pacer {
    /// Ticks to run this frame at `speed`, after a frame of `frame_dt_s`
    /// wall seconds. At most `left` ticks (the ticks before the end of the
    /// replay, or before a seek target).
    pub fn ticks_for_frame(&mut self, speed: Speed, frame_dt_s: f64, left: u64) -> u32 {
        let n = match speed.factor() {
            Some(f) => {
                let dt = if frame_dt_s.is_finite() {
                    frame_dt_s.clamp(0.0, MAX_FRAME_DT_S)
                } else {
                    0.0
                };
                self.acc += dt * FIXED_TICK_HZ * f;
                let whole = self.acc.floor();
                self.acc -= whole;
                let n = whole as u32;
                if n > MAX_TICKS_PER_FRAME {
                    // Too slow to keep up: drop the debt rather than burst.
                    self.acc = 0.0;
                    MAX_TICKS_PER_FRAME
                } else {
                    n
                }
            }
            None => {
                self.acc = 0.0;
                self.max_ticks()
            }
        };
        u64::from(n).min(left) as u32
    }

    /// Ticks one max-speed frame runs: [`MAX_SPEED_BUDGET_S`] of the
    /// estimated tick cost, in `1..=MAX_SPEED_TICKS`.
    pub fn max_ticks(&self) -> u32 {
        // The small epsilon keeps 0.04 / 0.0005 at 80, not 79.999..
        let n = (MAX_SPEED_BUDGET_S / self.tick_cost_s.max(1e-6) + 1e-6).floor();
        (n as u32).clamp(1, MAX_SPEED_TICKS)
    }

    /// `ticks` ticks took `elapsed_s` wall seconds: update the cost estimate.
    pub fn observe_cost(&mut self, ticks: u32, elapsed_s: f64) {
        if ticks == 0 || !elapsed_s.is_finite() || elapsed_s <= 0.0 {
            return;
        }
        let sample = elapsed_s / f64::from(ticks);
        self.tick_cost_s += COST_SMOOTHING * (sample - self.tick_cost_s);
    }

    /// The current per-tick cost estimate, seconds.
    pub fn tick_cost_s(&self) -> f64 {
        self.tick_cost_s
    }

    /// Forget fractional ticks (pause, seek).
    pub fn reset_accumulator(&mut self) {
        self.acc = 0.0;
    }
}

/// The tick at the start of video frame `frame` of an export: frames are
/// paced in sim ticks, `speed · 60 / fps` ticks apart, from `from_tick`
/// (rounded to whole ticks, so the spacing never drifts).
pub fn export_frame_tick(from_tick: u64, frame: u64, fps: u32, speed: Speed) -> u64 {
    let f = speed.factor().unwrap_or(1.0);
    let ticks = frame as f64 * f * FIXED_TICK_HZ / f64::from(fps.max(1));
    from_tick + ticks.round() as u64
}

/// Video frames of an export of ticks `from_tick..=to_tick`.
pub fn export_frame_count(from_tick: u64, to_tick: u64, fps: u32, speed: Speed) -> u64 {
    let f = speed.factor().unwrap_or(1.0);
    let span = to_tick.saturating_sub(from_tick) as f64;
    (span * f64::from(fps.max(1)) / (f * FIXED_TICK_HZ)).floor() as u64 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_round_trip_and_step() {
        for s in Speed::ALL {
            assert_eq!(Speed::from_label(s.label()), Some(s));
        }
        assert_eq!(Speed::from_label("4x"), Some(Speed::X4));
        assert_eq!(Speed::from_label("0.50"), Some(Speed::Half));
        assert_eq!(Speed::from_label("MAX"), Some(Speed::Max));
        assert_eq!(Speed::from_label("3"), None);
        assert_eq!(Speed::from_label("fast"), None);
        assert_eq!(Speed::X16.faster(), Speed::Max);
        assert_eq!(Speed::Max.faster(), Speed::Max);
        assert_eq!(Speed::Quarter.slower(), Speed::Quarter);
        assert_eq!(Speed::X1.slower(), Speed::Half);
        assert_eq!(Speed::default(), Speed::X1);
    }

    /// At a fixed speed the ticks per frame average out to `speed · 60 / fps`.
    #[test]
    fn fixed_speeds_average_out() {
        for (speed, fps, want) in [
            (Speed::X1, 60.0, 60u64),
            (Speed::X1, 144.0, 60),
            (Speed::Quarter, 60.0, 15),
            (Speed::Half, 30.0, 30),
            (Speed::X4, 60.0, 240),
            (Speed::X16, 30.0, 960),
        ] {
            let mut p = Pacer::default();
            let frames = fps as u32;
            let total: u64 = (0..frames)
                .map(|_| u64::from(p.ticks_for_frame(speed, 1.0 / fps, u64::MAX)))
                .sum();
            assert!(
                total.abs_diff(want) <= 1,
                "{speed:?} at {fps} fps: {total} ticks in a second, want {want}"
            );
        }
    }

    #[test]
    fn stalls_do_not_burst_and_end_clamps() {
        let mut p = Pacer::default();
        // A 5 s stall counts as MAX_FRAME_DT_S.
        assert_eq!(p.ticks_for_frame(Speed::X1, 5.0, u64::MAX), 6);
        // 16x on a 10 fps machine: capped, and the debt is dropped.
        let mut p = Pacer::default();
        assert_eq!(p.ticks_for_frame(Speed::X16, 0.1, u64::MAX), 96);
        let mut p = Pacer::default();
        assert_eq!(p.ticks_for_frame(Speed::X16, 0.2, u64::MAX), 96);
        assert_eq!(p.ticks_for_frame(Speed::X1, 1.0 / 120.0, u64::MAX), 0);
        // Never past the end.
        let mut p = Pacer::default();
        assert_eq!(p.ticks_for_frame(Speed::X4, 0.1, 3), 3);
        assert_eq!(p.ticks_for_frame(Speed::Max, 0.1, 0), 0);
        // Nonsense frame times run nothing.
        let mut p = Pacer::default();
        assert_eq!(p.ticks_for_frame(Speed::X1, f64::NAN, u64::MAX), 0);
        assert_eq!(p.ticks_for_frame(Speed::X1, -1.0, u64::MAX), 0);
    }

    #[test]
    fn max_speed_follows_the_measured_cost() {
        let mut p = Pacer::default();
        let first = p.ticks_for_frame(Speed::Max, 0.016, u64::MAX);
        assert_eq!(first, 10, "40 ms at the initial 4 ms guess");
        // The machine turns out to do a tick in 0.5 ms.
        for _ in 0..120 {
            p.observe_cost(100, 0.05);
        }
        assert!((p.tick_cost_s() - 0.0005).abs() < 1e-6);
        assert_eq!(p.ticks_for_frame(Speed::Max, 0.016, u64::MAX), 80);
        // Very fast ticks are capped.
        for _ in 0..40 {
            p.observe_cost(1000, 1e-6);
        }
        assert_eq!(p.max_ticks(), MAX_SPEED_TICKS);
        // Zero or bad samples are ignored.
        let before = p.tick_cost_s();
        p.observe_cost(0, 1.0);
        p.observe_cost(5, f64::NAN);
        assert_eq!(p.tick_cost_s(), before);
    }

    #[test]
    fn export_frames_are_paced_in_ticks() {
        // 30 fps at 4x: one frame every 8 ticks.
        assert_eq!(export_frame_tick(0, 1, 30, Speed::X4), 8);
        assert_eq!(export_frame_tick(600, 10, 30, Speed::X4), 680);
        // 30 fps at 8x: 16 ticks.
        assert_eq!(export_frame_tick(0, 3, 30, Speed::X8), 48);
        // 24 fps at 1x: 2.5 ticks, rounded without drift.
        let ticks: Vec<u64> = (0..5)
            .map(|i| export_frame_tick(0, i, 24, Speed::X1))
            .collect();
        assert_eq!(ticks, [0, 3, 5, 8, 10]);
        // 500 s at 8x and 30 fps: about a minute of video.
        assert_eq!(export_frame_count(0, 30_000, 30, Speed::X8), 1876);
        assert_eq!(export_frame_count(10, 10, 30, Speed::X8), 1);
    }
}

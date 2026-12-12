//! Simulation time scale (see `docs/adr/0004-acoustic-time-scale.md`).
//!
//! The wave simulation does not use the real speed of sound in seawater
//! (~1500 m/s): at that speed a ping would cross the 512 m window in a third
//! of a second and nobody could read it. It runs at a slower, tunable
//! *game* sound speed instead, and every system that reasons about arrival
//! times (AI hearing, audio delays, echo timing) uses the same value.
//!
//! **The speed is a playtest dial** (decision 2026-12-12, ADR 0004): 90 m/s by
//! default, and it must stay safe to change at runtime anywhere in
//! [`PLAYTEST_RANGE_MPS`]. So: never cache a value derived from it. Read the
//! `WaveTiming` resource each frame, and keep wavelengths and ranges in cells or
//! metres, not in seconds or substeps.

use pinger_core::units::CELL_SIZE_M;
use serde::{Deserialize, Serialize};

/// Stability limit of the 2D 5-point FDTD scheme: `c * dt / dx <= 1/sqrt(2)`.
pub const COURANT_LIMIT_2D: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Range of sound speeds playtests may explore. Every system must behave
/// correctly anywhere inside it (tests sweep it). Its upper bound comes from the
/// substep cap: `MAX_SUBSTEPS_PER_FRAME * courant * CELL_SIZE_M * 30 fps` at Courant 0.5.
pub const PLAYTEST_RANGE_MPS: std::ops::RangeInclusive<f32> = 30.0..=240.0;

/// Hard cap on FDTD substeps per rendered frame (GPU budget). Frames that would
/// need more drop the excess time with a warning, rather than stalling.
pub const MAX_SUBSTEPS_PER_FRAME: u32 = 16;

/// Tunable time-scale parameters for the wave simulation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WaveTiming {
    /// Game sound speed in metres per second.
    pub sound_speed_mps: f32,
    /// Courant number `c * dt / dx` actually used; must be below [`COURANT_LIMIT_2D`].
    pub courant: f32,
}

impl Default for WaveTiming {
    fn default() -> Self {
        // ~2.8 s for a ping to reach the window edge (256 m), 3 substeps per
        // 60 Hz frame. Chosen 2026-12-12; retuned by playtest in P1-11.
        Self {
            sound_speed_mps: 90.0,
            courant: 0.5,
        }
    }
}

impl WaveTiming {
    /// Simulated seconds per FDTD substep.
    pub fn substep_dt(&self) -> f32 {
        self.courant * CELL_SIZE_M / self.sound_speed_mps
    }

    /// `courant^2`, the coefficient the update kernel uses.
    pub fn courant_sq(&self) -> f32 {
        self.courant * self.courant
    }

    /// Whole substeps to run for a frame of `frame_dt` seconds, carrying the
    /// remainder in `accumulator` so the long-run rate is exact.
    pub fn substeps_for_frame(&self, frame_dt: f32, accumulator: &mut f32) -> u32 {
        *accumulator += frame_dt;
        let dt = self.substep_dt();
        let n = (*accumulator / dt).floor();
        *accumulator -= n * dt;
        n as u32
    }

    /// Seconds for sound to travel `distance_m` at game speed.
    pub fn travel_time(&self, distance_m: f32) -> f32 {
        distance_m / self.sound_speed_mps
    }

    pub fn is_stable(&self) -> bool {
        self.courant > 0.0 && self.courant < COURANT_LIMIT_2D && self.sound_speed_mps > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use proptest::prelude::*;

    #[test]
    fn default_timing_is_stable() {
        assert!(WaveTiming::default().is_stable());
        assert!(
            !WaveTiming {
                courant: 0.75,
                ..Default::default()
            }
            .is_stable()
        );
    }

    #[test]
    fn substep_accumulator_preserves_long_run_rate() {
        let t = WaveTiming::default();
        let mut acc = 0.0;
        let frames = 600; // 10 s at 60 Hz
        let total: u32 = (0..frames)
            .map(|_| t.substeps_for_frame(1.0 / 60.0, &mut acc))
            .sum();
        let expected = 10.0 / t.substep_dt();
        assert!(
            (total as f32 - expected).abs() <= 1.0,
            "{total} vs {expected}"
        );
    }

    #[test]
    fn travel_time_matches_speed() {
        let t = WaveTiming::default();
        assert_relative_eq!(t.travel_time(180.0), 2.0);
    }

    proptest! {
        /// Every speed a playtest may pick keeps the substep rate exact and within the cap at 30 fps or faster.
        #[test]
        fn whole_playtest_range_is_safe(speed in PLAYTEST_RANGE_MPS, fps in 30.0f32..=240.0) {
            let t = WaveTiming { sound_speed_mps: speed, ..Default::default() };
            prop_assert!(t.is_stable());
            let mut acc = 0.0;
            let frames = (fps * 5.0) as u32;
            let mut total = 0u32;
            for _ in 0..frames {
                let n = t.substeps_for_frame(1.0 / fps, &mut acc);
                prop_assert!(n <= MAX_SUBSTEPS_PER_FRAME, "{} substeps at {} m/s, {} fps", n, speed, fps);
                total += n;
            }
            let expected = frames as f32 / fps / t.substep_dt();
            prop_assert!((total as f32 - expected).abs() <= 1.0);
        }
    }
}

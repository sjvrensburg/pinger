//! Simulation time scale (see `docs/adr/0004-acoustic-time-scale.md`).
//!
//! The wave simulation does not use the real speed of sound in seawater
//! (~1500 m/s): at that speed a ping would cross the 512 m window in a third
//! of a second and nobody could read it. It runs at a slower, tunable
//! *game* sound speed instead, and every system that reasons about arrival
//! times (AI hearing, audio delays, echo timing) uses the same value.
//!
//! **The speed is a playtest dial** (decision 2026-12-12, ADR 0004): 90 m/s at
//! Courant 0.8 by default (P1-17), and it must stay safe to change at runtime anywhere in
//! [`PLAYTEST_RANGE_MPS`]. So: never cache a value derived from it. Read the
//! `WaveTiming` resource each frame, and keep wavelengths and ranges in cells or
//! metres, not in seconds or substeps.

use pinger_core::units::CELL_SIZE_M;
use serde::{Deserialize, Serialize};

/// Stability limit of the 2D FDTD scheme with the isotropic 9-point Laplacian
/// (P1-15): `C^2 * 16/3 <= 4`, i.e. `c * dt / dx <= sqrt(3)/2 ~ 0.866` (the
/// 5-point stencil allowed only `1/sqrt(2)`). See the `fdtd` module docs.
pub const COURANT_LIMIT_2D: f32 = 0.866_025_4;

/// Courant number at which the tunables that act per substep are specified
/// (P1-17): material `absorption`, the sponge's `sponge_max` and the ping
/// `amplitude`s. It is the default Courant number, so at the default those
/// values are used as written. At another Courant number the solver rescales
/// them ([`damping_per_substep`], `waveform::source_scale`) so that the loss per
/// metre travelled and the radiated field stay the same; only grid dispersion
/// (smaller at larger Courant numbers) still changes ranges slightly.
pub const REFERENCE_COURANT: f32 = 0.8;

/// Damping per substep at `courant` for a value `sigma_ref` specified at
/// [`REFERENCE_COURANT`]. One `f32` multiply and divide, computed on the
/// CPU for both solvers, so the CPU and GPU see the same bits.
pub fn damping_per_substep(sigma_ref: f32, courant: f32) -> f32 {
    sigma_ref * (courant / REFERENCE_COURANT)
}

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
        // ~2.8 s for a ping to reach the window edge (256 m), 1.875 substeps
        // per 60 Hz frame. 90 m/s chosen 2026-12-12; lowered to 60 m/s at
        // Courant 0.5 after the M1 sandbox playtest (P1-11); back to 90 m/s
        // with Courant 0.8 = REFERENCE_COURANT after P1-16 (P1-17).
        Self {
            sound_speed_mps: 90.0,
            courant: 0.8,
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

    /// Whether the scheme is stable at this Courant number (strictly below
    /// [`COURANT_LIMIT_2D`]) and the speed is positive.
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
        // Above the old 5-point limit 1/sqrt(2), below the 9-point one.
        assert!(
            WaveTiming {
                courant: 0.75,
                ..Default::default()
            }
            .is_stable()
        );
        assert!(
            !WaveTiming {
                courant: 0.87,
                ..Default::default()
            }
            .is_stable()
        );
    }

    #[test]
    fn courant_limit_is_sqrt_three_quarters() {
        assert_eq!(COURANT_LIMIT_2D, 0.75f32.sqrt());
        assert!((f64::from(COURANT_LIMIT_2D) - 0.75f64.sqrt()).abs() < 1e-7);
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
        let t = WaveTiming {
            sound_speed_mps: 60.0,
            ..Default::default()
        };
        assert_relative_eq!(t.travel_time(180.0), 3.0);
        let d = WaveTiming::default();
        assert_relative_eq!(d.travel_time(180.0), 180.0 / d.sound_speed_mps);
    }

    /// The per-substep tunables are specified at the default Courant number,
    /// so at the default they are used exactly as written (P1-17).
    #[test]
    fn default_courant_is_the_reference() {
        let t = WaveTiming::default();
        assert_eq!(t.courant, REFERENCE_COURANT);
        assert_eq!(t.sound_speed_mps, 90.0);
        for sigma in [0.002f32, 0.01, 0.15, 0.2] {
            assert_eq!(damping_per_substep(sigma, REFERENCE_COURANT), sigma);
        }
        // 90 m/s at Courant 0.8 on 1 m cells: 1.875 substeps per 60 Hz tick.
        assert_relative_eq!(1.0 / 60.0 / t.substep_dt(), 1.875, epsilon = 1e-5);
    }

    /// Damping per substep scales with the Courant number, so the damping per
    /// metre travelled (substep damping / cells per substep) is the same.
    #[test]
    fn damping_per_metre_is_courant_invariant() {
        let sigma = 0.002f32;
        let per_cell_ref = sigma / REFERENCE_COURANT;
        for c in [0.3f32, 0.5, 0.7, COURANT_LIMIT_2D] {
            let per_cell = damping_per_substep(sigma, c) / c;
            assert_relative_eq!(per_cell, per_cell_ref, max_relative = 1e-6);
        }
        assert_relative_eq!(damping_per_substep(sigma, 0.5), sigma * 0.625);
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

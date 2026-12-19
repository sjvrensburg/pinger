//! System faults from hard knocks (Q286): a hard impact knocks out one system
//! depending on where the hull hit. The pure model, stepped from
//! [`crate::vessel::tick_vessel`] after the resources step.
//!
//! # Knock rules
//! An impact at or above [`ResourceTuning::knock_min_mps`] (1.5 m/s) knocks
//! out one system for a time that grows with the speed:
//! `knock_base_s + knock_per_mps_s · (v − knock_min_mps)`, capped at
//! `knock_max_s`. A second knock on an already-out system extends it.
//!
//! # Which system
//! The hull is a 6×3 m ellipse along the sub's heading. The impact's
//! [`Impact::point`] relative to the sub's centre, projected onto the heading
//! axis:
//! - **front third** (≥ 1 m ahead): sonar (pings refused)
//! - **rear third** (≥ 1 m behind): thrusters (no thrust or yaw)
//! - **middle**: scrubber (no CO₂ removal)
//!
//! No randomness is needed (location decides). Faulted systems make no noise
//! of their own.

use pinger_core::{StableHasher, TrenchPos};

/// Which system a knock disabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultKind {
    /// The sonar: pings are refused (like an empty capacitor refusal).
    Sonar,
    /// The thrusters: the sub cannot move forward or yaw.
    Thrusters,
    /// The CO₂ scrubber: no CO₂ removal.
    Scrubber,
}

impl FaultKind {
    /// Every kind, for iteration.
    pub const ALL: [FaultKind; 3] = [FaultKind::Sonar, FaultKind::Thrusters, FaultKind::Scrubber];
}

/// Whether a system is currently knocked out and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Faults {
    /// Remaining seconds the sonar is out (0 = working).
    pub sonar_s: f32,
    /// Remaining seconds the thrusters are out (0 = working).
    pub thrusters_s: f32,
    /// Remaining seconds the scrubber is out (0 = working).
    pub scrubber_s: f32,
}

impl Faults {
    /// No faults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `kind` is currently out.
    pub fn is_out(&self, kind: FaultKind) -> bool {
        self.remaining(kind) > 0.0
    }

    /// Seconds left for `kind` (0 = working).
    pub fn remaining(&self, kind: FaultKind) -> f32 {
        match kind {
            FaultKind::Sonar => self.sonar_s,
            FaultKind::Thrusters => self.thrusters_s,
            FaultKind::Scrubber => self.scrubber_s,
        }
    }

    /// Apply a knock from an impact at `speed_mps` normal speed and
    /// `point` (world space, on the hull), given the sub's `pos` and
    /// `forward` unit vector and the tuning. Returns which system was hit
    /// (if any).
    pub fn knock(
        &mut self,
        speed_mps: f32,
        point: TrenchPos,
        pos: TrenchPos,
        forward: glam::Vec2,
        tuning: &super::ResourceTuning,
    ) -> Option<FaultKind> {
        let v = speed_mps.abs();
        if !(v.is_finite() && v >= tuning.knock_min_mps) {
            return None;
        }
        let kind = fault_location(point, pos, forward);
        let secs = knock_duration(v, tuning);
        // Extend: add the new duration (capped) to the remaining time.
        match kind {
            FaultKind::Sonar => self.sonar_s = (self.sonar_s + secs).min(tuning.knock_max_s),
            FaultKind::Thrusters => {
                self.thrusters_s = (self.thrusters_s + secs).min(tuning.knock_max_s)
            }
            FaultKind::Scrubber => {
                self.scrubber_s = (self.scrubber_s + secs).min(tuning.knock_max_s)
            }
        }
        Some(kind)
    }

    /// Advance the faults by `dt` seconds (elapsed time of one tick).
    /// Systems come back online when their timers reach 0.
    pub fn step(&mut self, dt: f32) {
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        self.sonar_s = (self.sonar_s - dt).max(0.0);
        self.thrusters_s = (self.thrusters_s - dt).max(0.0);
        self.scrubber_s = (self.scrubber_s - dt).max(0.0);
    }

    /// Feed every field into a checksum, floats by bit pattern.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32s(&[self.sonar_s, self.thrusters_s, self.scrubber_s]);
    }
}

/// Which third of the hull the impact hit, based on where `point` (world
/// space) lies relative to the sub's `pos` and heading `forward` (unit
/// vector, the long axis of the 6×3 m hull).
///
/// The hull half-length is 3 m; the front third is ≥ 1 m ahead of centre,
/// the rear third ≥ 1 m behind.
fn fault_location(point: TrenchPos, pos: TrenchPos, forward: glam::Vec2) -> FaultKind {
    let rel = glam::Vec2::new(point.x - pos.x, point.y - pos.y);
    let along = rel.dot(forward); // positive = ahead
    let half = 3.0; // hull half-length, m
    let third = half / 3.0; // 1.0 m
    if along >= third {
        FaultKind::Sonar
    } else if along <= -third {
        FaultKind::Thrusters
    } else {
        FaultKind::Scrubber
    }
}

/// Knock-out duration for an impact at normal speed `v` m/s. `v` must be
/// finite and at or above [`ResourceTuning::knock_min_mps`].
fn knock_duration(v: f32, tuning: &super::ResourceTuning) -> f32 {
    let base = tuning.knock_base_s;
    let extra = tuning.knock_per_mps_s * (v - tuning.knock_min_mps).max(0.0);
    (base + extra).min(tuning.knock_max_s)
}

#[cfg(test)]
mod tests {
    use super::super::ResourceTuning;
    use super::*;
    use glam::Vec2;

    fn t() -> ResourceTuning {
        ResourceTuning::default()
    }

    /// Forward = north (+y), heading 0°.
    fn north() -> Vec2 {
        Vec2::new(0.0, 1.0)
    }

    #[test]
    fn bow_stern_and_amidships_pick_the_right_system() {
        let pos = TrenchPos::new(0.0, 0.0, 3050.0);
        let fwd = north();
        // Bow: 2 m ahead along the heading.
        assert_eq!(
            fault_location(TrenchPos::new(0.0, 2.0, 3050.0), pos, fwd),
            FaultKind::Sonar
        );
        // Stern: 2 m behind.
        assert_eq!(
            fault_location(TrenchPos::new(0.0, -2.0, 3050.0), pos, fwd),
            FaultKind::Thrusters
        );
        // Amidships: the centre.
        assert_eq!(
            fault_location(TrenchPos::new(0.0, 0.0, 3050.0), pos, fwd),
            FaultKind::Scrubber
        );
        // Just inside the bow third: 1 m ahead is bow.
        assert_eq!(
            fault_location(TrenchPos::new(0.0, 1.0, 3050.0), pos, fwd),
            FaultKind::Sonar
        );
        // Just inside the stern third: -1 m is stern.
        assert_eq!(
            fault_location(TrenchPos::new(0.0, -1.0, 3050.0), pos, fwd),
            FaultKind::Thrusters
        );
        // Exactly at the boundary (0.999 m ahead): scrubber.
        assert_eq!(
            fault_location(TrenchPos::new(0.0, 0.999, 3050.0), pos, fwd),
            FaultKind::Scrubber
        );
        // At an angle: the component along fwd decides.
        let diag = TrenchPos::new(1.5, 1.5, 3050.0); // along = 1.5 > 1 → sonar
        assert_eq!(fault_location(diag, pos, fwd), FaultKind::Sonar);
        let diag_stern = TrenchPos::new(0.5, -1.2, 3050.0); // along = -1.2 < -1 → thrusters
        assert_eq!(fault_location(diag_stern, pos, fwd), FaultKind::Thrusters);
    }

    #[test]
    fn below_knock_min_mps_nothing_happens() {
        let tuning = t();
        let mut f = Faults::new();
        let pos = TrenchPos::new(0.0, 0.0, 3050.0);
        assert_eq!(
            f.knock(tuning.knock_min_mps - 1.0, pos, pos, north(), &tuning),
            None
        );
        assert!(!f.is_out(FaultKind::Sonar));
        assert!(!f.is_out(FaultKind::Thrusters));
        assert!(!f.is_out(FaultKind::Scrubber));
        // NaN and very slow speeds: nothing.
        assert_eq!(f.knock(f32::NAN, pos, pos, north(), &tuning), None);
        assert_eq!(f.knock(0.1, pos, pos, north(), &tuning), None);
    }

    #[test]
    fn duration_scales_with_speed_and_caps() {
        let tuning = t();
        // At exactly knock_min_mps (1.5): base 15 s.
        let d = knock_duration(1.5, &tuning);
        assert!((d - 15.0).abs() < 1e-6, "{d}");
        // At 2.5 m/s: 15 + 10·(2.5 − 1.5) = 25 s.
        let d = knock_duration(2.5, &tuning);
        assert!((d - 25.0).abs() < 1e-6, "{d}");
        // At very high speed: capped at 45 s.
        let d = knock_duration(10.0, &tuning);
        assert!((d - 45.0).abs() < 1e-6, "{d}");
    }

    #[test]
    fn step_reduces_remaining_time() {
        let mut f = Faults {
            sonar_s: 10.0,
            thrusters_s: 0.0,
            scrubber_s: 5.0,
        };
        f.step(1.0);
        assert!((f.sonar_s - 9.0).abs() < 1e-6);
        assert_eq!(f.thrusters_s, 0.0);
        assert!((f.scrubber_s - 4.0).abs() < 1e-6);
        // Step past zero.
        f.step(20.0);
        assert_eq!(f.sonar_s, 0.0);
        assert_eq!(f.scrubber_s, 0.0);
    }

    #[test]
    fn bad_dt_changes_nothing() {
        let f = Faults {
            sonar_s: 5.0,
            ..Faults::new()
        };
        for dt in [0.0, -1.0, f32::NAN] {
            let mut copy = f;
            copy.step(dt);
            assert_eq!(f, copy, "bad dt must not change state");
        }
    }

    #[test]
    fn second_knock_extends_and_caps() {
        let tuning = t();
        let pos = TrenchPos::new(0.0, 0.0, 3050.0);
        let bow = TrenchPos::new(0.0, 2.0, 3050.0);
        let mut f = Faults::new();
        // First knock at 1.5 m/s: 15 s.
        assert_eq!(
            f.knock(1.5, bow, pos, north(), &tuning),
            Some(FaultKind::Sonar)
        );
        assert!((f.sonar_s - 15.0).abs() < 1e-6);
        // Second knock at 2.0 m/s a second later: +20 s.
        f.step(1.0);
        assert!(f.sonar_s > 0.0);
        assert_eq!(
            f.knock(2.0, bow, pos, north(), &tuning),
            Some(FaultKind::Sonar)
        );
        // 14 left + 20 new = 34.
        assert!((f.sonar_s - 34.0).abs() < 1e-6);
        // A very fast knock caps at max_s.
        assert_eq!(
            f.knock(20.0, bow, pos, north(), &tuning),
            Some(FaultKind::Sonar)
        );
        assert!((f.sonar_s - tuning.knock_max_s).abs() < 1e-6);
    }

    #[test]
    fn hash_changes_with_faults() {
        let mut a = Faults::new();
        let b = Faults {
            sonar_s: 1.0,
            ..Faults::new()
        };
        let h = |f: &Faults| {
            let mut hasher = StableHasher::new();
            f.hash_into(&mut hasher);
            hasher.finish()
        };
        assert_ne!(h(&a), h(&b));
        a.knock(
            2.0,
            TrenchPos::new(0.0, 2.0, 3050.0),
            TrenchPos::new(0.0, 0.0, 3050.0),
            north(),
            &t(),
        );
        assert_ne!(h(&a), h(&Faults::new()));
    }
}

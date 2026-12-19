//! A bounded recheck of a remembered sound, never a search for a hidden hull.
use pinger_core::{StableHasher, TrenchPos};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::Rng;
use serde::{Deserialize, Serialize};

use crate::nav::distance;

/// Optional Listener aftermath, replacing the normal stationary linger.
/// A slow probe produces the same movement sound as any other swim. It then
/// listens once more and returns to patrol, even if its probe met rock.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AftermathTuning {
    /// First listening pause, seconds.
    pub pause_s: f32,
    /// Seeded spread of that pause, a fraction in `[0, 1)`.
    pub pause_jitter: f32,
    /// Maximum seconds spent moving toward the probe point.
    pub probe_s: f32,
    /// Horizontal offset around the old estimate and maximum goal displacement
    /// from the creature's own position, metres.
    pub radius_m: f32,
    /// Slow recheck speed, m/s (still audible through the normal ledger).
    pub speed_mps: f32,
    /// Final listening pause, seconds, before returning to patrol/home.
    pub settle_s: f32,
}

impl Default for AftermathTuning {
    fn default() -> Self {
        Self {
            pause_s: 12.0,
            pause_jitter: 0.4,
            probe_s: 14.0,
            radius_m: 18.0,
            speed_mps: 1.2,
            settle_s: 5.0,
        }
    }
}

impl AftermathTuning {
    pub(super) fn validate(&self) -> Result<(), String> {
        if [
            self.pause_s,
            self.probe_s,
            self.radius_m,
            self.speed_mps,
            self.settle_s,
        ]
        .into_iter()
        .all(|v| v.is_finite() && v > 0.0)
            && (0.0..1.0).contains(&self.pause_jitter)
        {
            Ok(())
        } else {
            Err("aftermath values must be finite and positive; pause_jitter must be in 0..1".into())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Aftermath {
    goal: TrenchPos,
    pause_s: f32,
    probe_until_s: f32,
}

impl Aftermath {
    pub(super) fn new(
        own: TrenchPos,
        estimate: TrenchPos,
        pause_s: f32,
        tuning: AftermathTuning,
        rng: &mut ChaCha8Rng,
    ) -> Self {
        let unit = (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
        let angle = unit * std::f32::consts::TAU;
        let around = TrenchPos::new(
            estimate.x + tuning.radius_m * angle.cos(),
            estimate.y + tuning.radius_m * angle.sin(),
            estimate.z,
        );
        // An old sound across a chamber does not become another full pursuit.
        // Navigation and collision still own the path; the probe has a deadline.
        let fraction = (tuning.radius_m / distance(own, around).max(0.001)).min(1.0);
        Self {
            goal: TrenchPos::new(
                own.x + (around.x - own.x) * fraction,
                own.y + (around.y - own.y) * fraction,
                own.z + (around.z - own.z) * fraction,
            ),
            pause_s,
            probe_until_s: pause_s + tuning.probe_s,
        }
    }

    pub(super) fn goal(&self, elapsed_s: f32) -> Option<TrenchPos> {
        (elapsed_s >= self.pause_s && elapsed_s < self.probe_until_s).then_some(self.goal)
    }

    pub(super) fn hash_into(&self, h: &mut StableHasher) {
        h.write(b"aftermath").write_f32s(&[
            self.goal.x,
            self.goal.y,
            self.goal.z,
            self.pause_s,
            self.probe_until_s,
        ]);
    }
}

//! What a creature makes of a sound it hears (the pure half of P3-03).
//!
//! The acoustic ledger (`pinger_acoustics::ledger`, P3-01) decides **whether**
//! and **when** a listener hears an [`Emission`], and how loud. It knows the
//! true origin; the creature must not. [`perceive`] turns one ledger
//! [`Reception`] into a [`Heard`]: what the creature knows about the sound,
//! with the origin replaced by a noisy estimate.
//!
//! # Origin uncertainty
//! `origin_estimate = true_origin + noise`, the noise Gaussian and independent
//! per axis with standard deviation `σ` metres horizontally and
//! `σ · depth_sigma_scale` in depth:
//!
//! ```text
//! snr_linear = 10^(snr_db / 20)          amplitude ratio (not power)
//! σ          = clamp(k / snr_linear, σ_min, σ_max)
//! ```
//!
//! `snr_linear` is the **amplitude** ratio of signal to noise. With the power
//! ratio (`10^(snr_db / 10)`) σ would fall a decade per 10 dB, so a sound
//! 20 dB over the noise would already be pinpointed; the amplitude ratio
//! falls a decade per 20 dB, which keeps faint sounds vague over a usefully
//! wide range. With the defaults (`k` 120 m, σ 2–60 m): a sound just audible
//! in the Low band (SNR 6 dB) has σ 60 m, 10 dB 38 m, 20 dB 12 m, 30 dB
//! 3.8 m, and anything over 35.6 dB the floor of 2 m (a ping, nearly always).
//!
//! **Continuous sources** (thrusters, scrubber, ...) arrive as one emission
//! per fixed tick. Taken at face value, 60 independent estimates a second
//! would let a creature average any faint hum down to centimetres, and how
//! fast would depend on the tick rate. So each per-tick observation of a
//! continuous source of duration `d` carries `σ · sqrt(T_int / d)` (for
//! `d < T_int`, the tunable `continuous_integration_s`): hearing it for
//! `T_int` seconds is worth one estimate at `σ`, whatever the tick rate.
//! Creature memory fuses the estimates (`crate::memory::Track`).
//!
//! # What is never heard
//! * Receptions the ledger did not find audible, including every
//!   [`OcclusionStatus::Skipped`] one (the ledger never marks those audible;
//!   [`perceive`] checks both).
//! * Kinds outside the species' `kinds` list (the Latcher hears only hull
//!   vibration, P3-05), and kinds on its `ignores` list (the Listener has
//!   learned the contract's locator beacons are not prey, P6-02, open
//!   question Q122).
//! * Sounds from farther than the species' `max_range_m` (the true
//!   straight-line distance the ledger measured; a property of the species'
//!   ears, not knowledge the creature gets).
//!
//! No random number is drawn for a sound that is not heard.
//!
//! # GPU correction (P3-03 glue)
//! Open question Q30 (lead decision): gameplay hearing uses the ledger only.
//! The GPU listener readback's correction of the level (P3-02/P3-03) is a
//! diagnostic, not an input here.

use std::f64::consts::TAU;

use pinger_acoustics::ledger::{OcclusionStatus, Reception};
use pinger_core::{Band, Emission, EmissionKind, StableHasher, TrenchPos};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::Rng;
use serde::{Deserialize, Serialize};

/// One sound as a creature perceives it. Carries **no** true position: the
/// origin is an estimate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    /// What made the sound (its signature).
    pub emission_kind: EmissionKind,
    /// Its band.
    pub band: Band,
    /// Where the creature thinks it came from, metres (`z` depth, positive down).
    pub origin_estimate: TrenchPos,
    /// The horizontal standard deviation of `origin_estimate`, metres (depth:
    /// times `depth_sigma_scale`). For continuous sources, the per-tick value.
    pub sigma_m: f32,
    /// Received level, dB.
    pub level_db: f32,
    /// Received level over the listener's noise in this band, dB.
    pub snr_db: f32,
    /// When the sound reached the creature, simulation seconds.
    pub t_arrival_s: f64,
    /// How long the sound lasts at its source, seconds (a tick for continuous sources).
    pub duration_s: f32,
}

impl Heard {
    /// Whether the sound is a continuous source (reported once per tick while it runs).
    pub fn continuous(&self) -> bool {
        self.emission_kind.is_continuous()
    }

    /// Feed every field into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write(&[kind_code(self.emission_kind), self.band as u8])
            .write_f32s(&[
                self.origin_estimate.x,
                self.origin_estimate.y,
                self.origin_estimate.z,
                self.sigma_m,
                self.level_db,
                self.snr_db,
            ])
            .write_u64(self.t_arrival_s.to_bits())
            .write_f32(self.duration_s);
    }
}

/// A stable small integer per [`EmissionKind`], for checksums.
pub(crate) fn kind_code(kind: EmissionKind) -> u8 {
    use pinger_core::PingKind;
    match kind {
        EmissionKind::Scrubber => 0,
        EmissionKind::HeaterTick => 1,
        EmissionKind::Thrusters => 2,
        EmissionKind::Cavitation => 3,
        EmissionKind::Pump => 4,
        EmissionKind::VentHiss => 5,
        EmissionKind::Flood => 6,
        EmissionKind::Manipulator => 7,
        EmissionKind::HullCreak => 8,
        EmissionKind::Impact => 9,
        EmissionKind::Ping(PingKind::Tick) => 10,
        EmissionKind::Ping(PingKind::Sweep) => 11,
        EmissionKind::Ping(PingKind::Pulse) => 12,
        EmissionKind::LatcherScrape => 13,
        EmissionKind::ListenerPresence => 14,
        EmissionKind::ClatterClick => 15,
        EmissionKind::ClatterLaunch => 16,
        EmissionKind::RecorderBeacon => 17,
        EmissionKind::BuoyBeacon => 18,
        EmissionKind::ManipulatorWhine => 19,
        EmissionKind::ChattererClick => 20,
        EmissionKind::ListenerKill => 21,
        EmissionKind::ListenerWarning => 22,
    }
}

/// How a species turns receptions into [`Heard`]s (per species in
/// `assets/tuning/fauna.ron`). See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerceptionTuning {
    /// `k` in `σ = k / snr_linear`, metres (>= 0).
    pub sigma_k_m: f32,
    /// Smallest σ, metres (> 0).
    pub sigma_min_m: f32,
    /// Largest σ, metres (>= `sigma_min_m`).
    pub sigma_max_m: f32,
    /// Depth σ as a multiple of the horizontal σ (>= 0).
    pub depth_sigma_scale: f32,
    /// A continuous source heard this long is worth one estimate at σ,
    /// seconds (> 0).
    pub continuous_integration_s: f32,
    /// Sounds from farther away are not heard, metres (`None`: no limit).
    pub max_range_m: Option<f32>,
    /// The kinds this species hears (`None`: all).
    pub kinds: Option<Vec<EmissionKind>>,
    /// Kinds it ignores even when `kinds` allows them (P6-02: the steady
    /// locator beacons, which never move and are never prey).
    pub ignores: Vec<EmissionKind>,
}

impl Default for PerceptionTuning {
    fn default() -> Self {
        Self {
            sigma_k_m: 120.0,
            sigma_min_m: 2.0,
            sigma_max_m: 60.0,
            depth_sigma_scale: 1.0,
            continuous_integration_s: 1.0,
            max_range_m: None,
            kinds: None,
            ignores: Vec::new(),
        }
    }
}

impl PerceptionTuning {
    /// The horizontal σ of one estimate at `snr_db`, metres, clamped to
    /// `[sigma_min_m, sigma_max_m]`. See [`snr_linear`].
    pub fn sigma_m(&self, snr_db: f32) -> f32 {
        let s = self.sigma_k_m / snr_linear(snr_db);
        // NaN (k = 0 at an infinite SNR) and +inf both clamp into range.
        if s.is_nan() {
            self.sigma_min_m
        } else {
            s.clamp(self.sigma_min_m, self.sigma_max_m)
        }
    }

    /// The σ of one observation of `kind` lasting `duration_s`: [`sigma_m`],
    /// widened by `sqrt(continuous_integration_s / duration_s)` for a
    /// continuous source shorter than the integration time.
    ///
    /// [`sigma_m`]: Self::sigma_m
    pub fn observation_sigma_m(&self, snr_db: f32, kind: EmissionKind, duration_s: f32) -> f32 {
        let sigma = self.sigma_m(snr_db);
        if kind.is_continuous() && duration_s < self.continuous_integration_s {
            let d = duration_s.max(1e-6);
            sigma * (self.continuous_integration_s / d).sqrt()
        } else {
            sigma
        }
    }

    /// Whether this species hears sounds of `kind` at all.
    pub fn hears_kind(&self, kind: EmissionKind) -> bool {
        !self.ignores.contains(&kind) && self.kinds.as_ref().is_none_or(|ks| ks.contains(&kind))
    }

    /// Reject values perception cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("sigma_k_m", self.sigma_k_m),
            ("sigma_min_m", self.sigma_min_m),
            ("sigma_max_m", self.sigma_max_m),
            ("depth_sigma_scale", self.depth_sigma_scale),
            ("continuous_integration_s", self.continuous_integration_s),
        ] {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        if self.sigma_k_m < 0.0 || self.depth_sigma_scale < 0.0 {
            return Err("sigma_k_m and depth_sigma_scale must be >= 0".into());
        }
        if self.sigma_min_m <= 0.0 || self.sigma_max_m < self.sigma_min_m {
            return Err(format!(
                "need 0 < sigma_min_m ({}) <= sigma_max_m ({})",
                self.sigma_min_m, self.sigma_max_m
            ));
        }
        if self.continuous_integration_s <= 0.0 {
            return Err("continuous_integration_s must be > 0".into());
        }
        if let Some(r) = self.max_range_m
            && !(r.is_finite() && r > 0.0)
        {
            return Err(format!("max_range_m {r} must be finite and > 0"));
        }
        Ok(())
    }
}

/// The signal-to-noise **amplitude** ratio for `snr_db`: `10^(snr_db / 20)`.
pub fn snr_linear(snr_db: f32) -> f32 {
    10f32.powf(snr_db / 20.0)
}

/// What a creature hears of `emission`, given the ledger's `reception` of it
/// at the creature, or `None` if it does not hear it (see the
/// [module docs](self)). `emission` supplies the true origin, which only
/// seeds the estimate. Draws four `u64` from `rng` when it returns `Some`,
/// none otherwise.
pub fn perceive(
    reception: &Reception,
    emission: &Emission,
    tuning: &PerceptionTuning,
    rng: &mut ChaCha8Rng,
) -> Option<Heard> {
    if !reception.audible || reception.occlusion == OcclusionStatus::Skipped {
        return None;
    }
    if !tuning.hears_kind(emission.kind) {
        return None;
    }
    if tuning
        .max_range_m
        .is_some_and(|r| reception.loss.distance_m > r)
    {
        return None;
    }
    let sigma = tuning.observation_sigma_m(reception.snr_db, emission.kind, emission.duration_s);
    let sigma_z = sigma * tuning.depth_sigma_scale;
    let (nx, ny) = standard_normal_pair(rng);
    let (nz, _) = standard_normal_pair(rng);
    let o = emission.pos;
    Some(Heard {
        emission_kind: emission.kind,
        band: emission.band,
        origin_estimate: TrenchPos::new(
            o.x + sigma * nx as f32,
            o.y + sigma * ny as f32,
            o.z + sigma_z * nz as f32,
        ),
        sigma_m: sigma,
        level_db: reception.received_level_db,
        snr_db: reception.snr_db,
        t_arrival_s: reception.arrival_time_s,
        duration_s: emission.duration_s,
    })
}

/// Uniform in `[0, 1)` from 53 random bits.
fn unit(rng: &mut ChaCha8Rng) -> f64 {
    (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64
}

/// Two independent standard normal samples (Box–Muller, two `u64` draws).
pub fn standard_normal_pair(rng: &mut ChaCha8Rng) -> (f64, f64) {
    // 1 - [0, 1) is (0, 1], so the logarithm is finite.
    let u1 = 1.0 - unit(rng);
    let u2 = unit(rng);
    let r = (-2.0 * u1.ln()).sqrt();
    let (s, c) = (TAU * u2).sin_cos();
    (r * c, r * s)
}

#[cfg(test)]
mod tests;

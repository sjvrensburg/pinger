//! What a creature remembers between ticks (P3-04): the last sound that
//! counted, a fused estimate of where sounds come from, how interested it
//! is, how long it has been quiet, and its territory.
//!
//! # Interest
//! A number in `[0, 1]` ([`INTEREST_MAX`]). A [`Heard`] **counts** when its
//! SNR is at least `min_snr_db`; quieter ones are ignored entirely. A
//! counted sound adds
//!
//! ```text
//! gain = clamp(interest_base + interest_per_db · (snr_db − min_snr_db), 0, max_gain_per_heard)
//! ```
//!
//! once for an impulse, and **per second of hearing** for a continuous
//! source (`gain × duration_s` per tick), so one ping and one second of
//! thruster hum at the same SNR are worth the same, whatever the tick rate.
//! Interest falls linearly by `interest_decay_per_s` and never below 0.
//! The FSM (`crate::brain`) investigates at `investigate_interest` and
//! hunts at `hunt_interest`; with the defaults no single sound reaches
//! `hunt_interest` (one ping makes a creature curious, not murderous).
//!
//! # Silence
//! `since_heard_s` counts seconds since the last counted sound. After
//! `lose_interest_after_s` (`T`) of it, an investigating or hunting creature
//! loses interest.
//!
//! # Track (estimate fusion)
//! Each counted sound updates a [`Track`]: one isotropic 3D estimate with
//! its σ, a per-axis Kalman filter with a random-walk model. Before a new
//! estimate is folded in, the track's variance grows by
//! `track_diffusion_m2_per_s · Δt` (the source may have moved). Linear in
//! `Δt`, so with continuous sources (whose per-tick σ is widened by
//! `sqrt(1 s / tick)`, `crate::perception`) the steady state does not depend
//! on the tick rate: σ settles near `sqrt(σ₁ · sqrt(D))`, σ₁ being the
//! one-second σ and `D` the diffusion (4 m²/s: 11 m at σ₁ 60 m, 4.9 m at
//! 12 m, 2 m at 2 m). The track is
//! **replaced** instead of fused when it is older than `fuse_window_s`, or
//! when the new estimate is more than `track_gate_sigmas` combined σ away
//! (a different source, e.g. a decoy, P3-07, or the source jumped). The FSM
//! chases the track's estimate, so a hunt sharpens while the sub keeps
//! making noise and stays where it was last heard when it stops.

use pinger_core::{StableHasher, TrenchPos};
use serde::{Deserialize, Serialize};

use crate::brain::BrainTuning;
use crate::nav::{NodeId, distance};
use crate::perception::Heard;

/// Largest interest.
pub const INTEREST_MAX: f32 = 1.0;

/// Where a creature lives: home, and the nodes it patrols (in order, looping).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Territory {
    /// Where it rests when it has no patrol (the Latcher's silt bed).
    pub home: TrenchPos,
    /// Nav graph nodes visited in a loop; empty means it rests at `home`.
    pub patrol: Vec<NodeId>,
}

impl Territory {
    /// A creature that rests at `home`.
    pub fn home(home: TrenchPos) -> Self {
        Self {
            home,
            patrol: Vec::new(),
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32s(&[self.home.x, self.home.y, self.home.z])
            .write_u64(self.patrol.len() as u64);
        for n in &self.patrol {
            h.write_u64(u64::from(n.0));
        }
    }
}

/// A fused estimate of where sounds come from. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    /// Estimated origin, metres.
    pub estimate: TrenchPos,
    /// Its standard deviation per axis, metres.
    pub sigma_m: f32,
    /// Arrival time of the last estimate folded in, simulation seconds.
    pub t_s: f64,
}

impl Track {
    /// A track from one estimate.
    pub fn new(heard: &Heard) -> Self {
        Self {
            estimate: heard.origin_estimate,
            sigma_m: heard.sigma_m,
            t_s: heard.t_arrival_s,
        }
    }

    /// Fold `heard` in (or replace the track; see the [module docs](self)).
    pub fn fuse(&mut self, heard: &Heard, t: &BrainTuning) {
        let dt = (heard.t_arrival_s - self.t_s).max(0.0) as f32;
        let var_t = self.sigma_m * self.sigma_m + t.track_diffusion_m2_per_s * dt;
        let var_n = heard.sigma_m * heard.sigma_m;
        let gate = t.track_gate_sigmas * (var_t + var_n).sqrt();
        if dt > t.fuse_window_s || distance(self.estimate, heard.origin_estimate) > gate {
            *self = Self::new(heard);
            return;
        }
        let w = var_t / (var_t + var_n);
        let (e, n) = (self.estimate, heard.origin_estimate);
        self.estimate = TrenchPos::new(
            e.x + w * (n.x - e.x),
            e.y + w * (n.y - e.y),
            e.z + w * (n.z - e.z),
        );
        self.sigma_m = (var_t * var_n / (var_t + var_n)).sqrt();
        self.t_s = heard.t_arrival_s;
    }

    fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32s(&[
            self.estimate.x,
            self.estimate.y,
            self.estimate.z,
            self.sigma_m,
        ])
        .write_u64(self.t_s.to_bits());
    }
}

/// A creature's memory. See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    /// The last sound that counted.
    pub last_heard: Option<Heard>,
    /// The fused origin estimate the creature chases.
    pub track: Option<Track>,
    /// `[0, INTEREST_MAX]`.
    pub interest: f32,
    /// Seconds since the last sound that counted.
    pub since_heard_s: f32,
    /// Home and patrol.
    pub territory: Territory,
}

impl Memory {
    /// A creature that has heard nothing yet.
    pub fn new(territory: Territory) -> Self {
        Self {
            last_heard: None,
            track: None,
            interest: 0.0,
            since_heard_s: 0.0,
            territory,
        }
    }

    /// Let `dt` seconds pass: interest decays, the silence grows.
    pub fn pass(&mut self, dt: f32, t: &BrainTuning) {
        let dt = dt.max(0.0);
        self.interest = (self.interest - t.interest_decay_per_s * dt).clamp(0.0, INTEREST_MAX);
        self.since_heard_s += dt;
    }

    /// Whether `heard` counts (its SNR is at least `min_snr_db`).
    pub fn counts(heard: &Heard, t: &BrainTuning) -> bool {
        heard.snr_db >= t.min_snr_db
    }

    /// The interest `heard` adds (0 if it does not count).
    pub fn interest_gain(heard: &Heard, t: &BrainTuning) -> f32 {
        if !Self::counts(heard, t) {
            return 0.0;
        }
        let raw = (t.interest_base + t.interest_per_db * (heard.snr_db - t.min_snr_db))
            .clamp(0.0, t.max_gain_per_heard);
        if heard.continuous() {
            raw * heard.duration_s.max(0.0)
        } else {
            raw
        }
    }

    /// Take in `heard`. Returns whether it counted; if so, interest, the
    /// track, `last_heard` and the silence timer are updated.
    pub fn hear(&mut self, heard: &Heard, t: &BrainTuning) -> bool {
        if !Self::counts(heard, t) {
            return false;
        }
        self.interest = (self.interest + Self::interest_gain(heard, t)).clamp(0.0, INTEREST_MAX);
        match &mut self.track {
            Some(track) => track.fuse(heard, t),
            None => self.track = Some(Track::new(heard)),
        }
        self.last_heard = Some(*heard);
        self.since_heard_s = 0.0;
        true
    }

    /// Feed everything into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        match &self.last_heard {
            Some(heard) => {
                h.write_bool(true);
                heard.hash_into(h);
            }
            None => {
                h.write_bool(false);
            }
        }
        match &self.track {
            Some(track) => {
                h.write_bool(true);
                track.hash_into(h);
            }
            None => {
                h.write_bool(false);
            }
        }
        h.write_f32s(&[self.interest, self.since_heard_s]);
        self.territory.hash_into(h);
    }
}

#[cfg(test)]
mod tests;

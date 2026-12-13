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
//!
//! # Quarries (P6-12)
//! A hunter keeps all of the above **per [`Quarry`]**, in one [`Channel`]
//! each: prey (sounds on its `targets.prey_kinds` list, e.g. a Chatterer
//! swarm's clicks) and the sub (everything else). Sounds of one quarry never
//! fuse into the other's track. It attends to one channel at a time (the
//! [`Memory`] derefs to it) and switches ([`Memory::choose`]) when the other
//! scores higher by `targets.switch_margin`:
//!
//! ```text
//! score = interest + bias − stale_per_s · since_heard_s     (bias: prey_bias for prey, 0 for the sub)
//! ```
//!
//! and no score at all without a track or after `lose_interest_after_s` of
//! silence. So the freshest, most interesting quarry wins, the tunable
//! bias tips a tie, and a quarry that falls silent soon loses to one that
//! does not. With an empty prey list every sound is the sub's: the creature
//! behaves exactly as before.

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
        self.fuse_with(
            heard,
            t.track_diffusion_m2_per_s,
            t.fuse_window_s,
            t.track_gate_sigmas,
        );
    }

    /// [`fuse`](Self::fuse) with the constants given: the diffusion, m²/s,
    /// the fuse window, seconds, and the gate, σ.
    pub fn fuse_with(
        &mut self,
        heard: &Heard,
        diffusion_m2_per_s: f32,
        fuse_window_s: f32,
        gate_sigmas: f32,
    ) {
        let dt = (heard.t_arrival_s - self.t_s).max(0.0) as f32;
        let var_t = self.sigma_m * self.sigma_m + diffusion_m2_per_s * dt;
        let var_n = heard.sigma_m * heard.sigma_m;
        let gate = gate_sigmas * (var_t + var_n).sqrt();
        if dt > fuse_window_s || distance(self.estimate, heard.origin_estimate) > gate {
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

    /// Feed into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32s(&[
            self.estimate.x,
            self.estimate.y,
            self.estimate.z,
            self.sigma_m,
        ])
        .write_u64(self.t_s.to_bits());
    }
}

/// What a hunter makes of a sound it hears (P6-12, open question Q211):
/// prey (the kinds on its `targets.prey_kinds` list, e.g. a Chatterer
/// swarm's clicking) or anything else, which is the sub and what it leaves
/// about (its decoys). The creature tells them apart by the sound itself,
/// its signature, never by who made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Quarry {
    /// Everything that is not on the prey list: the sub, its decoys.
    #[default]
    Sub,
    /// The prey list's kinds.
    Prey,
}

impl Quarry {
    /// `sub` or `prey`, for logs, telemetry and the oracle.
    pub fn label(self) -> &'static str {
        match self {
            Self::Sub => "sub",
            Self::Prey => "prey",
        }
    }

    /// What `heard` is to a creature with `t`'s prey list.
    pub fn of(heard: &Heard, t: &BrainTuning) -> Self {
        if t.targets.prey_kinds.contains(&heard.emission_kind) {
            Self::Prey
        } else {
            Self::Sub
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::Sub => 0,
            Self::Prey => 1,
        }
    }
}

/// What a creature remembers of one [`Quarry`]: the last sound of it that
/// counted, the fused track, the interest and the silence. See the
/// [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    /// Which quarry.
    pub quarry: Quarry,
    /// The last sound that counted.
    pub last_heard: Option<Heard>,
    /// The fused origin estimate the creature chases.
    pub track: Option<Track>,
    /// `[0, INTEREST_MAX]`.
    pub interest: f32,
    /// Seconds since the last sound that counted.
    pub since_heard_s: f32,
}

impl Channel {
    /// Nothing heard of `quarry` yet.
    pub fn new(quarry: Quarry) -> Self {
        Self {
            quarry,
            last_heard: None,
            track: None,
            interest: 0.0,
            since_heard_s: 0.0,
        }
    }

    fn pass(&mut self, dt: f32, t: &BrainTuning) {
        self.interest = (self.interest - t.interest_decay_per_s * dt).clamp(0.0, INTEREST_MAX);
        self.since_heard_s += dt;
    }

    fn hear(&mut self, heard: &Heard, t: &BrainTuning) {
        self.interest = (self.interest + Memory::interest_gain(heard, t)).clamp(0.0, INTEREST_MAX);
        match &mut self.track {
            Some(track) => track.fuse(heard, t),
            None => self.track = Some(Track::new(heard)),
        }
        self.last_heard = Some(*heard);
        self.since_heard_s = 0.0;
    }

    /// How much the creature wants to go after this quarry (P6-12, Q211):
    /// `interest + bias − stale_per_s · since_heard_s` (`bias` is
    /// `targets.prey_bias` for prey, 0 for the sub), or `None` with no
    /// track or after `lose_interest_after_s` of silence.
    pub fn score(&self, t: &BrainTuning) -> Option<f32> {
        if self.track.is_none() || self.since_heard_s >= t.lose_interest_after_s {
            return None;
        }
        let bias = match self.quarry {
            Quarry::Sub => 0.0,
            Quarry::Prey => t.targets.prey_bias,
        };
        Some(self.interest + bias - t.targets.stale_per_s * self.since_heard_s)
    }

    /// Feed everything into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write(&[self.quarry.code()]);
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
    }
}

/// A creature's memory. See the [module docs](self). It holds one
/// [`Channel`] per [`Quarry`] and **attends** to one of them, `current`
/// (the sub, until it hears prey), and derefs to it: `memory.interest`,
/// `memory.track` are the attended quarry's.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    /// The quarry it attends to: its interest and track drive the FSM.
    pub current: Channel,
    /// The other quarry, remembered all the same.
    pub other: Channel,
    /// Home and patrol.
    pub territory: Territory,
}

impl std::ops::Deref for Memory {
    type Target = Channel;
    fn deref(&self) -> &Channel {
        &self.current
    }
}

impl std::ops::DerefMut for Memory {
    fn deref_mut(&mut self) -> &mut Channel {
        &mut self.current
    }
}

impl Memory {
    /// A creature that has heard nothing yet, attending to the sub.
    pub fn new(territory: Territory) -> Self {
        Self {
            current: Channel::new(Quarry::Sub),
            other: Channel::new(Quarry::Prey),
            territory,
        }
    }

    /// The channel of `quarry`.
    pub fn channel(&self, quarry: Quarry) -> &Channel {
        if self.current.quarry == quarry {
            &self.current
        } else {
            &self.other
        }
    }

    fn channel_mut(&mut self, quarry: Quarry) -> &mut Channel {
        if self.current.quarry == quarry {
            &mut self.current
        } else {
            &mut self.other
        }
    }

    /// Let `dt` seconds pass: interest decays, the silence grows (both quarries).
    pub fn pass(&mut self, dt: f32, t: &BrainTuning) {
        let dt = dt.max(0.0);
        self.current.pass(dt, t);
        self.other.pass(dt, t);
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

    /// Take in `heard`. Returns whether it counted; if so, the interest,
    /// track, `last_heard` and silence timer of its [`Quarry`]'s channel
    /// are updated (attended or not).
    pub fn hear(&mut self, heard: &Heard, t: &BrainTuning) -> bool {
        if !Self::counts(heard, t) {
            return false;
        }
        self.channel_mut(Quarry::of(heard, t)).hear(heard, t);
        true
    }

    /// Attend to the other quarry if its [`Channel::score`] beats the
    /// attended one's by more than `targets.switch_margin` (or the
    /// attended one has none). Returns whether it switched.
    pub fn choose(&mut self, t: &BrainTuning) -> bool {
        let Some(other) = self.other.score(t) else {
            return false;
        };
        let switch = match self.current.score(t) {
            Some(current) => other > current + t.targets.switch_margin,
            None => true,
        };
        if switch {
            std::mem::swap(&mut self.current, &mut self.other);
        }
        switch
    }

    /// Forget `quarry` (it was caught: the sounds it made are over).
    pub fn forget(&mut self, quarry: Quarry) {
        *self.channel_mut(quarry) = Channel::new(quarry);
    }

    /// Set `quarry`'s interest (clamped to `[0, INTEREST_MAX]`). A strike
    /// ends by resetting the struck quarry's interest (Q225).
    pub fn set_interest(&mut self, quarry: Quarry, interest: f32) {
        self.channel_mut(quarry).interest = interest.clamp(0.0, INTEREST_MAX);
    }

    /// Feed everything into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        self.current.hash_into(h);
        self.other.hash_into(h);
        self.territory.hash_into(h);
    }
}

#[cfg(test)]
mod tests;

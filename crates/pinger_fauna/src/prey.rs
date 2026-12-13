//! Prey (P6-12): the brain of a Chatterer swarm, the Listener's food.
//!
//! The GDD's Chatterers (section 7) are swarms of small clicking
//! crustaceans. Here a swarm is **one creature** (one body, one brain, a
//! member count kept by the game) that drifts between chambers along the nav
//! graph, clicking while it grazes, and goes quiet and runs when it hears a
//! threat. Open questions Q210 (the species) and Q214 (fleeing).
//!
//! # Contract
//! Like [`crate::brain`]: [`PreyBrain::tick`] is pure; it takes
//! [`PreyInputs`] (what it heard, whether it was struck, its own position,
//! the nav graph, its tuning) and a seeded RNG and returns an [`Intent`].
//! There is no field for the sub's or a hunter's position: a swarm knows
//! where a threat is only through the noisy estimates in the sounds it
//! hears, and, when it is struck, where the strike came from (a touch).
//! Whether it clicks is [`PreyBrain::vocal`]; the game makes the sound.
//!
//! # States
//! ```text
//!   Graze(leg) ── threat heard / struck ──► Flee(from) ── flee_s without a threat ──► Hide
//!     ▲  (clicks)                             ▲ (panic_s clicking, then silent)        │ (silent)
//!     │                                       └──────────── threat heard ──────────────┤
//!     └───────────────────────────────────── hide_s over ─────────────────────────────┘
//! ```
//! * **Graze** `leg`: heads for route node `leg` at `graze_speed_mps`,
//!   clicking; once there it grazes for `dwell_s · (1 ± dwell_jitter)`
//!   (drawn on arrival), then heads for the next node of its route (a
//!   one-node route: it stays). Resumes at the route node nearest it.
//! * **Flee** `from`: a threat counted (a sound of a kind its perception
//!   hears, at least `min_snr_db` over the noise) or a strike. It fuses the
//!   threat's estimates into one track (`threat_*`) and runs at
//!   `flee_speed_mps` for the nav node farthest from the track among the
//!   node nearest it and that node's neighbours (lowest id on a tie),
//!   re-chosen on each new estimate and on arrival, clicking in panic for
//!   its first `panic_s` and silent after. Every new threat restarts the
//!   `flee_s` clock (not the panic).
//! * **Hide**: holds still, silent, for `hide_s`; a threat sends it
//!   fleeing again.
//!
//! # Determinism
//! The only random draw is the dwell (one `u32` on arriving at a route
//! node). Floats hash by bit pattern.

use pinger_core::{StableHasher, TrenchPos};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::Rng;
use serde::{Deserialize, Serialize};

use crate::brain::Intent;
use crate::memory::{Territory, Track};
use crate::nav::{NavGraph, Navigator, NodeId, distance};
use crate::perception::Heard;

/// A prey brain's state. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PreyState {
    /// Drifting along its route and grazing, clicking.
    Graze {
        /// The route node it heads for (or grazes at).
        leg: u32,
    },
    /// Running from a threat, silent.
    Flee {
        /// The threat's estimated position.
        from: TrenchPos,
    },
    /// Holding still and silent after fleeing.
    Hide,
}

impl PreyState {
    /// Short label for logs and the oracle.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Graze { .. } => "graze",
            Self::Flee { .. } => "flee",
            Self::Hide => "hide",
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        match *self {
            Self::Graze { leg } => h.write(&[0]).write_u64(u64::from(leg)),
            Self::Flee { from } => h.write(&[1]).write_f32s(&[from.x, from.y, from.z]),
            Self::Hide => h.write(&[2]),
        };
    }
}

/// A prey species' behaviour (`fauna.ron`, e.g. `chatterer.brain`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreyBrainTuning {
    /// A threat counts at or above this SNR, dB.
    pub min_snr_db: f32,
    /// Drifting between route nodes, m/s (> 0).
    pub graze_speed_mps: f32,
    /// Running, m/s (> 0).
    pub flee_speed_mps: f32,
    /// It clicks in panic for this long after it starts running, then
    /// runs silent, seconds (>= 0).
    pub panic_s: f32,
    /// It keeps running this long after the last threat it heard, seconds (> 0).
    pub flee_s: f32,
    /// Then holds still and silent this long, seconds (>= 0).
    pub hide_s: f32,
    /// Grazes this long at each route node, seconds (>= 0) ...
    pub dwell_s: f32,
    /// ... times `1 ± dwell_jitter`, `[0, 1)`.
    pub dwell_jitter: f32,
    /// A goal within this is reached, metres (> 0).
    pub arrive_radius_m: f32,
    /// The threat track's diffusion, m²/s (>= 0).
    pub threat_diffusion_m2_per_s: f32,
    /// An estimate older than this starts a new threat track, seconds (>= 0).
    pub threat_fuse_window_s: f32,
    /// An estimate farther than this many combined σ replaces it (> 0).
    pub threat_gate_sigmas: f32,
}

impl Default for PreyBrainTuning {
    fn default() -> Self {
        Self {
            min_snr_db: 12.0,
            graze_speed_mps: 0.6,
            flee_speed_mps: 1.5,
            panic_s: 4.0,
            flee_s: 8.0,
            hide_s: 20.0,
            dwell_s: 40.0,
            dwell_jitter: 0.5,
            arrive_radius_m: 4.0,
            threat_diffusion_m2_per_s: 4.0,
            threat_fuse_window_s: 10.0,
            threat_gate_sigmas: 5.0,
        }
    }
}

impl PreyBrainTuning {
    /// Reject values the brain cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let values = [
            ("min_snr_db", self.min_snr_db),
            ("graze_speed_mps", self.graze_speed_mps),
            ("flee_speed_mps", self.flee_speed_mps),
            ("panic_s", self.panic_s),
            ("flee_s", self.flee_s),
            ("hide_s", self.hide_s),
            ("dwell_s", self.dwell_s),
            ("dwell_jitter", self.dwell_jitter),
            ("arrive_radius_m", self.arrive_radius_m),
            ("threat_diffusion_m2_per_s", self.threat_diffusion_m2_per_s),
            ("threat_fuse_window_s", self.threat_fuse_window_s),
            ("threat_gate_sigmas", self.threat_gate_sigmas),
        ];
        for (name, v) in values {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
            if name != "min_snr_db" && v < 0.0 {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if !(self.graze_speed_mps > 0.0
            && self.flee_speed_mps > 0.0
            && self.flee_s > 0.0
            && self.arrive_radius_m > 0.0
            && self.threat_gate_sigmas > 0.0)
        {
            return Err(
                "graze_speed_mps, flee_speed_mps, flee_s, arrive_radius_m and threat_gate_sigmas must be > 0"
                    .into(),
            );
        }
        if self.dwell_jitter >= 1.0 {
            return Err(format!("dwell_jitter {} must be < 1", self.dwell_jitter));
        }
        Ok(())
    }
}

/// Everything a prey brain may know this tick. **No field for the sub's or
/// a hunter's position.**
#[derive(Debug, Clone, Copy)]
pub struct PreyInputs<'a> {
    /// Simulation time now, seconds.
    pub time_s: f64,
    /// Where it is, metres.
    pub pos: TrenchPos,
    /// Threat sounds that reached it this tick (what its perception hears), in a stable order.
    pub heard: &'a [Heard],
    /// Struck this tick: where the strike came from (felt, not heard).
    pub struck_from: Option<TrenchPos>,
    /// The sector's navigation graph.
    pub nav: &'a NavGraph,
    /// The species' constants in force this tick.
    pub tuning: &'a PreyBrainTuning,
}

/// The prey brain. See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct PreyBrain {
    state: PreyState,
    territory: Territory,
    nav: Navigator,
    /// The fused threat estimate.
    threat: Option<Track>,
    /// Seconds in the current state.
    state_time_s: f32,
    /// Seconds since the last threat (or strike).
    since_threat_s: f32,
    /// Grazing at the current route node: seconds left (`None`: not arrived yet).
    dwell_left_s: Option<f32>,
}

impl PreyBrain {
    /// A swarm grazing its `territory`'s route from the first node (with no
    /// route, at home).
    pub fn new(territory: Territory) -> Self {
        Self {
            state: PreyState::Graze { leg: 0 },
            territory,
            nav: Navigator::default(),
            threat: None,
            state_time_s: 0.0,
            since_threat_s: 0.0,
            dwell_left_s: None,
        }
    }

    /// The current state.
    pub fn state(&self) -> PreyState {
        self.state
    }

    /// Whether it clicks: grazing, or in the first `panic_s` of a flight.
    pub fn vocal(&self, t: &PreyBrainTuning) -> bool {
        match self.state {
            PreyState::Graze { .. } => true,
            PreyState::Flee { .. } => self.state_time_s < t.panic_s,
            PreyState::Hide => false,
        }
    }

    /// Seconds in the current state.
    pub fn state_time_s(&self) -> f32 {
        self.state_time_s
    }

    /// Its home and route.
    pub fn territory(&self) -> &Territory {
        &self.territory
    }

    /// The fused threat estimate, if any.
    pub fn threat(&self) -> Option<&Track> {
        self.threat.as_ref()
    }

    fn enter(&mut self, state: PreyState) {
        if std::mem::discriminant(&state) != std::mem::discriminant(&self.state) {
            self.state_time_s = 0.0;
            self.nav.reset();
            self.dwell_left_s = None;
        }
        self.state = state;
    }

    /// The point of the current state's goal: the route node, the flee node, or none.
    fn goal(&self, inputs: &PreyInputs) -> Option<TrenchPos> {
        match self.state {
            PreyState::Graze { leg } => match self.territory.patrol.get(leg as usize) {
                Some(&id) => inputs.nav.node(id).map(|n| n.pos),
                None => Some(self.territory.home),
            },
            PreyState::Flee { from } => flee_node(inputs.nav, inputs.pos, from)
                .and_then(|id| inputs.nav.node(id))
                .map(|n| n.pos),
            PreyState::Hide => None,
        }
    }

    /// Advance by `dt` seconds and say where to go. See the [module docs](self).
    pub fn tick(&mut self, inputs: &PreyInputs, dt: f32, rng: &mut ChaCha8Rng) -> Intent {
        let t = inputs.tuning;
        let dt = dt.max(0.0);
        self.state_time_s += dt;
        self.since_threat_s += dt;

        // 1. Threats.
        let mut threatened = false;
        for h in inputs.heard.iter().filter(|h| h.snr_db >= t.min_snr_db) {
            match &mut self.threat {
                Some(track) => track.fuse_with(
                    h,
                    t.threat_diffusion_m2_per_s,
                    t.threat_fuse_window_s,
                    t.threat_gate_sigmas,
                ),
                None => self.threat = Some(Track::new(h)),
            }
            threatened = true;
        }
        if let Some(from) = inputs.struck_from {
            self.threat = Some(Track {
                estimate: from,
                sigma_m: t.arrive_radius_m,
                t_s: inputs.time_s,
            });
            threatened = true;
        }
        if threatened && let Some(track) = self.threat {
            self.since_threat_s = 0.0;
            self.enter(PreyState::Flee {
                from: track.estimate,
            });
        }

        // 2. Calming down.
        match self.state {
            PreyState::Flee { .. } if self.since_threat_s >= t.flee_s => {
                self.enter(PreyState::Hide)
            }
            PreyState::Hide if self.state_time_s >= t.hide_s => {
                let leg = nearest_leg(inputs.nav, &self.territory.patrol, inputs.pos);
                self.enter(PreyState::Graze { leg });
            }
            _ => {}
        }

        // 3. Grazing: dwell at a node, then the next.
        if let PreyState::Graze { leg } = self.state
            && let Some(left) = self.dwell_left_s.as_mut()
        {
            *left -= dt;
            if *left > 0.0 || self.territory.patrol.len() < 2 {
                return Intent::HOLD;
            }
            let next = (leg + 1) % self.territory.patrol.len() as u32;
            self.dwell_left_s = None;
            self.nav.reset();
            self.state = PreyState::Graze { leg: next };
        }

        // 4. Steer.
        let Some(goal) = self.goal(inputs) else {
            return Intent::HOLD;
        };
        let s = self
            .nav
            .steer(inputs.nav, inputs.pos, goal, t.arrive_radius_m);
        if s.arrived {
            match self.state {
                PreyState::Graze { .. } => {
                    let u = (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
                    self.dwell_left_s = Some(t.dwell_s * (1.0 + t.dwell_jitter * (2.0 * u - 1.0)));
                }
                // At the flee node: the next one away is chosen from here.
                PreyState::Flee { .. } => self.nav.reset(),
                PreyState::Hide => {}
            }
            return Intent::HOLD;
        }
        match s.waypoint {
            Some(w) => Intent {
                waypoint: Some(w),
                speed_mps: match self.state {
                    PreyState::Flee { .. } => t.flee_speed_mps,
                    _ => t.graze_speed_mps,
                },
                depth_target_m: Some(w.z),
                ..Intent::HOLD
            },
            None => Intent::HOLD,
        }
    }

    /// Feed the whole brain into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        self.state.hash_into(h);
        let home = self.territory.home;
        h.write_f32s(&[home.x, home.y, home.z])
            .write_u64(self.territory.patrol.len() as u64);
        for n in &self.territory.patrol {
            h.write_u64(u64::from(n.0));
        }
        self.nav.hash_into(h);
        match &self.threat {
            Some(t) => {
                h.write_bool(true);
                t.hash_into(h);
            }
            None => {
                h.write_bool(false);
            }
        }
        h.write_f32s(&[self.state_time_s, self.since_threat_s]);
        match self.dwell_left_s {
            Some(d) => h.write_bool(true).write_f32(d),
            None => h.write_bool(false),
        };
    }
}

/// The node to run for from `pos` away from `threat`: among the node nearest
/// `pos` and its neighbours, the farthest from `threat` (lowest id on a tie).
pub fn flee_node(nav: &NavGraph, pos: TrenchPos, threat: TrenchPos) -> Option<NodeId> {
    let start = nav.nearest(pos)?;
    let mut best = (
        start,
        nav.node(start).map_or(0.0, |n| distance(n.pos, threat)),
    );
    for (id, _) in nav.neighbours(start) {
        let Some(n) = nav.node(id) else { continue };
        let d = distance(n.pos, threat);
        if d > best.1 || (d == best.1 && id < best.0) {
            best = (id, d);
        }
    }
    Some(best.0)
}

/// The index of the route node nearest `pos` (lowest on a tie; 0 with none).
fn nearest_leg(nav: &NavGraph, route: &[NodeId], pos: TrenchPos) -> u32 {
    let mut best: Option<(f32, u32)> = None;
    for (i, id) in route.iter().enumerate() {
        if let Some(n) = nav.node(*id) {
            let d = distance(pos, n.pos);
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i as u32));
            }
        }
    }
    best.map_or(0, |(_, i)| i)
}

#[cfg(test)]
mod tests;

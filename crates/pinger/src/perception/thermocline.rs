//! Thermocline crossings as the pilot perceives them (P5-04), as data.
//!
//! Crossing a thermocline is felt: the water changes temperature and density
//! around the hull, the hydrophone's world goes dull for a moment, the scope
//! takes a burst of static and the comms link drops out. The pilot also sees
//! it coming on the depth gauge and the fathometer's thermocline bands. So a
//! crossing is perception data, not hidden state:
//!
//! * [`ThermoclineCrossed`]: a `Message` on the tick the sub crosses (one per
//!   layer, in travel order), with the direction and the layer's depth (the
//!   fathometer already shows both);
//! * [`ThermoclineObservation`]: the last crossing of the dive and a count,
//!   like the [`ImpactObservation`](super::ImpactObservation), so a consumer
//!   that samples now and then misses nothing;
//! * [`CommsDropout`]: the comms dropout hook for P6-03 (Moss comms): the
//!   ticks the link is out after a crossing.
//!
//! Agents get each crossing as a `thermocline_crossed` game event
//! (`agent::events`, open question Q128). The audio sweep
//! ([`crate::audio::thermocline`]) and the CRT static burst
//! ([`crate::crt::static_burst`]) draw from [`ThermoclineObservation::last`].
//!
//! # Detection
//! [`detect_crossings`] runs in `FixedUpdate` after the vessel step, in a
//! dive. For each layer of the [`CurrentSector`] (the test sector's 3100 m
//! layer, or a generated sector's) it keeps which side the sub is on, and
//! flips it only once the sub's depth is [`ThermoclineFxTuning::hysteresis_m`]
//! past the layer: a sub hovering on a layer (pumps hunting around neutral)
//! does not cross it every few ticks. The first tick of a dive only learns
//! the sides. The sub's depth (`z`, positive down) is the same value the
//! depth gauge shows.
//!
//! The observation carries history (the sides, the last crossing, the
//! dropout), so it is hashed ([`hash_thermocline`]).

use bevy::prelude::*;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_trench::Thermocline;
use serde::{Deserialize, Serialize};

use crate::determinism::StateHash;
use crate::sim::SimTick;
use crate::trench::CurrentSector;
use crate::tuning::Tuned;
use crate::vessel::Vessel;

/// Which way the sub went through a layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossingDirection {
    /// Down through it (deeper, colder water).
    Down,
    /// Up through it.
    Up,
}

/// The sub crossed a thermocline on `tick` (see the [module docs](self)).
#[derive(Message, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThermoclineCrossed {
    /// The fixed tick of the crossing.
    pub tick: u64,
    /// Down or up.
    pub direction: CrossingDirection,
    /// The layer's depth, metres (positive down), as the fathometer shows it.
    pub depth_m: f32,
}

impl ThermoclineCrossed {
    /// Whole ticks from the crossing to `now` (`None` before it).
    pub fn ticks_since(&self, now: u64) -> Option<u64> {
        now.checked_sub(self.tick)
    }
}

/// The thermocline effects' numbers (`assets/tuning/thermocline_fx.ron`,
/// P5-04, open questions Q129, Q130). The detection and the dropout are
/// perception (deterministic, recorded with the run like every tunable);
/// the sweep and the static are presentation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThermoclineFxTuning {
    /// A crossing counts once the sub is this far past the layer, metres.
    pub hysteresis_m: f32,
    /// How long the comms link drops out after a crossing, s (0 = never).
    pub dropout_s: f32,
    /// The hydrophone bus low-pass sweep.
    pub sweep: SweepTuning,
    /// The CRT static burst.
    pub static_burst: StaticBurstTuning,
}

/// The hydrophone bus low-pass sweep of a crossing (P5-04): the cutoff dives
/// from `open_hz` to `floor_hz` in `dip_s`, then climbs back to `open_hz`
/// by `duration_s`, both in equal steps of octaves (log frequency).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SweepTuning {
    /// The whole sweep, s (0 = no sweep).
    pub duration_s: f32,
    /// Time to the bottom of the sweep, s (at most `duration_s`).
    pub dip_s: f32,
    /// The cutoff at the bottom of the sweep, Hz.
    pub floor_hz: f32,
    /// The cutoff with no sweep (wide open), Hz.
    pub open_hz: f32,
    /// The filter's resonance (Q); 0.707 is flat.
    pub q: f32,
}

/// The CRT static burst of a crossing (P5-04, open question Q130): the noise
/// floor rises by `noise` and the picture dims by `picture_dim` under a
/// smooth envelope (up in `attack_s`, back down by `duration_s`), scaled by
/// the player's `video.static` setting. The noise never exceeds `noise_cap`.
/// Flicker is never touched (photosensitivity, review B6).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StaticBurstTuning {
    /// The whole burst, s (0 = no burst).
    pub duration_s: f32,
    /// Rise time, s (at most `duration_s`).
    pub attack_s: f32,
    /// Noise intensity added at the peak (`CrtTuning::noise_intensity` units).
    pub noise: f32,
    /// The noise intensity never goes above this during a burst.
    pub noise_cap: f32,
    /// Share the picture dims by at the peak, `[0, 0.5]`.
    pub picture_dim: f32,
}

/// The highest `noise_cap` a tuning file may set: static stays gentle.
pub const MAX_STATIC_NOISE: f32 = 0.35;

impl Default for ThermoclineFxTuning {
    fn default() -> Self {
        Self {
            hysteresis_m: 0.25,
            dropout_s: 2.0,
            sweep: SweepTuning::default(),
            static_burst: StaticBurstTuning::default(),
        }
    }
}

impl Default for SweepTuning {
    fn default() -> Self {
        Self {
            duration_s: 0.5,
            dip_s: 0.12,
            floor_hz: 300.0,
            open_hz: 20_000.0,
            q: 0.707,
        }
    }
}

impl Default for StaticBurstTuning {
    fn default() -> Self {
        Self {
            duration_s: 0.6,
            attack_s: 0.1,
            noise: 0.18,
            noise_cap: 0.25,
            picture_dim: 0.15,
        }
    }
}

impl ThermoclineFxTuning {
    /// Reject values the effects cannot use.
    pub fn validate(&self) -> Result<(), String> {
        let s = &self.sweep;
        let b = &self.static_burst;
        for (name, v, lo, hi) in [
            ("hysteresis_m", self.hysteresis_m, 0.0, 10.0),
            ("dropout_s", self.dropout_s, 0.0, 30.0),
            ("sweep.duration_s", s.duration_s, 0.0, 5.0),
            ("sweep.dip_s", s.dip_s, 0.0, 5.0),
            ("sweep.floor_hz", s.floor_hz, 20.0, 20_480.0),
            ("sweep.open_hz", s.open_hz, 20.0, 20_480.0),
            ("sweep.q", s.q, 0.1, 10.0),
            ("static_burst.duration_s", b.duration_s, 0.0, 5.0),
            ("static_burst.attack_s", b.attack_s, 0.0, 5.0),
            ("static_burst.noise", b.noise, 0.0, MAX_STATIC_NOISE),
            ("static_burst.noise_cap", b.noise_cap, 0.0, MAX_STATIC_NOISE),
            ("static_burst.picture_dim", b.picture_dim, 0.0, 0.5),
        ] {
            // `contains` is false for NaN.
            if !(lo..=hi).contains(&v) {
                return Err(format!("{name} {v} outside [{lo}, {hi}]"));
            }
        }
        if s.dip_s > s.duration_s {
            return Err(format!(
                "sweep.dip_s {} longer than sweep.duration_s {}",
                s.dip_s, s.duration_s
            ));
        }
        if s.floor_hz > s.open_hz {
            return Err(format!(
                "sweep.floor_hz {} above sweep.open_hz {}",
                s.floor_hz, s.open_hz
            ));
        }
        if b.attack_s > b.duration_s {
            return Err(format!(
                "static_burst.attack_s {} longer than static_burst.duration_s {}",
                b.attack_s, b.duration_s
            ));
        }
        Ok(())
    }

    /// The dropout, whole ticks (rounded up: a non-zero dropout lasts at least one).
    pub fn dropout_ticks(&self) -> u64 {
        (f64::from(self.dropout_s) * FIXED_TICK_HZ).ceil() as u64
    }
}

/// The thermocline crossings of the current dive (see the [module docs](self)).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct ThermoclineObservation {
    /// The most recent crossing, if any this dive.
    pub last: Option<ThermoclineCrossed>,
    /// Crossings this dive.
    pub count: u32,
    /// Per layer (sector order, shallowest first): the sub is below it.
    /// Empty until the first tick of a dive.
    below: Vec<bool>,
}

impl ThermoclineObservation {
    /// Fold the sub's depth `z` on `tick` into the sides of `layers`, and
    /// return the crossings it makes, in travel order. The first call (no
    /// sides yet, or a different layer count) only learns the sides.
    pub fn step(
        &mut self,
        tick: u64,
        z: f32,
        layers: &[Thermocline],
        hysteresis_m: f32,
    ) -> Vec<ThermoclineCrossed> {
        if !z.is_finite() {
            return Vec::new();
        }
        if self.below.len() != layers.len() {
            self.below = layers.iter().map(|l| z >= l.depth_m).collect();
            return Vec::new();
        }
        let h = hysteresis_m.max(0.0);
        let mut out = Vec::new();
        for (below, layer) in self.below.iter_mut().zip(layers) {
            let direction = if !*below && z > layer.depth_m + h {
                CrossingDirection::Down
            } else if *below && z < layer.depth_m - h {
                CrossingDirection::Up
            } else {
                continue;
            };
            *below = direction == CrossingDirection::Down;
            out.push(ThermoclineCrossed {
                tick,
                direction,
                depth_m: layer.depth_m,
            });
        }
        // Layers are shallowest first; going up, the deepest is crossed first.
        if out
            .first()
            .is_some_and(|c| c.direction == CrossingDirection::Up)
        {
            out.reverse();
        }
        if let Some(c) = out.last() {
            self.last = Some(*c);
            self.count = self.count.saturating_add(out.len() as u32);
        }
        out
    }

    /// Whether the sub is below the layer at index `i` (sector order), once known.
    pub fn below(&self, i: usize) -> Option<bool> {
        self.below.get(i).copied()
    }

    fn hash_into(&self, h: &mut pinger_core::StableHasher) {
        h.write_u64(u64::from(self.count))
            .write_u64(self.last.map_or(u64::MAX, |c| c.tick))
            .write_bool(
                self.last
                    .is_some_and(|c| c.direction == CrossingDirection::Down),
            )
            .write_f32(self.last.map_or(0.0, |c| c.depth_m))
            .write_u64(self.below.len() as u64);
        for b in &self.below {
            h.write_bool(*b);
        }
    }
}

/// The comms dropout hook (P5-04 for P6-03): after a thermocline crossing the
/// acoustic comms link drops out for [`ThermoclineFxTuning::dropout_s`].
/// P6-03 degrades Moss's lines while it is active (dropped words, static);
/// until then nothing reads it but tests. Perception data, deterministic.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CommsDropout {
    /// The link is out from this tick (the crossing's) ...
    pub from_tick: u64,
    /// ... up to, not including, this one. Equal: no dropout.
    pub until_tick: u64,
}

impl CommsDropout {
    /// Whether the link is out on `tick`.
    pub fn active(&self, tick: u64) -> bool {
        (self.from_tick..self.until_tick).contains(&tick)
    }

    /// Share of the dropout gone by on `tick`, `[0, 1]` (1 when over or none).
    pub fn progress(&self, tick: u64) -> f32 {
        let len = self.until_tick.saturating_sub(self.from_tick);
        if len == 0 || tick >= self.until_tick {
            return 1.0;
        }
        (tick.saturating_sub(self.from_tick) as f32 / len as f32).clamp(0.0, 1.0)
    }
}

/// `FixedUpdate`, in a dive, after the vessel step: this tick's crossings
/// (see the [module docs](self)).
pub(super) fn detect_crossings(
    tick: Res<SimTick>,
    subs: Query<&Vessel>,
    sector: Res<CurrentSector>,
    tuning: Res<Tuned<ThermoclineFxTuning>>,
    mut obs: ResMut<ThermoclineObservation>,
    mut dropout: ResMut<CommsDropout>,
    mut out: MessageWriter<ThermoclineCrossed>,
) {
    let Some(sub) = subs.iter().next() else {
        return;
    };
    let crossings = obs.step(
        tick.0,
        sub.state.pos.z,
        sector.volume.thermoclines(),
        tuning.hysteresis_m,
    );
    if crossings.is_empty() {
        return;
    }
    let ticks = tuning.dropout_ticks();
    if ticks > 0 {
        *dropout = CommsDropout {
            from_tick: tick.0,
            until_tick: tick.0 + ticks,
        };
    }
    out.write_batch(crossings);
}

/// `OnEnter(Dive)`: a fresh dive has crossed nothing; the sides are learnt
/// on its first tick.
pub(super) fn reset_thermocline(
    mut obs: ResMut<ThermoclineObservation>,
    mut dropout: ResMut<CommsDropout>,
) {
    *obs = ThermoclineObservation::default();
    *dropout = CommsDropout::default();
}

/// Checksum contribution: the crossings and the dropout, in a dive.
pub(super) fn hash_thermocline(
    obs: Res<ThermoclineObservation>,
    dropout: Res<CommsDropout>,
    mut hash: ResMut<StateHash>,
) {
    hash.add("thermocline", |h| {
        obs.hash_into(h);
        h.write_u64(dropout.from_tick).write_u64(dropout.until_tick);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layers() -> Vec<Thermocline> {
        vec![
            Thermocline {
                depth_m: 3100.0,
                energy_loss: 0.95,
            },
            Thermocline {
                depth_m: 3200.0,
                energy_loss: 0.95,
            },
        ]
    }

    #[test]
    fn crossings_both_ways_with_hysteresis() {
        let l = layers();
        let mut o = ThermoclineObservation::default();
        assert!(o.step(1, 3099.0, &l, 0.25).is_empty(), "first tick learns");
        assert_eq!(o.below(0), Some(false));
        // On the layer and just past it, inside the hysteresis: nothing.
        assert!(o.step(2, 3100.0, &l, 0.25).is_empty());
        assert!(o.step(3, 3100.2, &l, 0.25).is_empty());
        let down = o.step(4, 3100.3, &l, 0.25);
        assert_eq!(
            down,
            [ThermoclineCrossed {
                tick: 4,
                direction: CrossingDirection::Down,
                depth_m: 3100.0
            }]
        );
        // Bobbing back within the band does not cross again.
        assert!(o.step(5, 3099.9, &l, 0.25).is_empty());
        assert!(o.step(6, 3100.4, &l, 0.25).is_empty());
        let up = o.step(7, 3099.7, &l, 0.25);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].direction, CrossingDirection::Up);
        assert_eq!(o.count, 2);
        assert_eq!(o.last, Some(up[0]));
    }

    #[test]
    fn a_big_step_crosses_layers_in_travel_order() {
        let l = layers();
        let mut o = ThermoclineObservation::default();
        o.step(1, 3050.0, &l, 0.25);
        let down: Vec<f32> = o
            .step(2, 3250.0, &l, 0.25)
            .iter()
            .map(|c| c.depth_m)
            .collect();
        assert_eq!(down, [3100.0, 3200.0]);
        let up: Vec<f32> = o
            .step(3, 3050.0, &l, 0.25)
            .iter()
            .map(|c| c.depth_m)
            .collect();
        assert_eq!(up, [3200.0, 3100.0]);
        assert_eq!(o.count, 4);
        assert_eq!(o.last.map(|c| c.depth_m), Some(3100.0));
        // No layers, no crossings; NaN depth is ignored.
        let mut none = ThermoclineObservation::default();
        assert!(none.step(1, 3000.0, &[], 0.0).is_empty());
        assert!(none.step(2, 4000.0, &[], 0.0).is_empty());
        assert!(o.step(4, f32::NAN, &l, 0.25).is_empty());
    }

    #[test]
    fn dropout_window() {
        let d = CommsDropout {
            from_tick: 10,
            until_tick: 20,
        };
        assert!(!d.active(9) && d.active(10) && d.active(19) && !d.active(20));
        assert_eq!(d.progress(10), 0.0);
        assert_eq!(d.progress(15), 0.5);
        assert_eq!(d.progress(25), 1.0);
        assert!(!CommsDropout::default().active(0));
        let t = ThermoclineFxTuning::default();
        assert_eq!(t.dropout_ticks(), 120);
    }

    #[test]
    fn shipped_file_parses_as_default_and_bad_values_are_rejected() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/tuning/thermocline_fx.ron");
        let text = std::fs::read_to_string(path).expect("shipped thermocline_fx.ron");
        let t: ThermoclineFxTuning = ron::from_str(&text).expect("parses");
        assert_eq!(t, ThermoclineFxTuning::default());
        assert_eq!(t.validate(), Ok(()));
        let mut bad = t;
        bad.static_burst.noise_cap = 0.9;
        assert!(bad.validate().is_err(), "static stays gentle");
        let mut bad = t;
        bad.sweep.dip_s = 2.0;
        assert!(bad.validate().is_err());
        let mut bad = t;
        bad.sweep.floor_hz = f32::NAN;
        assert!(bad.validate().is_err());
    }
}

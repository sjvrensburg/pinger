//! The sonar capacitor (P2-17): pings cost charge, the charge comes back
//! from the battery at a jittered rate, and the pilot sees it only through
//! an approximate gauge.
//!
//! Why (P1-11 playtest, project lead): the horror is the darkness *between*
//! pings. You have to wait before you can ping again, and you cannot time
//! that wait exactly.
//!
//! # Model
//! * One capacitor, charge `0..=1` ([`SonarState::charge`], `f64`). The sub
//!   starts a dive with it full.
//! * A ping of kind `k` needs and spends [`SonarTuning::cost`]`(k)`: Tick
//!   `0.15`, Sweep `0.4`, Pulse `1.0` by default. A ping is accepted when
//!   `charge >= cost` and refused otherwise (no emission; the bridge makes a
//!   soft "dry click"). Several pings in one step are tried in issue order,
//!   each against what the earlier ones left.
//! * **Recharge.** Each step adds `dt / (full_charge_s · cycle_factor)`, up
//!   to full, paid from the battery through
//!   [`ResourceState::draw_wh`] at `battery_wh_per_charge` Wh per full
//!   charge. A flat battery gives nothing, so charging stops; a nearly flat
//!   one gives what it has. Silent running does not pause charging unless
//!   `pause_when_silent` is set (open question Q24, default no).
//! * **Jitter.** Every accepted ping starts a new recharge cycle and draws a
//!   new `cycle_factor` uniformly in `[1 − rate_jitter, 1 + rate_jitter)`
//!   from the sub-stream [`SONAR_STREAM`] of the run seed (ChaCha8). The
//!   factor scales the cycle's *duration*: empty to full takes
//!   `full_charge_s · cycle_factor`, so a held Pulse refires between
//!   `0.8×` and `1.2×` `full_charge_s` after the last one (default ±20 %).
//!   The stream position is plain data in the state ([`SonarState::draws`]),
//!   so the state serialises, hashes and replays exactly.
//!
//! # Per-step order ([`step`])
//! 1. Recharge (before the pings, so a ping on the step the charge arrives
//!    fires).
//! 2. Try the pings in order; spend the accepted ones.
//! 3. Update the gauge (after spending: it drops on the same step).
//!
//! # The gauge (what the pilot sees)
//! * `gauge_segments` (5) segments. The *target* is the largest `k` with
//!   `charge >= k / segments` (quantised down, never up). Lit segments
//!   ([`SonarState::lit`]) drop to the target at once and climb towards it
//!   one segment per `gauge_lag_s` (lagging).
//! * A **ready lamp** per kind lights when `lit / segments >= cost`. Since
//!   `charge >= lit / segments`, a lit lamp means the ping will be accepted:
//!   lamps are never early. They are late by up to one segment plus the lag
//!   (Tick by ≈ 0.05 of a charge, Sweep and Pulse only by the lag).
//! * The exact charge and the cycle factor are never on the gauge
//!   ([`SonarOracle`] has them for oracle channels and tests).
//!
//! # Defaults
//! Full charge 8 s, ±20 %, 6 Wh per full charge (a Pulse costs what the
//! P2-06 per-ping cost did; Tick 0.9 Wh, Sweep 2.4 Wh), 5 segments, 0.25 s
//! lag. Recharging draws ≈ 2.7 kW while it runs; that draw is deliberately
//! **not** on the ammeter (it would show exactly when the charge is full).

use pinger_core::{PingKind, Seed, StableHasher};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use crate::noise::PingFired;
use crate::resources::ResourceState;

/// The labelled sub-stream of the run seed the recharge jitter draws from.
pub const SONAR_STREAM: &str = "vessel/sonar";

/// Within this of full, the charge snaps to full (float residue of summing
/// per-step increments must not cost a whole extra step).
const FULL_EPS: f64 = 1e-9;

/// The capacitor's constants. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SonarTuning {
    /// Battery energy for one full charge (empty to full), Wh. `0` = free.
    pub battery_wh_per_charge: f32,
    /// Base time from empty to full, s (before the per-cycle jitter).
    pub full_charge_s: f32,
    /// Per-cycle jitter of the recharge time, `[0, 1)`: each cycle takes
    /// `full_charge_s · (1 ± rate_jitter)` for a full charge.
    pub rate_jitter: f32,
    /// Charge a Tick needs and spends, `(0, 1]`.
    pub tick_cost: f64,
    /// Charge a Sweep needs and spends, `(0, 1]`.
    pub sweep_cost: f64,
    /// Charge a Pulse needs and spends, `(0, 1]`.
    pub pulse_cost: f64,
    /// Segments on the cockpit gauge, `1..=20`.
    pub gauge_segments: u8,
    /// A rising gauge lights at most one more segment per this many
    /// seconds, `>= 0` (`0` = no lag; it still quantises).
    pub gauge_lag_s: f32,
    /// Silent running pauses charging (open question Q24, default `false`).
    pub pause_when_silent: bool,
}

impl Default for SonarTuning {
    fn default() -> Self {
        Self {
            battery_wh_per_charge: 6.0,
            full_charge_s: 8.0,
            rate_jitter: 0.2,
            tick_cost: 0.15,
            sweep_cost: 0.4,
            pulse_cost: 1.0,
            gauge_segments: 5,
            gauge_lag_s: 0.25,
            pause_when_silent: false,
        }
    }
}

impl SonarTuning {
    /// The charge a ping of `kind` needs and spends.
    pub fn cost(&self, kind: PingKind) -> f64 {
        match kind {
            PingKind::Tick => self.tick_cost,
            PingKind::Sweep => self.sweep_cost,
            PingKind::Pulse => self.pulse_cost,
        }
    }

    /// Reject values the model cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        if !(self.battery_wh_per_charge >= 0.0 && self.battery_wh_per_charge.is_finite()) {
            return Err(format!(
                "battery_wh_per_charge {} must be >= 0 and finite",
                self.battery_wh_per_charge
            ));
        }
        if !(self.full_charge_s > 0.0 && self.full_charge_s.is_finite()) {
            return Err(format!(
                "full_charge_s {} must be > 0 and finite",
                self.full_charge_s
            ));
        }
        if !(0.0..1.0).contains(&self.rate_jitter) {
            return Err(format!("rate_jitter {} outside [0, 1)", self.rate_jitter));
        }
        for (name, c) in [
            ("tick_cost", self.tick_cost),
            ("sweep_cost", self.sweep_cost),
            ("pulse_cost", self.pulse_cost),
        ] {
            if !(c > 0.0 && c <= 1.0) {
                return Err(format!("{name} {c} outside (0, 1]"));
            }
        }
        if !(1..=20).contains(&self.gauge_segments) {
            return Err(format!(
                "gauge_segments {} outside 1..=20",
                self.gauge_segments
            ));
        }
        if !(self.gauge_lag_s >= 0.0 && self.gauge_lag_s.is_finite()) {
            return Err(format!(
                "gauge_lag_s {} must be >= 0 and finite",
                self.gauge_lag_s
            ));
        }
        Ok(())
    }
}

/// The capacitor. Gameplay state: hash it ([`SonarState::hash_into`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SonarState {
    /// Charge, `0..=1`. Hidden from the pilot (oracle only).
    pub charge: f64,
    /// This recharge cycle's duration factor, `1 ± rate_jitter`. Hidden.
    pub cycle_factor: f64,
    /// Seed of the jitter stream (the run seed's [`SONAR_STREAM`]).
    pub stream_seed: u64,
    /// Words drawn from the stream so far (its position).
    pub draws: u64,
    /// Gauge segments lit.
    pub lit: u8,
    /// How long the gauge has been climbing towards its target, s.
    pub gauge_timer_s: f32,
}

impl Default for SonarState {
    fn default() -> Self {
        Self::new(Seed(0), &SonarTuning::default())
    }
}

/// What one [`step`] did with the commanded pings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SonarOutcome {
    /// Pings accepted (pass these, and only these, to
    /// [`emissions`](crate::emissions)), in issue order.
    pub fired: Vec<PingFired>,
    /// Pings refused for lack of charge, in issue order.
    pub refused: Vec<PingKind>,
    /// Battery energy the recharge drew this step, Wh.
    pub drawn_wh: f64,
}

/// The exact capacitor state, for oracle channels and tests only (ADR 0008:
/// never in a fair observation).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SonarOracle {
    /// Charge, `0..=1`.
    pub charge: f64,
    /// This recharge cycle's duration factor.
    pub cycle_factor: f64,
}

impl SonarState {
    /// A full capacitor at dive start, its jitter stream taken from `run`
    /// (the run seed) under [`SONAR_STREAM`], with the first cycle factor
    /// drawn and the gauge full.
    pub fn new(run: Seed, tuning: &SonarTuning) -> Self {
        let mut s = Self {
            charge: 1.0,
            cycle_factor: 1.0,
            stream_seed: run.derive(SONAR_STREAM).0,
            draws: 0,
            lit: tuning.gauge_segments,
            gauge_timer_s: 0.0,
        };
        s.cycle_factor = s.draw_factor(tuning);
        s
    }

    /// The next uniform `[0, 1)` of the jitter stream (24 bits).
    fn next_unit(&mut self) -> f64 {
        let mut rng = ChaCha8Rng::seed_from_u64(self.stream_seed);
        rng.set_word_pos(u128::from(self.draws));
        self.draws += 1;
        f64::from(rng.next_u32() >> 8) / f64::from(1u32 << 24)
    }

    /// A new cycle factor in `[1 − j, 1 + j)`.
    fn draw_factor(&mut self, tuning: &SonarTuning) -> f64 {
        let u = self.next_unit();
        1.0 + f64::from(tuning.rate_jitter) * (2.0 * u - 1.0)
    }

    /// A ping of `kind` would be accepted now.
    pub fn can_fire(&self, kind: PingKind, tuning: &SonarTuning) -> bool {
        self.charge >= tuning.cost(kind)
    }

    /// Fire a ping of `kind` if there is charge: spend it, start a new
    /// recharge cycle and return `true`; otherwise change nothing and
    /// return `false`. The gauge follows at the next [`SonarState::update_gauge`].
    pub fn try_fire(&mut self, kind: PingKind, tuning: &SonarTuning) -> bool {
        if !self.can_fire(kind, tuning) {
            return false;
        }
        self.charge = (self.charge - tuning.cost(kind)).max(0.0);
        self.cycle_factor = self.draw_factor(tuning);
        true
    }

    /// Recharge for `dt` seconds from `battery`. Returns the Wh drawn.
    pub fn recharge(
        &mut self,
        battery: &mut ResourceState,
        silent_running: bool,
        tuning: &SonarTuning,
        dt: f32,
    ) -> f64 {
        if !(dt > 0.0 && dt.is_finite()) || self.charge >= 1.0 {
            return 0.0;
        }
        if silent_running && tuning.pause_when_silent {
            return 0.0;
        }
        let rate = 1.0 / (f64::from(tuning.full_charge_s) * self.cycle_factor);
        let want = (f64::from(dt) * rate).min(1.0 - self.charge);
        let per_charge = f64::from(tuning.battery_wh_per_charge);
        let (gain, drawn) = if per_charge > 0.0 {
            let drawn = battery.draw_wh(want * per_charge);
            (drawn / per_charge, drawn)
        } else if battery.battery_flat() {
            (0.0, 0.0)
        } else {
            (want, 0.0)
        };
        self.charge = (self.charge + gain).min(1.0);
        if gain > 0.0 && 1.0 - self.charge <= FULL_EPS {
            self.charge = 1.0;
        }
        drawn
    }

    /// The gauge's target: the largest `k` in `0..=segments` with
    /// `charge >= k / segments`.
    pub fn gauge_target(&self, tuning: &SonarTuning) -> u8 {
        let n = tuning.gauge_segments;
        let level = |k: u8| f64::from(k) / f64::from(n);
        let mut k = (self.charge.clamp(0.0, 1.0) * f64::from(n)).floor() as u8;
        k = k.min(n);
        while k > 0 && self.charge < level(k) {
            k -= 1;
        }
        while k < n && self.charge >= level(k + 1) {
            k += 1;
        }
        k
    }

    /// Move the lit segments towards the target: down at once, up one
    /// segment per `gauge_lag_s`.
    pub fn update_gauge(&mut self, tuning: &SonarTuning, dt: f32) {
        let target = self.gauge_target(tuning);
        if target <= self.lit || tuning.gauge_lag_s <= 0.0 {
            if target < self.lit || tuning.gauge_lag_s <= 0.0 {
                self.lit = target;
            }
            self.gauge_timer_s = 0.0;
            return;
        }
        if dt.is_finite() && dt > 0.0 {
            self.gauge_timer_s += dt;
        }
        if self.gauge_timer_s >= tuning.gauge_lag_s {
            self.lit += 1;
            self.gauge_timer_s = 0.0;
        }
    }

    /// Lit segments, `0..=gauge_segments` (what the gauge shows).
    pub fn lit(&self, tuning: &SonarTuning) -> u8 {
        self.lit.min(tuning.gauge_segments)
    }

    /// The ready lamp of `kind`: the lit segments certainly cover its cost.
    pub fn ready(&self, kind: PingKind, tuning: &SonarTuning) -> bool {
        f64::from(self.lit(tuning)) / f64::from(tuning.gauge_segments) >= tuning.cost(kind)
    }

    /// The exact state, for oracle channels and tests.
    pub fn oracle(&self) -> SonarOracle {
        SonarOracle {
            charge: self.charge,
            cycle_factor: self.cycle_factor,
        }
    }

    /// Feed every field into a checksum, floats by bit pattern.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.charge.to_bits())
            .write_u64(self.cycle_factor.to_bits())
            .write_u64(self.stream_seed)
            .write_u64(self.draws)
            .write_u64(u64::from(self.lit))
            .write_f32(self.gauge_timer_s);
    }
}

/// One fixed step of the capacitor: recharge from `battery`, try `pings` in
/// order, update the gauge. See the [module docs](self).
pub fn step(
    state: &mut SonarState,
    battery: &mut ResourceState,
    pings: &[PingFired],
    silent_running: bool,
    tuning: &SonarTuning,
    dt: f32,
) -> SonarOutcome {
    let drawn_wh = state.recharge(battery, silent_running, tuning, dt);
    let mut out = SonarOutcome {
        drawn_wh,
        ..Default::default()
    };
    for p in pings {
        if state.try_fire(p.kind, tuning) {
            out.fired.push(*p);
        } else {
            out.refused.push(p.kind);
        }
    }
    state.update_gauge(tuning, dt);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::ResourceTuning;
    use approx::assert_abs_diff_eq;
    use pinger_core::units::FIXED_TICK_HZ;
    use proptest::prelude::*;

    const DT: f32 = (1.0 / FIXED_TICK_HZ) as f32;

    fn t() -> SonarTuning {
        SonarTuning::default()
    }

    fn battery() -> ResourceState {
        ResourceState::new(&ResourceTuning::default())
    }

    fn ping(kind: PingKind) -> Vec<PingFired> {
        vec![PingFired::ahead(kind)]
    }

    /// Steps from a Pulse until a held Pulse fires again.
    fn pulse_refire_steps(seed: u64) -> u32 {
        let tuning = t();
        let mut s = SonarState::new(Seed(seed), &tuning);
        let mut b = battery();
        let out = step(&mut s, &mut b, &ping(PingKind::Pulse), false, &tuning, DT);
        assert_eq!(out.fired.len(), 1);
        for n in 1..10_000 {
            let out = step(&mut s, &mut b, &ping(PingKind::Pulse), false, &tuning, DT);
            if !out.fired.is_empty() {
                return n;
            }
            assert_eq!(out.refused, vec![PingKind::Pulse]);
        }
        panic!("never refired");
    }

    #[test]
    fn defaults_validate_and_bad_values_do_not() {
        assert_eq!(t().validate(), Ok(()));
        let bad = [
            SonarTuning {
                full_charge_s: 0.0,
                ..t()
            },
            SonarTuning {
                rate_jitter: 1.0,
                ..t()
            },
            SonarTuning {
                rate_jitter: -0.1,
                ..t()
            },
            SonarTuning {
                tick_cost: 0.0,
                ..t()
            },
            SonarTuning {
                pulse_cost: 1.5,
                ..t()
            },
            SonarTuning {
                gauge_segments: 0,
                ..t()
            },
            SonarTuning {
                gauge_lag_s: f32::NAN,
                ..t()
            },
            SonarTuning {
                battery_wh_per_charge: -1.0,
                ..t()
            },
        ];
        for b in bad {
            assert!(b.validate().is_err(), "{b:?}");
        }
    }

    #[test]
    fn spend_arithmetic_and_refusal() {
        let tuning = t();
        let mut s = SonarState::new(Seed(1), &tuning);
        assert_eq!(s.charge, 1.0);
        assert_eq!(s.lit, 5);
        assert!(PingKind::ALL.iter().all(|k| s.ready(*k, &tuning)));
        // Tick + Sweep from full leaves 0.45; a Pulse is then refused.
        assert!(s.try_fire(PingKind::Tick, &tuning));
        assert!(s.try_fire(PingKind::Sweep, &tuning));
        assert_abs_diff_eq!(s.charge, 0.45, epsilon = 1e-12);
        let before = s;
        assert!(!s.try_fire(PingKind::Pulse, &tuning));
        assert_eq!(s, before, "a refusal changes nothing");
        // Exactly enough is enough.
        s.charge = 0.4;
        assert!(s.try_fire(PingKind::Sweep, &tuning));
        assert_eq!(s.charge, 0.0);
        assert!(!s.try_fire(PingKind::Tick, &tuning));
        // In one step: issue order, each against what is left.
        let mut s = SonarState::new(Seed(1), &tuning);
        let mut b = battery();
        let pings = [
            PingFired::ahead(PingKind::Sweep),
            PingFired {
                kind: PingKind::Pulse,
                aim_deg: 0.0,
            },
            PingFired {
                kind: PingKind::Sweep,
                aim_deg: 30.0,
            },
        ];
        let out = step(&mut s, &mut b, &pings, false, &tuning, DT);
        assert_eq!(out.fired, vec![pings[0], pings[2]]);
        assert_eq!(out.refused, vec![PingKind::Pulse]);
        assert_abs_diff_eq!(s.charge, 0.2, epsilon = 1e-12);
        // The gauge drops on the same step (1 − 0.4 − 0.4 is a hair under
        // 0.2 in f64: no segment; it quantises down).
        assert_eq!(s.lit, s.gauge_target(&tuning));
        assert!(s.lit <= 1);
        assert_eq!(out.drawn_wh, 0.0, "it was full: no recharge");
    }

    #[test]
    fn recharge_costs_battery_and_stops_when_flat() {
        let tuning = t();
        let mut s = SonarState::new(Seed(2), &tuning);
        let mut b = battery();
        let start = b.battery_wh;
        assert!(s.try_fire(PingKind::Pulse, &tuning));
        let mut drawn = 0.0;
        for _ in 0..(12.0 * FIXED_TICK_HZ) as u32 {
            drawn += step(&mut s, &mut b, &[], false, &tuning, DT).drawn_wh;
        }
        assert_eq!(s.charge, 1.0);
        // A full charge costs `battery_wh_per_charge`.
        assert_abs_diff_eq!(drawn, 6.0, epsilon = 1e-6);
        assert_abs_diff_eq!(start - b.battery_wh, 6.0, epsilon = 1e-6);
        // Full: no further draw.
        assert_eq!(step(&mut s, &mut b, &[], false, &tuning, DT).drawn_wh, 0.0);

        // A flat battery stops charging.
        assert!(s.try_fire(PingKind::Pulse, &tuning));
        b.battery_wh = 0.0;
        for _ in 0..(12.0 * FIXED_TICK_HZ) as u32 {
            assert_eq!(step(&mut s, &mut b, &[], false, &tuning, DT).drawn_wh, 0.0);
        }
        assert_eq!(s.charge, 0.0);
        assert_eq!(s.lit, 0);
        // A nearly flat one gives what it has: 0.6 Wh is a tenth of a charge.
        b.battery_wh = 0.6;
        for _ in 0..(12.0 * FIXED_TICK_HZ) as u32 {
            step(&mut s, &mut b, &[], false, &tuning, DT);
        }
        assert_abs_diff_eq!(s.charge, 0.1, epsilon = 1e-9);
        assert!(b.battery_flat());
        // Free charging (`battery_wh_per_charge: 0`) still needs a live battery.
        let free = SonarTuning {
            battery_wh_per_charge: 0.0,
            ..t()
        };
        let mut s = SonarState::new(Seed(2), &free);
        s.charge = 0.0;
        step(&mut s, &mut b, &[], false, &free, DT);
        assert_eq!(s.charge, 0.0, "flat");
        b.battery_wh = 1.0;
        step(&mut s, &mut b, &[], false, &free, DT);
        assert!(s.charge > 0.0);
        assert_eq!(b.battery_wh, 1.0, "free");
    }

    #[test]
    fn silent_running_pauses_only_when_tuned_to() {
        let mut b = battery();
        let tuning = t();
        let mut s = SonarState::new(Seed(3), &tuning);
        s.charge = 0.0;
        step(&mut s, &mut b, &[], true, &tuning, DT);
        assert!(s.charge > 0.0, "default: silent running keeps charging");
        let paused = SonarTuning {
            pause_when_silent: true,
            ..t()
        };
        s.charge = 0.0;
        step(&mut s, &mut b, &[], true, &paused, DT);
        assert_eq!(s.charge, 0.0);
        step(&mut s, &mut b, &[], false, &paused, DT);
        assert!(s.charge > 0.0);
    }

    #[test]
    fn held_pulse_refires_within_the_jitter_band() {
        let tuning = t();
        let lo = (0.8 * f64::from(tuning.full_charge_s) * FIXED_TICK_HZ).floor() as u32;
        let hi = (1.2 * f64::from(tuning.full_charge_s) * FIXED_TICK_HZ).ceil() as u32;
        let times: Vec<u32> = (0..32).map(pulse_refire_steps).collect();
        for &n in &times {
            assert!((lo..=hi).contains(&n), "{n} steps outside {lo}..={hi}");
        }
        // Differs across seeds, identical for the same seed.
        let distinct: std::collections::BTreeSet<_> = times.iter().collect();
        assert!(distinct.len() > 10, "{times:?}");
        assert_eq!(pulse_refire_steps(7), pulse_refire_steps(7));
        eprintln!("pulse refire (s) by seed 0..32: {:?}", {
            times
                .iter()
                .map(|n| f64::from(*n) / FIXED_TICK_HZ)
                .collect::<Vec<_>>()
        });
    }

    #[test]
    fn tick_comes_back_after_about_its_share() {
        let tuning = t();
        let mut s = SonarState::new(Seed(4), &tuning);
        let mut b = battery();
        // Drain to below a Tick's cost with Ticks held from full.
        let mut fired = 0;
        while step(&mut s, &mut b, &ping(PingKind::Tick), false, &tuning, DT)
            .refused
            .is_empty()
        {
            fired += 1;
        }
        assert_eq!(fired, 6, "1.0 / 0.15 = 6 Ticks from full");
        // From here, held Ticks come every 0.15 × (0.8..1.2) × full.
        let mut last = 0u32;
        let mut gaps = Vec::new();
        for n in 1..(60.0 * FIXED_TICK_HZ) as u32 {
            let out = step(&mut s, &mut b, &ping(PingKind::Tick), false, &tuning, DT);
            if !out.fired.is_empty() {
                if last > 0 {
                    gaps.push(f64::from(n - last) / FIXED_TICK_HZ);
                }
                last = n;
            }
        }
        let full = f64::from(tuning.full_charge_s);
        assert!(gaps.len() > 20, "{gaps:?}");
        for g in &gaps {
            assert!(
                (0.15 * 0.8 * full - 0.02..=0.15 * 1.2 * full + 0.02).contains(g),
                "{g} s"
            );
        }
    }

    #[test]
    fn gauge_quantises_down_and_lags_up() {
        let tuning = t();
        let mut s = SonarState::new(Seed(5), &tuning);
        let cases = [
            (0.0, 0),
            (0.19, 0),
            (0.2, 1),
            (0.39, 1),
            (0.4, 2),
            (0.6, 3),
            (0.8, 4),
            (0.99, 4),
            (1.0, 5),
        ];
        for (c, k) in cases {
            s.charge = c;
            assert_eq!(s.gauge_target(&tuning), k, "charge {c}");
        }
        // Rising: one segment per lag period, never ahead of the target.
        s.charge = 0.0;
        s.update_gauge(&tuning, DT);
        assert_eq!(s.lit, 0);
        s.charge = 0.65;
        let lag_steps = (f64::from(tuning.gauge_lag_s) * FIXED_TICK_HZ).ceil() as u32;
        let mut steps = 0;
        while s.lit < 3 {
            s.update_gauge(&tuning, DT);
            steps += 1;
            assert!(steps < 1000);
        }
        assert!(
            steps >= 3 * lag_steps - 3 && steps <= 3 * lag_steps + 3,
            "{steps}"
        );
        for _ in 0..100 {
            s.update_gauge(&tuning, DT);
        }
        assert_eq!(s.lit, 3, "never past the target");
        // Falling: at once.
        s.charge = 0.1;
        s.update_gauge(&tuning, DT);
        assert_eq!(s.lit, 0);
        // No lag: straight to the target.
        let fast = SonarTuning {
            gauge_lag_s: 0.0,
            ..t()
        };
        s.charge = 0.85;
        s.update_gauge(&fast, DT);
        assert_eq!(s.lit, 4);
    }

    #[test]
    fn lamps_follow_lit_segments() {
        let tuning = t();
        let mut s = SonarState::new(Seed(6), &tuning);
        let lamps = |s: &SonarState| PingKind::ALL.map(|k| s.ready(k, &tuning));
        s.lit = 0;
        assert_eq!(lamps(&s), [false, false, false]);
        s.lit = 1;
        assert_eq!(lamps(&s), [true, false, false]);
        s.lit = 2;
        assert_eq!(lamps(&s), [true, true, false], "0.4 is exactly two of five");
        s.lit = 4;
        assert_eq!(lamps(&s), [true, true, false]);
        s.lit = 5;
        assert_eq!(lamps(&s), [true, true, true]);
    }

    #[test]
    fn serde_and_hash_round_trip() {
        let tuning = t();
        let mut s = SonarState::new(Seed(8), &tuning);
        let mut b = battery();
        step(&mut s, &mut b, &ping(PingKind::Sweep), false, &tuning, DT);
        let text = ron::to_string(&s).expect("ron");
        let back: SonarState = ron::from_str(&text).expect("parse");
        assert_eq!(back, s);
        let hash = |s: &SonarState| {
            let mut h = StableHasher::new();
            s.hash_into(&mut h);
            h.finish()
        };
        assert_eq!(hash(&back), hash(&s));
        // Continuing from the copy draws the same jitter.
        let (mut a, mut c) = (s, back);
        a.try_fire(PingKind::Tick, &tuning);
        c.try_fire(PingKind::Tick, &tuning);
        assert_eq!(a, c);
        assert_ne!(hash(&a), hash(&s));
        let tuning_back: SonarTuning =
            ron::from_str(&ron::to_string(&tuning).expect("ron")).expect("parse");
        assert_eq!(tuning_back, tuning);
    }

    /// A random sequence of steps: a ping kind (or none) per step, silent
    /// running, sometimes a drained battery.
    fn script() -> impl Strategy<Value = Vec<(Option<u8>, bool)>> {
        prop::collection::vec((prop::option::of(0u8..3), any::<bool>()), 1..1500)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        /// Lamp-never-early: whenever a lamp is lit after a step, a ping of
        /// that kind as the next step's first ping is accepted.
        #[test]
        fn lamps_are_never_early(
            seed in any::<u64>(),
            steps in script(),
            segments in 1u8..10,
            lag in 0.0f32..0.6,
            jitter in 0.0f32..0.5,
            flat_at in prop::option::of(0usize..1500),
        ) {
            let tuning = SonarTuning {
                gauge_segments: segments,
                gauge_lag_s: lag,
                rate_jitter: jitter,
                ..t()
            };
            let mut s = SonarState::new(Seed(seed), &tuning);
            let mut b = battery();
            for (i, (kind, silent)) in steps.into_iter().enumerate() {
                if flat_at == Some(i) {
                    b.battery_wh = 0.0;
                }
                let lit_before = PingKind::ALL.map(|k| s.ready(k, &tuning));
                let pings: Vec<PingFired> = kind
                    .map(|k| PingFired::ahead(PingKind::ALL[usize::from(k)]))
                    .into_iter()
                    .collect();
                let out = step(&mut s, &mut b, &pings, silent, &tuning, DT);
                if let Some(k) = kind
                    && lit_before[usize::from(k)]
                {
                    prop_assert!(out.refused.is_empty(), "lamp lit but refused at step {}", i);
                }
                // And right now: lit lamp ⇒ would be accepted.
                for k in PingKind::ALL {
                    prop_assert!(!s.ready(k, &tuning) || s.can_fire(k, &tuning));
                }
                prop_assert!((0.0..=1.0).contains(&s.charge));
                prop_assert!(s.lit <= s.gauge_target(&tuning));
            }
        }

        /// Jitter bounds and per-seed determinism.
        #[test]
        fn cycle_factors_stay_in_band_and_replay(seed in any::<u64>(), jitter in 0.0f32..0.9) {
            let tuning = SonarTuning { rate_jitter: jitter, ..t() };
            let mut a = SonarState::new(Seed(seed), &tuning);
            let mut b = SonarState::new(Seed(seed), &tuning);
            let j = f64::from(jitter);
            for _ in 0..64 {
                prop_assert!(a.cycle_factor >= 1.0 - j && a.cycle_factor < 1.0 + j || j == 0.0);
                a.charge = 1.0;
                b.charge = 1.0;
                prop_assert!(a.try_fire(PingKind::Tick, &tuning));
                prop_assert!(b.try_fire(PingKind::Tick, &tuning));
                prop_assert_eq!(a, b);
            }
            let other = SonarState::new(Seed(seed ^ 1), &tuning);
            prop_assert!(jitter == 0.0 || other.cycle_factor != a.cycle_factor || other.stream_seed != a.stream_seed);
        }
    }
}

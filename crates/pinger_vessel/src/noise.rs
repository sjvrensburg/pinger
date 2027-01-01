//! The sub's noise signature: which [`Emission`]s it makes each fixed tick.
//!
//! [`emissions`] turns the vessel state after a [`step`](crate::step), the
//! [`SystemSwitches`], the step's [`StepEvents`] and a [`NoiseInput`] (time,
//! over-depth, pings and the manipulator) into the tick's emissions. It is
//! pure apart from the small [`NoiseState`] (the creak timer), and
//! deterministic. The Bevy bridge (P2-08) calls it once per fixed tick, right
//! after `step`, and sends the result into the ECS emission stream (ADR 0006).
//!
//! # Sources
//! Levels are dB at 1 m, all from [`NoiseTuning`] (defaults in brackets).
//!
//! | Kind | When | Level (dB) | Band | Duration |
//! |---|---|---|---|---|
//! | `Scrubber` | scrubber switched on | 95 | Low (hum) | tick |
//! | `Thrusters` | thrusters switched on | 100 + 25·\|throttle\|, −10 silent running | Low (motor/blade hum) | tick |
//! | `Cavitation` | thrusters on and cavitating | thrusters + 20 | High (crackle) | tick |
//! | `Pump` | pumps moving water (`pump_flow ≠ 0`) | 120 | Low (thrum) | tick |
//! | `VentHiss` | a blow fired | 115 | High (hiss) | 2.0 s |
//! | `Flood` | a flood fired | 115 | Mid (rushing water) | 2.0 s |
//! | `ManipulatorWhine` | the arm is working (P6-02) | 105 | Mid (whine) | tick |
//! | `HullCreak` | below the rated depth, on the creak timer | 110 → 130 | Low (groan) | 1.0 s |
//! | `HullCreak` | hull damaged below 60 %, on the same timer | 100 → 110 | Low (groan) | 1.0 s |
//! | `Impact` | the hull hit rock | 110 + 6·v | Low (thud) | 0.3 s |
//! | `Ping(Tick)` | a Tick fired | 110 | High | 0.05 s |
//! | `Ping(Sweep)` | a Sweep fired | 130 | Mid | 0.08 s, cone ±45° |
//!
//! * **Continuous sources** (the first five, and the arm's whine) are aggregated per tick: one
//!   emission per running source per tick, starting at `t` with
//!   `duration_s = dt`. A consumer that wants "the scrubber is on" looks for
//!   its emission on the latest tick.
//! * **Thrusters** use the effective throttle ([`VesselState::throttle`]:
//!   already zero with the thrusters off, capped while silent running) and
//!   are powered-on noise: a thruster switched on at zero throttle still hums
//!   at the base level. Astern is as loud as ahead.
//! * **Cavitation** is a second emission on top of the thrusters, exactly
//!   `cavitation_gain_db` louder, in its own band, so the audio can layer a
//!   crackle on the hum and the ledger sees the propulsion get 20 dB louder.
//! * **Blow / flood** fire whenever [`StepEvents`] reports them, even when the
//!   tanks were already empty/full (the valves still open).
//! * **Hull creak** (GDD: "involuntary pings" below the rated depth). The
//!   input is the over-depth fraction `(z − rated) / rated` that the
//!   resources model (P2-06) uses for hull stress. With `f =
//!   clamp(over_depth / creak_full_over_depth, 0, 1)`, a creak is
//!   `lerp(creak.level_db, creak_max_db, f)` loud and they come every
//!   `lerp(creak_interval_s, creak_interval_full_s, f)` seconds (the rate is
//!   interpolated). The first creak comes on the tick the sub crosses the
//!   rating; within the rating there are none and the timer re-arms.
//! * **Damage creaks** (Q352): a hull below `damage_creak_start_pct` creaks at
//!   any depth, running dark too, so a badly holed sub cannot hide for ever.
//!   With `f` from 0 at that integrity to 1 at 0 %, a creak is
//!   `lerp(damage_creak_db, damage_creak_max_db, f)` loud and they come every
//!   `damage_creak_interval_s` to `damage_creak_interval_full_s` seconds (the
//!   rate is interpolated). Below the rating as well, the two rates add on
//!   the one timer and the louder level counts.
//! * **Impact** level grows with the impact speed into the wall (m/s), from
//!   the hull point that hit.
//! * **Pings** come from the sub's position. A Sweep carries a [`Cone`] along
//!   the heading turned by the ping's aim (clockwise), half-angle
//!   `sweep_half_angle_deg`. Only pings the sonar actually fired go in: a
//!   ping refused for lack of charge (P2-17) is simply not passed.
//!
//! Bands follow [`Band`]'s rough meaning; the pings follow their
//! wavelengths (Tick 6 cells High, Sweep 8 Mid).
//!
//! "Running dark" (scrubber and thrusters off), with the pumps idle, the
//! hull sound and no events, emits **nothing**.
//!
//! # Order
//! The output is in [`EmissionKind`] order (`Scrubber` first, then `Impact`
//! and the arm's `ManipulatorWhine` last before the pings), then the pings
//! in the order given. Given equal inputs
//! and state, the output and the new state are bit-identical.

use std::f32::consts::{PI, TAU};

use pinger_core::{Band, Cone, Emission, EmissionKind, PingKind, StableHasher, TrenchPos};
use serde::{Deserialize, Serialize};

use crate::motion::{StepEvents, VesselState};
use crate::systems::SystemSwitches;

/// Level and band of a continuous source (its duration is the tick).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ContinuousSpec {
    /// Source level, dB at 1 m.
    pub level_db: f32,
    /// Frequency band.
    pub band: Band,
}

/// Level, band and duration of an impulsive source.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImpulseSpec {
    /// Source level, dB at 1 m.
    pub level_db: f32,
    /// Frequency band.
    pub band: Band,
    /// How long it lasts at the source, seconds (> 0).
    pub duration_s: f32,
}

/// All constants of the noise model. See the [module docs](self) for what
/// each one does. Loads from RON with `#[serde(default)]` (a spec that is
/// given must list all of its fields); the Bevy crate registers it as a
/// tunable (P2-08) and calls [`NoiseTuning::validate`] on load.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseTuning {
    /// CO2 scrubber hum.
    pub scrubber: ContinuousSpec,
    /// Thrusters at zero throttle (switched on).
    pub thrusters: ContinuousSpec,
    /// Thruster level added per unit of `|throttle|`, dB.
    pub thrusters_db_per_throttle: f32,
    /// Thruster level change while silent running, dB (<= 0): the drive
    /// runs its quiet regime, on top of the crawl cap (open question Q234).
    pub thrusters_silent_db: f32,
    /// Cavitation level above the thruster level, dB (>= 0).
    pub cavitation_gain_db: f32,
    /// Cavitation band.
    pub cavitation_band: Band,
    /// Ballast pumps while moving water.
    pub pump: ContinuousSpec,
    /// Ballast blow (air vent hiss).
    pub blow: ImpulseSpec,
    /// Ballast flood (water rushing in).
    pub flood: ImpulseSpec,
    /// Manipulator arm whine while it works (P6-02; continuous).
    pub manipulator: ContinuousSpec,
    /// Hull impact; `level_db` is the level at 0 m/s.
    pub impact: ImpulseSpec,
    /// Impact level added per m/s of impact speed, dB.
    pub impact_db_per_mps: f32,
    /// Hull creak; `level_db` is the level just past the rated depth.
    pub creak: ImpulseSpec,
    /// Creak level at and beyond `creak_full_over_depth`, dB.
    pub creak_max_db: f32,
    /// Over-depth fraction `(z − rated) / rated` at which creaks reach
    /// `creak_max_db` and `creak_interval_full_s` (> 0).
    pub creak_full_over_depth: f32,
    /// Seconds between creaks just past the rated depth (> 0).
    pub creak_interval_s: f32,
    /// Seconds between creaks at `creak_full_over_depth` (> 0).
    pub creak_interval_full_s: f32,
    /// Hull integrity, percent, below which a damaged hull creaks at any
    /// depth (Q352), `[0, 100]`. 0: never.
    pub damage_creak_start_pct: f32,
    /// Damage creak level just below `damage_creak_start_pct`, dB (band and
    /// duration are `creak`'s).
    pub damage_creak_db: f32,
    /// Damage creak level at 0 % hull, dB.
    pub damage_creak_max_db: f32,
    /// Seconds between damage creaks just below `damage_creak_start_pct` (> 0).
    pub damage_creak_interval_s: f32,
    /// Seconds between damage creaks at 0 % hull (> 0).
    pub damage_creak_interval_full_s: f32,
    /// Tick ping.
    pub ping_tick: ImpulseSpec,
    /// Sweep ping (directional).
    pub ping_sweep: ImpulseSpec,
    /// Half-angle of the Sweep's [`Cone`], degrees, `(0, 180]`. Keep it near
    /// the beam the wave simulation measures for the Sweep (`PingTuning`,
    /// ~40–45° at the default Courant number).
    pub sweep_half_angle_deg: f32,
}

impl Default for NoiseTuning {
    fn default() -> Self {
        let cont = |level_db, band| ContinuousSpec { level_db, band };
        let imp = |level_db, band, duration_s| ImpulseSpec {
            level_db,
            band,
            duration_s,
        };
        Self {
            scrubber: cont(95.0, Band::Low),
            thrusters: cont(100.0, Band::Low),
            thrusters_db_per_throttle: 25.0,
            // Q234 (user, 2026-12-16): silent running is quieter, not only slower.
            thrusters_silent_db: -10.0,
            cavitation_gain_db: 20.0,
            cavitation_band: Band::High,
            pump: cont(120.0, Band::Low),
            blow: imp(115.0, Band::High, 2.0),
            flood: imp(115.0, Band::Mid, 2.0),
            manipulator: cont(105.0, Band::Mid),
            impact: imp(110.0, Band::Low, 0.3),
            impact_db_per_mps: 6.0,
            creak: imp(110.0, Band::Low, 1.0),
            creak_max_db: 130.0,
            creak_full_over_depth: 0.25,
            creak_interval_s: 8.0,
            creak_interval_full_s: 1.5,
            // Q352 (user, 2027-01-01): damage is heard.
            damage_creak_start_pct: 60.0,
            damage_creak_db: 100.0,
            damage_creak_max_db: 110.0,
            damage_creak_interval_s: 20.0,
            damage_creak_interval_full_s: 6.0,
            // Q220 (user, 2026-12-14): creatures no longer hear pings sector-wide.
            ping_tick: imp(110.0, Band::High, 0.05),
            ping_sweep: imp(130.0, Band::Mid, 0.08),
            sweep_half_angle_deg: 45.0,
        }
    }
}

impl NoiseTuning {
    /// The spec of a ping kind.
    pub fn ping(&self, kind: PingKind) -> &ImpulseSpec {
        match kind {
            PingKind::Tick => &self.ping_tick,
            PingKind::Sweep => &self.ping_sweep,
        }
    }

    /// Thruster level at effective throttle `throttle`, dB (no cavitation).
    pub fn thruster_level_db(&self, throttle: f32) -> f32 {
        let t = if throttle.is_finite() {
            throttle.abs().min(1.0)
        } else {
            0.0
        };
        self.thrusters.level_db + self.thrusters_db_per_throttle * t
    }

    /// Thruster level at effective throttle `throttle`, dB, with silent
    /// running on or off (no cavitation).
    pub fn thruster_level_db_in(&self, throttle: f32, silent_running: bool) -> f32 {
        let quiet = if silent_running {
            self.thrusters_silent_db
        } else {
            0.0
        };
        self.thruster_level_db(throttle) + quiet
    }

    /// Impact level at `speed` m/s into the wall, dB.
    pub fn impact_level_db(&self, speed: f32) -> f32 {
        let v = if speed.is_finite() {
            speed.max(0.0)
        } else {
            0.0
        };
        self.impact.level_db + self.impact_db_per_mps * v
    }

    /// How far into the creak range an over-depth fraction is, `[0, 1]`.
    fn creak_fraction(&self, over_depth: f32) -> f32 {
        (over_depth / self.creak_full_over_depth).clamp(0.0, 1.0)
    }

    /// Creak level at over-depth fraction `over_depth`, dB.
    pub fn creak_level_db(&self, over_depth: f32) -> f32 {
        let f = self.creak_fraction(over_depth);
        self.creak.level_db + (self.creak_max_db - self.creak.level_db) * f
    }

    /// Creaks per second at over-depth fraction `over_depth` (> 0).
    pub fn creak_rate_hz(&self, over_depth: f32) -> f32 {
        let f = self.creak_fraction(over_depth);
        let (slow, fast) = (
            1.0 / self.creak_interval_s,
            1.0 / self.creak_interval_full_s,
        );
        slow + (fast - slow) * f
    }

    /// The level (dB) and rate (Hz) of the creaks of a hull that has lost
    /// `hull_lost_pct` percent (Q352); `None` while it is sound enough.
    pub fn damage_creak(&self, hull_lost_pct: f32) -> Option<(f32, f32)> {
        let below = self.damage_creak_start_pct - (100.0 - hull_lost_pct);
        if !(below > 0.0 && self.damage_creak_start_pct > 0.0) {
            return None;
        }
        let f = (below / self.damage_creak_start_pct).min(1.0);
        let (slow, fast) = (
            1.0 / self.damage_creak_interval_s,
            1.0 / self.damage_creak_interval_full_s,
        );
        Some((
            self.damage_creak_db + (self.damage_creak_max_db - self.damage_creak_db) * f,
            slow + (fast - slow) * f,
        ))
    }

    /// Reject values the model cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let continuous = [
            ("scrubber", self.scrubber),
            ("thrusters", self.thrusters),
            ("pump", self.pump),
            ("manipulator", self.manipulator),
        ];
        for (name, s) in continuous {
            if !s.level_db.is_finite() {
                return Err(format!("{name}.level_db {} must be finite", s.level_db));
            }
        }
        let impulses = [
            ("blow", self.blow),
            ("flood", self.flood),
            ("impact", self.impact),
            ("creak", self.creak),
            ("ping_tick", self.ping_tick),
            ("ping_sweep", self.ping_sweep),
        ];
        for (name, s) in impulses {
            if !s.level_db.is_finite() {
                return Err(format!("{name}.level_db {} must be finite", s.level_db));
            }
            if !(s.duration_s > 0.0 && s.duration_s.is_finite()) {
                return Err(format!(
                    "{name}.duration_s {} must be > 0 and finite",
                    s.duration_s
                ));
            }
        }
        if !(self.thrusters_silent_db <= 0.0 && self.thrusters_silent_db.is_finite()) {
            return Err(format!(
                "thrusters_silent_db {} must be <= 0 and finite",
                self.thrusters_silent_db
            ));
        }
        let non_negative = [
            ("thrusters_db_per_throttle", self.thrusters_db_per_throttle),
            ("cavitation_gain_db", self.cavitation_gain_db),
            ("impact_db_per_mps", self.impact_db_per_mps),
        ];
        for (name, v) in non_negative {
            if !(v >= 0.0 && v.is_finite()) {
                return Err(format!("{name} {v} must be >= 0 and finite"));
            }
        }
        let positive = [
            ("creak_full_over_depth", self.creak_full_over_depth),
            ("creak_interval_s", self.creak_interval_s),
            ("creak_interval_full_s", self.creak_interval_full_s),
            ("damage_creak_interval_s", self.damage_creak_interval_s),
            (
                "damage_creak_interval_full_s",
                self.damage_creak_interval_full_s,
            ),
        ];
        for (name, v) in positive {
            if !(v > 0.0 && v.is_finite()) {
                return Err(format!("{name} {v} must be > 0 and finite"));
            }
        }
        if !(self.creak_max_db.is_finite() && self.creak_max_db >= self.creak.level_db) {
            return Err(format!(
                "creak_max_db {} must be finite and >= creak.level_db {}",
                self.creak_max_db, self.creak.level_db
            ));
        }
        if !(0.0..=100.0).contains(&self.damage_creak_start_pct) {
            return Err(format!(
                "damage_creak_start_pct {} outside 0..=100",
                self.damage_creak_start_pct
            ));
        }
        if !(self.damage_creak_db.is_finite()
            && self.damage_creak_max_db.is_finite()
            && self.damage_creak_max_db >= self.damage_creak_db)
        {
            return Err(format!(
                "damage_creak_max_db {} must be finite and >= damage_creak_db {}",
                self.damage_creak_max_db, self.damage_creak_db
            ));
        }
        if !(self.sweep_half_angle_deg > 0.0 && self.sweep_half_angle_deg <= 180.0) {
            return Err(format!(
                "sweep_half_angle_deg {} outside (0, 180]",
                self.sweep_half_angle_deg
            ));
        }
        Ok(())
    }
}

/// A ping the sonar fired this tick.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PingFired {
    /// Which ping.
    pub kind: PingKind,
    /// Aim relative to the heading, degrees clockwise (the protocol's
    /// `aim_deg`; `0` = straight ahead). Only the Sweep uses it. NaN counts
    /// as 0.
    pub aim_deg: f32,
}

impl PingFired {
    /// A ping straight ahead.
    pub fn ahead(kind: PingKind) -> Self {
        Self { kind, aim_deg: 0.0 }
    }
}

/// Per-tick inputs of [`emissions`] beyond the motion model's state and
/// events.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NoiseInput<'a> {
    /// Simulation time at which this tick's sounds start, seconds.
    pub t: f64,
    /// Tick length, seconds. Not finite and positive counts as 0: continuous
    /// sources then report nothing and the creak timer does not advance.
    pub dt: f32,
    /// How far below the rated depth the hull is, as the fraction
    /// `(z − rated) / rated` (P2-06 owns the rating). `<= 0` = within the
    /// rating; NaN counts as 0.
    pub over_depth: f32,
    /// Hull lost, percent of a full hull (0 = sound; NaN counts as 0).
    pub hull_lost_pct: f32,
    /// The manipulator arm is working this tick (P6-02: the game's recorder
    /// rules decide when it works).
    pub manipulator: bool,
    /// Silent running is on: the thrusters hum
    /// [`NoiseTuning::thrusters_silent_db`] quieter.
    pub silent_running: bool,
    /// Pings fired this tick, in firing order.
    pub pings: &'a [PingFired],
}

/// The noise model's own state: the hull-creak timer. Gameplay state: hash
/// it ([`NoiseState::hash_into`]) with the vessel state.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseState {
    /// Creak timer phase; a creak fires when it reaches 1. Held at 1
    /// (armed) while a sound hull is within the rated depth.
    pub creak_phase: f32,
}

impl Default for NoiseState {
    fn default() -> Self {
        Self { creak_phase: 1.0 }
    }
}

impl NoiseState {
    /// Feed the state into a checksum (by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32(self.creak_phase);
    }
}

/// The emissions of one fixed tick. See the [module docs](self).
///
/// `state` and `events` are the result of this tick's
/// [`step`](crate::step); `switches` are the switches in force.
pub fn emissions(
    state: &VesselState,
    switches: &SystemSwitches,
    events: &StepEvents,
    input: &NoiseInput<'_>,
    noise: &mut NoiseState,
    tuning: &NoiseTuning,
) -> Vec<Emission> {
    let dt = if input.dt.is_finite() && input.dt > 0.0 {
        input.dt
    } else {
        0.0
    };
    let at = |kind, pos: TrenchPos, level_db, band, duration_s| Emission {
        kind,
        pos,
        t: input.t,
        source_level_db: level_db,
        band,
        duration_s,
        directivity: None,
    };
    let continuous = |kind, level_db, band| at(kind, state.pos, level_db, band, dt);
    let impulse = |kind, level_db, spec: &ImpulseSpec, pos| {
        at(kind, pos, level_db, spec.band, spec.duration_s)
    };
    let mut out = Vec::new();

    // Continuous sources, one emission each per tick.
    if dt > 0.0 {
        if switches.scrubber {
            let s = tuning.scrubber;
            out.push(continuous(EmissionKind::Scrubber, s.level_db, s.band));
        }
        if switches.thrusters {
            let level = tuning.thruster_level_db_in(state.throttle, input.silent_running);
            out.push(continuous(
                EmissionKind::Thrusters,
                level,
                tuning.thrusters.band,
            ));
            if state.cavitating {
                out.push(continuous(
                    EmissionKind::Cavitation,
                    level + tuning.cavitation_gain_db,
                    tuning.cavitation_band,
                ));
            }
        }
        if state.pump_flow != 0.0 && state.pump_flow.is_finite() {
            let s = tuning.pump;
            out.push(continuous(EmissionKind::Pump, s.level_db, s.band));
        }
    }

    // Impulses.
    if events.blow.is_some() {
        let s = &tuning.blow;
        out.push(impulse(EmissionKind::VentHiss, s.level_db, s, state.pos));
    }
    if events.flood.is_some() {
        let s = &tuning.flood;
        out.push(impulse(EmissionKind::Flood, s.level_db, s, state.pos));
    }
    let over = if input.over_depth.is_nan() {
        0.0
    } else {
        input.over_depth
    };
    let strain = (over > 0.0).then(|| (tuning.creak_level_db(over), tuning.creak_rate_hz(over)));
    let creaks = match (strain, tuning.damage_creak(input.hull_lost_pct)) {
        (Some((a, p)), Some((b, q))) => Some((a.max(b), p + q)),
        (one, other) => one.or(other),
    };
    if let Some((level, rate_hz)) = creaks {
        if noise.creak_phase >= 1.0 {
            noise.creak_phase -= 1.0;
            out.push(impulse(
                EmissionKind::HullCreak,
                level,
                &tuning.creak,
                state.pos,
            ));
        }
        // At most one creak per tick: a huge `dt` does not queue a backlog.
        noise.creak_phase = (noise.creak_phase + rate_hz * dt).min(1.0);
    } else {
        noise.creak_phase = 1.0;
    }
    if let Some(hit) = events.impact {
        let level = tuning.impact_level_db(hit.speed);
        out.push(impulse(
            EmissionKind::Impact,
            level,
            &tuning.impact,
            hit.point,
        ));
    }
    // The arm's whine: continuous, but after the impulses so the output
    // stays in kind order.
    if input.manipulator && dt > 0.0 {
        let s = tuning.manipulator;
        out.push(continuous(
            EmissionKind::ManipulatorWhine,
            s.level_db,
            s.band,
        ));
    }

    // Pings, in firing order.
    for ping in input.pings {
        let spec = tuning.ping(ping.kind);
        let mut e = impulse(
            EmissionKind::Ping(ping.kind),
            spec.level_db,
            spec,
            state.pos,
        );
        if ping.kind == PingKind::Sweep {
            let aim = if ping.aim_deg.is_finite() {
                ping.aim_deg.to_radians()
            } else {
                0.0
            };
            let half = tuning.sweep_half_angle_deg.to_radians().min(PI);
            e.directivity = Some(Cone::new((state.heading + aim).rem_euclid(TAU), half));
        }
        out.push(e);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Impact;
    use crate::tuning::MotionTuning;
    use approx::assert_abs_diff_eq;
    use glam::{Vec2, Vec3};
    use std::f32::consts::FRAC_PI_2;

    const DT: f32 = 1.0 / 60.0;
    const DARK: SystemSwitches = SystemSwitches {
        scrubber: false,
        thrusters: false,
    };
    const ALL_ON: SystemSwitches = SystemSwitches {
        scrubber: true,
        thrusters: true,
    };

    fn sub() -> VesselState {
        VesselState::new(
            TrenchPos::new(40.0, -12.0, 3050.0),
            FRAC_PI_2,
            &MotionTuning::default(),
        )
    }

    fn input(pings: &[PingFired]) -> NoiseInput<'_> {
        NoiseInput {
            t: 12.5,
            dt: DT,
            over_depth: -0.2,
            hull_lost_pct: 0.0,
            manipulator: false,
            silent_running: false,
            pings,
        }
    }

    fn impact(speed: f32) -> StepEvents {
        StepEvents {
            impact: Some(Impact {
                speed,
                normal: Vec3::X,
                point: TrenchPos::new(43.0, -12.0, 3050.0),
            }),
            ..Default::default()
        }
    }

    /// One row: a scenario and the `(kind, level dB, band)` it must emit,
    /// in order.
    struct Case {
        name: &'static str,
        state: VesselState,
        switches: SystemSwitches,
        events: StepEvents,
        over_depth: f32,
        manipulator: bool,
        silent_running: bool,
        pings: Vec<PingFired>,
        expect: Vec<(EmissionKind, f32, Band)>,
    }

    fn case(name: &'static str) -> Case {
        Case {
            name,
            state: sub(),
            switches: DARK,
            events: StepEvents::default(),
            over_depth: -0.2,
            manipulator: false,
            silent_running: false,
            pings: Vec::new(),
            expect: Vec::new(),
        }
    }

    fn table() -> Vec<Case> {
        use Band::{High, Low, Mid};
        use EmissionKind as K;
        let with_throttle = |throttle: f32, cavitating: bool| VesselState {
            throttle,
            cavitating,
            ..sub()
        };
        let crawl = MotionTuning::default().crawl_fraction;
        vec![
            Case {
                ..case("running dark")
            },
            Case {
                switches: ALL_ON,
                expect: vec![(K::Scrubber, 95.0, Low), (K::Thrusters, 100.0, Low)],
                ..case("idle, all systems on")
            },
            Case {
                state: with_throttle(crawl, false),
                switches: SystemSwitches {
                    thrusters: true,
                    ..DARK
                },
                expect: vec![(K::Thrusters, 100.0 + 25.0 * crawl, Low)],
                ..case("crawl throttle, silent running off")
            },
            Case {
                state: with_throttle(crawl, false),
                switches: SystemSwitches {
                    thrusters: true,
                    ..DARK
                },
                silent_running: true,
                expect: vec![(K::Thrusters, 90.0 + 25.0 * crawl, Low)],
                ..case("crawl (silent running): 10 dB quieter")
            },
            Case {
                switches: SystemSwitches {
                    thrusters: true,
                    ..DARK
                },
                silent_running: true,
                expect: vec![(K::Thrusters, 90.0, Low)],
                ..case("idle, silent running")
            },
            Case {
                silent_running: true,
                ..case("silent running with the thrusters off is silent")
            },
            Case {
                state: with_throttle(0.8, false),
                switches: SystemSwitches {
                    thrusters: true,
                    ..DARK
                },
                expect: vec![(K::Thrusters, 120.0, Low)],
                ..case("full throttle below cavitation")
            },
            Case {
                state: with_throttle(-1.0, false),
                switches: SystemSwitches {
                    thrusters: true,
                    ..DARK
                },
                expect: vec![(K::Thrusters, 125.0, Low)],
                ..case("full astern")
            },
            Case {
                state: with_throttle(1.0, true),
                switches: SystemSwitches {
                    thrusters: true,
                    ..DARK
                },
                expect: vec![(K::Thrusters, 125.0, Low), (K::Cavitation, 145.0, High)],
                ..case("cavitating")
            },
            Case {
                state: with_throttle(0.0, true),
                expect: vec![],
                ..case("cavitating flag with thrusters off is silent")
            },
            Case {
                state: VesselState {
                    pump_flow: -0.08,
                    ..sub()
                },
                expect: vec![(K::Pump, 120.0, Low)],
                ..case("pumping")
            },
            Case {
                events: StepEvents {
                    blow: Some(0.15),
                    ..Default::default()
                },
                expect: vec![(K::VentHiss, 115.0, High)],
                ..case("blow")
            },
            Case {
                events: StepEvents {
                    blow: Some(0.0),
                    ..Default::default()
                },
                expect: vec![(K::VentHiss, 115.0, High)],
                ..case("blow with empty tanks")
            },
            Case {
                events: StepEvents {
                    flood: Some(0.15),
                    ..Default::default()
                },
                expect: vec![(K::Flood, 115.0, Mid)],
                ..case("flood")
            },
            Case {
                manipulator: true,
                expect: vec![(K::ManipulatorWhine, 105.0, Mid)],
                ..case("manipulator")
            },
            Case {
                events: impact(1.0),
                expect: vec![(K::Impact, 116.0, Low)],
                ..case("impact at 1 m/s")
            },
            Case {
                events: impact(3.0),
                expect: vec![(K::Impact, 128.0, Low)],
                ..case("impact at 3 m/s")
            },
            Case {
                over_depth: 0.05,
                expect: vec![(K::HullCreak, 114.0, Low)],
                ..case("creak 5 % over the rating")
            },
            Case {
                over_depth: 0.25,
                expect: vec![(K::HullCreak, 130.0, Low)],
                ..case("creak 25 % over the rating")
            },
            Case {
                over_depth: 0.6,
                expect: vec![(K::HullCreak, 130.0, Low)],
                ..case("creak level saturates")
            },
            Case {
                over_depth: 0.0,
                expect: vec![],
                ..case("exactly at the rating: no creak")
            },
            Case {
                pings: vec![PingFired::ahead(PingKind::Tick)],
                expect: vec![(K::Ping(PingKind::Tick), 110.0, High)],
                ..case("ping Tick")
            },
            Case {
                pings: vec![PingFired::ahead(PingKind::Sweep)],
                expect: vec![(K::Ping(PingKind::Sweep), 130.0, Mid)],
                ..case("ping Sweep")
            },
        ]
    }

    fn run(c: &Case) -> Vec<Emission> {
        let mut noise = NoiseState::default();
        let inp = NoiseInput {
            over_depth: c.over_depth,
            manipulator: c.manipulator,
            silent_running: c.silent_running,
            ..input(&c.pings)
        };
        emissions(
            &c.state,
            &c.switches,
            &c.events,
            &inp,
            &mut noise,
            &NoiseTuning::default(),
        )
    }

    #[test]
    fn table_of_states() {
        let tuning = NoiseTuning::default();
        for c in table() {
            let out = run(&c);
            let got: Vec<_> = out.iter().map(|e| (e.kind, e.band)).collect();
            let want: Vec<_> = c.expect.iter().map(|(k, _, b)| (*k, *b)).collect();
            assert_eq!(got, want, "{}", c.name);
            for (e, (_, level, _)) in out.iter().zip(&c.expect) {
                assert_abs_diff_eq!(e.source_level_db, *level, epsilon = 1e-4);
                assert_eq!(e.t, 12.5, "{}", c.name);
                if e.kind.is_continuous() {
                    assert_eq!(e.duration_s, DT, "{}", c.name);
                } else {
                    let spec = match e.kind {
                        EmissionKind::VentHiss => tuning.blow,
                        EmissionKind::Flood => tuning.flood,
                        EmissionKind::HullCreak => tuning.creak,
                        EmissionKind::Impact => tuning.impact,
                        EmissionKind::Ping(k) => *tuning.ping(k),
                        other => panic!("unexpected {other:?}"),
                    };
                    assert_eq!(e.duration_s, spec.duration_s, "{}", c.name);
                }
                let expected_pos = match (e.kind, c.events.impact) {
                    (EmissionKind::Impact, Some(hit)) => hit.point,
                    _ => c.state.pos,
                };
                assert_eq!(e.pos, expected_pos, "{}", c.name);
                let directional = e.kind == EmissionKind::Ping(PingKind::Sweep);
                assert_eq!(e.directivity.is_some(), directional, "{}", c.name);
            }
        }
    }

    #[test]
    fn running_dark_emits_nothing_above_0_db() {
        // Neutral trim, pumps idle, any throttle the (unpowered) thrusters report.
        for state in [
            sub(),
            VesselState {
                vel: Vec3::new(0.0, 0.0, 0.4),
                ..sub()
            },
        ] {
            let out = emissions(
                &state,
                &DARK,
                &StepEvents::default(),
                &input(&[]),
                &mut NoiseState::default(),
                &NoiseTuning::default(),
            );
            assert!(out.iter().all(|e| e.source_level_db <= 0.0), "{out:?}");
            assert!(out.is_empty());
        }
    }

    #[test]
    fn cavitation_adds_exactly_the_gain() {
        let tuning = NoiseTuning::default();
        for throttle in [0.81, 0.9, 1.0, -0.95] {
            let state = VesselState {
                throttle,
                cavitating: true,
                ..sub()
            };
            let out = emissions(
                &state,
                &ALL_ON,
                &StepEvents::default(),
                &input(&[]),
                &mut NoiseState::default(),
                &tuning,
            );
            let level = |k| {
                out.iter()
                    .find(|e| e.kind == k)
                    .map(|e| e.source_level_db)
                    .expect("present")
            };
            let thrusters_db = level(EmissionKind::Thrusters);
            assert_abs_diff_eq!(thrusters_db, tuning.thruster_level_db(throttle));
            assert_eq!(level(EmissionKind::Cavitation) - thrusters_db, 20.0);
        }
    }

    #[test]
    fn sweep_cone_follows_heading_and_aim() {
        let tuning = NoiseTuning::default();
        let cases = [
            // (heading, aim_deg, expected cone heading)
            (FRAC_PI_2, 0.0, FRAC_PI_2),
            (0.0, 0.0, 0.0),
            (3.0 * FRAC_PI_2, 90.0, 0.0),
            (0.0, -90.0, 3.0 * FRAC_PI_2),
            (1.0, f32::NAN, 1.0),
        ];
        for (heading, aim_deg, want) in cases {
            let state = VesselState { heading, ..sub() };
            let pings = [PingFired {
                kind: PingKind::Sweep,
                aim_deg,
            }];
            let out = emissions(
                &state,
                &DARK,
                &StepEvents::default(),
                &input(&pings),
                &mut NoiseState::default(),
                &tuning,
            );
            assert_eq!(out.len(), 1);
            let cone = out[0].directivity.expect("Sweep has a cone");
            let diff = (cone.heading - want).rem_euclid(TAU);
            assert!(diff.min(TAU - diff) < 1e-5, "{heading} {aim_deg}: {cone:?}");
            assert_abs_diff_eq!(cone.half_angle, 45f32.to_radians());
            assert!((0.0..TAU).contains(&cone.heading));
        }
        // Heading east: the cone looks east, not north or west.
        let state = sub();
        let pings = [PingFired::ahead(PingKind::Sweep)];
        let out = emissions(
            &state,
            &DARK,
            &StepEvents::default(),
            &input(&pings),
            &mut NoiseState::default(),
            &tuning,
        );
        let cone = out[0].directivity.expect("cone");
        assert!(cone.contains(Vec2::X));
        assert!(!cone.contains(Vec2::Y));
        assert!(!cone.contains(-Vec2::X));
    }

    /// Everything at once, to pin the output order.
    fn kitchen_sink(noise: &mut NoiseState) -> Vec<Emission> {
        let state = VesselState {
            throttle: 1.0,
            cavitating: true,
            pump_flow: 0.05,
            ..sub()
        };
        let events = StepEvents {
            blow: Some(0.1),
            flood: Some(0.1),
            ..impact(2.0)
        };
        let pings = [
            PingFired::ahead(PingKind::Sweep),
            PingFired::ahead(PingKind::Tick),
            PingFired::ahead(PingKind::Sweep),
        ];
        let inp = NoiseInput {
            over_depth: 0.1,
            manipulator: true,
            ..input(&pings)
        };
        emissions(
            &state,
            &ALL_ON,
            &events,
            &inp,
            noise,
            &NoiseTuning::default(),
        )
    }

    #[test]
    fn output_order_is_kind_order_then_pings_as_fired() {
        let out = kitchen_sink(&mut NoiseState::default());
        let kinds: Vec<_> = out.iter().map(|e| e.kind).collect();
        use EmissionKind as K;
        assert_eq!(
            kinds,
            vec![
                K::Scrubber,
                K::Thrusters,
                K::Cavitation,
                K::Pump,
                K::VentHiss,
                K::Flood,
                K::HullCreak,
                K::Impact,
                K::ManipulatorWhine,
                K::Ping(PingKind::Sweep),
                K::Ping(PingKind::Tick),
                K::Ping(PingKind::Sweep),
            ]
        );
        let non_ping: Vec<_> = kinds.iter().filter(|k| k.ping().is_none()).collect();
        assert!(non_ping.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn output_is_deterministic() {
        let hash = |out: &[Emission], noise: &NoiseState| {
            let mut h = StableHasher::new();
            for e in out {
                e.hash_into(&mut h);
            }
            noise.hash_into(&mut h);
            h.finish()
        };
        let mut runs = Vec::new();
        for _ in 0..3 {
            let mut noise = NoiseState::default();
            let mut acc = Vec::new();
            for _ in 0..200 {
                let out = kitchen_sink(&mut noise);
                acc.push(hash(&out, &noise));
            }
            runs.push(acc);
        }
        assert_eq!(runs[0], runs[1]);
        assert_eq!(runs[0], runs[2]);
    }

    /// Creak times over `seconds` at a fixed over-depth, from a fresh state.
    fn creak_ticks(over_depth: f32, seconds: f32) -> Vec<u32> {
        let tuning = NoiseTuning::default();
        let mut noise = NoiseState::default();
        let ticks = (seconds / DT).round() as u32;
        (0..ticks)
            .filter(|_| {
                let inp = NoiseInput {
                    over_depth,
                    ..input(&[])
                };
                emissions(
                    &sub(),
                    &DARK,
                    &StepEvents::default(),
                    &inp,
                    &mut noise,
                    &tuning,
                )
                .iter()
                .any(|e| e.kind == EmissionKind::HullCreak)
            })
            .collect()
    }

    #[test]
    fn creaks_come_faster_deeper_past_the_rating() {
        assert!(creak_ticks(0.0, 60.0).is_empty());
        assert!(creak_ticks(-0.5, 60.0).is_empty());
        assert!(creak_ticks(f32::NAN, 60.0).is_empty());

        // Just over the rating: first creak at once, then every 8 s.
        let slow = creak_ticks(1e-6, 60.0);
        assert_eq!(slow.first(), Some(&0));
        assert_eq!(slow.len(), 8, "{slow:?}"); // t = 0, 8, ..., 56
        let gap = slow[1] - slow[0];
        assert!((479..=481).contains(&gap), "{gap}");

        // At full over-depth: every 1.5 s.
        let fast = creak_ticks(0.25, 60.0);
        assert_eq!(fast.len(), 40, "{fast:?}");
        assert!(fast.windows(2).all(|w| (89..=91).contains(&(w[1] - w[0]))));

        let mid = creak_ticks(0.1, 60.0).len();
        assert!(slow.len() < mid && mid < fast.len(), "{mid}");
    }

    #[test]
    fn creak_timer_rearms_within_the_rating() {
        let tuning = NoiseTuning::default();
        let mut noise = NoiseState::default();
        let step = |noise: &mut NoiseState, over_depth| {
            let inp = NoiseInput {
                over_depth,
                ..input(&[])
            };
            emissions(&sub(), &DARK, &StepEvents::default(), &inp, noise, &tuning).len()
        };
        assert_eq!(step(&mut noise, 0.1), 1);
        assert_eq!(step(&mut noise, 0.1), 0);
        assert!(noise.creak_phase < 1.0);
        assert_eq!(step(&mut noise, -0.01), 0);
        assert_eq!(noise, NoiseState::default());
        assert_eq!(step(&mut noise, 0.1), 1, "re-crossing creaks at once");
    }

    /// Q352: what a sub running dark within its rating gives away at
    /// `hull_lost_pct`: the creaks' ticks over `seconds` and the level.
    fn damage_creaks(hull_lost_pct: f32, over_depth: f32, seconds: f32) -> (usize, f32) {
        let mut noise = NoiseState::default();
        let mut levels = Vec::new();
        for _ in 0..(seconds / DT).round() as u32 {
            let inp = NoiseInput {
                hull_lost_pct,
                over_depth,
                ..input(&[])
            };
            let (events, t) = (StepEvents::default(), NoiseTuning::default());
            for e in emissions(&sub(), &DARK, &events, &inp, &mut noise, &t) {
                assert_eq!((e.kind, e.band), (EmissionKind::HullCreak, Band::Low));
                levels.push(e.source_level_db);
            }
        }
        (levels.len(), levels.first().copied().unwrap_or(0.0))
    }

    #[test]
    fn a_damaged_hull_creaks_even_running_dark() {
        // Sound, or at the threshold exactly (one bite of 40 %): silent.
        for lost in [0.0, 30.0, 40.0, f32::NAN, -5.0] {
            assert_eq!(damage_creaks(lost, -0.2, 120.0).0, 0, "{lost} % lost");
        }
        // Just below it: every 20 s, as quiet as idle thrusters.
        let (n, level) = damage_creaks(40.1, -0.2, 119.0);
        assert_eq!(n, 6);
        assert!((100.0..100.1).contains(&level), "{level}");
        // Two bites: every 8 s or so, and louder.
        let (two, louder) = damage_creaks(80.0, -0.2, 119.0);
        assert!((14..=17).contains(&two), "{two}");
        assert!(louder > level + 5.0, "{louder}");
        // Nearly gone: every 6 s.
        assert_eq!(damage_creaks(100.0, -0.2, 119.0), (20, 110.0));
    }

    #[test]
    fn damage_and_depth_share_the_creak_timer() {
        let (deep, level) = damage_creaks(0.0, 0.1, 119.0);
        let (both, both_level) = damage_creaks(80.0, 0.1, 119.0);
        assert!(both > deep, "{both} > {deep}");
        assert_eq!(both_level, level, "the louder of the two");
    }

    #[test]
    fn bad_dt_skips_continuous_sources_but_keeps_impulses() {
        for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let pings = [PingFired::ahead(PingKind::Tick)];
            let inp = NoiseInput {
                dt,
                ..input(&pings)
            };
            let out = emissions(
                &sub(),
                &ALL_ON,
                &StepEvents::default(),
                &inp,
                &mut NoiseState::default(),
                &NoiseTuning::default(),
            );
            let kinds: Vec<_> = out.iter().map(|e| e.kind).collect();
            assert_eq!(kinds, vec![EmissionKind::Ping(PingKind::Tick)], "{dt}");
        }
    }

    #[test]
    fn tuning_defaults_validate_and_match_the_plan() {
        let t = NoiseTuning::default();
        t.validate().expect("defaults are valid");
        assert_eq!(t.thruster_level_db(0.0), 100.0);
        assert_eq!(t.thruster_level_db(1.0), 125.0);
        assert_eq!(t.thruster_level_db(f32::NAN), 100.0);
        assert_eq!(t.impact_level_db(0.0), 110.0);
        assert_eq!(t.creak_level_db(0.0), 110.0);
        assert_eq!(t.creak_level_db(1.0), 130.0);
        assert_eq!(t.ping(PingKind::Tick).level_db, 110.0);
        assert_eq!(t.ping(PingKind::Sweep).level_db, 130.0);
    }

    #[test]
    fn tuning_validate_rejects_bad_values() {
        let d = NoiseTuning::default;
        let bad = [
            NoiseTuning {
                scrubber: ContinuousSpec {
                    level_db: f32::NAN,
                    band: Band::Low,
                },
                ..d()
            },
            NoiseTuning {
                ping_sweep: ImpulseSpec {
                    duration_s: 0.0,
                    ..d().ping_sweep
                },
                ..d()
            },
            NoiseTuning {
                cavitation_gain_db: -1.0,
                ..d()
            },
            NoiseTuning {
                creak_max_db: 100.0,
                ..d()
            },
            NoiseTuning {
                creak_full_over_depth: 0.0,
                ..d()
            },
            NoiseTuning {
                creak_interval_full_s: f32::INFINITY,
                ..d()
            },
            NoiseTuning {
                damage_creak_start_pct: 120.0,
                ..d()
            },
            NoiseTuning {
                damage_creak_max_db: 90.0,
                ..d()
            },
            NoiseTuning {
                damage_creak_interval_s: 0.0,
                ..d()
            },
            NoiseTuning {
                sweep_half_angle_deg: 0.0,
                ..d()
            },
            NoiseTuning {
                sweep_half_angle_deg: 181.0,
                ..d()
            },
        ];
        for t in bad {
            assert!(t.validate().is_err(), "{t:?}");
        }
    }

    #[test]
    fn tuning_ron_round_trip_and_missing_fields_default() {
        let t = NoiseTuning::default();
        let text = ron::to_string(&t).expect("serialise");
        let back: NoiseTuning = ron::from_str(&text).expect("parse");
        assert_eq!(back, t);
        let partial: NoiseTuning =
            ron::from_str("(cavitation_gain_db: 15.0, pump: (level_db: 110.0, band: Mid))")
                .expect("parse");
        assert_eq!(partial.cavitation_gain_db, 15.0);
        assert_eq!(partial.pump.band, Band::Mid);
        assert_eq!(partial.scrubber, t.scrubber);
    }

    #[test]
    fn emissions_and_state_round_trip_through_serde() {
        let mut noise = NoiseState::default();
        let out = kitchen_sink(&mut noise);
        let text = ron::to_string(&out).expect("serialise");
        let back: Vec<Emission> = ron::from_str(&text).expect("parse");
        assert_eq!(back, out);
        let s: NoiseState = ron::from_str(&ron::to_string(&noise).expect("ser")).expect("de");
        assert_eq!(s, noise);
        let p = PingFired {
            kind: PingKind::Sweep,
            aim_deg: -30.0,
        };
        let q: PingFired = ron::from_str(&ron::to_string(&p).expect("ser")).expect("de");
        assert_eq!(q, p);
    }
}

//! Vessel resources: battery, oxygen, CO2, cabin temperature, hull integrity
//! and the depth rating (GDD section 5, "Resources"; review B4).
//!
//! [`step`] advances a [`ResourceState`] by `dt` seconds under a
//! [`ResourceInput`] (what ran this tick) with the constants of a
//! [`ResourceTuning`], and returns the [`ResourceEvent`]s (threshold
//! alarms) that fired. It is pure and deterministic: plain `f32` arithmetic
//! in a fixed order, no transcendental functions, no hidden state.
//!
//! # Units
//! * Battery: watt-hours (Wh); the cockpit gauge shows percent of
//!   [`ResourceTuning::battery_capacity_wh`]. Draws are watts (continuous)
//!   or watt-hours (one-shot).
//! * Oxygen: percent of the O2 supply left, `0..=100`.
//! * CO2: percent of the cabin air, `0..=100` (normal ≈ 0.5).
//! * Temperature: cabin and hull temperature, °C (one lumped value).
//! * Hull integrity: percent, `0..=100`.
//! * Depth `z`: metres, positive down.
//!
//! # Per-tick order (P2-08 bridge)
//! 1. Gate the switches by power: [`ResourceState::powered_switches`] (a flat
//!    battery switches everything off). Pass `thrusters` and
//!    [`ResourceState::cold_factor`] into [`MotionInput`](crate::MotionInput).
//! 2. Run [`motion::step`](crate::motion::step).
//! 3. Run [`step`] with [`ResourceInput::from_motion`] (plus pings and the
//!    manipulator), and forward the returned events.
//!
//! # Battery
//! Every system draws from one battery:
//! * hotel load (instruments, display, lights) `hotel_w`, always;
//! * thrusters `thruster_idle_w + thruster_max_w · throttle²` while switched
//!   on (`throttle` is the *effective* throttle, [`VesselState::throttle`]);
//! * scrubber `scrubber_w` and heater `heater_w` while switched on;
//! * manipulator `manipulator_w` while working;
//! * pumps `pump_wh_per_fill` per unit of ballast fill moved
//!   ([`StepEvents::pumped`]);
//! * one-shot costs: a blow `blow_wh`, a flood `flood_wh`, and a ping by
//!   [`PingKind`] ([`ResourceTuning::ping_cost_wh`]: `ping_tick_wh`,
//!   `ping_sweep_wh`; count a tick's pings in
//!   [`PingCounts`], e.g. `kinds.into_iter().collect()`). These default to
//!   **0**: the sonar capacitor ([`crate::sonar`], P2-17) pays for pings by
//!   recharging through [`ResourceState::draw_wh`] (6 Wh per full charge),
//!   so pings are not paid twice. That draw is not on the ammeter
//!   ([`ResourceState::power_w`]).
//!
//! When the request of a step exceeds the charge, the battery drains to
//! exactly 0 and every continuous system runs for the powered fraction of
//! the step only. A **flat** battery (`battery_wh <= 0`) powers nothing:
//! the scrubber stops (CO2 rises), the heater stops (the cabin cools), and
//! [`ResourceState::powered_switches`] turns the thrusters off. The battery
//! failure alarm ([`ResourceEvent::BATTERY_FLAT`]) fires once.
//!
//! # Air
//! O2 falls at `o2_use_pct_per_min` whatever runs. CO2 is produced at
//! `co2_production_pct_per_min`; the scrubber removes up to
//! `scrubber_removal_pct_per_min` (times its powered fraction) but never
//! below `co2_baseline_pct`. After a dark spell the scrubber recovers slowly:
//! one minute off needs two minutes on. Oxygen still limits every dive
//! to twenty minutes (P6-13).
//!
//! # Temperature
//! The cabin loses heat toward the water temperature with time constant
//! `heat_loss_tau_s` (explicit Euler, `dT = (T_water − T) · dt/τ`). With
//! the heater on, a thermostat adds up to `heater_c_per_s` (times its
//! powered fraction) while the cabin is below `heater_setpoint_c`, never
//! overshooting it: the heater holds the setpoint. The water temperature is
//! [`ResourceInput::water_temp_c`] when given (thermoclines), else
//! `water_temp_c`. [`ResourceState::cold_factor`] maps the temperature to
//! the motion model's pump/yaw response through
//! [`MotionTuning::cold_factor`].
//!
//! # Hull
//! * **Impacts** ([`StepEvents::impact`]) at normal speed `v` take
//!   `impact_damage_pct_per_mps2 · (v² − v₀²)` with `v₀ =
//!   impact_threshold_mps` (nothing at or below `v₀`, continuous above it).
//!   Defaults: no damage up to 0.5 m/s (scrapes at crawl speed, ≈ 0.86 m/s,
//!   still cost nothing), **~17.5 %** for a head-on ram at the 3.0 m/s top
//!   speed.
//! * **Knocks** ([`ResourceTuning::knock_min_mps`]): a hard impact whose
//!   normal speed is at or above `knock_min_mps` (1.5 m/s) knocks out one
//!   system for a time that grows with the speed: `knock_base_s` (15 s) +
//!   `knock_per_mps_s` (10 s) per m/s above the threshold, capped at
//!   `knock_max_s` (45 s). Which system depends on where the hull hit (bow →
//!   sonar, stern → thrusters, amidships → scrubber). A second knock on an
//!   already-out system extends it. Faulted systems make no noise of their
//!   own.
//! * **Depth stress** below the rating: `depth_stress_pct_per_s ·
//!   (z − rated) / rated` percent per second ([`ResourceTuning::over_depth`]).
//!
//! # Alarms
//! Each [`ResourceKind`] has [`Thresholds`]: warning, critical and an
//! optional failure level. For battery, O2, hull and temperature low values
//! are bad; for CO2 high values are ([`ResourceKind::rises_when_bad`]).
//!
//! Alarms are **edge-triggered** and latched per level: a level fires one
//! [`ResourceEvent`] when the reading reaches it (`<=` threshold, or `>=` for
//! CO2) and then stays latched (shown in [`ResourceReadout::alarms`]) until
//! the reading recovers **past the hysteresis band**, `threshold +
//! hysteresis` (`threshold − hysteresis` for CO2), strictly. Only then can it
//! fire again. A reading that wobbles around a threshold therefore fires
//! once. Several levels crossed in one step fire in rising severity
//! (warning, critical, failure). **Failure never re-arms**: each failure
//! event fires at most once per [`ResourceState`] (a later recharge or
//! repair does not re-arm it).
//!
//! # Defaults (B4 first pass)
//! The test `scripted_twenty_minute_dive_is_comfortable` pins these.
//! * Battery 1500 Wh. Hotel 150 W, scrubber 100 W, heater 400 W, thrusters
//!   30 W idle + 2400 W · throttle², manipulator 300 W, pumps 2 Wh per fill
//!   (≈ 576 W at the full pump rate), blow 15 Wh, flood 1 Wh, pings 0 here
//!   (the P2-17 capacitor: 6 Wh per full charge, so Tick 0.9 / Sweep 2.4 Wh;
//!   before P2-17 they were 0.5 / 2 Wh). Everything on,
//!   holding still: ≈ 2.2 h; flat out: ≈ 29 min; the scripted 20-minute mix
//!   (pings through the capacitor) ends at ≈ 52 % (≈ 56 % before P2-17).
//! * O2 (Q284): 5 %/min, so the supply lasts 20 min: warning (30 %) after
//!   14 min, critical (15 %) after 17 min.
//! * CO2 (Q284): baseline 0.5 %, +0.8 %/min with the scrubber off: warning
//!   (2 %) after ≈ 2 min, critical (3.5 %) after ≈ 4 min, failure (5 %) after
//!   **≈ 5.6 min**. The scrubber removes 1.2 %/min, giving 0.4 %/min net
//!   recovery while powered: two minutes of noisy recovery per minute dark.
//! * Temperature: water 2 °C, heater setpoint 14 °C, τ = 300 s. Heater off:
//!   10 °C (controls start to stiffen) after ≈ 2 min, warning (8 °C) after
//!   ≈ 3.5 min, critical (4 °C) after ≈ 9 min. Heater on: back from 2 °C to
//!   14 °C in ≈ 2.5 min.
//! * Depth rating **3150 m** (open question Q17): the bottom 50 m of the
//!   P2-04 test sector, including the wreck, is over-depth. 50 m over costs
//!   ≈ 4.8 % hull per minute.

use pinger_core::{PingKind, StableHasher};
use serde::{Deserialize, Serialize};

use crate::motion::{StepEvents, VesselState};
use crate::systems::SystemSwitches;
use crate::tuning::MotionTuning;

/// Seconds per hour (Wh ↔ W·s).
const S_PER_H: f64 = 3600.0;
/// Seconds per minute (per-minute rates).
const S_PER_MIN: f64 = 60.0;

// --- alarms ------------------------------------------------------------------

/// A resource with a cockpit gauge and alarms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    /// Battery charge, percent of capacity.
    Battery,
    /// Oxygen supply, percent.
    Oxygen,
    /// Cabin CO2, percent of the air.
    Co2,
    /// Hull integrity, percent.
    Hull,
    /// Cabin temperature, °C.
    Temperature,
}

impl ResourceKind {
    /// Every kind, in gauge order.
    pub const ALL: [ResourceKind; 5] = [
        ResourceKind::Battery,
        ResourceKind::Oxygen,
        ResourceKind::Co2,
        ResourceKind::Hull,
        ResourceKind::Temperature,
    ];

    /// Whether high readings are the bad direction (only CO2).
    pub fn rises_when_bad(self) -> bool {
        matches!(self, ResourceKind::Co2)
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// How bad an alarm is. Ordered: `Warning < Critical < Failure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Amber: act soon.
    Warning,
    /// Red: act now.
    Critical,
    /// The resource has run out (battery flat, O2 exhausted, CO2 blackout,
    /// hull breached). Fires once; game-over handling is the caller's.
    Failure,
}

impl Severity {
    const ALL: [Severity; 3] = [Severity::Warning, Severity::Critical, Severity::Failure];
}

/// A threshold crossing, returned by [`step`] on the step it happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResourceEvent {
    /// Which resource.
    pub kind: ResourceKind,
    /// Which level it reached.
    pub severity: Severity,
}

impl ResourceEvent {
    /// The battery went flat: nothing is powered any more.
    pub const BATTERY_FLAT: ResourceEvent = ResourceEvent {
        kind: ResourceKind::Battery,
        severity: Severity::Failure,
    };
}

/// An alarm currently showing on the cockpit (the highest latched level of
/// one resource).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ActiveAlarm {
    /// Which resource.
    pub kind: ResourceKind,
    /// The worst level latched.
    pub severity: Severity,
}

/// Alarm levels of one resource, in the gauge's unit. For low-is-bad
/// resources `warning >= critical >= failure`; for CO2 the reverse.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    /// Warning level.
    pub warning: f32,
    /// Critical level.
    pub critical: f32,
    /// Failure level; `None` = this resource cannot fail.
    pub failure: Option<f32>,
    /// Recovery band (gauge units, `>= 0`) a reading must clear beyond a
    /// threshold before that level re-arms.
    pub hysteresis: f32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            warning: 25.0,
            critical: 10.0,
            failure: Some(0.0),
            hysteresis: 2.0,
        }
    }
}

impl Thresholds {
    fn level(&self, severity: Severity) -> Option<f32> {
        match severity {
            Severity::Warning => Some(self.warning),
            Severity::Critical => Some(self.critical),
            Severity::Failure => self.failure,
        }
    }

    fn validate(&self, name: &str, rises_when_bad: bool) -> Result<(), String> {
        let levels = [Some(self.warning), Some(self.critical), self.failure];
        if levels.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("{name} thresholds must be finite: {self:?}"));
        }
        if !(self.hysteresis >= 0.0 && self.hysteresis.is_finite()) {
            return Err(format!(
                "{name} hysteresis {} must be >= 0",
                self.hysteresis
            ));
        }
        let ordered = |a: f32, b: f32| if rises_when_bad { a <= b } else { a >= b };
        let fail_ok = self.failure.is_none_or(|f| ordered(self.critical, f));
        if !(ordered(self.warning, self.critical) && fail_ok) {
            let dir = if rises_when_bad { "rising" } else { "falling" };
            return Err(format!(
                "{name} thresholds must be in {dir} order (warning, critical, failure): {self:?}"
            ));
        }
        Ok(())
    }
}

/// Which levels of one resource have fired and not re-armed yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AlarmLatch {
    /// Warning fired, not yet recovered past its band.
    pub warning: bool,
    /// Critical fired, not yet recovered past its band.
    pub critical: bool,
    /// Failure fired (never re-arms by itself; only
    /// [`ResourceState::refill_oxygen`] clears the O2's).
    pub failure: bool,
}

impl AlarmLatch {
    fn get(&self, s: Severity) -> bool {
        match s {
            Severity::Warning => self.warning,
            Severity::Critical => self.critical,
            Severity::Failure => self.failure,
        }
    }

    fn set(&mut self, s: Severity, v: bool) {
        match s {
            Severity::Warning => self.warning = v,
            Severity::Critical => self.critical = v,
            Severity::Failure => self.failure = v,
        }
    }

    /// The worst latched level.
    pub fn highest(&self) -> Option<Severity> {
        Severity::ALL.into_iter().rev().find(|s| self.get(*s))
    }
}

// --- tuning --------------------------------------------------------------------

/// All constants of the resources model. See the [module docs](self) for
/// the defaults and what they give.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceTuning {
    // --- battery ---------------------------------------------------------
    /// Battery capacity, Wh (a full battery at dive start).
    pub battery_capacity_wh: f32,
    /// Always-on load (instruments, display, lights), W.
    pub hotel_w: f32,
    /// Thrusters switched on at zero throttle, W.
    pub thruster_idle_w: f32,
    /// Extra thruster draw at full throttle, W (`· throttle²`).
    pub thruster_max_w: f32,
    /// CO2 scrubber, W.
    pub scrubber_w: f32,
    /// Heater, W (drawn whenever it is switched on; the thermostat only
    /// limits the heat).
    pub heater_w: f32,
    /// Manipulator arm while working, W.
    pub manipulator_w: f32,
    /// Ballast pumps, Wh per unit of fill moved.
    pub pump_wh_per_fill: f32,
    /// One ballast blow, Wh.
    pub blow_wh: f32,
    /// One ballast flood (vent valves), Wh.
    pub flood_wh: f32,
    /// One Tick ping, Wh.
    pub ping_tick_wh: f32,
    /// One Sweep ping, Wh.
    pub ping_sweep_wh: f32,

    // --- air -------------------------------------------------------------
    /// O2 used, percent of the supply per minute.
    pub o2_use_pct_per_min: f32,
    /// Normal cabin CO2 (start value and the scrubber's floor), percent.
    pub co2_baseline_pct: f32,
    /// CO2 the crew breathes out, percent per minute.
    pub co2_production_pct_per_min: f32,
    /// Most CO2 the scrubber removes, percent per minute.
    pub scrubber_removal_pct_per_min: f32,

    // --- temperature -----------------------------------------------------
    /// Water temperature when the input does not give one, °C.
    pub water_temp_c: f32,
    /// Cabin start temperature and heater thermostat setpoint, °C.
    pub heater_setpoint_c: f32,
    /// Heat-loss time constant toward the water temperature, s.
    pub heat_loss_tau_s: f32,
    /// Heater warming rate, °C per second (must beat the loss at the
    /// setpoint to hold it).
    pub heater_c_per_s: f32,

    // --- hull ------------------------------------------------------------
    /// Impacts at or below this normal speed do no damage, m/s. A scrape at
    /// crawl speed (≈ 0.86 m/s) costs nothing; a full-speed ram (3 m/s) costs
    /// about 17.5 % hull.
    pub impact_threshold_mps: f32,
    /// Impact damage, percent per (m/s)² above the threshold. 2.0 · (3² − 0.5²)
    /// ≈ 17.5 % at the 3.0 m/s top speed.
    pub impact_damage_pct_per_mps2: f32,
    /// Depth rating, m (upgrades raise it).
    pub depth_rating_m: f32,
    /// Hull loss per second at a depth 100 % beyond the rating, percent
    /// (scales linearly with `(z − rated) / rated`).
    pub depth_stress_pct_per_s: f32,
    /// A hard impact at or above this normal speed knocks out one system, m/s.
    pub knock_min_mps: f32,
    /// Base knock-out time, seconds.
    pub knock_base_s: f32,
    /// Extra knock-out seconds per m/s above knock_min_mps.
    pub knock_per_mps_s: f32,
    /// Longest knock-out, seconds.
    pub knock_max_s: f32,

    // --- alarms ----------------------------------------------------------
    /// Battery alarms, percent of capacity.
    pub battery_alarms: Thresholds,
    /// O2 alarms, percent of supply.
    pub oxygen_alarms: Thresholds,
    /// CO2 alarms, percent (rising is bad).
    pub co2_alarms: Thresholds,
    /// Hull alarms, percent.
    pub hull_alarms: Thresholds,
    /// Temperature alarms, °C.
    pub temperature_alarms: Thresholds,
}

impl Default for ResourceTuning {
    fn default() -> Self {
        Self {
            battery_capacity_wh: 1500.0,
            hotel_w: 150.0,
            thruster_idle_w: 30.0,
            thruster_max_w: 2400.0,
            scrubber_w: 100.0,
            heater_w: 400.0,
            manipulator_w: 300.0,
            // 0.08 fill/s at the full pump rate: ≈ 576 W.
            pump_wh_per_fill: 2.0,
            blow_wh: 15.0,
            flood_wh: 1.0,
            // Pings are paid through the sonar capacitor (P2-17).
            ping_tick_wh: 0.0,
            ping_sweep_wh: 0.0,

            o2_use_pct_per_min: 5.0,
            co2_baseline_pct: 0.5,
            // 0.5 → 5.0 % in 6 min with the scrubber off (B4).
            co2_production_pct_per_min: 0.8,
            scrubber_removal_pct_per_min: 1.2,

            water_temp_c: 2.0,
            heater_setpoint_c: 14.0,
            heat_loss_tau_s: 300.0,
            heater_c_per_s: 0.1,
            // Just above the crawl, so a silent-running scrape stays free (Q286).
            impact_threshold_mps: 0.9,
            // 1.6 · (3² − 0.9²) ≈ 13.1 % at the 3.0 m/s top speed.
            impact_damage_pct_per_mps2: 1.6,
            depth_rating_m: 3150.0,
            depth_stress_pct_per_s: 5.0,
            knock_min_mps: 1.5,
            knock_base_s: 15.0,
            knock_per_mps_s: 10.0,
            knock_max_s: 45.0,

            battery_alarms: Thresholds {
                warning: 25.0,
                critical: 10.0,
                failure: Some(0.0),
                hysteresis: 2.0,
            },
            oxygen_alarms: Thresholds {
                warning: 30.0,
                critical: 15.0,
                failure: Some(0.0),
                hysteresis: 2.0,
            },
            co2_alarms: Thresholds {
                warning: 2.0,
                critical: 3.5,
                failure: Some(5.0),
                hysteresis: 0.25,
            },
            hull_alarms: Thresholds {
                warning: 60.0,
                critical: 30.0,
                failure: Some(0.0),
                hysteresis: 5.0,
            },
            temperature_alarms: Thresholds {
                warning: 8.0,
                critical: 4.0,
                failure: None,
                hysteresis: 1.0,
            },
        }
    }
}

impl ResourceTuning {
    /// The alarm levels of `kind`.
    pub fn thresholds(&self, kind: ResourceKind) -> &Thresholds {
        match kind {
            ResourceKind::Battery => &self.battery_alarms,
            ResourceKind::Oxygen => &self.oxygen_alarms,
            ResourceKind::Co2 => &self.co2_alarms,
            ResourceKind::Hull => &self.hull_alarms,
            ResourceKind::Temperature => &self.temperature_alarms,
        }
    }

    /// Hull damage of an impact at normal speed `speed_mps`, percent. `0` at
    /// or below the threshold, and for non-finite speeds.
    pub fn impact_damage(&self, speed_mps: f32) -> f32 {
        let v = speed_mps.abs();
        if !(v.is_finite() && v > self.impact_threshold_mps) {
            return 0.0;
        }
        let v0 = self.impact_threshold_mps;
        self.impact_damage_pct_per_mps2 * (v * v - v0 * v0)
    }

    /// How far beyond the depth rating `z` is, as a fraction of the rating:
    /// `max(0, (z − rated) / rated)`. `0` for non-finite depths. The noise
    /// model's hull creak (P2-07) scales with it: pass this as
    /// [`NoiseInput::over_depth`](crate::NoiseInput::over_depth).
    pub fn over_depth(&self, z: f32) -> f32 {
        if !z.is_finite() {
            return 0.0;
        }
        ((z - self.depth_rating_m) / self.depth_rating_m).max(0.0)
    }

    /// Hull loss from depth stress at depth `z`, percent per second.
    pub fn depth_stress_rate(&self, z: f32) -> f32 {
        self.depth_stress_pct_per_s * self.over_depth(z)
    }

    /// Battery cost of one ping of `kind`, Wh.
    pub fn ping_cost_wh(&self, kind: PingKind) -> f32 {
        match kind {
            PingKind::Tick => self.ping_tick_wh,
            PingKind::Sweep => self.ping_sweep_wh,
        }
    }

    /// Battery cost of the pings in `pings`, Wh.
    pub fn ping_wh(&self, pings: &PingCounts) -> f32 {
        PingKind::ALL
            .into_iter()
            .map(|kind| pings.count(kind) as f32 * self.ping_cost_wh(kind))
            .sum()
    }

    /// Continuous electrical draw of the given systems, W (before power
    /// gating). `throttle` is the effective throttle (clamped to `[-1, 1]`,
    /// NaN counts as 0).
    pub fn continuous_w(&self, switches: SystemSwitches, throttle: f32, manipulator: bool) -> f32 {
        let lever = if throttle.is_finite() {
            throttle.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let mut w = self.hotel_w;
        if switches.thrusters {
            w += self.thruster_idle_w + self.thruster_max_w * lever * lever;
        }
        if switches.scrubber {
            w += self.scrubber_w;
        }
        if switches.heater {
            w += self.heater_w;
        }
        if manipulator {
            w += self.manipulator_w;
        }
        w
    }

    /// Reject values the model cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("battery_capacity_wh", self.battery_capacity_wh),
            ("heat_loss_tau_s", self.heat_loss_tau_s),
            ("depth_rating_m", self.depth_rating_m),
        ];
        for (name, v) in positive {
            if !(v > 0.0 && v.is_finite()) {
                return Err(format!("{name} {v} must be > 0 and finite"));
            }
        }
        let non_negative = [
            ("hotel_w", self.hotel_w),
            ("thruster_idle_w", self.thruster_idle_w),
            ("thruster_max_w", self.thruster_max_w),
            ("scrubber_w", self.scrubber_w),
            ("heater_w", self.heater_w),
            ("manipulator_w", self.manipulator_w),
            ("pump_wh_per_fill", self.pump_wh_per_fill),
            ("blow_wh", self.blow_wh),
            ("flood_wh", self.flood_wh),
            ("ping_tick_wh", self.ping_tick_wh),
            ("ping_sweep_wh", self.ping_sweep_wh),
            ("o2_use_pct_per_min", self.o2_use_pct_per_min),
            (
                "co2_production_pct_per_min",
                self.co2_production_pct_per_min,
            ),
            (
                "scrubber_removal_pct_per_min",
                self.scrubber_removal_pct_per_min,
            ),
            ("heater_c_per_s", self.heater_c_per_s),
            ("impact_threshold_mps", self.impact_threshold_mps),
            (
                "impact_damage_pct_per_mps2",
                self.impact_damage_pct_per_mps2,
            ),
            ("depth_stress_pct_per_s", self.depth_stress_pct_per_s),
            ("knock_min_mps", self.knock_min_mps),
            ("knock_base_s", self.knock_base_s),
            ("knock_per_mps_s", self.knock_per_mps_s),
            ("knock_max_s", self.knock_max_s),
        ];
        for (name, v) in non_negative {
            if !(v >= 0.0 && v.is_finite()) {
                return Err(format!("{name} {v} must be >= 0 and finite"));
            }
        }
        if !(0.0..=100.0).contains(&self.co2_baseline_pct) {
            return Err(format!(
                "co2_baseline_pct {} outside [0, 100]",
                self.co2_baseline_pct
            ));
        }
        for (name, v) in [
            ("water_temp_c", self.water_temp_c),
            ("heater_setpoint_c", self.heater_setpoint_c),
        ] {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        for kind in ResourceKind::ALL {
            self.thresholds(kind)
                .validate(&format!("{kind:?}"), kind.rises_when_bad())?;
        }
        Ok(())
    }
}

// --- input -------------------------------------------------------------------

/// Pings fired in one step, by kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PingCounts {
    /// Tick pings.
    pub tick: u32,
    /// Sweep pings.
    pub sweep: u32,
}

impl PingCounts {
    /// Pings of `kind`.
    pub fn count(&self, kind: PingKind) -> u32 {
        match kind {
            PingKind::Tick => self.tick,
            PingKind::Sweep => self.sweep,
        }
    }

    /// Count one more ping of `kind` (saturating).
    pub fn add(&mut self, kind: PingKind) {
        let n = match kind {
            PingKind::Tick => &mut self.tick,
            PingKind::Sweep => &mut self.sweep,
        };
        *n = n.saturating_add(1);
    }
}

impl FromIterator<PingKind> for PingCounts {
    fn from_iter<I: IntoIterator<Item = PingKind>>(iter: I) -> Self {
        let mut counts = Self::default();
        for kind in iter {
            counts.add(kind);
        }
        counts
    }
}

/// What ran during one step. Build it with [`ResourceInput::from_motion`]
/// and add the pings and the manipulator.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceInput {
    /// The pilot's switches (power gating happens inside [`step`]).
    pub switches: SystemSwitches,
    /// Effective throttle of the step, [`VesselState::throttle`]. Clamped
    /// to `[-1, 1]`; NaN counts as 0.
    pub throttle: f32,
    /// Ballast fill the pumps moved this step (sign ignored),
    /// [`StepEvents::pumped`].
    pub pumped_fill: f32,
    /// A blow fired this step.
    pub blow: bool,
    /// A flood fired this step.
    pub flood: bool,
    /// Pings fired this step.
    pub pings: PingCounts,
    /// The manipulator arm worked this step.
    pub manipulator: bool,
    /// Normal speed of this step's hull impact, m/s, if any.
    pub impact_speed: Option<f32>,
    /// Hull depth, m (positive down). Non-finite counts as no depth stress.
    pub depth_m: f32,
    /// Water temperature outside, °C; `None` (or non-finite) uses
    /// [`ResourceTuning::water_temp_c`].
    pub water_temp_c: Option<f32>,
}

impl Default for ResourceInput {
    fn default() -> Self {
        Self {
            switches: SystemSwitches::default(),
            throttle: 0.0,
            pumped_fill: 0.0,
            blow: false,
            flood: false,
            pings: PingCounts::default(),
            manipulator: false,
            impact_speed: None,
            depth_m: 0.0,
            water_temp_c: None,
        }
    }
}

impl ResourceInput {
    /// The motion-derived part of the input: throttle, pumping, blow, flood,
    /// impact and depth from the state and events of the motion step just
    /// taken. Pings, the manipulator and the water temperature stay at their
    /// defaults.
    pub fn from_motion(state: &VesselState, events: &StepEvents, switches: SystemSwitches) -> Self {
        Self {
            switches,
            throttle: state.throttle,
            pumped_fill: events.pumped,
            blow: events.blow.is_some(),
            flood: events.flood.is_some(),
            impact_speed: events.impact.map(|i| i.speed),
            depth_m: state.pos.z,
            ..Self::default()
        }
    }
}

// --- state -------------------------------------------------------------------

/// The resource levels. Hash it with [`ResourceState::hash_into`] for
/// replays.
///
/// The levels are `f64`: per-tick changes are tiny (a 180 W draw takes
/// 0.0008 Wh per 60 Hz tick, ≈ 7 `f32` ulps of a 1500 Wh battery), so `f32`
/// accumulation would be off by percent.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceState {
    /// Battery charge, Wh, `[0, capacity]`.
    pub battery_wh: f64,
    /// O2 supply left, percent.
    pub o2_pct: f64,
    /// Cabin CO2, percent.
    pub co2_pct: f64,
    /// Cabin and hull temperature, °C.
    pub temp_c: f64,
    /// Hull integrity, percent.
    pub hull_pct: f64,
    /// Average electrical draw over the last step, W (the ammeter).
    pub power_w: f64,
    /// Alarm latches, indexed in [`ResourceKind::ALL`] order.
    pub latches: [AlarmLatch; 5],
}

impl Default for ResourceState {
    fn default() -> Self {
        Self::new(&ResourceTuning::default())
    }
}

impl ResourceState {
    /// Dive start: full battery and O2, baseline CO2, cabin at the heater
    /// setpoint, intact hull, no alarms.
    pub fn new(tuning: &ResourceTuning) -> Self {
        Self {
            battery_wh: f64::from(tuning.battery_capacity_wh),
            o2_pct: 100.0,
            co2_pct: f64::from(tuning.co2_baseline_pct),
            temp_c: f64::from(tuning.heater_setpoint_c),
            hull_pct: 100.0,
            power_w: 0.0,
            latches: [AlarmLatch::default(); 5],
        }
    }

    /// Battery charge, percent of capacity.
    pub fn battery_pct(&self, tuning: &ResourceTuning) -> f64 {
        100.0 * self.battery_wh / f64::from(tuning.battery_capacity_wh)
    }

    /// The battery is empty: nothing is powered.
    pub fn battery_flat(&self) -> bool {
        self.battery_wh <= 0.0
    }

    /// Take up to `wh` watt-hours from the battery now (e.g. the sonar
    /// capacitor, P2-17). Returns what was actually drawn: `wh` when there is
    /// enough, the rest of the charge otherwise, `0` when flat or for a
    /// non-positive or non-finite request. The battery alarms see the drop
    /// at the next [`step`].
    pub fn draw_wh(&mut self, wh: f64) -> f64 {
        if !(wh > 0.0 && wh.is_finite()) {
            return 0.0;
        }
        let drawn = wh.min(self.battery_wh.max(0.0));
        self.battery_wh -= drawn;
        drawn
    }

    /// Put `pct` percent of the O2 supply back (the spare bottle, Q326), at
    /// most to a full supply. Every O2 alarm, the failure too, starts over:
    /// the next [`step`] raises again what the new reading still calls for.
    /// Nothing happens for a non-positive or non-finite amount.
    pub fn refill_oxygen(&mut self, pct: f64) {
        if !(pct > 0.0 && pct.is_finite()) {
            return;
        }
        self.o2_pct = (self.o2_pct + pct).min(100.0);
        self.latches[ResourceKind::Oxygen.index()] = AlarmLatch::default();
    }

    /// The switches as the hardware sees them: all off with a flat battery,
    /// `switches` otherwise. Pass `thrusters` on to the motion model.
    pub fn powered_switches(&self, switches: SystemSwitches) -> SystemSwitches {
        if self.battery_flat() {
            SystemSwitches {
                scrubber: false,
                heater: false,
                thrusters: false,
            }
        } else {
            switches
        }
    }

    /// Pump and yaw response factor for [`MotionInput::cold_factor`](crate::MotionInput::cold_factor).
    pub fn cold_factor(&self, motion: &MotionTuning) -> f32 {
        motion.cold_factor(self.temp_c as f32)
    }

    /// The reading of `kind` in its gauge unit (battery in percent).
    pub fn reading(&self, kind: ResourceKind, tuning: &ResourceTuning) -> f64 {
        match kind {
            ResourceKind::Battery => self.battery_pct(tuning),
            ResourceKind::Oxygen => self.o2_pct,
            ResourceKind::Co2 => self.co2_pct,
            ResourceKind::Hull => self.hull_pct,
            ResourceKind::Temperature => self.temp_c,
        }
    }

    /// The latch of `kind`.
    pub fn latch(&self, kind: ResourceKind) -> AlarmLatch {
        self.latches[kind.index()]
    }

    /// The highest latched alarm of every resource that has one, in
    /// [`ResourceKind::ALL`] order.
    pub fn active_alarms(&self) -> Vec<ActiveAlarm> {
        ResourceKind::ALL
            .into_iter()
            .filter_map(|kind| {
                self.latch(kind)
                    .highest()
                    .map(|severity| ActiveAlarm { kind, severity })
            })
            .collect()
    }

    /// What the cockpit gauges show (HUD, agent observations), with the sub
    /// at depth `depth_m`.
    pub fn readout(&self, tuning: &ResourceTuning, depth_m: f32) -> ResourceReadout {
        ResourceReadout {
            battery_pct: self.battery_pct(tuning) as f32,
            battery_flat: self.battery_flat(),
            power_w: self.power_w as f32,
            o2_pct: self.o2_pct as f32,
            co2_pct: self.co2_pct as f32,
            temp_c: self.temp_c as f32,
            hull_pct: self.hull_pct as f32,
            depth_rating_m: tuning.depth_rating_m,
            over_depth: tuning.over_depth(depth_m) > 0.0,
            alarms: self.active_alarms(),
        }
    }

    /// Feed every field into a checksum, floats by bit pattern.
    pub fn hash_into(&self, h: &mut StableHasher) {
        for v in [
            self.battery_wh,
            self.o2_pct,
            self.co2_pct,
            self.temp_c,
            self.hull_pct,
            self.power_w,
        ] {
            h.write_u64(v.to_bits());
        }
        for l in &self.latches {
            h.write_bool(l.warning)
                .write_bool(l.critical)
                .write_bool(l.failure);
        }
    }
}

/// The cockpit's resource gauges: data only (ADR 0008 R3), nothing a gauge
/// would not show. The HUD (P2-12) draws it; observations serialise it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceReadout {
    /// Battery charge, percent.
    pub battery_pct: f32,
    /// The battery is flat.
    pub battery_flat: bool,
    /// Electrical draw, W.
    pub power_w: f32,
    /// O2 supply, percent.
    pub o2_pct: f32,
    /// Cabin CO2, percent.
    pub co2_pct: f32,
    /// Cabin temperature, °C.
    pub temp_c: f32,
    /// Hull integrity, percent.
    pub hull_pct: f32,
    /// Depth rating, m (the fathometer's crush-depth line).
    pub depth_rating_m: f32,
    /// Deeper than the rating.
    pub over_depth: bool,
    /// Active alarms, one per resource (its highest level), in
    /// [`ResourceKind::ALL`] order.
    pub alarms: Vec<ActiveAlarm>,
}

impl Default for ResourceReadout {
    fn default() -> Self {
        ResourceState::default().readout(&ResourceTuning::default(), 0.0)
    }
}

// --- step ----------------------------------------------------------------------

/// Advance `state` by `dt` seconds. See the [module docs](self).
///
/// Returns the alarms that fired this step, in [`ResourceKind::ALL`] order
/// and rising severity. A `dt` that is not finite and positive changes
/// nothing and returns no events. Arithmetic is `f64` in a fixed order.
pub fn step(
    state: &mut ResourceState,
    input: &ResourceInput,
    tuning: &ResourceTuning,
    dt: f32,
) -> Vec<ResourceEvent> {
    if !(dt > 0.0 && dt.is_finite()) {
        return Vec::new();
    }
    let dt = f64::from(dt);
    let f = f64::from;

    // --- battery ---------------------------------------------------------
    let switches = state.powered_switches(input.switches);
    let pumped = if input.pumped_fill.is_finite() {
        f(input.pumped_fill.abs())
    } else {
        0.0
    };
    let mut request_wh = f(tuning.continuous_w(switches, input.throttle, input.manipulator)) * dt
        / S_PER_H
        + f(tuning.pump_wh_per_fill) * pumped
        + f(tuning.ping_wh(&input.pings));
    if input.blow {
        request_wh += f(tuning.blow_wh);
    }
    if input.flood {
        request_wh += f(tuning.flood_wh);
    }
    let available = state.battery_wh.max(0.0);
    let drawn_wh = request_wh.min(available);
    // Fraction of the step the systems actually ran.
    let powered = if request_wh > 0.0 {
        drawn_wh / request_wh
    } else if state.battery_flat() {
        0.0
    } else {
        1.0
    };
    state.battery_wh = (available - drawn_wh).min(f(tuning.battery_capacity_wh));
    state.power_w = drawn_wh * S_PER_H / dt;

    // --- air -------------------------------------------------------------
    state.o2_pct = (state.o2_pct - f(tuning.o2_use_pct_per_min) * dt / S_PER_MIN).clamp(0.0, 100.0);
    let mut co2 = state.co2_pct + f(tuning.co2_production_pct_per_min) * dt / S_PER_MIN;
    if switches.scrubber {
        let removed = f(tuning.scrubber_removal_pct_per_min) * powered * dt / S_PER_MIN;
        co2 = (co2 - removed).max(f(tuning.co2_baseline_pct).min(co2));
    }
    state.co2_pct = co2.clamp(0.0, 100.0);

    // --- temperature -----------------------------------------------------
    let water = f(input
        .water_temp_c
        .filter(|t| t.is_finite())
        .unwrap_or(tuning.water_temp_c));
    let setpoint = f(tuning.heater_setpoint_c);
    let k = (dt / f(tuning.heat_loss_tau_s)).min(1.0);
    let mut temp = state.temp_c + (water - state.temp_c) * k;
    if switches.heater && temp < setpoint {
        temp = (temp + f(tuning.heater_c_per_s) * powered * dt).min(setpoint);
    }
    state.temp_c = temp;

    // --- hull ------------------------------------------------------------
    let mut hull = state.hull_pct;
    if let Some(v) = input.impact_speed {
        hull -= f(tuning.impact_damage(v));
    }
    hull -= f(tuning.depth_stress_rate(input.depth_m)) * dt;
    state.hull_pct = hull.clamp(0.0, 100.0);

    // --- alarms ----------------------------------------------------------
    let mut events = Vec::new();
    for kind in ResourceKind::ALL {
        let value = state.reading(kind, tuning);
        let th = *tuning.thresholds(kind);
        let band = f(th.hysteresis);
        let rising = kind.rises_when_bad();
        let latch = &mut state.latches[kind.index()];
        for severity in Severity::ALL {
            let Some(level) = th.level(severity).map(f) else {
                continue;
            };
            let reached = if rising {
                value >= level
            } else {
                value <= level
            };
            let recovered = if rising {
                value < level - band
            } else {
                value > level + band
            };
            if !latch.get(severity) {
                if reached {
                    latch.set(severity, true);
                    events.push(ResourceEvent { kind, severity });
                }
            } else if severity != Severity::Failure && recovered {
                latch.set(severity, false);
            }
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::{self, MotionInput};
    use crate::systems::TrimState;
    use approx::assert_abs_diff_eq;
    use glam::Vec3;
    use pinger_core::units::FIXED_TICK_HZ;
    use pinger_core::{DensityField, TrenchPos};
    use proptest::prelude::*;
    use proptest::strategy::ValueTree;

    const DT: f32 = (1.0 / FIXED_TICK_HZ) as f32;
    const TICKS_PER_S: u32 = FIXED_TICK_HZ as u32;

    fn t() -> ResourceTuning {
        ResourceTuning::default()
    }

    fn off() -> SystemSwitches {
        SystemSwitches {
            scrubber: false,
            heater: false,
            thrusters: false,
        }
    }

    /// Run `secs` of fixed ticks with a constant input; returns all events.
    fn run(
        s: &mut ResourceState,
        input: &ResourceInput,
        tuning: &ResourceTuning,
        secs: f32,
    ) -> Vec<ResourceEvent> {
        let ticks = (secs * TICKS_PER_S as f32).round() as u32;
        let mut ev = Vec::new();
        for _ in 0..ticks {
            ev.extend(step(s, input, tuning, DT));
        }
        ev
    }

    /// Wh drawn by `input` held for one minute from a fresh state.
    fn wh_per_min(input: &ResourceInput) -> f64 {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        run(&mut s, input, &tuning, 60.0);
        f64::from(tuning.battery_capacity_wh) - s.battery_wh
    }

    struct OpenWater;

    impl DensityField for OpenWater {
        fn density(&self, _: TrenchPos) -> f32 {
            0.0
        }
        fn gradient(&self, _: TrenchPos) -> Vec3 {
            Vec3::ZERO
        }
    }

    #[test]
    fn defaults_validate_and_give_the_documented_numbers() {
        let tuning = t();
        tuning.validate().expect("defaults are valid");
        let all_on = tuning.continuous_w(SystemSwitches::default(), 0.0, false);
        assert_abs_diff_eq!(all_on, 680.0);
        // Everything on, holding still: ≈ 2.2 h.
        assert_abs_diff_eq!(tuning.battery_capacity_wh / all_on, 2.206, epsilon = 1e-3);
        // Flat out: ≈ 29 min.
        let flat_out = tuning.continuous_w(SystemSwitches::default(), 1.0, false);
        assert_abs_diff_eq!(
            60.0 * tuning.battery_capacity_wh / flat_out,
            29.2,
            epsilon = 0.1
        );
        // Pumps at the P2-05 full rate.
        let rate = MotionTuning::default().pump_rate;
        assert_abs_diff_eq!(
            f64::from(tuning.pump_wh_per_fill * rate) * S_PER_H,
            576.0,
            epsilon = 1e-2
        );
        assert_abs_diff_eq!(100.0 / tuning.o2_use_pct_per_min, 20.0);
    }

    /// Q326: the spare bottle.
    #[test]
    fn a_refill_adds_oxygen_and_starts_its_alarms_over() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        let run = |s: &mut ResourceState, minutes: u32| {
            for _ in 0..minutes * 60 * 60 {
                step(s, &ResourceInput::default(), &tuning, 1.0 / 60.0);
            }
        };
        run(&mut s, 25);
        assert_abs_diff_eq!(s.o2_pct, 0.0);
        let i = ResourceKind::Oxygen.index();
        assert_ne!(s.latches[i], AlarmLatch::default());
        let others = (s.co2_pct, s.battery_wh);
        s.refill_oxygen(50.0);
        assert_abs_diff_eq!(s.o2_pct, 50.0);
        assert_eq!(s.latches[i], AlarmLatch::default());
        assert_eq!((s.co2_pct, s.battery_wh), others, "air and nothing else");
        // The alarms come again on the way down.
        run(&mut s, 1);
        assert_eq!(s.latches[i], AlarmLatch::default(), "half full: quiet");
        run(&mut s, 14);
        assert_ne!(s.latches[i], AlarmLatch::default());
        // Never over a full supply; nonsense does nothing.
        s.refill_oxygen(500.0);
        assert_abs_diff_eq!(s.o2_pct, 100.0);
        s.o2_pct = 30.0;
        for pct in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            s.refill_oxygen(pct);
            assert_abs_diff_eq!(s.o2_pct, 30.0);
        }
    }

    #[test]
    fn validate_rejects_bad_values() {
        let bad = [
            ResourceTuning {
                battery_capacity_wh: 0.0,
                ..t()
            },
            ResourceTuning {
                heater_w: -1.0,
                ..t()
            },
            ResourceTuning {
                o2_use_pct_per_min: f32::NAN,
                ..t()
            },
            ResourceTuning {
                depth_rating_m: f32::INFINITY,
                ..t()
            },
            ResourceTuning {
                co2_baseline_pct: 120.0,
                ..t()
            },
            ResourceTuning {
                // Falling resource with rising thresholds.
                battery_alarms: Thresholds {
                    warning: 10.0,
                    critical: 25.0,
                    ..Thresholds::default()
                },
                ..t()
            },
            ResourceTuning {
                // Rising resource with falling thresholds.
                co2_alarms: Thresholds {
                    warning: 3.0,
                    critical: 2.0,
                    failure: Some(5.0),
                    hysteresis: 0.1,
                },
                ..t()
            },
            ResourceTuning {
                hull_alarms: Thresholds {
                    hysteresis: -1.0,
                    ..t().hull_alarms
                },
                ..t()
            },
        ];
        for tuning in bad {
            assert!(tuning.validate().is_err(), "{tuning:?}");
        }
    }

    // --- battery -----------------------------------------------------------

    #[test]
    fn thruster_draw_scales_with_throttle_squared() {
        let base = ResourceInput {
            switches: SystemSwitches {
                thrusters: true,
                ..off()
            },
            ..Default::default()
        };
        let idle = wh_per_min(&base);
        let draw = |throttle: f32| wh_per_min(&ResourceInput { throttle, ..base }) - idle;
        let full = draw(1.0);
        assert_abs_diff_eq!(full, 2400.0 / 60.0, epsilon = 0.05);
        assert_abs_diff_eq!(draw(0.5), 0.25 * full, epsilon = 0.02);
        assert_abs_diff_eq!(draw(-0.5), 0.25 * full, epsilon = 0.02);
        assert_abs_diff_eq!(draw(0.1), 0.01 * full, epsilon = 0.02);
        // Out-of-range and NaN throttle.
        assert_abs_diff_eq!(draw(3.0), full, epsilon = 0.02);
        assert_abs_diff_eq!(draw(f32::NAN), 0.0, epsilon = 0.02);
        // Idle = hotel + thruster idle.
        assert_abs_diff_eq!(idle, (150.0 + 30.0) / 60.0, epsilon = 0.01);
    }

    #[test]
    fn each_system_draws_its_power() {
        let hotel = wh_per_min(&ResourceInput {
            switches: off(),
            ..Default::default()
        });
        assert_abs_diff_eq!(hotel, 150.0 / 60.0, epsilon = 0.01);
        let with = |switches, manipulator| {
            wh_per_min(&ResourceInput {
                switches,
                manipulator,
                ..Default::default()
            }) - hotel
        };
        let scrubber = with(
            SystemSwitches {
                scrubber: true,
                ..off()
            },
            false,
        );
        let heater = with(
            SystemSwitches {
                heater: true,
                ..off()
            },
            false,
        );
        let arm = with(off(), true);
        assert_abs_diff_eq!(scrubber, 100.0 / 60.0, epsilon = 0.01);
        assert_abs_diff_eq!(heater, 400.0 / 60.0, epsilon = 0.01);
        assert_abs_diff_eq!(arm, 300.0 / 60.0, epsilon = 0.01);
    }

    #[test]
    fn ping_costs_default_to_zero_the_capacitor_pays() {
        let tuning = t();
        for kind in PingKind::ALL {
            assert_eq!(tuning.ping_cost_wh(kind), 0.0, "{kind:?}");
        }
    }

    #[test]
    fn one_shot_costs_pings_pumps_blow_flood() {
        // The per-ping battery costs still work when tuned (pre-P2-17 values).
        let tuning = ResourceTuning {
            ping_tick_wh: 0.5,
            ping_sweep_wh: 2.0,
            ..t()
        };
        let one = |input: ResourceInput| {
            let mut s = ResourceState::new(&tuning);
            let quiet = ResourceInput {
                switches: off(),
                ..Default::default()
            };
            let mut q = s;
            step(&mut q, &quiet, &tuning, DT);
            step(&mut s, &input, &tuning, DT);
            q.battery_wh - s.battery_wh
        };
        let base = ResourceInput {
            switches: off(),
            ..Default::default()
        };
        let ping = |tick, sweep| {
            one(ResourceInput {
                pings: PingCounts { tick, sweep },
                ..base
            })
        };
        assert_abs_diff_eq!(ping(1, 0), 0.5, epsilon = 1e-3);
        assert_abs_diff_eq!(ping(0, 1), 2.0, epsilon = 1e-3);
        assert_abs_diff_eq!(ping(2, 1), 3.0, epsilon = 1e-3);
        let blow = one(ResourceInput { blow: true, ..base });
        let flood = one(ResourceInput {
            flood: true,
            ..base
        });
        assert_abs_diff_eq!(blow, 15.0, epsilon = 1e-3);
        assert_abs_diff_eq!(flood, 1.0, epsilon = 1e-3);
        // Pumps by fill moved, either direction.
        let pump = one(ResourceInput {
            pumped_fill: -0.1,
            ..base
        });
        assert_abs_diff_eq!(pump, 0.2, epsilon = 1e-3);
        assert_eq!(tuning.ping_wh(&PingCounts::default()), 0.0);
        // By `PingKind`.
        assert_eq!(tuning.ping_cost_wh(PingKind::Tick), 0.5);
        assert_eq!(tuning.ping_cost_wh(PingKind::Sweep), 2.0);
        let fired: PingCounts = [PingKind::Sweep, PingKind::Tick, PingKind::Sweep]
            .into_iter()
            .collect();
        assert_eq!(fired, PingCounts { tick: 1, sweep: 2 });
        assert_eq!(fired.count(PingKind::Sweep), 2);
        assert_abs_diff_eq!(tuning.ping_wh(&fired), 4.5);
    }

    #[test]
    fn draw_wh_takes_what_is_there() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        assert_eq!(s.draw_wh(100.0), 100.0);
        assert_eq!(s.battery_wh, 1400.0);
        assert_eq!(s.draw_wh(-5.0), 0.0);
        assert_eq!(s.draw_wh(f64::NAN), 0.0);
        assert_eq!(s.draw_wh(f64::INFINITY), 0.0);
        assert_eq!(s.draw_wh(5000.0), 1400.0);
        assert!(s.battery_flat());
        assert_eq!(s.draw_wh(1.0), 0.0);
        // The alarm comes with the next step, once.
        let ev = step(&mut s, &ResourceInput::default(), &tuning, DT);
        assert!(ev.contains(&ResourceEvent::BATTERY_FLAT), "{ev:?}");
        let ev = run(&mut s, &ResourceInput::default(), &tuning, 5.0);
        assert!(ev.is_empty(), "{ev:?}");
    }

    #[test]
    fn flat_battery_stops_every_system() {
        let tuning = ResourceTuning {
            battery_capacity_wh: 1.0,
            ..t()
        };
        let mut s = ResourceState::new(&tuning);
        let input = ResourceInput {
            throttle: 1.0,
            ..Default::default()
        };
        // ~3.2 kW drains 1 Wh in ~1.1 s.
        let ev = run(&mut s, &input, &tuning, 3.0);
        assert!(s.battery_flat());
        assert_eq!(s.battery_wh, 0.0);
        let flats = ev
            .iter()
            .filter(|e| **e == ResourceEvent::BATTERY_FLAT)
            .count();
        assert_eq!(flats, 1, "{ev:?}");
        assert_eq!(s.power_w, 0.0);
        assert_eq!(s.powered_switches(SystemSwitches::default()), off());
        // Unpowered: CO2 rises with the scrubber switched on, the cabin cools
        // with the heater switched on.
        let (co2, temp) = (s.co2_pct, s.temp_c);
        let ev = run(&mut s, &input, &tuning, 60.0);
        assert!(s.co2_pct > co2 + 0.7, "{} -> {}", co2, s.co2_pct);
        assert!(s.temp_c < temp - 1.0, "{} -> {}", temp, s.temp_c);
        assert!(!ev.contains(&ResourceEvent::BATTERY_FLAT));
        // A recharge powers things again but does not re-arm the failure.
        s.battery_wh = 1.0;
        assert_eq!(
            s.powered_switches(SystemSwitches::default()),
            SystemSwitches::default()
        );
        let ev = run(&mut s, &input, &tuning, 3.0);
        assert!(s.battery_flat());
        assert!(!ev.contains(&ResourceEvent::BATTERY_FLAT), "{ev:?}");
    }

    #[test]
    fn partially_powered_step_drains_to_exactly_zero() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        s.battery_wh = 1e-4;
        s.co2_pct = 3.0;
        let ev = step(&mut s, &ResourceInput::default(), &tuning, DT);
        assert_eq!(s.battery_wh, 0.0);
        assert!(ev.contains(&ResourceEvent::BATTERY_FLAT));
        // The scrubber ran for a small part of the step only: CO2 rose, but
        // less than with the scrubber off.
        let unscrubbed = 3.0 + 0.8 / 60.0 * f64::from(DT);
        assert!(
            s.co2_pct > 3.0 && s.co2_pct < unscrubbed,
            "{} vs {unscrubbed}",
            s.co2_pct
        );
    }

    // --- air ---------------------------------------------------------------

    #[test]
    fn oxygen_falls_whatever_runs() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        run(&mut s, &ResourceInput::default(), &tuning, 120.0);
        assert_abs_diff_eq!(s.o2_pct, 90.0, epsilon = 1e-3);
        let mut dark = ResourceState::new(&tuning);
        let input = ResourceInput {
            switches: off(),
            ..Default::default()
        };
        run(&mut dark, &input, &tuning, 120.0);
        assert_eq!(dark.o2_pct, s.o2_pct);
    }

    #[test]
    fn a_minute_dark_needs_two_minutes_of_powered_recovery() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        let no_scrub = ResourceInput {
            switches: SystemSwitches {
                scrubber: false,
                ..Default::default()
            },
            ..Default::default()
        };
        run(&mut s, &no_scrub, &tuning, 60.0);
        assert_abs_diff_eq!(s.co2_pct, 1.3, epsilon = 2e-3);
        run(&mut s, &ResourceInput::default(), &tuning, 60.0);
        assert_abs_diff_eq!(s.co2_pct, 0.9, epsilon = 2e-3);
        run(&mut s, &ResourceInput::default(), &tuning, 60.0);
        assert_abs_diff_eq!(s.co2_pct, 0.5, epsilon = 2e-3);
        assert_abs_diff_eq!(s.o2_pct, 85.0, epsilon = 2e-3);
        run(&mut s, &ResourceInput::default(), &tuning, 60.0);
        assert_eq!(s.co2_pct, f64::from(tuning.co2_baseline_pct));
    }

    /// Review B4 / Q284: about 5.6 minutes of scrubber-off margin from the
    /// baseline. Asserted: failure between 5 and 7 minutes after switching
    /// the scrubber off, warning and critical before it, each once.
    #[test]
    fn scrubber_off_margin_is_under_six_minutes() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        // Some ordinary diving first, scrubber on.
        let cruise = ResourceInput {
            throttle: 0.5,
            depth_m: 3050.0,
            ..Default::default()
        };
        run(&mut s, &cruise, &tuning, 240.0);
        assert_abs_diff_eq!(s.co2_pct, 0.5, epsilon = 2e-3);
        // Measure from a fresh cabin (the 20-minute O2 clock would otherwise
        // warn first, Q284).
        s.co2_pct = f64::from(tuning.co2_baseline_pct);
        s.o2_pct = 100.0;
        // Thermocline drop: scrubber and thrusters off, heater on.
        let dark = ResourceInput {
            switches: SystemSwitches {
                scrubber: false,
                heater: true,
                thrusters: false,
            },
            depth_m: 3050.0,
            ..Default::default()
        };
        let mut first = std::collections::BTreeMap::new();
        let mut counts = std::collections::BTreeMap::new();
        for tick in 1..=(10 * 60 * TICKS_PER_S) {
            for e in step(&mut s, &dark, &tuning, DT) {
                assert_eq!(e.kind, ResourceKind::Co2, "only CO2 alarms: {e:?}");
                first
                    .entry(e.severity)
                    .or_insert(tick as f32 / TICKS_PER_S as f32 / 60.0);
                *counts.entry(e.severity).or_insert(0) += 1;
            }
        }
        let warn = first[&Severity::Warning];
        let crit = first[&Severity::Critical];
        let fail = first[&Severity::Failure];
        assert!((1.5..=2.5).contains(&warn), "warning at {warn} min");
        assert!((3.5..=4.5).contains(&crit), "critical at {crit} min");
        assert!((5.0..=7.0).contains(&fail), "failure at {fail} min");
        assert_abs_diff_eq!(fail, 5.625, epsilon = 0.01);
        assert!(counts.values().all(|c| *c == 1), "{counts:?}");
    }

    // --- temperature ---------------------------------------------------------

    #[test]
    fn heater_holds_the_setpoint_and_the_cabin_cools_without_it() {
        let tuning = t();
        let motion = MotionTuning::default();
        let mut s = ResourceState::new(&tuning);
        assert_eq!(s.cold_factor(&motion), 1.0);
        run(&mut s, &ResourceInput::default(), &tuning, 600.0);
        assert_eq!(s.temp_c, f64::from(tuning.heater_setpoint_c));

        let cold = ResourceInput {
            switches: SystemSwitches {
                heater: false,
                ..Default::default()
            },
            ..Default::default()
        };
        // T = 2 + 12·exp(−t/300): 10 °C after ≈ 122 s.
        run(&mut s, &cold, &tuning, 122.0);
        assert_abs_diff_eq!(s.temp_c, 10.0, epsilon = 0.05);
        assert_abs_diff_eq!(s.cold_factor(&motion), 1.0, epsilon = 0.01);
        let ev: Vec<_> = run(&mut s, &cold, &tuning, 3000.0)
            .into_iter()
            .filter(|e| e.kind == ResourceKind::Temperature)
            .collect();
        assert_abs_diff_eq!(s.temp_c, 2.0, epsilon = 0.01);
        assert_abs_diff_eq!(
            s.cold_factor(&motion),
            motion.cold_min_factor,
            epsilon = 0.01
        );
        assert_eq!(
            ev,
            vec![
                ResourceEvent {
                    kind: ResourceKind::Temperature,
                    severity: Severity::Warning
                },
                ResourceEvent {
                    kind: ResourceKind::Temperature,
                    severity: Severity::Critical
                },
            ]
        );
        // A colder thermocline layer pulls it lower.
        let deep = ResourceInput {
            water_temp_c: Some(1.0),
            ..cold
        };
        run(&mut s, &deep, &tuning, 3000.0);
        assert_abs_diff_eq!(s.temp_c, 1.0, epsilon = 0.01);
        // Heater on: back to the setpoint within ≈ 2.5 min, warm response.
        run(&mut s, &ResourceInput::default(), &tuning, 200.0);
        assert_eq!(s.temp_c, f64::from(tuning.heater_setpoint_c));
        assert_eq!(s.cold_factor(&motion), 1.0);
        assert_eq!(s.latch(ResourceKind::Temperature), AlarmLatch::default());
    }

    #[test]
    fn heater_cools_an_overheated_cabin_to_the_setpoint() {
        let tuning = t();
        let mut s = ResourceState {
            temp_c: 25.0,
            ..ResourceState::new(&tuning)
        };
        run(&mut s, &ResourceInput::default(), &tuning, 600.0);
        assert_eq!(s.temp_c, f64::from(tuning.heater_setpoint_c));
    }

    // --- hull ----------------------------------------------------------------

    #[test]
    fn impact_damage_has_a_threshold_and_grows_with_v_squared() {
        let tuning = t();
        let motion = MotionTuning::default();
        // At or below the threshold (0.9 m/s, above the crawl) there is no damage.
        assert_eq!(tuning.impact_damage(0.9), 0.0);
        assert_eq!(tuning.impact_damage(0.86), 0.0);
        assert_eq!(tuning.impact_damage(0.3), 0.0);
        assert_eq!(tuning.impact_damage(f32::NAN), 0.0);
        // A full-speed ram: 10–20 %.
        let ram = tuning.impact_damage(motion.top_speed());
        assert!((10.0..=20.0).contains(&ram), "{ram}");
        assert_abs_diff_eq!(ram, 13.104, epsilon = 1e-3);
        // ∝ v² above the threshold.
        assert_abs_diff_eq!(
            tuning.impact_damage(2.0),
            1.6 * (4.0 - 0.81),
            epsilon = 1e-4
        );
        // Through step.
        let mut s = ResourceState::new(&tuning);
        let ev = step(
            &mut s,
            &ResourceInput {
                impact_speed: Some(motion.top_speed()),
                ..Default::default()
            },
            &tuning,
            DT,
        );
        assert_abs_diff_eq!(s.hull_pct, 86.896, epsilon = 1e-3);
        assert!(ev.is_empty());
    }

    #[test]
    fn rams_at_full_speed_through_the_motion_model() {
        // A wall 100 m ahead (top speed by then); full throttle into it, then
        // the same at a silent-running crawl.
        struct Wall;
        impl DensityField for Wall {
            fn density(&self, p: TrenchPos) -> f32 {
                ((p.y - 100.0) + 0.5).clamp(0.0, 1.0)
            }
            fn gradient(&self, p: TrenchPos) -> Vec3 {
                if (p.y - 100.0).abs() < 0.5 {
                    Vec3::Y
                } else {
                    Vec3::ZERO
                }
            }
        }
        let motion = MotionTuning::default();
        let tuning = t();
        for (throttle, silent, lo, hi) in [(1.0, false, 10.0, 20.0), (1.0, true, 0.0, 2.0)] {
            let mut v = VesselState::new(TrenchPos::new(0.0, 0.0, 3050.0), 0.0, &motion);
            let mut r = ResourceState::new(&tuning);
            let input = MotionInput {
                throttle,
                silent_running: silent,
                ..Default::default()
            };
            let mut hit = false;
            for _ in 0..(120 * TICKS_PER_S) {
                let ev = motion::step(&mut v, &input, &Wall, &motion, DT);
                hit |= ev.impact.is_some();
                let ri = ResourceInput::from_motion(&v, &ev, SystemSwitches::default());
                step(&mut r, &ri, &tuning, DT);
            }
            assert!(hit, "never reached the wall");
            let damage = 100.0 - r.hull_pct;
            assert!(
                (lo..=hi).contains(&damage),
                "throttle {throttle} silent {silent}: {damage} %"
            );
            eprintln!("throttle {throttle} silent {silent}: hull damage {damage:.2} %");
        }
    }

    #[test]
    fn depth_stress_rate_beyond_the_rating() {
        let tuning = t();
        assert_eq!(tuning.over_depth(3100.0), 0.0);
        assert_eq!(tuning.over_depth(3150.0), 0.0);
        assert_eq!(tuning.over_depth(f32::NAN), 0.0);
        assert_eq!(tuning.depth_stress_rate(3000.0), 0.0);
        let r50 = tuning.depth_stress_rate(3200.0);
        assert_abs_diff_eq!(r50, 5.0 * 50.0 / 3150.0, epsilon = 1e-6);
        // Linear in the over-depth.
        assert_abs_diff_eq!(tuning.depth_stress_rate(3250.0), 2.0 * r50, epsilon = 1e-6);
        // ≈ 4.8 % per minute at 50 m over, through step.
        let mut s = ResourceState::new(&tuning);
        let input = ResourceInput {
            depth_m: 3200.0,
            ..Default::default()
        };
        run(&mut s, &input, &tuning, 60.0);
        assert_abs_diff_eq!(100.0 - s.hull_pct, 4.76, epsilon = 0.01);
        assert!(s.readout(&tuning, 3200.0).over_depth);
        assert!(!s.readout(&tuning, 3100.0).over_depth);
        // Above the rating: no stress.
        let mut s = ResourceState::new(&tuning);
        run(
            &mut s,
            &ResourceInput {
                depth_m: 3149.0,
                ..Default::default()
            },
            &tuning,
            60.0,
        );
        assert_eq!(s.hull_pct, 100.0);
    }

    #[test]
    fn hull_failure_fires_once() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        let ram = ResourceInput {
            impact_speed: Some(3.0),
            ..Default::default()
        };
        let mut ev = Vec::new();
        for _ in 0..10 {
            ev.extend(step(&mut s, &ram, &tuning, DT));
        }
        assert_eq!(s.hull_pct, 0.0);
        let hull = |sev| ResourceEvent {
            kind: ResourceKind::Hull,
            severity: sev,
        };
        assert_eq!(
            ev,
            vec![
                hull(Severity::Warning),
                hull(Severity::Critical),
                hull(Severity::Failure)
            ]
        );
        // Repaired (patch kit) and wrecked again: warning and critical
        // re-arm, failure does not.
        s.hull_pct = 100.0;
        run(&mut s, &ResourceInput::default(), &tuning, 0.1);
        let mut ev = Vec::new();
        for _ in 0..10 {
            ev.extend(step(&mut s, &ram, &tuning, DT));
        }
        assert_eq!(ev, vec![hull(Severity::Warning), hull(Severity::Critical)]);
        assert_eq!(
            s.active_alarms(),
            vec![ActiveAlarm {
                kind: ResourceKind::Hull,
                severity: Severity::Failure
            }]
        );
    }

    #[test]
    fn several_levels_in_one_step_fire_in_rising_severity() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        s.o2_pct = 1e-5;
        s.co2_pct = 9.0;
        let ev = step(&mut s, &ResourceInput::default(), &tuning, DT);
        let sev = [Severity::Warning, Severity::Critical, Severity::Failure];
        let want: Vec<_> = [ResourceKind::Oxygen, ResourceKind::Co2]
            .into_iter()
            .flat_map(|kind| sev.map(|severity| ResourceEvent { kind, severity }))
            .collect();
        assert_eq!(ev, want);
    }

    // --- alarms ----------------------------------------------------------------

    #[test]
    fn alarms_are_edge_triggered_with_hysteresis() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        let warn = ResourceEvent {
            kind: ResourceKind::Co2,
            severity: Severity::Warning,
        };
        let crossings = |s: &mut ResourceState, v: f32| {
            s.co2_pct = f64::from(v);
            // A zero-production tuning so the reading stays where it is put.
            let still = ResourceTuning {
                co2_production_pct_per_min: 0.0,
                o2_use_pct_per_min: 0.0,
                ..t()
            };
            let input = ResourceInput {
                switches: SystemSwitches {
                    scrubber: false,
                    ..Default::default()
                },
                ..Default::default()
            };
            step(s, &input, &still, DT)
        };
        // Reaching the threshold fires once.
        assert_eq!(crossings(&mut s, 2.0), vec![warn]);
        assert!(crossings(&mut s, 2.1).is_empty());
        // Wobbling inside the band (2.0 − 0.25 ..) never re-fires.
        for v in [1.9, 2.05, 1.8, 2.3, 1.76, 2.0] {
            assert!(crossings(&mut s, v).is_empty(), "{v}");
            assert_eq!(
                s.active_alarms(),
                vec![ActiveAlarm {
                    kind: ResourceKind::Co2,
                    severity: Severity::Warning
                }]
            );
        }
        // Exactly at the band edge is not yet recovered.
        assert!(crossings(&mut s, 1.75).is_empty());
        assert!(s.latch(ResourceKind::Co2).warning);
        // Past it: re-armed, the alarm clears ...
        assert!(crossings(&mut s, 1.7).is_empty());
        assert!(s.active_alarms().is_empty());
        // ... and fires again on the next crossing.
        assert_eq!(crossings(&mut s, 2.2), vec![warn]);
        // Critical on top shows as the active level; dropping back below
        // critical's band leaves the warning showing.
        let crit = ResourceEvent {
            severity: Severity::Critical,
            ..warn
        };
        assert_eq!(crossings(&mut s, 3.6), vec![crit]);
        assert_eq!(s.active_alarms()[0].severity, Severity::Critical);
        assert!(crossings(&mut s, 3.0).is_empty());
        assert_eq!(s.active_alarms()[0].severity, Severity::Warning);
    }

    #[test]
    fn falling_resources_rearm_above_the_band() {
        let tuning = t();
        let mut s = ResourceState::new(&tuning);
        let at = |s: &mut ResourceState, pct: f32| {
            s.battery_wh = f64::from(pct / 100.0 * tuning.battery_capacity_wh);
            let still = ResourceTuning {
                hotel_w: 0.0,
                ..t()
            };
            step(
                s,
                &ResourceInput {
                    switches: off(),
                    ..Default::default()
                },
                &still,
                DT,
            )
        };
        let warn = ResourceEvent {
            kind: ResourceKind::Battery,
            severity: Severity::Warning,
        };
        assert_eq!(at(&mut s, 24.0), vec![warn]);
        assert!(at(&mut s, 26.5).is_empty()); // inside 25 + 2
        assert!(at(&mut s, 24.0).is_empty());
        assert!(at(&mut s, 27.5).is_empty()); // re-armed
        assert_eq!(at(&mut s, 25.0), vec![warn]);
    }

    // --- the B4 budget ---------------------------------------------------------

    /// Review B4: a scripted 20-minute dive with a realistic mix of throttle,
    /// trim changes (pumps), blow/flood, pings and the manipulator, scrubber
    /// and heater on, coupled to the motion model. It must end
    /// "comfortable": no alarm at all, every resource well above critical.
    ///
    /// Since P2-17 the pings are paid by the sonar capacitor recharging from
    /// the battery (per-ping costs are 0), in the bridge's order: motion,
    /// capacitor, resources. The schedule is chosen so the capacitor accepts
    /// every ping (asserted).
    #[test]
    fn scripted_twelve_minute_dive_is_comfortable() {
        use crate::noise::PingFired;
        use crate::sonar::{self, SonarState, SonarTuning};
        use pinger_core::Seed;
        let motion = MotionTuning::default();
        let tuning = t();
        let sonar_tuning = SonarTuning::default();
        let mut cap = SonarState::new(Seed(1), &sonar_tuning);
        let mut sonar_wh = 0.0;
        let mut v = VesselState::new(TrenchPos::new(0.0, 0.0, 3040.0), 0.0, &motion);
        let mut r = ResourceState::new(&tuning);
        let switches = SystemSwitches::default();
        let mut events = Vec::new();
        let mut pings = PingCounts::default();
        let mut depth = (f32::INFINITY, f32::NEG_INFINITY);
        let total = 12 * 60 * TICKS_PER_S;
        for tick in 0..total {
            let sec = tick / TICKS_PER_S;
            let sub = tick % TICKS_PER_S;
            // A 2-minute cycle: cruise, sprint, creep, hover.
            let c = sec % 120;
            let (throttle, silent) = match c {
                0..40 => (0.5, false),
                40..60 => (1.0, false),
                60..90 => (1.0, true),
                _ => (0.0, false),
            };
            // Depth changes: down 20 s, hold, up 20 s, hold (every lever
            // change runs the pumps).
            let trim = match c {
                0..20 => TrimState::Negative,
                60..80 => TrimState::Positive,
                _ => TrimState::Neutral,
            };
            let on_second = sub == 0;
            let input = MotionInput {
                throttle,
                yaw: if (100..105).contains(&c) { 1.0 } else { 0.0 },
                trim,
                silent_running: silent,
                blow: on_second && sec == 700,
                flood: on_second && sec == 400,
                thrusters: r.powered_switches(switches).thrusters,
                cold_factor: r.cold_factor(&motion),
                ..Default::default()
            };
            let ev = motion::step(&mut v, &input, &OpenWater, &motion, DT);
            depth.0 = depth.0.min(v.pos.z);
            depth.1 = depth.1.max(v.pos.z);
            let mut ri = ResourceInput::from_motion(&v, &ev, switches);
            // Pings: a Tick every 10 s, a Sweep every 30 s (the capacitor is
            // ready for each).
            let mut want = Vec::new();
            if on_second {
                if sec % 10 == 5 {
                    want.push(PingFired::ahead(PingKind::Tick));
                }
                if sec % 30 == 15 {
                    want.push(PingFired::ahead(PingKind::Sweep));
                }
            }
            let out = sonar::step(&mut cap, &mut r, &want, silent, &sonar_tuning, DT);
            assert!(out.refused.is_empty(), "refused at {sec} s: {out:?}");
            sonar_wh += out.drawn_wh;
            ri.pings = out.fired.iter().map(|p| p.kind).collect();
            pings.tick += ri.pings.tick;
            pings.sweep += ri.pings.sweep;
            // Thirty seconds of manipulator work.
            ri.manipulator = (600..630).contains(&sec);
            events.extend(step(&mut r, &ri, &tuning, DT));
        }
        assert_eq!(
            pings,
            PingCounts {
                tick: 72,
                sweep: 24
            }
        );
        assert!(events.is_empty(), "{events:?}");
        let out = r.readout(&tuning, v.pos.z);
        assert!(out.alarms.is_empty());
        for kind in ResourceKind::ALL {
            let th = tuning.thresholds(kind);
            let value = r.reading(kind, &tuning);
            let above = if kind.rises_when_bad() {
                value < f64::from(th.critical)
            } else {
                value > f64::from(th.critical)
            };
            assert!(above, "{kind:?} {value} not comfortable");
        }
        // The capacitor paid for every ping: 72 · 0.15 + 24 · 0.4
        // = 20.4 charges · 6 Wh = 122.4 Wh (the last Tick's refill may still be
        // running at the end).
        let charges = 72.0 * 0.15 + 24.0 * 0.4;
        let wh = charges * f64::from(sonar_tuning.battery_wh_per_charge);
        assert!(
            (wh - 0.15 * 6.0 - 1e-6..=wh + 1e-6).contains(&sonar_wh),
            "{sonar_wh} Wh vs {wh}"
        );
        // The documented budget (Q284): ≈ 71 % battery, 40 % O2 (the warning
        // is at 30 %, two minutes on), CO2 held at the 0.5 % baseline.
        assert!(
            (64.0..=78.0).contains(&out.battery_pct),
            "{}",
            out.battery_pct
        );
        assert_abs_diff_eq!(out.o2_pct, 40.0, epsilon = 0.01);
        assert_abs_diff_eq!(out.co2_pct, 0.5, epsilon = 0.01);
        assert_eq!(out.temp_c, tuning.heater_setpoint_c);
        assert_eq!(out.hull_pct, 100.0);
        // It stayed above the depth rating (no hull stress) but did move.
        assert!(depth.1 < tuning.depth_rating_m, "{depth:?}");
        assert!(depth.1 - depth.0 > 10.0, "{depth:?}");
        eprintln!("12 min dive ends at {out:?}, depths {depth:?}");
    }

    // --- determinism, serde, properties -----------------------------------------

    fn any_input() -> impl Strategy<Value = ResourceInput> {
        (
            (any::<bool>(), any::<bool>(), any::<bool>()),
            prop_oneof![-2.0f32..2.0, Just(f32::NAN)],
            prop_oneof![-0.2f32..0.2, Just(f32::NAN)],
            (any::<bool>(), any::<bool>(), any::<bool>()),
            (0u32..3, 0u32..3),
            prop::option::of(prop_oneof![0.0f32..6.0, Just(f32::NAN)]),
            prop_oneof![2900.0f32..3600.0, Just(f32::NAN)],
            prop::option::of(prop_oneof![-2.0f32..20.0, Just(f32::NAN)]),
        )
            .prop_map(
                |(
                    (scrubber, heater, thrusters),
                    throttle,
                    pumped_fill,
                    (blow, flood, manipulator),
                    (tick, sweep),
                    impact_speed,
                    depth_m,
                    water_temp_c,
                )| ResourceInput {
                    switches: SystemSwitches {
                        scrubber,
                        heater,
                        thrusters,
                    },
                    throttle,
                    pumped_fill,
                    blow,
                    flood,
                    pings: PingCounts { tick, sweep },
                    manipulator,
                    impact_speed,
                    depth_m,
                    water_temp_c,
                },
            )
    }

    fn checksum(s: &ResourceState) -> u64 {
        let mut h = StableHasher::new();
        s.hash_into(&mut h);
        h.finish()
    }

    #[test]
    fn deterministic_for_the_same_inputs() {
        let tuning = ResourceTuning {
            battery_capacity_wh: 40.0,
            ..t()
        };
        let mut runner = proptest::test_runner::TestRunner::deterministic();
        let inputs: Vec<ResourceInput> = (0..200)
            .map(|_| any_input().new_tree(&mut runner).expect("tree").current())
            .collect();
        let play = || {
            let mut s = ResourceState::new(&tuning);
            let mut ev = Vec::new();
            for (i, input) in inputs.iter().cycle().take(20_000).enumerate() {
                let dt = if i % 7 == 0 { 0.05 } else { DT };
                ev.extend(step(&mut s, input, &tuning, dt));
            }
            (s, ev)
        };
        let (a, ea) = play();
        let (b, eb) = play();
        assert_eq!(checksum(&a), checksum(&b));
        assert_eq!(ea, eb);
        assert!(!ea.is_empty(), "the script should trip some alarms");
        // The checksum sees every field.
        let mut c = a;
        c.latches[4].critical = !c.latches[4].critical;
        assert_ne!(checksum(&a), checksum(&c));
    }

    #[test]
    fn bad_dt_changes_nothing() {
        let tuning = t();
        let s0 = ResourceState::new(&tuning);
        for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let mut s = s0;
            assert!(step(&mut s, &ResourceInput::default(), &tuning, dt).is_empty());
            assert_eq!(s, s0);
        }
    }

    #[test]
    fn serde_round_trips() {
        let tuning = t();
        let text = ron::to_string(&tuning).expect("serialise");
        let back: ResourceTuning = ron::from_str(&text).expect("parse");
        assert_eq!(back, tuning);
        let partial: ResourceTuning =
            ron::from_str("(depth_rating_m: 4000.0, co2_alarms: (failure: None))").expect("parse");
        assert_eq!(partial.depth_rating_m, 4000.0);
        assert_eq!(partial.co2_alarms.failure, None);
        assert_eq!(partial.hotel_w, tuning.hotel_w);

        let mut s = ResourceState::new(&tuning);
        run(
            &mut s,
            &ResourceInput {
                throttle: 0.7,
                impact_speed: Some(2.5),
                depth_m: 3300.0,
                ..Default::default()
            },
            &tuning,
            10.0,
        );
        let text = ron::to_string(&s).expect("serialise");
        let back: ResourceState = ron::from_str(&text).expect("parse");
        assert_eq!(back, s);
        assert_eq!(checksum(&back), checksum(&s));

        let out = s.readout(&tuning, 3300.0);
        assert!(!out.alarms.is_empty());
        let text = ron::to_string(&out).expect("serialise");
        let back: ResourceReadout = ron::from_str(&text).expect("parse");
        assert_eq!(back, out);

        let input = ResourceInput {
            pings: PingCounts { tick: 1, sweep: 2 },
            water_temp_c: Some(1.5),
            ..Default::default()
        };
        let back: ResourceInput =
            ron::from_str(&ron::to_string(&input).expect("serialise")).expect("parse");
        assert_eq!(back, input);
        let ev = ResourceEvent::BATTERY_FLAT;
        let back: ResourceEvent =
            ron::from_str(&ron::to_string(&ev).expect("serialise")).expect("parse");
        assert_eq!(back, ev);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn values_stay_finite_and_in_range(
            inputs in prop::collection::vec(any_input(), 1..60),
            dt in prop_oneof![Just(DT), 1e-4f32..2.0],
            repeat in 1usize..200,
            capacity in 1.0f32..3000.0,
        ) {
            let tuning = ResourceTuning { battery_capacity_wh: capacity, ..t() };
            let mut s = ResourceState::new(&tuning);
            let mut failures = std::collections::BTreeMap::new();
            for input in inputs.iter().cycle().take(inputs.len() * repeat) {
                for e in step(&mut s, input, &tuning, dt) {
                    if e.severity == Severity::Failure {
                        *failures.entry(e.kind).or_insert(0) += 1;
                    }
                }
                for v in [s.battery_wh, s.o2_pct, s.co2_pct, s.temp_c, s.hull_pct, s.power_w] {
                    prop_assert!(v.is_finite(), "{s:?}");
                }
                prop_assert!((0.0..=f64::from(capacity)).contains(&s.battery_wh));
                prop_assert!((0.0..=100.0).contains(&s.o2_pct));
                prop_assert!((0.0..=100.0).contains(&s.co2_pct));
                prop_assert!((0.0..=100.0).contains(&s.hull_pct));
                prop_assert!(s.power_w >= 0.0);
                // Temperature stays between the coldest water and the warmest
                // of setpoint and start.
                prop_assert!((-2.0..=20.0).contains(&s.temp_c), "{}", s.temp_c);
                let c = s.cold_factor(&MotionTuning::default());
                prop_assert!(c > 0.0 && c <= 1.0);
            }
            prop_assert!(failures.values().all(|n| *n == 1), "{failures:?}");
        }
    }
}

//! The cockpit gauges (P2-12), as data: [`HudState`].
//!
//! Everything the cockpit instruments show the pilot, at the precision the
//! gauges show it, and nothing else (ADR 0008 R3, fair channel). The HUD
//! ([`crate::hud`]) only draws this; agents get it serialised in their
//! observation (P2-14).
//!
//! # What is in it, and at what precision
//!
//! | Gauge | Field | Precision |
//! |---|---|---|
//! | Depth gauge | `depth_m` | 0.1 m |
//! | Depth rating (the hull's placard) | `depth_rating_m` | 1 m |
//! | Compass | `heading_deg` | 1° (`0..=359`) |
//! | Speed log (along the heading, astern negative) | `speed_mps` | 0.1 m/s |
//! | Engine telegraph (effective throttle) | `throttle_pct` | 1 % |
//! | Cavitation and silent-running lamps | `cavitating`, `silent_running` | on/off |
//! | Trim lever and pump lamp | `trim`, `pumps` | state |
//! | Battery, O2, hull | `battery_pct`, `o2_pct`, `hull_pct` | 1 % |
//! | Ammeter | `power_w` | 10 W |
//! | CO2 and cabin thermometer | `co2_pct`, `cabin_temp_c` | 0.1 % / 0.1 °C |
//! | System switch lamps | `systems` | off / on / no power |
//! | Alarm panel | `warnings` | kind + severity |
//! | Impact lamp | `impact` | side + scrape/damaging, for `impact_window_s` |
//! | Sonar capacitor gauge (P2-17) | `sonar` | lit segments + ready lamps |
//! | Clatter charge rack (P3-07) | `decoys` | charges left |
//! | Cargo panel (P6-02) | `cargo` | recorders aboard / contract, the arm's lamp and whole-percent progress, "recorder in reach", at the buoy, docking progress |
//!
//! Values are rounded to that precision here, so an observation carries no
//! more than the gauge shows. Warnings come from the resource model's latched
//! alarms (P2-06 thresholds and hysteresis), not from the rounded values, so
//! they appear on exactly the tick the alarm fires.
//!
//! Hidden state never appears: no position, velocity vector, ballast fill,
//! neutral trim, contact point or wall normal, and no exact capacitor charge
//! or recharge rate (the serialised keys are tested).
//!
//! The sonar gauge (P2-17) is `Some` in a dive: `segments` and `lit` from the
//! capacitor's lagging, quantised gauge and a ready lamp per ping kind that
//! lights only when the lit segments cover its cost, so a lit lamp means the
//! ping will fire ([`pinger_vessel::sonar`]).
//!
//! # Update
//! `FixedUpdate`, in a dive, after the vessel step and the impact perception
//! ([`PerceptionSystems::Hud`](super::PerceptionSystems::Hud)). Derived from
//! hashed state (the [`Vessel`], this tick's commands), so it adds nothing to
//! the checksum.

use bevy::prelude::*;
use pinger_agent_protocol::TrimSetting;
use pinger_core::PingKind;
use pinger_vessel::{ResourceKind, ResourceTuning, Severity, SonarTuning, SystemSwitches};
use serde::{Deserialize, Serialize};

use super::impact::{ImpactObservation, ImpactSeverity, ImpactSide};
use crate::command::CurrentCommands;
use crate::hud::HudTuning;
use crate::sim::SimTick;
use crate::tuning::Tuned;
use crate::vessel::Vessel;

/// The trim lever's position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudTrim {
    /// Lighter than water: rises.
    Positive,
    /// Holds depth.
    #[default]
    Neutral,
    /// Heavier than water: sinks.
    Negative,
}

impl From<TrimSetting> for HudTrim {
    fn from(t: TrimSetting) -> Self {
        match t {
            TrimSetting::Positive => Self::Positive,
            TrimSetting::Neutral => Self::Neutral,
            TrimSetting::Negative => Self::Negative,
        }
    }
}

/// The ballast pump lamp: whether the (loud) pumps ran in the last step, and
/// which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PumpActivity {
    /// The pumps are quiet.
    #[default]
    Idle,
    /// Taking on water (getting heavier).
    Filling,
    /// Pumping water out (getting lighter).
    Emptying,
}

/// A system switch lamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchLamp {
    /// Switched off.
    Off,
    /// Switched on and running.
    #[default]
    On,
    /// Switched on, but the battery is flat: not running.
    NoPower,
}

impl SwitchLamp {
    fn of(switched: bool, powered: bool) -> Self {
        match (switched, powered) {
            (false, _) => Self::Off,
            (true, true) => Self::On,
            (true, false) => Self::NoPower,
        }
    }
}

/// The system switch panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HudSystems {
    /// CO2 scrubber.
    pub scrubber: SwitchLamp,
    /// Cabin heater.
    pub heater: SwitchLamp,
    /// Thrusters.
    pub thrusters: SwitchLamp,
}

/// What an alarm is about.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum WarningKind {
    /// Battery charge (failure: flat).
    #[default]
    Battery,
    /// Oxygen supply.
    Oxygen,
    /// Cabin CO2.
    Co2,
    /// Hull integrity.
    Hull,
    /// Cabin temperature.
    Temperature,
    /// Deeper than the hull's rating: the hull is being crushed.
    OverDepth,
    /// The sonar is knocked out: pings are refused.
    SonarFault,
    /// The thrusters are knocked out: no thrust or yaw.
    ThrusterFault,
    /// The CO₂ scrubber is knocked out: no CO₂ removal.
    ScrubberFault,
}

impl From<ResourceKind> for WarningKind {
    fn from(k: ResourceKind) -> Self {
        match k {
            ResourceKind::Battery => Self::Battery,
            ResourceKind::Oxygen => Self::Oxygen,
            ResourceKind::Co2 => Self::Co2,
            ResourceKind::Hull => Self::Hull,
            ResourceKind::Temperature => Self::Temperature,
        }
    }
}

/// One lit alarm. Severity colours: warning amber, critical and failure red.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudWarning {
    /// What it is about.
    pub kind: WarningKind,
    /// How bad (`warning < critical < failure`).
    pub severity: Severity,
}

/// The impact lamp: a hull impact felt within the last `impact_window_s`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudImpact {
    /// Which side of the hull hit.
    pub side: ImpactSide,
    /// Whether it hurt.
    pub severity: ImpactSeverity,
}

/// The ready lamps of the sonar capacitor gauge, one per ping kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SonarReady {
    /// Enough charge for a Tick, certainly.
    pub tick: bool,
    /// Enough charge for a Sweep, certainly.
    pub sweep: bool,
}

/// The sonar capacitor's approximate gauge (P2-17): lit segments (a lagging,
/// quantised view of the charge) and ready lamps. Never the exact charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SonarGauge {
    /// Segments on the gauge.
    pub segments: u8,
    /// Segments lit, `0..=segments`.
    pub lit: u8,
    /// Ready lamps.
    pub ready: SonarReady,
}

/// The cockpit gauges. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HudState {
    /// Depth, metres (positive down), to 0.1 m.
    pub depth_m: f32,
    /// The hull's depth rating, metres, to 1 m.
    pub depth_rating_m: f32,
    /// Compass heading, whole degrees `0..=359` (0 = north, clockwise).
    pub heading_deg: u16,
    /// Speed along the heading, m/s (astern negative), to 0.1 m/s.
    pub speed_mps: f32,
    /// Effective throttle, percent `-100..=100` (silent running caps it).
    pub throttle_pct: i16,
    /// The propeller is cavitating (loud).
    pub cavitating: bool,
    /// Silent running is engaged.
    pub silent_running: bool,
    /// Trim lever.
    pub trim: HudTrim,
    /// Ballast pumps.
    pub pumps: PumpActivity,
    /// Battery charge, whole percent.
    pub battery_pct: f32,
    /// Electrical draw, W, to 10 W.
    pub power_w: u32,
    /// O2 supply left, whole percent.
    pub o2_pct: f32,
    /// Cabin CO2, percent of the air, to 0.1 %.
    pub co2_pct: f32,
    /// Cabin temperature, °C, to 0.1 °C.
    pub cabin_temp_c: f32,
    /// Hull integrity, whole percent.
    pub hull_pct: f32,
    /// System switch lamps.
    pub systems: HudSystems,
    /// Lit alarms, at most one per kind (its worst level), in
    /// [`WarningKind`] order.
    pub warnings: Vec<HudWarning>,
    /// A hull impact felt recently, if any.
    pub impact: Option<HudImpact>,
    /// The sonar capacitor gauge (P2-17); `Some` in a dive, `None` where
    /// there is no capacitor (the sandbox's unlimited pings).
    pub sonar: Option<SonarGauge>,
    /// The dive is over (P3-06), and why: the alerts panel leads with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dive_over: Option<pinger_agent_protocol::DiveEndCause>,
    /// Clatter charges left in the rack (P3-07); `Some` in a dive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoys: Option<u8>,
    /// The radius the scope shows, whole metres (the range switch, Q256);
    /// `Some` in a dive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_range_m: Option<u16>,
    /// Recorders aboard, the arm and the buoy dock (P6-02); `Some` in a dive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cargo: Option<crate::recorders::HudCargo>,
    /// Which view of the cockpit console is up (Q270).
    pub view: pinger_agent_protocol::ConsoleView,
    /// Systems knocked out by impacts (Q286): which system and how many
    /// seconds left until it comes back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faults: Vec<FaultReadout>,
}

/// A system knocked out by a hard impact (Q286), as the annunciator shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FaultReadout {
    /// Which system is out.
    pub kind: WarningKind,
    /// Seconds left until it comes back, rounded up to whole seconds.
    pub seconds: u32,
}

/// `x` rounded to a multiple of `step` (deterministic: plain `f32` ops).
pub fn quantise(x: f32, step: f32) -> f32 {
    let q = (x / step).round() * step;
    // No "-0.0" on the gauges.
    if q == 0.0 { 0.0 } else { q }
}

/// Pump flows below this (fill per second) count as idle.
const PUMP_IDLE_FLOW: f32 = 1e-6;

impl SonarGauge {
    /// The gauge of `vessel`'s capacitor: lit segments and lamps only.
    pub fn read(vessel: &Vessel, tuning: &SonarTuning) -> Self {
        let c = &vessel.sonar;
        Self {
            segments: tuning.gauge_segments,
            lit: c.lit(tuning),
            ready: SonarReady {
                tick: c.ready(PingKind::Tick, tuning),
                sweep: c.ready(PingKind::Sweep, tuning),
            },
        }
    }
}

impl HudState {
    /// The gauges for `vessel` under this tick's levers (`silent_running`,
    /// `trim`), with the impacts felt so far and the fixed tick `now`.
    pub fn read(
        vessel: &Vessel,
        levers: &pinger_agent_protocol::PilotCommand,
        impacts: &ImpactObservation,
        now: u64,
        tunings: (&ResourceTuning, &HudTuning, &SonarTuning),
    ) -> Self {
        let (resources, hud, sonar) = tunings;
        let s = &vessel.state;
        let r = vessel.resources.readout(resources, s.pos.z);
        let heading = (s.heading_deg().round() as i32).rem_euclid(360) as u16;
        let speed = s.vel.truncate().dot(s.forward());
        let pumps = if s.pump_flow > PUMP_IDLE_FLOW {
            PumpActivity::Filling
        } else if s.pump_flow < -PUMP_IDLE_FLOW {
            PumpActivity::Emptying
        } else {
            PumpActivity::Idle
        };
        let powered = vessel.resources.powered_switches(vessel.switches);
        let SystemSwitches {
            scrubber,
            heater,
            thrusters,
        } = vessel.switches;
        let mut warnings: Vec<HudWarning> = r
            .alarms
            .iter()
            .map(|a| HudWarning {
                kind: a.kind.into(),
                severity: a.severity,
            })
            .collect();
        if r.over_depth {
            warnings.push(HudWarning {
                kind: WarningKind::OverDepth,
                severity: Severity::Critical,
            });
        }
        // Faulted systems (Q286): shown as warnings with seconds left.
        let faults: Vec<FaultReadout> = {
            let f = &vessel.faults;
            [
                (
                    WarningKind::SonarFault,
                    f.remaining(pinger_vessel::FaultKind::Sonar),
                ),
                (
                    WarningKind::ThrusterFault,
                    f.remaining(pinger_vessel::FaultKind::Thrusters),
                ),
                (
                    WarningKind::ScrubberFault,
                    f.remaining(pinger_vessel::FaultKind::Scrubber),
                ),
            ]
            .into_iter()
            .filter(|(_, s)| *s > 0.0)
            .map(|(kind, s)| FaultReadout {
                kind,
                seconds: s.ceil() as u32,
            })
            .collect()
        };
        for f in &faults {
            warnings.push(HudWarning {
                kind: f.kind,
                severity: Severity::Warning,
            });
        }
        warnings.sort_by_key(|w| w.kind);
        Self {
            depth_m: quantise(s.pos.z, 0.1),
            depth_rating_m: quantise(r.depth_rating_m, 1.0),
            heading_deg: heading,
            speed_mps: quantise(speed, 0.1),
            throttle_pct: (s.throttle * 100.0).round() as i16,
            cavitating: s.cavitating,
            silent_running: levers.silent_running,
            trim: levers.trim.into(),
            pumps,
            battery_pct: quantise(r.battery_pct, 1.0),
            power_w: quantise(r.power_w.max(0.0), 10.0) as u32,
            o2_pct: quantise(r.o2_pct, 1.0),
            co2_pct: quantise(r.co2_pct, 0.1),
            cabin_temp_c: quantise(r.temp_c, 0.1),
            hull_pct: quantise(r.hull_pct, 1.0),
            systems: HudSystems {
                scrubber: SwitchLamp::of(scrubber, powered.scrubber),
                heater: SwitchLamp::of(heater, powered.heater),
                thrusters: SwitchLamp::of(thrusters, powered.thrusters),
            },
            warnings,
            impact: impacts.recent(now, hud.impact_window_s).map(|f| HudImpact {
                side: f.side,
                severity: f.severity,
            }),
            sonar: Some(SonarGauge::read(vessel, sonar)),
            dive_over: None,
            decoys: None,
            scope_range_m: None,
            cargo: None,
            view: pinger_agent_protocol::ConsoleView::Console,
            faults,
        }
    }

    /// The worst lit alarm of `kind`, if any.
    pub fn warning(&self, kind: WarningKind) -> Option<Severity> {
        self.warnings
            .iter()
            .filter(|w| w.kind == kind)
            .map(|w| w.severity)
            .max()
    }
}

/// `FixedUpdate` ([`PerceptionSystems::Hud`](super::PerceptionSystems::Hud),
/// in a dive): read the gauges.
pub(super) fn read_gauges(
    subs: Query<&Vessel>,
    cmds: Res<CurrentCommands>,
    impacts: Res<ImpactObservation>,
    tick: Res<SimTick>,
    resources: Res<Tuned<ResourceTuning>>,
    hud: Res<Tuned<HudTuning>>,
    sonar: Res<Tuned<SonarTuning>>,
    ended: Option<Res<crate::vessel::DiveEnded>>,
    rack: Option<Res<crate::vessel::ClatterState>>,
    (cargo, cargo_tuning, flow, dropout): (
        Option<Res<crate::recorders::RecorderState>>,
        Res<Tuned<crate::recorders::RecorderTuning>>,
        Res<Tuned<crate::flow::FlowTuning>>,
        Res<super::CommsDropout>,
    ),
    (range, crt, focus): (
        Res<super::ScopeRange>,
        Res<Tuned<crate::crt::CrtTuning>>,
        Res<super::ConsoleFocus>,
    ),
    mut state: ResMut<HudState>,
) {
    if let Some(vessel) = subs.iter().next() {
        let mut next = HudState::read(
            vessel,
            &cmds.pilot,
            &impacts,
            tick.0,
            (&resources, &hud, &sonar),
        );
        next.dive_over = ended.map(|e| e.cause);
        next.decoys = rack.map(|r| r.remaining);
        next.scope_range_m = Some(range.of(&crt).range_m().round() as u16);
        next.view = focus.0;
        next.cargo = cargo.map(|c| {
            crate::recorders::HudCargo::read(
                &c,
                vessel.state.pos,
                vessel.resources.o2_pct,
                !dropout.active(tick.0),
                tick.0,
                flow.recorders_contract,
                &cargo_tuning,
            )
        });
        state.set_if_neq(next);
    }
}

/// `OnEnter(Dive)`: no stale gauges from a previous dive.
pub(super) fn reset_gauges(mut state: ResMut<HudState>) {
    *state = HudState::default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::ImpactFeel;
    use pinger_agent_protocol::PilotCommand;
    use pinger_core::TrenchPos;
    use pinger_vessel::MotionTuning;
    use std::collections::BTreeSet;

    fn vessel() -> Vessel {
        Vessel::new(
            TrenchPos::new(10.0, -20.0, 3012.345),
            0.0,
            &MotionTuning::default(),
            &ResourceTuning::default(),
        )
    }

    fn read(v: &Vessel, cmd: &PilotCommand, impacts: &ImpactObservation, now: u64) -> HudState {
        HudState::read(
            v,
            cmd,
            impacts,
            now,
            (
                &ResourceTuning::default(),
                &HudTuning::default(),
                &SonarTuning::default(),
            ),
        )
    }

    #[test]
    fn values_are_rounded_to_gauge_precision() {
        let mut v = vessel();
        v.state.heading = 359.7_f32.to_radians();
        // Heading 359.7° = facing (just west of) north; 1.26 m/s ahead.
        let fwd = v.state.forward();
        v.state.vel = (fwd * 1.26).extend(0.3);
        v.state.throttle = 0.333;
        v.state.pump_flow = 0.05;
        v.resources.co2_pct = 0.549;
        v.resources.temp_c = 13.96;
        let hud = read(
            &v,
            &PilotCommand::default(),
            &ImpactObservation::default(),
            1,
        );
        assert_eq!(hud.depth_m, quantise(3012.345, 0.1));
        assert!((hud.depth_m - 3012.3).abs() < 1e-3);
        assert_eq!(hud.heading_deg, 0, "359.7° rounds to north");
        assert!((hud.speed_mps - 1.3).abs() < 1e-6);
        assert_eq!(hud.throttle_pct, 33);
        assert_eq!(hud.pumps, PumpActivity::Filling);
        assert!((hud.co2_pct - 0.5).abs() < 1e-6);
        assert!((hud.cabin_temp_c - 14.0).abs() < 1e-6);
        assert_eq!(hud.battery_pct, 100.0);
        assert_eq!(hud.hull_pct, 100.0);
        assert_eq!(hud.depth_rating_m, 3150.0);
        assert_eq!(hud.systems, HudSystems::default());
        assert!(hud.warnings.is_empty());
        assert_eq!(hud.impact, None);
        // A full capacitor: all segments, all lamps.
        assert_eq!(
            hud.sonar,
            Some(SonarGauge {
                segments: 5,
                lit: 5,
                ready: SonarReady {
                    tick: true,
                    sweep: true
                }
            })
        );
        assert_eq!(quantise(-0.04, 0.1).to_bits(), 0.0_f32.to_bits(), "no -0");
    }

    #[test]
    fn alarms_become_warnings_with_their_severity() {
        let mut v = vessel();
        let tuning = ResourceTuning::default();
        // Deeper than the rating, CO2 past critical.
        v.state.pos.z = tuning.depth_rating_m + 10.0;
        v.resources.co2_pct = 3.6;
        let input = pinger_vessel::ResourceInput {
            switches: SystemSwitches {
                scrubber: false,
                ..Default::default()
            },
            depth_m: v.state.pos.z,
            ..Default::default()
        };
        pinger_vessel::resources::step(&mut v.resources, &input, &tuning, 1.0 / 60.0);
        let hud = read(
            &v,
            &PilotCommand::default(),
            &ImpactObservation::default(),
            1,
        );
        assert_eq!(hud.warning(WarningKind::Co2), Some(Severity::Critical));
        assert_eq!(
            hud.warning(WarningKind::OverDepth),
            Some(Severity::Critical)
        );
        assert_eq!(hud.warning(WarningKind::Battery), None);
        let kinds: Vec<_> = hud.warnings.iter().map(|w| w.kind).collect();
        assert_eq!(kinds, vec![WarningKind::Co2, WarningKind::OverDepth]);
    }

    #[test]
    fn switches_show_power_and_levers() {
        let mut v = vessel();
        v.switches.heater = false;
        v.resources.battery_wh = 0.0;
        let cmd = PilotCommand {
            silent_running: true,
            trim: TrimSetting::Negative,
            ..Default::default()
        };
        let hud = read(&v, &cmd, &ImpactObservation::default(), 1);
        assert_eq!(hud.systems.heater, SwitchLamp::Off);
        assert_eq!(hud.systems.scrubber, SwitchLamp::NoPower);
        assert_eq!(hud.systems.thrusters, SwitchLamp::NoPower);
        assert!(hud.silent_running);
        assert_eq!(hud.trim, HudTrim::Negative);
    }

    #[test]
    fn impact_lamp_lights_for_the_window() {
        let v = vessel();
        let mut obs = ImpactObservation::default();
        obs.feel(ImpactFeel {
            tick: 100,
            speed_mps: 3.0,
            severity: ImpactSeverity::Damaging,
            side: ImpactSide::Bow,
        });
        let window = HudTuning::default().impact_window_s;
        let last_tick = 100 + (f64::from(window) * 60.0).round() as u64;
        let cmd = PilotCommand::default();
        let lit = read(&v, &cmd, &obs, last_tick).impact;
        assert_eq!(
            lit,
            Some(HudImpact {
                side: ImpactSide::Bow,
                severity: ImpactSeverity::Damaging
            })
        );
        assert_eq!(read(&v, &cmd, &obs, last_tick + 1).impact, None);
    }

    /// Every key of a serialised value, recursively (`a.b` for nesting).
    fn keys(value: &serde_json::Value, prefix: &str, out: &mut BTreeSet<String>) {
        if let serde_json::Value::Object(map) = value {
            for (k, v) in map {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                keys(v, &path, out);
                out.insert(path);
            }
        } else if let serde_json::Value::Array(items) = value {
            for v in items {
                keys(v, &format!("{prefix}[]"), out);
            }
        }
    }

    /// The serialised HUD has exactly the gauge keys: no hidden state.
    #[test]
    fn serialised_keys_are_only_gauges() {
        let mut v = vessel();
        v.resources.co2_pct = 2.5;
        let input = pinger_vessel::ResourceInput {
            switches: SystemSwitches {
                scrubber: false,
                ..Default::default()
            },
            depth_m: v.state.pos.z,
            ..Default::default()
        };
        pinger_vessel::resources::step(
            &mut v.resources,
            &input,
            &ResourceTuning::default(),
            1.0 / 60.0,
        );
        let mut obs = ImpactObservation::default();
        obs.feel(ImpactFeel {
            tick: 1,
            speed_mps: 0.5,
            severity: ImpactSeverity::Scrape,
            side: ImpactSide::Port,
        });
        // A part-charged capacitor (after a Sweep and a Tick).
        let tuning = SonarTuning::default();
        let mut battery = v.resources;
        let pings = [PingKind::Sweep, PingKind::Tick].map(pinger_vessel::PingFired::ahead);
        pinger_vessel::sonar::step(
            &mut v.sonar,
            &mut battery,
            &pings,
            false,
            &tuning,
            1.0 / 60.0,
        );
        let hud = read(&v, &PilotCommand::default(), &obs, 2);
        assert_eq!(
            hud.sonar,
            Some(SonarGauge {
                segments: 5,
                lit: 2,
                ready: SonarReady {
                    tick: true,
                    sweep: true
                }
            })
        );
        assert!(!hud.warnings.is_empty() && hud.impact.is_some());
        let hud = HudState {
            decoys: Some(2),
            scope_range_m: Some(220),
            ..hud
        };
        let json = serde_json::to_value(&hud).expect("json");
        let mut found = BTreeSet::new();
        keys(&json, "", &mut found);
        let expected: BTreeSet<String> = [
            "depth_m",
            "depth_rating_m",
            "heading_deg",
            "speed_mps",
            "throttle_pct",
            "cavitating",
            "silent_running",
            "trim",
            "pumps",
            "battery_pct",
            "power_w",
            "o2_pct",
            "co2_pct",
            "cabin_temp_c",
            "hull_pct",
            "systems",
            "systems.scrubber",
            "systems.heater",
            "systems.thrusters",
            "warnings",
            "warnings[].kind",
            "warnings[].severity",
            "impact",
            "impact.side",
            "impact.severity",
            "sonar",
            "sonar.segments",
            "sonar.lit",
            "sonar.ready",
            "sonar.ready.tick",
            "sonar.ready.sweep",
            "decoys",
            "scope_range_m",
            // The console view up (Q270): what the player looks at, never
            // hidden state.
            "view",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(found, expected);
        // snake_case enums on the wire, and a lossless round trip.
        let text = serde_json::to_string(&hud).expect("json");
        assert!(
            text.contains("\"co2\"") && text.contains("\"warning\""),
            "{text}"
        );
        assert!(
            text.contains("\"port\"") && text.contains("\"scrape\""),
            "{text}"
        );
        // The capacitor shows segments and lamps only: never its charge or rate.
        for hidden in ["charge", "rate", "factor", "jitter"] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
        let back: HudState = serde_json::from_str(&text).expect("parse");
        assert_eq!(back, hud);
        let ron_back: HudState =
            ron::from_str(&ron::to_string(&hud).expect("ron")).expect("ron parse");
        assert_eq!(ron_back, hud);
    }
}

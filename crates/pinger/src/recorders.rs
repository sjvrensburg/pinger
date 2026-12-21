//! Acoustic recorders, the manipulator arm and the extraction buoy (P6-02).
//!
//! The contract (`flow.ron` `recorders_contract`, 3): recover the recorders
//! with the arm and dock at the buoy. Docking ends the dive in extraction
//! (P6-01's [`ExtractionRequested`]); it is a success only with every
//! recorder the contract asks for. A partial haul is allowed, and so is
//! none at all (Q302): the buoy takes any sub up.
//!
//! # Where they are
//! A generated sector places them ([`SectorLayout::recorders`] and
//! [`SectorLayout::extraction`], P4-06: open water 3 m above a chamber
//! floor, metal wreckage painted around each; the buoy above the shallowest
//! thermocline). The hand-built test sector has no placements of its own, so
//! `recorders.ron` `test_sector` holds them (open question Q125): one in each
//! of chambers B, C and D (D's beside the wreck) and the buoy high in A, the
//! antechamber the dive starts in. [`RecorderState`] is built from the one
//! or the other on entering a dive.
//!
//! # Finding them (open question Q122)
//! Nothing tells the pilot where a recorder is. They are found the way a
//! pilot would find them:
//!
//! * **Locator beacons.** Every recorder still on the floor clicks
//!   ([`EmissionKind::RecorderBeacon`], `recorder_beacon`: 94 dB, High,
//!   every 1.5 s; the recorders' clicks are spread over the period by
//!   index). The buoy pings slower and louder ([`EmissionKind::BuoyBeacon`],
//!   `buoy_beacon`: 105 dB, High, every 2.5 s) **from the start of the
//!   dive** (Q301; before, only once a recorder was aboard, on the grounds
//!   that the descent starts at the buoy. That holds in the test sector
//!   alone: a generated sector hangs it in another chamber, Q85, and since
//!   Q302 it takes an empty-handed sub up too). They are ordinary sounds in
//!   the shared sounds-in-flight store, so the hydrophone hears them as
//!   `recorder.beacon` / `buoy.beacon` cues with a bearing (and so the
//!   bearing ring and the sweep smear show them), coalesced into one steady
//!   cue per beacon kind while heard ([`crate::perception::hearing`]).
//!   With the default hydrophone a recorder is heard within ~40 m (≈ 47 m
//!   running dark), the buoy within ~90–105 m. The Latcher's ears do not
//!   take them, and the Listener ignores them (`fauna.ron` `ignores`: steady
//!   machine clicks are not prey; its high band would have heard a recorder
//!   within ~17 m and the buoy within ~46 m). The arm's whine draws it.
//! * **Wreckage.** In generated sectors the metal around each recorder
//!   returns bright, long-lasting echoes on the scope (P4-04). In the test
//!   sector only D's recorder lies by metal (the wreck); B's and C's are
//!   found by ear.
//! * **In reach.** Within the arm's reach the cockpit shows
//!   `RECORDER IN REACH`, as a pilot looking through the viewport would see
//!   one ([`HudCargo::in_reach`]).
//!
//! # The arm (open question Q123)
//! `PilotAction::Manipulator` starts the arm on the nearest recorder within
//! `reach_m` (6 m, hull centre to recorder) that is still on the floor;
//! with none in reach it does nothing (`NOTHING IN REACH`). It then works
//! for `work_s` (3 s: the tick it starts and the next 179), whining
//! ([`EmissionKind::ManipulatorWhine`], a continuous own sound at `noise.ron`
//! `manipulator`, 105 dB Mid) and drawing `resources.ron` `manipulator_w`.
//! On its last tick the recorder is aboard: it stops beaconing and is gone
//! from the floor. It **cancels** (`ARM CANCELLED`, nothing recovered) on
//! the first tick that has
//!
//! * a lever moved: `|throttle|` or `|yaw|` above `lever_deadzone`;
//! * any action other than `Manipulator` (a ping, trim, blow, flood, decoy,
//!   retrim): "input" means flying the sub, and the switches (scrubber,
//!   heater, thrusters, silent running) and the trim lever are not input;
//! * the recorder out of reach (the sub drifted), or the dive over.
//!
//! The same rule applies on the tick it would start, so a `Manipulator`
//! sent with the throttle open cancels at once. More `Manipulator`s while
//! it works change nothing.
//!
//! # Docking (open questions Q124, Q242)
//! The sub is **at the buoy** while its hull centre is within
//! `dock_radius_m` (8 m) of it. It **docks** while at the buoy, moving no
//! faster than `dock_max_speed_mps` (0.3 m/s, nearly still), with the dock
//! **ready**, the arm not working and the dive not over: `dock_s`
//! (5 s) of that in a row ends the dive by extraction ([`ExtractionRequested`] with the
//! recorders aboard), and P6-01's flow shows the extraction screen and the
//! debrief. Leaving the dock or speeding up starts the count again.
//! While it counts, air that runs out does not end the dive (Q313,
//! [`crate::vessel::dive_end`]).
//!
//! The dock is ready by itself only with the **whole contract** aboard
//! (Q242). With part of it, or with nothing (Q302), leaving early is the
//! pilot's choice: a `Manipulator` at the buoy with no recorder in reach
//! **hooks the buoy's line**, and the dock is ready until the hull leaves
//! the buoy. (Before Q242, any sub that slowed beside the buoy with one
//! recorder aboard was extracted, contract unfinished. Before Q302 the buoy
//! did nothing for a sub with no recorder aboard: on the lead's third dive
//! that left a pilot who runs low on air before the first recorder with no
//! way out but the pause menu, while Moss sent them to the buoy.)
//!
//! # Order and determinism
//! `FixedUpdate`, in a dive:
//!
//! * [`RecorderSystems::Arm`]: after the command latch, **before** the
//!   vessel step (which reads [`RecorderState::worked`] for the whine and
//!   the power draw), from the sub as the last tick left it;
//! * [`RecorderSystems::Step`]: after the vessel step, before the sounds in
//!   flight record the tick, the HUD and the flow: the beacons of this tick
//!   and the dock.
//!
//! [`RecorderState`] is inserted on entering a dive, removed on leaving it,
//! and hashed (`recorders`).
//!
//! # Fairness (ADR 0008)
//! The fair observation carries the recorders aboard and the contract's
//! total, the arm's lamp and progress, `in_reach`, `at_buoy` and the dock's
//! progress (`HudFrame.cargo`), and the beacons only as heard cues. Where the
//! recorders and the buoy are is oracle data (`OracleObservation.recorders`,
//! `.buoy`; the replay viewer's map).
//! Since Q255 Moss leads the sub to them one leg at a time
//! (`Observation.guidance`, [`crate::perception::guidance`]): a compass
//! point and a rough distance from where the surface last fixed the sub
//! (Q259), and a depth, on the last leg to the site itself. Still never a
//! position.

use bevy::prelude::*;
use pinger_agent_protocol::{PilotAction, PilotCommand};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind, StableHasher, TrenchPos};
use serde::{Deserialize, Serialize};

use crate::acoustics::AcousticsSystems;
use crate::command::{CommandSystems, CurrentCommands};
use crate::determinism::{DeterminismSystems, StateHash};
use crate::emission::SoundEmitted;
use crate::flow::{ExtractionRequested, FlowSystems, FlowTuning};
use crate::perception::PerceptionSystems;
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::{SectorLayout, SectorSource, SectorSystems};
use crate::tuning::Tuned;
use crate::vessel::{DiveEnded, Vessel, VesselSystems};

/// Most recorders a sector may hold.
pub const MAX_RECORDERS: usize = 64;

/// Longest any of the timed rules may be, seconds.
const MAX_SECONDS: f32 = 600.0;

/// A beacon: a short click repeated every `period_s` from a fixed place.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BeaconSpec {
    /// Source level, dB at 1 m.
    pub level_db: f32,
    /// Band.
    pub band: Band,
    /// How long one click lasts, seconds (> 0).
    pub duration_s: f32,
    /// Seconds from one click to the next (> 0).
    pub period_s: f32,
}

impl BeaconSpec {
    /// The period in whole ticks (at least 1).
    pub fn period_ticks(&self) -> u64 {
        secs_to_ticks(self.period_s).max(1)
    }

    fn validate(&self, name: &str) -> Result<(), String> {
        if !self.level_db.is_finite() {
            return Err(format!("{name}.level_db {} must be finite", self.level_db));
        }
        for (field, v) in [("duration_s", self.duration_s), ("period_s", self.period_s)] {
            if !(v.is_finite() && v > 0.0 && v <= MAX_SECONDS) {
                return Err(format!("{name}.{field} {v} outside (0, {MAX_SECONDS}]"));
            }
        }
        Ok(())
    }
}

/// Where the recorders and the buoy are in a sector without placements of
/// its own (the test sector).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SectorSites {
    /// The recorders, metres (open water).
    pub recorders: Vec<TrenchPos>,
    /// The extraction buoy, metres (open water); `None`: no buoy.
    pub buoy: Option<TrenchPos>,
}

/// The recorders, the arm and the buoy (`assets/tuning/recorders.ron`). See
/// the [module docs](self). The arm's whine is `noise.ron` `manipulator`
/// and its power `resources.ron` `manipulator_w`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderTuning {
    /// The arm reaches recorders this far from the hull centre, metres (> 0).
    pub reach_m: f32,
    /// The arm works this long on a recorder, seconds (> 0).
    pub work_s: f32,
    /// A lever beyond this (`|throttle|`, `|yaw|`) cancels the arm (`[0, 1)`).
    pub lever_deadzone: f32,
    /// How long the cockpit shows the arm's last result, seconds (>= 0).
    pub notice_s: f32,
    /// The sub is at the buoy within this of it, metres (> 0).
    pub dock_radius_m: f32,
    /// ... and docks while no faster than this, m/s (>= 0).
    pub dock_max_speed_mps: f32,
    /// Docked this long in a row, with a recorder aboard, ends the dive by
    /// extraction, seconds (> 0).
    pub dock_s: f32,
    /// A recorder's locator beacon.
    pub recorder_beacon: BeaconSpec,
    /// The buoy's homing beacon.
    pub buoy_beacon: BeaconSpec,
    /// The test sector's recorders and buoy (open question Q125).
    pub test_sector: SectorSites,
}

impl Default for RecorderTuning {
    fn default() -> Self {
        Self {
            reach_m: 6.0,
            work_s: 3.0,
            lever_deadzone: 0.05,
            notice_s: 2.0,
            dock_radius_m: 8.0,
            dock_max_speed_mps: 0.3,
            dock_s: 5.0,
            recorder_beacon: BeaconSpec {
                level_db: 94.0,
                band: Band::High,
                duration_s: 0.1,
                period_s: 1.5,
            },
            buoy_beacon: BeaconSpec {
                level_db: 105.0,
                band: Band::High,
                duration_s: 0.3,
                period_s: 2.5,
            },
            test_sector: SectorSites {
                recorders: vec![
                    // B: on the floor (3095 m) between the centre and the
                    // chimney's mouth.
                    TrenchPos::new(300.0, 350.0, 3092.0),
                    // C: on the silt (3152 m), east of the centre, away from
                    // the Latcher's bed.
                    TrenchPos::new(335.0, 300.0, 3149.0),
                    // D: on the silt (3185 m) beside the wreck's hull.
                    TrenchPos::new(384.0, 128.0, 3182.0),
                ],
                // High in A, above the spawn.
                buoy: Some(TrenchPos::new(100.0, 250.0, 3030.0)),
            },
        }
    }
}

impl RecorderTuning {
    /// Reject values the rules cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("reach_m", self.reach_m),
            ("work_s", self.work_s),
            ("dock_radius_m", self.dock_radius_m),
            ("dock_s", self.dock_s),
        ] {
            if !(v.is_finite() && v > 0.0 && v <= MAX_SECONDS) {
                return Err(format!("{name} {v} outside (0, {MAX_SECONDS}]"));
            }
        }
        for (name, v) in [
            ("notice_s", self.notice_s),
            ("dock_max_speed_mps", self.dock_max_speed_mps),
        ] {
            if !(v.is_finite() && (0.0..=MAX_SECONDS).contains(&v)) {
                return Err(format!("{name} {v} outside [0, {MAX_SECONDS}]"));
            }
        }
        if !(self.lever_deadzone.is_finite() && (0.0..1.0).contains(&self.lever_deadzone)) {
            return Err(format!(
                "lever_deadzone {} outside [0, 1)",
                self.lever_deadzone
            ));
        }
        self.recorder_beacon.validate("recorder_beacon")?;
        self.buoy_beacon.validate("buoy_beacon")?;
        let sites = &self.test_sector;
        if sites.recorders.len() > MAX_RECORDERS {
            return Err(format!(
                "test_sector: {} recorders, at most {MAX_RECORDERS}",
                sites.recorders.len()
            ));
        }
        if !sites
            .recorders
            .iter()
            .chain(&sites.buoy)
            .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        {
            return Err("test_sector positions must be finite".into());
        }
        Ok(())
    }

    /// `work_s` in whole ticks (at least 1).
    pub fn work_ticks(&self) -> u64 {
        secs_to_ticks(self.work_s).max(1)
    }

    /// `dock_s` in whole ticks (at least 1).
    pub fn dock_ticks(&self) -> u64 {
        secs_to_ticks(self.dock_s).max(1)
    }

    /// `notice_s` in whole ticks.
    pub fn notice_ticks(&self) -> u64 {
        secs_to_ticks(self.notice_s)
    }
}

fn secs_to_ticks(s: f32) -> u64 {
    (f64::from(s.max(0.0)) * FIXED_TICK_HZ).round() as u64
}

fn distance(a: TrenchPos, b: TrenchPos) -> f32 {
    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// One recorder of the dive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Recorder {
    /// Its index in the placements, from 0.
    pub index: u32,
    /// Where it lies, metres (open water, a few metres above the floor).
    pub pos: TrenchPos,
    /// The tick the arm recovered it; `None` while it waits on the floor.
    pub recovered_tick: Option<u64>,
}

impl Recorder {
    /// Still on the floor (beaconing).
    pub fn waiting(&self) -> bool {
        self.recovered_tick.is_none()
    }
}

/// What the arm is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Arm {
    /// Stowed.
    #[default]
    Idle,
    /// Working on recorder `target` for `elapsed_ticks` ticks so far
    /// (counting this one).
    Working {
        /// The recorder's index.
        target: u32,
        /// Ticks worked, from 1.
        elapsed_ticks: u64,
    },
}

/// How the arm's last attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArmOutcome {
    /// The recorder is aboard.
    Recovered,
    /// It stopped short (input, out of reach, dive over).
    Cancelled,
    /// `Manipulator` with nothing in reach.
    NothingInReach,
}

impl ArmOutcome {
    fn code(self) -> u8 {
        match self {
            Self::Recovered => 0,
            Self::Cancelled => 1,
            Self::NothingInReach => 2,
        }
    }
}

/// The arm's last result and when (the cockpit shows it for `notice_s`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmNotice {
    /// What happened.
    pub outcome: ArmOutcome,
    /// On which tick.
    pub tick: u64,
}

/// Whether this tick's command is "input" that stops the arm: a lever
/// beyond `deadzone` or any action but `Manipulator`, the scope's range
/// switch and the console's focus (Q270), which are only instruments (see the
/// [module docs](self#the-arm-open-question-q123)).
pub fn cancels_arm(cmd: &PilotCommand, deadzone: f32) -> bool {
    let lever = |v: f32| !v.is_finite() || v.abs() > deadzone;
    lever(cmd.throttle)
        || lever(cmd.yaw)
        || cmd.actions.iter().any(|a| {
            !matches!(
                a,
                PilotAction::Manipulator | PilotAction::ScopeRange | PilotAction::Focus { .. }
            )
        })
}

/// The recorders, the arm and the dock during a dive. See the
/// [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct RecorderState {
    /// Every recorder of the sector, in placement order.
    pub recorders: Vec<Recorder>,
    /// The extraction buoy, if the sector has one.
    pub buoy: Option<TrenchPos>,
    /// The tick the dive began on (the beacons' phase).
    pub started_tick: u64,
    /// The arm.
    pub arm: Arm,
    /// The arm worked this tick (the vessel's whine and power draw).
    pub worked: bool,
    /// The arm's last result.
    pub notice: Option<ArmNotice>,
    /// Ticks docked in a row so far.
    pub dock_ticks: u64,
    /// The recorders the contract asks for (`flow.ron` `recorders_contract`
    /// when the dive began). 0: no contract, any haul is the whole of it.
    pub contract: u32,
    /// The pilot hooked the buoy's line with less than the contract aboard
    /// (Q242; with nothing aboard too, Q302). Cleared when the hull leaves
    /// the buoy.
    pub dock_hooked: bool,
    /// The dock asked for the extraction (once).
    pub extraction_requested: bool,
}

/// What [`RecorderState::dock_step`] saw.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SubAtDock {
    /// Hull centre, metres.
    pub pos: TrenchPos,
    /// Speed, m/s (3D).
    pub speed_mps: f32,
}

impl RecorderState {
    /// A dive's start on `started_tick`: `recorders` on the floor, the buoy
    /// at `buoy`, the arm stowed.
    pub fn new(recorders: &[TrenchPos], buoy: Option<TrenchPos>, started_tick: u64) -> Self {
        Self {
            recorders: recorders
                .iter()
                .enumerate()
                .map(|(i, &pos)| Recorder {
                    index: i as u32,
                    pos,
                    recovered_tick: None,
                })
                .collect(),
            buoy,
            started_tick,
            ..Default::default()
        }
    }

    /// Recorders aboard.
    pub fn aboard(&self) -> u32 {
        self.recorders.iter().filter(|r| !r.waiting()).count() as u32
    }

    /// The whole contract is aboard: as many recorders as it asks for, or
    /// all the sector holds if that is fewer (at least one).
    pub fn haul_complete(&self) -> bool {
        let want = match self.contract {
            0 => 1,
            n => n.min(self.recorders.len() as u32).max(1),
        };
        self.aboard() >= want
    }

    /// The dock would count a still hull at the buoy: the whole contract is
    /// aboard, or the pilot hooked the line (Q242, Q302).
    pub fn dock_ready(&self) -> bool {
        self.haul_complete() || self.dock_hooked
    }

    /// The nearest recorder still on the floor within `reach_m` of `pos`
    /// (ties: the lowest index).
    pub fn in_reach(&self, pos: TrenchPos, reach_m: f32) -> Option<u32> {
        self.recorders
            .iter()
            .filter(|r| r.waiting())
            .map(|r| (distance(pos, r.pos), r.index))
            .filter(|(d, _)| *d <= reach_m)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, i)| i)
    }

    /// Whether `pos` is at the buoy's dock.
    pub fn at_buoy(&self, pos: TrenchPos, tuning: &RecorderTuning) -> bool {
        self.buoy
            .is_some_and(|b| distance(pos, b) <= tuning.dock_radius_m)
    }

    /// The arm's work so far, `[0, 1]` (0 when stowed).
    pub fn arm_progress(&self, tuning: &RecorderTuning) -> f32 {
        match self.arm {
            Arm::Idle => 0.0,
            Arm::Working { elapsed_ticks, .. } => {
                (elapsed_ticks as f32 / tuning.work_ticks() as f32).clamp(0.0, 1.0)
            }
        }
    }

    fn notify(&mut self, outcome: ArmOutcome, tick: u64) {
        self.notice = Some(ArmNotice { outcome, tick });
    }

    /// One tick of the arm (pure apart from its arguments): `cmd` is this
    /// tick's pilot command, `sub` the hull centre (`None`: no sub), `dead`
    /// whether the dive is over. See the
    /// [module docs](self#the-arm-open-question-q123).
    pub fn arm_step(
        &mut self,
        cmd: &PilotCommand,
        sub: Option<TrenchPos>,
        dead: bool,
        tick: u64,
        tuning: &RecorderTuning,
    ) {
        self.worked = false;
        let input = cancels_arm(cmd, tuning.lever_deadzone);
        match self.arm {
            Arm::Working {
                target,
                elapsed_ticks,
            } => {
                let reachable = sub.is_some_and(|p| {
                    self.recorders
                        .get(target as usize)
                        .is_some_and(|r| r.waiting() && distance(p, r.pos) <= tuning.reach_m)
                });
                if dead || input || !reachable {
                    self.arm = Arm::Idle;
                    self.notify(ArmOutcome::Cancelled, tick);
                    return;
                }
                let elapsed_ticks = elapsed_ticks + 1;
                self.worked = true;
                if elapsed_ticks >= tuning.work_ticks() {
                    if let Some(r) = self.recorders.get_mut(target as usize) {
                        r.recovered_tick = Some(tick);
                    }
                    self.arm = Arm::Idle;
                    self.notify(ArmOutcome::Recovered, tick);
                } else {
                    self.arm = Arm::Working {
                        target,
                        elapsed_ticks,
                    };
                }
            }
            Arm::Idle => {
                if dead || !cmd.actions.contains(&PilotAction::Manipulator) {
                    return;
                }
                let Some(target) = sub.and_then(|p| self.in_reach(p, tuning.reach_m)) else {
                    // At the buoy with less than the contract (or nothing,
                    // Q302): the arm hooks the line, and the dock is ready
                    // (Q242).
                    let hooks =
                        !self.haul_complete() && sub.is_some_and(|p| self.at_buoy(p, tuning));
                    if hooks {
                        self.dock_hooked = true;
                    } else {
                        self.notify(ArmOutcome::NothingInReach, tick);
                    }
                    return;
                };
                if input {
                    self.notify(ArmOutcome::Cancelled, tick);
                    return;
                }
                self.worked = true;
                if tuning.work_ticks() <= 1 {
                    if let Some(r) = self.recorders.get_mut(target as usize) {
                        r.recovered_tick = Some(tick);
                    }
                    self.notify(ArmOutcome::Recovered, tick);
                } else {
                    self.arm = Arm::Working {
                        target,
                        elapsed_ticks: 1,
                    };
                }
            }
        }
    }

    /// This tick's beacon clicks (pure): each recorder still on the floor
    /// clicks once per `recorder_beacon.period_s`, recorder `i` of `n`
    /// offset by `i / n` of the period; the buoy once per
    /// `buoy_beacon.period_s`, half a period in, from the start (Q301).
    pub fn beacons(&self, tick: u64, tuning: &RecorderTuning) -> Vec<Emission> {
        let elapsed = tick.saturating_sub(self.started_tick);
        let mut out = Vec::new();
        let spec = tuning.recorder_beacon;
        let period = spec.period_ticks();
        let n = self.recorders.len().max(1) as u64;
        for r in self.recorders.iter().filter(|r| r.waiting()) {
            let phase = u64::from(r.index) * period / n;
            if elapsed % period == phase % period {
                out.push(sound(EmissionKind::RecorderBeacon, r.pos, tick, &spec));
            }
        }
        if let Some(buoy) = self.buoy {
            let spec = tuning.buoy_beacon;
            let period = spec.period_ticks();
            if elapsed % period == period / 2 {
                out.push(sound(EmissionKind::BuoyBeacon, buoy, tick, &spec));
            }
        }
        out
    }

    /// One tick of the dock (pure): returns `true` on the tick docking
    /// completes (the dive then ends by extraction). See the
    /// [module docs](self#docking-open-question-q124).
    pub fn dock_step(
        &mut self,
        sub: Option<SubAtDock>,
        dead: bool,
        tuning: &RecorderTuning,
    ) -> bool {
        if self.extraction_requested {
            return false;
        }
        if !sub.is_some_and(|s| self.at_buoy(s.pos, tuning)) {
            self.dock_hooked = false;
        }
        let docking = !dead
            && self.dock_ready()
            && !matches!(self.arm, Arm::Working { .. })
            && sub.is_some_and(|s| {
                self.at_buoy(s.pos, tuning) && s.speed_mps <= tuning.dock_max_speed_mps
            });
        if !docking {
            self.dock_ticks = 0;
            return false;
        }
        self.dock_ticks += 1;
        if self.dock_ticks >= tuning.dock_ticks() {
            self.extraction_requested = true;
            return true;
        }
        false
    }

    /// Whether the dock is counting (as of the last [`Self::dock_step`]).
    /// Moss says he has the sub, and the air running out no longer ends the
    /// dive (Q313).
    pub fn docking(&self) -> bool {
        self.dock_ticks > 0
    }

    /// The dock's progress, `[0, 1]`, while docking.
    pub fn dock_progress(&self, tuning: &RecorderTuning) -> Option<f32> {
        self.docking()
            .then(|| (self.dock_ticks as f32 / tuning.dock_ticks() as f32).clamp(0.0, 1.0))
    }

    /// Feed the whole state into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.recorders.len() as u64);
        for r in &self.recorders {
            h.write_u64(u64::from(r.index))
                .write_f32s(&[r.pos.x, r.pos.y, r.pos.z])
                .write_u64(r.recovered_tick.unwrap_or(u64::MAX));
        }
        match self.buoy {
            Some(b) => h.write_bool(true).write_f32s(&[b.x, b.y, b.z]),
            None => h.write_bool(false),
        };
        h.write_u64(self.started_tick);
        match self.arm {
            Arm::Idle => h.write_u64(u64::MAX),
            Arm::Working {
                target,
                elapsed_ticks,
            } => h.write_u64(u64::from(target)).write_u64(elapsed_ticks),
        };
        h.write_bool(self.worked);
        match self.notice {
            Some(n) => h.write(&[n.outcome.code()]).write_u64(n.tick),
            None => h.write(&[255]),
        };
        h.write_u64(self.dock_ticks)
            .write_u64(u64::from(self.contract))
            .write_bool(self.dock_hooked)
            .write_bool(self.extraction_requested);
    }
}

fn sound(kind: EmissionKind, pos: TrenchPos, tick: u64, spec: &BeaconSpec) -> Emission {
    Emission {
        kind,
        pos,
        t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
        source_level_db: spec.level_db,
        band: spec.band,
        duration_s: spec.duration_s,
        directivity: None,
    }
}

/// The arm's lamp (fair, at the cockpit's precision).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArmLamp {
    /// Stowed.
    #[default]
    Idle,
    /// Working (`arm_pct`).
    Working,
    /// Just secured a recorder.
    Recovered,
    /// Just stopped short.
    Cancelled,
    /// Just found nothing in reach.
    NothingInReach,
}

/// The cockpit's cargo panel (P6-02): what [`crate::perception::HudState`]
/// carries. Never where a recorder or the buoy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HudCargo {
    /// Recorders aboard.
    pub recorders: u8,
    /// Recorders the contract asks for.
    pub recorders_total: u8,
    /// A recorder is within the arm's reach ("RECORDER IN REACH").
    pub in_reach: bool,
    /// The arm's lamp.
    pub arm: ArmLamp,
    /// The arm's progress, whole percent (0 unless working).
    pub arm_pct: u8,
    /// The hull is at the buoy's dock.
    pub at_buoy: bool,
    /// At the buoy and the dock is ready: holding still docks. With part
    /// of the contract aboard only after the arm hooked the line (Q242).
    pub dock_ready: bool,
    /// Docking progress, whole percent, while docking.
    pub docking_pct: Option<u8>,
}

fn pct(f: f32) -> u8 {
    (f.clamp(0.0, 1.0) * 100.0).floor() as u8
}

impl HudCargo {
    /// The panel for `state`, the sub at `pos`, on `tick`, with a contract
    /// of `total` recorders.
    pub fn read(
        state: &RecorderState,
        pos: TrenchPos,
        tick: u64,
        total: u32,
        tuning: &RecorderTuning,
    ) -> Self {
        let arm = match (state.arm, state.notice) {
            (Arm::Working { .. }, _) => ArmLamp::Working,
            (Arm::Idle, Some(n)) if tick.saturating_sub(n.tick) < tuning.notice_ticks() => {
                match n.outcome {
                    ArmOutcome::Recovered => ArmLamp::Recovered,
                    ArmOutcome::Cancelled => ArmLamp::Cancelled,
                    ArmOutcome::NothingInReach => ArmLamp::NothingInReach,
                }
            }
            _ => ArmLamp::Idle,
        };
        Self {
            recorders: state.aboard().min(255) as u8,
            recorders_total: total.min(255) as u8,
            in_reach: state.in_reach(pos, tuning.reach_m).is_some(),
            arm,
            arm_pct: pct(state.arm_progress(tuning)),
            at_buoy: state.at_buoy(pos, tuning),
            dock_ready: state.at_buoy(pos, tuning) && state.dock_ready(),
            docking_pct: state.dock_progress(tuning).map(pct),
        }
    }
}

/// The recorder systems in `FixedUpdate`. See the [module docs](self).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum RecorderSystems {
    /// The arm: after the command latch, before the vessel step.
    Arm,
    /// Beacons and the dock: after the vessel step, before the sounds in
    /// flight, the HUD and the flow.
    Step,
}

/// The recorders, the arm and the buoy. Part of
/// [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct RecorderPlugin;

impl Plugin for RecorderPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<SoundEmitted>()
            .configure_sets(
                FixedUpdate,
                (
                    RecorderSystems::Arm
                        .after(CommandSystems::Latch)
                        .before(VesselSystems::Step),
                    RecorderSystems::Step
                        .after(VesselSystems::Step)
                        .before(AcousticsSystems::Record)
                        .before(PerceptionSystems::Hud)
                        .before(PerceptionSystems::Passive)
                        .before(FlowSystems::Rules),
                ),
            )
            .add_systems(
                OnEnter(AppState::Dive),
                place_recorders.after(SectorSystems::Setup),
            )
            .add_systems(OnExit(AppState::Dive), clear_recorders)
            .add_systems(
                FixedUpdate,
                (
                    work_arm.in_set(RecorderSystems::Arm),
                    beacons_and_dock.in_set(RecorderSystems::Step),
                )
                    .run_if(in_state(AppState::Dive))
                    .run_if(resource_exists::<RecorderState>),
            )
            .add_systems(
                FixedLast,
                hash_recorders.in_set(DeterminismSystems::Contribute),
            );
    }
}

/// The sites of the dive's sector: a generated sector's placements, or the
/// test sector's from `recorders.ron`.
pub fn sector_sites(layout: &SectorLayout, tuning: &RecorderTuning) -> SectorSites {
    match layout.source {
        SectorSource::Generated { .. } => SectorSites {
            recorders: layout.recorders.clone(),
            buoy: layout.extraction,
        },
        SectorSource::Test | SectorSource::Fallback { .. } => tuning.test_sector.clone(),
    }
}

/// `OnEnter(Dive)`, after the sector: the recorders on the floor.
fn place_recorders(
    mut commands: Commands,
    layout: Option<Res<SectorLayout>>,
    tuning: Res<Tuned<RecorderTuning>>,
    flow: Res<Tuned<FlowTuning>>,
    tick: Res<SimTick>,
) {
    let sites = layout.map_or_else(|| tuning.test_sector.clone(), |l| sector_sites(&l, &tuning));
    if sites.recorders.len() != flow.recorders_contract as usize {
        warn!(
            "recorders: the sector holds {} recorders, the contract asks for {}",
            sites.recorders.len(),
            flow.recorders_contract
        );
    }
    commands.insert_resource(RecorderState {
        contract: flow.recorders_contract,
        ..RecorderState::new(&sites.recorders, sites.buoy, tick.0)
    });
}

fn clear_recorders(mut commands: Commands) {
    commands.remove_resource::<RecorderState>();
}

/// `FixedUpdate` ([`RecorderSystems::Arm`]): one [`RecorderState::arm_step`].
fn work_arm(
    cmds: Res<CurrentCommands>,
    tick: Res<SimTick>,
    tuning: Res<Tuned<RecorderTuning>>,
    ended: Option<Res<DiveEnded>>,
    subs: Query<&Vessel>,
    mut state: ResMut<RecorderState>,
) {
    let sub = subs.iter().next().map(|v| v.state.pos);
    state.arm_step(&cmds.pilot, sub, ended.is_some(), tick.0, &tuning);
}

/// `FixedUpdate` ([`RecorderSystems::Step`]): the beacons, then the dock.
fn beacons_and_dock(
    mut commands: Commands,
    tick: Res<SimTick>,
    tuning: Res<Tuned<RecorderTuning>>,
    ended: Option<Res<DiveEnded>>,
    subs: Query<&Vessel>,
    mut state: ResMut<RecorderState>,
    mut sounds: MessageWriter<SoundEmitted>,
) {
    sounds.write_batch(state.beacons(tick.0, &tuning).into_iter().map(SoundEmitted));
    let sub = subs.iter().next().map(|v| SubAtDock {
        pos: v.state.pos,
        speed_mps: v.state.vel.length(),
    });
    if state.dock_step(sub, ended.is_some(), &tuning) {
        let recorders = state.aboard();
        info!(
            "tick {}: docked at the buoy with {recorders} recorder(s): extraction",
            tick.0
        );
        commands.insert_resource(ExtractionRequested { recorders });
    }
}

fn hash_recorders(state: Option<Res<RecorderState>>, mut hash: ResMut<StateHash>) {
    if let Some(s) = state {
        hash.add("recorders", |h| s.hash_into(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuning() -> RecorderTuning {
        RecorderTuning::default()
    }

    fn still() -> PilotCommand {
        PilotCommand::default()
    }

    fn press() -> PilotCommand {
        PilotCommand {
            actions: vec![PilotAction::Manipulator],
            ..Default::default()
        }
    }

    fn state() -> RecorderState {
        RecorderState::new(
            &[
                TrenchPos::new(0.0, 0.0, 100.0),
                TrenchPos::new(50.0, 0.0, 100.0),
            ],
            Some(TrenchPos::new(0.0, 100.0, 50.0)),
            0,
        )
    }

    #[test]
    fn shipped_defaults_validate_and_bad_values_do_not() {
        let t = tuning();
        assert_eq!(t.validate(), Ok(()));
        assert_eq!((t.work_ticks(), t.dock_ticks()), (180, 300));
        assert_eq!(t.test_sector.recorders.len(), 3);
        for bad in [
            RecorderTuning {
                reach_m: 0.0,
                ..t.clone()
            },
            RecorderTuning {
                work_s: f32::NAN,
                ..t.clone()
            },
            RecorderTuning {
                lever_deadzone: 1.0,
                ..t.clone()
            },
            RecorderTuning {
                dock_max_speed_mps: -1.0,
                ..t.clone()
            },
            RecorderTuning {
                recorder_beacon: BeaconSpec {
                    period_s: 0.0,
                    ..t.recorder_beacon
                },
                ..t.clone()
            },
            RecorderTuning {
                test_sector: SectorSites {
                    recorders: vec![TrenchPos::new(f32::NAN, 0.0, 0.0)],
                    buoy: None,
                },
                ..t.clone()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_arm_takes_its_time_and_recovers_the_nearest() {
        let t = tuning();
        let mut s = state();
        let at = TrenchPos::new(1.0, 0.0, 96.0);
        s.arm_step(&press(), Some(at), false, 10, &t);
        assert!(s.worked);
        assert_eq!(
            s.arm,
            Arm::Working {
                target: 0,
                elapsed_ticks: 1
            }
        );
        for tick in 11..10 + 179 {
            // Pressing again while it works changes nothing.
            let cmd = if tick == 50 { press() } else { still() };
            s.arm_step(&cmd, Some(at), false, tick, &t);
            assert!(s.worked && matches!(s.arm, Arm::Working { .. }), "{tick}");
        }
        assert_eq!(s.aboard(), 0);
        s.arm_step(&still(), Some(at), false, 189, &t);
        assert!(s.worked, "the last tick works too");
        assert_eq!(s.arm, Arm::Idle);
        assert_eq!(s.aboard(), 1);
        assert_eq!(s.recorders[0].recovered_tick, Some(189));
        assert_eq!(s.notice.map(|n| n.outcome), Some(ArmOutcome::Recovered));
        // It is gone: nothing more in reach here.
        assert_eq!(s.in_reach(at, t.reach_m), None);
        s.arm_step(&press(), Some(at), false, 200, &t);
        assert!(!s.worked);
        assert_eq!(
            s.notice.map(|n| n.outcome),
            Some(ArmOutcome::NothingInReach)
        );
    }

    #[test]
    fn input_drift_and_death_cancel_the_arm() {
        let t = tuning();
        let at = TrenchPos::new(0.0, 0.0, 95.0);
        let cancel = |cmd: PilotCommand, sub: Option<TrenchPos>, dead: bool| {
            let mut s = state();
            s.arm_step(&press(), Some(at), false, 1, &t);
            s.arm_step(&cmd, sub, dead, 2, &t);
            assert_eq!(s.arm, Arm::Idle, "{cmd:?} {sub:?} {dead}");
            assert!(!s.worked);
            assert_eq!(s.notice.map(|n| n.outcome), Some(ArmOutcome::Cancelled));
            assert_eq!(s.aboard(), 0);
        };
        cancel(
            PilotCommand {
                throttle: 0.2,
                ..still()
            },
            Some(at),
            false,
        );
        cancel(
            PilotCommand {
                yaw: -0.5,
                ..still()
            },
            Some(at),
            false,
        );
        cancel(
            PilotCommand {
                actions: vec![PilotAction::Retrim],
                ..still()
            },
            Some(at),
            false,
        );
        cancel(still(), Some(TrenchPos::new(0.0, 0.0, 90.0)), false);
        cancel(still(), Some(at), true);
        // Switches and the trim lever are not input; a tiny lever is not.
        let mut s = state();
        s.arm_step(&press(), Some(at), false, 1, &t);
        let cmd = PilotCommand {
            scrubber: false,
            heater: false,
            silent_running: true,
            trim: pinger_agent_protocol::TrimSetting::Positive,
            throttle: 0.01,
            ..still()
        };
        s.arm_step(&cmd, Some(at), false, 2, &t);
        assert!(s.worked);
        // A start with the throttle open cancels at once.
        let mut s = state();
        let cmd = PilotCommand {
            throttle: 1.0,
            ..press()
        };
        s.arm_step(&cmd, Some(at), false, 1, &t);
        assert_eq!(
            (s.arm, s.worked, s.notice.map(|n| n.outcome)),
            (Arm::Idle, false, Some(ArmOutcome::Cancelled))
        );
    }

    #[test]
    fn beacons_click_on_their_phase_until_recovered() {
        let t = tuning();
        let mut s = state();
        let period = t.recorder_beacon.period_ticks();
        let mut ticks: Vec<(u64, EmissionKind, f32)> = Vec::new();
        for tick in 1..=300 {
            for e in s.beacons(tick, &t) {
                ticks.push((tick, e.kind, e.pos.x));
            }
        }
        let rec0: Vec<u64> = ticks
            .iter()
            .filter(|(_, k, x)| *k == EmissionKind::RecorderBeacon && *x == 0.0)
            .map(|(t, ..)| *t)
            .collect();
        assert_eq!(rec0, [period, 2 * period, 3 * period]);
        let rec1: Vec<u64> = ticks
            .iter()
            .filter(|(_, k, x)| *k == EmissionKind::RecorderBeacon && *x == 50.0)
            .map(|(t, ..)| *t)
            .collect();
        assert_eq!(rec1[0], period / 2, "spread over the period");
        // Q301: the buoy pings from the start, a recorder aboard or not.
        let buoy_ticks = |s: &RecorderState| -> Vec<u64> {
            (1..=300)
                .filter(|&tick| {
                    s.beacons(tick, &t)
                        .iter()
                        .any(|e| e.kind == EmissionKind::BuoyBeacon)
                })
                .collect()
        };
        assert_eq!(buoy_ticks(&s), [75, 225]);
        let mut laden = s.clone();
        laden.recorders[1].recovered_tick = Some(1);
        assert_eq!(buoy_ticks(&laden), [75, 225]);
        let e = s.beacons(period, &t)[0];
        assert_eq!(e.kind, EmissionKind::RecorderBeacon);
        assert_eq!(
            (e.source_level_db, e.band, e.duration_s),
            (94.0, Band::High, 0.1)
        );
        s.recorders[0].recovered_tick = Some(1);
        assert!(
            (1..=300)
                .flat_map(|tick| s.beacons(tick, &t))
                .all(|e| e.kind != EmissionKind::RecorderBeacon || e.pos.x != 0.0),
            "a recovered recorder is silent"
        );
    }

    #[test]
    fn part_of_the_contract_docks_only_after_the_arm_hooks_the_line() {
        let t = tuning();
        let at_buoy = TrenchPos::new(0.0, 95.0, 52.0);
        let still_at = |pos| {
            Some(SubAtDock {
                pos,
                speed_mps: 0.0,
            })
        };
        let mut s = RecorderState {
            contract: 2,
            ..state()
        };
        s.recorders[1].recovered_tick = Some(1);
        assert!(!s.haul_complete() && !s.dock_ready());
        for _ in 0..1000 {
            assert!(
                !s.dock_step(still_at(at_buoy), false, &t),
                "idling beside the buoy"
            );
        }
        assert_eq!(s.dock_progress(&t), None);
        // The arm away from the buoy finds nothing and hooks nothing.
        s.arm_step(
            &press(),
            Some(TrenchPos::new(0.0, 60.0, 50.0)),
            false,
            5,
            &t,
        );
        assert!(!s.dock_hooked);
        assert_eq!(
            s.notice.map(|n| n.outcome),
            Some(ArmOutcome::NothingInReach)
        );
        // At the buoy it hooks the line; the dock then counts.
        s.notice = None;
        s.arm_step(&press(), Some(at_buoy), false, 6, &t);
        assert!(s.dock_hooked && s.dock_ready());
        assert_eq!(s.notice, None);
        assert!(!s.dock_step(still_at(at_buoy), false, &t));
        assert_eq!(s.dock_ticks, 1);
        // Leaving the buoy lets go of the line.
        assert!(!s.dock_step(still_at(TrenchPos::new(0.0, 60.0, 50.0)), false, &t));
        assert!(!s.dock_hooked);
        for _ in 0..1000 {
            assert!(!s.dock_step(still_at(at_buoy), false, &t));
        }
        // The whole contract docks by itself, and the arm hooks nothing.
        s.recorders[0].recovered_tick = Some(2);
        assert!(s.haul_complete());
        s.arm_step(&press(), Some(at_buoy), false, 7, &t);
        assert!(!s.dock_hooked);
        for _ in 1..t.dock_ticks() {
            assert!(!s.dock_step(still_at(at_buoy), false, &t));
        }
        assert!(s.dock_step(still_at(at_buoy), false, &t));
        // Q302: with nothing aboard the arm hooks the line all the same,
        // and the buoy takes the sub up empty-handed.
        let mut s = RecorderState {
            contract: 2,
            ..state()
        };
        for _ in 0..1000 {
            assert!(!s.dock_step(still_at(at_buoy), false, &t), "not hooked");
        }
        s.arm_step(&press(), Some(at_buoy), false, 8, &t);
        assert!(s.dock_hooked && s.dock_ready());
        assert_eq!(s.notice, None, "the hook is not a miss");
        for _ in 1..t.dock_ticks() {
            assert!(!s.dock_step(still_at(at_buoy), false, &t));
        }
        assert!(s.dock_step(still_at(at_buoy), false, &t));
        assert_eq!(s.aboard(), 0);
    }

    #[test]
    fn docking_needs_a_recorder_stillness_and_time() {
        let t = tuning();
        let buoy = TrenchPos::new(0.0, 100.0, 50.0);
        let at = |speed_mps| {
            Some(SubAtDock {
                pos: TrenchPos::new(0.0, 95.0, 52.0),
                speed_mps,
            })
        };
        let mut s = state();
        assert!(s.at_buoy(buoy, &t));
        for _ in 0..1000 {
            assert!(
                !s.dock_step(at(0.0), false, &t),
                "nothing aboard, not hooked"
            );
        }
        assert_eq!(s.dock_progress(&t), None);
        s.recorders[1].recovered_tick = Some(1);
        for i in 1..t.dock_ticks() {
            assert!(!s.dock_step(at(0.1), false, &t));
            assert_eq!(s.dock_ticks, i);
        }
        // Too fast: the count starts again.
        assert!(!s.dock_step(at(0.5), false, &t));
        assert_eq!(s.dock_ticks, 0);
        // The arm at work: no docking either.
        s.dock_step(at(0.0), false, &t);
        s.arm = Arm::Working {
            target: 0,
            elapsed_ticks: 5,
        };
        assert!(!s.dock_step(at(0.0), false, &t));
        assert_eq!(s.dock_ticks, 0);
        s.arm = Arm::Idle;
        for _ in 1..t.dock_ticks() {
            assert!(!s.dock_step(at(0.0), false, &t));
        }
        assert!(s.dock_step(at(0.0), false, &t), "5 s docked");
        assert!(s.extraction_requested);
        assert!(!s.dock_step(at(0.0), false, &t), "only once");
        // Dead or away: never.
        let mut s = state();
        s.recorders[0].recovered_tick = Some(1);
        for _ in 0..1000 {
            assert!(!s.dock_step(at(0.0), true, &t));
            assert!(!s.dock_step(
                Some(SubAtDock {
                    pos: TrenchPos::new(0.0, 80.0, 50.0),
                    speed_mps: 0.0
                }),
                false,
                &t
            ));
        }
    }

    #[test]
    fn the_cargo_panel_reads_the_state() {
        let t = tuning();
        let mut s = state();
        let at = TrenchPos::new(0.0, 3.0, 100.0);
        let p = HudCargo::read(&s, at, 1, 3, &t);
        assert_eq!(
            (p.recorders, p.recorders_total, p.in_reach, p.arm),
            (0, 3, true, ArmLamp::Idle)
        );
        s.arm_step(&press(), Some(at), false, 1, &t);
        for tick in 2..=90 {
            s.arm_step(&still(), Some(at), false, tick, &t);
        }
        let p = HudCargo::read(&s, at, 90, 3, &t);
        assert_eq!((p.arm, p.arm_pct), (ArmLamp::Working, 50));
        s.arm_step(
            &PilotCommand {
                yaw: 1.0,
                ..still()
            },
            Some(at),
            false,
            91,
            &t,
        );
        assert_eq!(HudCargo::read(&s, at, 91, 3, &t).arm, ArmLamp::Cancelled);
        assert_eq!(HudCargo::read(&s, at, 91 + 120, 3, &t).arm, ArmLamp::Idle);
        assert!(!HudCargo::read(&s, TrenchPos::new(0.0, 7.0, 100.0), 1, 3, &t).in_reach);
    }

    #[test]
    fn hash_sees_the_state() {
        let hash = |s: &RecorderState| {
            let mut h = StableHasher::new();
            s.hash_into(&mut h);
            h.finish()
        };
        let t = tuning();
        let mut s = state();
        let h0 = hash(&s);
        s.arm_step(&press(), Some(TrenchPos::new(0.0, 0.0, 99.0)), false, 1, &t);
        let h1 = hash(&s);
        assert_ne!(h0, h1);
        s.dock_ticks = 3;
        assert_ne!(hash(&s), h1);
    }
}

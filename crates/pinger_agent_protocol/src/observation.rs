//! The parts of an [`Observation`](crate::Observation) beyond the scope and
//! screenshot (P2-14): the cockpit gauges (P2-12), the fathometer (P2-11),
//! felt impacts (P2-13), what the hydrophone hears (P3-10), and the
//! oracle-only world truth.
//!
//! These mirror game-side perception types (`pinger::perception`) so this
//! crate stays engine-free; the game converts (`pinger::agent::observe`).
//!
//! **Fair** types hold only what a player in the sub can read off the
//! instruments or feel, at the instruments' precision: the gauges and their
//! alarms, the fathometer strip, the jolt of a hit. Never the sub's
//! position, the map, creature data or values no gauge shows. **Oracle**
//! types ([`OracleVessel`], [`OracleSector`]) carry exactly those and only
//! ever appear inside [`OracleObservation`](crate::OracleObservation).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{ConsoleView, PingKind, TrimSetting};
use crate::oracle::{OracleResources, OracleSwitches};

/// What an observation includes, chosen at session start (`reset`). Costly
/// parts are opt-in.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ObsConfig {
    /// Include the scope ([`ScopeFrame`](crate::ScopeFrame), P1-13) when the
    /// backend has one (the CPU backend). Default on.
    pub scope: bool,
    /// Add the scope's PNG raster (`ScopeFrame.png`) for vision agents.
    /// Default off.
    pub scope_png: bool,
    /// Include the CRT screenshot (`headless-gpu` only, P1-14). Costs a GPU
    /// readback every tick while time runs and a PNG encode per observation.
    /// Default off.
    pub screenshot: bool,
    /// Include the fathometer's 60 s trace (up to 600 samples). Without it
    /// the fathometer still carries the caret, scale, blips and warnings.
    /// Default on.
    pub fathometer_trace: bool,
    /// `Observation.events` holds the events of the last this many game
    /// seconds. Default 10.
    pub recent_events_s: f32,
    /// ... and at most this many (the newest). Default 64.
    pub max_events: u32,
    /// Include the visible dots of the passive ambient sweep
    /// ([`PassiveReadout::dots`], P2-18; a few hundred near walls). Without
    /// them the readout still carries the beam bearing and range. Default on.
    pub passive_dots: bool,
    /// On the oracle channel, include the dive's navigation graphs
    /// ([`OracleObservation::nav`](crate::OracleObservation::nav), P3-11, and
    /// [`OracleObservation::sub_nav`](crate::OracleObservation::sub_nav),
    /// P4-11) in every observation during a dive. Ignored on the fair
    /// channel. Default on.
    pub oracle_nav: bool,
}

impl Default for ObsConfig {
    fn default() -> Self {
        Self {
            scope: true,
            scope_png: false,
            screenshot: false,
            fathometer_trace: true,
            recent_events_s: 10.0,
            max_events: 64,
            passive_dots: true,
            oracle_nav: true,
        }
    }
}

/// How bad a warning or alarm is. Ordered: `warning < critical < failure`.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Amber: act soon.
    #[default]
    Warning,
    /// Red: act now.
    Critical,
    /// The resource has run out (battery flat, O2 exhausted, CO2 blackout,
    /// hull breached).
    Failure,
}

/// What a cockpit alarm is about. Mirrors `pinger::perception::hud::WarningKind`.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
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
    /// Deeper than the hull's rating.
    OverDepth,
    /// The sonar is knocked out: pings are refused.
    SonarFault,
    /// The thrusters are knocked out: no thrust or yaw.
    ThrusterFault,
    /// The CO₂ scrubber is knocked out: no CO₂ removal.
    ScrubberFault,
}

/// One lit alarm on the cockpit's alarm panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HudWarning {
    /// What it is about.
    pub kind: WarningKind,
    /// How bad.
    pub severity: Severity,
}

/// The ballast pump lamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PumpLamp {
    /// The pumps are quiet.
    #[default]
    Idle,
    /// Taking on water (getting heavier).
    Filling,
    /// Pumping water out (getting lighter).
    Emptying,
}

/// A system switch lamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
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

/// The system switch panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct HudSystems {
    /// CO2 scrubber.
    pub scrubber: SwitchLamp,
    /// Thrusters.
    pub thrusters: SwitchLamp,
}

/// The impact lamp: a hull impact felt within the HUD's impact window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HudImpact {
    /// Which side of the hull hit.
    pub side: HullSide,
    /// Whether it hurt.
    pub severity: ImpactSeverity,
}

/// The ready lamps of the sonar capacitor gauge, one per ping kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SonarReady {
    /// Enough charge for a Tick.
    pub tick: bool,
    /// Enough charge for a Sweep.
    pub sweep: bool,
}

/// The sonar capacitor's approximate gauge (P2-17): lit segments and ready
/// lamps, never the exact charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SonarGauge {
    /// Segments on the gauge.
    pub segments: u8,
    /// Segments lit, `0..=segments`.
    pub lit: u8,
    /// Ready lamps.
    pub ready: SonarReady,
}

/// The cockpit gauges (P2-12), at the precision the gauges show, during a
/// dive. Mirrors `pinger::perception::HudState`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct HudFrame {
    /// Depth gauge, metres (positive down), to 0.1 m.
    pub depth_m: f32,
    /// The hull's depth rating, metres, to 1 m.
    pub depth_rating_m: f32,
    /// Compass, whole degrees `0..=359` (0 = north, clockwise).
    pub heading_deg: u16,
    /// Speed log along the heading, m/s (astern negative), to 0.1 m/s.
    pub speed_mps: f32,
    /// Engine telegraph: effective throttle, percent `-100..=100`.
    pub throttle_pct: i16,
    /// The propeller is cavitating (loud).
    pub cavitating: bool,
    /// Silent running is engaged.
    pub silent_running: bool,
    /// Trim lever.
    pub trim: TrimSetting,
    /// Ballast pump lamp.
    pub pumps: PumpLamp,
    /// Battery charge, whole percent.
    pub battery_pct: f32,
    /// Ammeter, W, to 10 W.
    pub power_w: u32,
    /// O2 supply left, whole percent.
    pub o2_pct: f32,
    /// Cabin CO2, percent of the air, to 0.1 %.
    pub co2_pct: f32,
    /// Hull integrity, whole percent.
    pub hull_pct: f32,
    /// System switch lamps.
    pub systems: HudSystems,
    /// Lit alarms, at most one per kind (its worst level), in kind order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<HudWarning>,
    /// A hull impact felt recently.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact: Option<HudImpact>,
    /// The sonar capacitor gauge (P2-17); absent until the capacitor exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sonar: Option<SonarGauge>,
    /// Clatter charges (decoys, P3-07) left in the rack: what
    /// `PilotAction::Decoy` can still throw. Absent outside a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoys: Option<u8>,
    /// The scope's range switch (Q256): the radius the scope shows now,
    /// whole metres. `PilotAction::ScopeRange` flips it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_range_m: Option<u16>,
    /// The recorders aboard, the manipulator arm and the buoy dock (P6-02).
    /// Absent outside a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cargo: Option<CargoFrame>,
    /// Which view of the cockpit console is up (Q270): the whole console or
    /// one instrument large (`PilotAction::Focus` changes it). Every other
    /// field is there whatever the view.
    pub view: ConsoleView,
    /// Systems knocked out by hard impacts (Q286): which system and the
    /// seconds left until it comes back, absent when nothing is out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub faults: Vec<FaultReadout>,
}

/// A system knocked out by a hard impact (Q286), as the annunciator shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FaultReadout {
    /// Which system is out.
    pub kind: WarningKind,
    /// Seconds left until it comes back, rounded up to a whole second.
    pub seconds: u32,
}

/// What the manipulator arm is doing, as its lamp shows it (P6-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArmLamp {
    /// Stowed.
    #[default]
    Idle,
    /// Working on a recorder (`arm_pct` says how far).
    Working,
    /// It just secured a recorder (shown for a moment).
    Recovered,
    /// It just stopped short: the pilot moved the levers or acted, or the
    /// recorder drifted out of reach (shown for a moment).
    Cancelled,
    /// `Manipulator` with no recorder in reach (shown for a moment).
    NothingInReach,
    /// It just took the bottle of air (shown for a moment, Q326).
    AirAboard,
}

/// How an attempt of the manipulator arm ended (Q311): the three results
/// [`ArmLamp`] shows for a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArmOutcome {
    /// A recorder is aboard.
    Recovered,
    /// It stopped short: the pilot moved the levers or acted, or the
    /// recorder drifted out of reach.
    Cancelled,
    /// `Manipulator` with no recorder in reach.
    NothingInReach,
    /// The bottle of air is aboard (Q326).
    AirAboard,
}

/// What the current leg of Moss's guidance ends at (Q255).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GuidanceGoal {
    /// A point on the way: the mouth of a passage, the middle of a chamber.
    #[default]
    Waypoint,
    /// A flight recorder: bring the arm to it.
    Recorder,
    /// The extraction buoy: dock there. Known only with the whole contract
    /// aboard (Q326).
    Buoy,
    /// The drone with the bottle of air (Q326): take it with the arm.
    Air,
}

/// A place on the briefing's map (Q324), relative to where the dive starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MapPoint {
    /// Metres east of the start (negative: west), to the nearest 10 m.
    pub east_m: i32,
    /// Metres north of the start (negative: south), to the nearest 10 m.
    pub north_m: i32,
    /// Depth, to the nearest 5 m.
    pub depth_m: i32,
}

/// A room on the briefing's map (Q324).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MapRoom {
    /// Its number; [`MapPassage`]s name their rooms by it.
    pub id: u32,
    /// Its middle.
    pub at: MapPoint,
    /// How far its walls stand from the middle, about, metres.
    pub radius_m: u32,
    /// Depth of its ceiling, to the nearest 5 m.
    pub top_m: i32,
    /// Depth of its floor, to the nearest 5 m.
    pub bottom_m: i32,
    /// Flight recorders somewhere in this room. The map marks the room, not
    /// the spot.
    #[serde(skip_serializing_if = "is_zero")]
    pub recorders: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A main passage on the briefing's map (Q324).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MapPassage {
    /// The room it starts in ([`MapRoom::id`]).
    pub from: u32,
    /// The room it ends in.
    pub to: u32,
    /// How far its walls stand from its middle, about, metres.
    pub radius_m: u32,
    /// The way along its middle, from room to room.
    pub path: Vec<MapPoint>,
}

/// The support ship's map of the sector, on the `briefing` screen only
/// (Q324): a human sees it as a turning wireframe. It shows the rooms, the
/// main passages, which rooms hold recorders, where the dive starts and the
/// buoy. It does **not** show the blind side passages, and it warns of
/// nothing that lives there. It is gone once the dive begins.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BriefingMapFrame {
    /// The room the dive starts in ([`MapRoom::id`]).
    pub start_room: u32,
    /// The depth the dive starts at, to the nearest 5 m.
    pub start_depth_m: i32,
    /// The way the bow points then, to the nearest 5 degrees (0 north,
    /// clockwise).
    pub start_heading_deg: u16,
    /// Where the extraction buoy hangs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buoy: Option<MapPoint>,
    /// Depths of the thermal layers, to the nearest 5 m, shallowest first.
    pub layers_m: Vec<i32>,
    /// The rooms.
    pub rooms: Vec<MapRoom>,
    /// The main passages between them.
    pub passages: Vec<MapPassage>,
}

/// Moss's guidance (Q255, Q259), in a dive: the support ship calls the next
/// leg of the way to the nearest recorder still on the floor, then to the
/// buoy. It knows the chart but not where the sub is, only where it last
/// fixed it, so the call is a compass point and a rough distance from that
/// fix and does not change until the next fix (a ping buys one). The
/// cockpit shows it as Moss's line of text, the age of the fix and one mark
/// on the scope's rim. Fair: it is what a human pilot is told, no more.
/// Never coordinates and never the way beyond the next point.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct GuidanceFrame {
    /// Legs called so far this dive, from 1. A new number means Moss called
    /// a new leg (`call`).
    pub leg: u32,
    /// What the leg ends at.
    pub goal: GuidanceGoal,
    /// The direction Moss called: the compass point from the **last fix of
    /// the sub** to the leg's end, as that point's bearing in whole degrees
    /// (0 north, clockwise; with eight points 0, 45, 90, ...). Not the
    /// bearing from where the sub is now (Q259).
    pub bearing_deg: u16,
    /// The distance Moss called: over the ground from that fix to the leg's
    /// end, rounded (to the nearest 10 m as shipped), metres. On a recorder
    /// leg a fix within 20 m is called to the nearest 5 m, and 0 means the
    /// recorder is right under or above the fix (Q291).
    pub distance_m: u32,
    /// The charted depth of the leg's end, whole metres.
    pub depth_m: i32,
    /// On a recorder leg (Q291): how far the recorder lies **below that
    /// fix**, rounded (to the nearest 5 m as shipped), metres; negative
    /// when it is above, 0 when level. This is what Moss says in place of
    /// the depth ("ABOUT 20 METRES BELOW YOU"). Absent on other legs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down_m: Option<i32>,
    /// The tick of the fix the call stands on. The surface fixes the sub
    /// when the dive starts, on each of the sub's own pings and when a
    /// recorder comes aboard, only while the link is up.
    pub fix_tick: u64,
    /// The acoustic link is up. While it is down (after a thermocline
    /// crossing) no fix is taken and no leg is called.
    pub link: bool,
    /// Moss's last call, as the cockpit prints it.
    pub call: String,
    /// The tick of that call.
    pub call_tick: u64,
    /// Where the extraction buoy hangs, read from the last fix (Q301): a
    /// ring on the scope's rim, which takes the place of the leg's mark. Only
    /// on the leg that ends at the buoy (`goal` `buoy`, Q358).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buoy_mark: Option<BuoyBearing>,
    /// Moss has turned the legs to the buoy (Q300): the sub's air only
    /// just covers the way there (or the oxygen alarm went critical), and
    /// from then on the legs lead to the buoy whatever recorders wait. Or
    /// the CO2 or battery alarm is critical (Q306): then only until it is
    /// not.
    pub turn_back: bool,
}

/// The buoy's rim mark (Q301): which way the extraction buoy hangs and
/// roughly how far, **straight from the last fix of the sub**, not along
/// the passages and not from where the sub is now. Only on the leg that
/// ends at the buoy (Q358). Like the leg it only changes with a fix (a ping
/// buys one), and is held while the link is down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BuoyBearing {
    /// The compass point from that fix to the buoy, as the point's bearing
    /// in whole degrees (0 north, clockwise; one of eight as shipped).
    pub bearing_deg: u16,
    /// The distance over the ground from that fix to the buoy, rounded (to
    /// the nearest 10 m as shipped), metres. 0: the fix was at the buoy.
    pub distance_m: u32,
    /// How far the buoy hangs below that fix, rounded (to the nearest 5 m
    /// as shipped), metres; negative when it is above, 0 when level.
    pub down_m: i32,
    /// The tick of that fix.
    pub fix_tick: u64,
}

/// The cargo panel (P6-02): recorders aboard, the arm, the buoy dock. Only
/// what the cockpit shows: never where a recorder or the buoy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CargoFrame {
    /// Recorders aboard (recovered by the arm this dive).
    pub recorders_aboard: u8,
    /// Recorders the contract asks for.
    pub recorders_total: u8,
    /// A recorder is within the arm's reach: `Manipulator` would start on it
    /// ("RECORDER IN REACH").
    pub in_reach: bool,
    /// The arm.
    pub arm: ArmLamp,
    /// How far the arm's work has got, whole percent (0 unless working).
    pub arm_pct: u8,
    /// The hull is at the buoy's dock (within the dock radius).
    pub at_buoy: bool,
    /// At the buoy and holding still would dock: the whole contract is
    /// aboard. (With `air` `none`, a recording from before Q326, also after a
    /// `Manipulator` at the buoy hooked its line, Q242.)
    pub dock_ready: bool,
    /// Docking at the buoy, whole percent: present while the sub holds
    /// still at the dock with `dock_ready`; at 100 the dive
    /// ends in extraction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docking_pct: Option<u8>,
    /// The one spare bottle of air (Q326).
    pub air: AirLamp,
    /// `CallAir` would send for it now: one is left, the link is up and the
    /// O2 gauge low enough.
    pub air_callable: bool,
    /// The drone waits within the arm's reach: `Manipulator` takes its
    /// bottle, as it would a recorder.
    pub air_in_reach: bool,
    /// Seconds until the drone is there, while it is on its way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub air_eta_s: Option<u16>,
    /// Seconds until the bottle aboard is empty, while it feeds the cabin
    /// (Q355): the O2 gauge climbs that long.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub air_flow_s: Option<u16>,
}

/// The spare bottle of air (Q326).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AirLamp {
    /// The dive's rules have none (recordings from before Q326).
    #[default]
    None,
    /// One waits on the surface.
    Ready,
    /// A drone is bringing it (`air_eta_s`), loudly.
    Coming,
    /// The drone waits with it; Moss's legs lead there.
    Waiting,
    /// Used: there is no other.
    Spent,
}

/// One fathometer sounding. Mirrors `pinger::perception::TraceSample`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FathometerSample {
    /// Game time of the sounding, seconds.
    pub t_s: f64,
    /// The sub's depth then, metres.
    pub depth_m: f32,
    /// Depth of the nearest rock above, metres; absent if open or out of range.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ceiling_m: Option<f32>,
    /// Depth of the nearest rock below, metres; absent if open or out of range.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor_m: Option<f32>,
    /// That floor is soft (Q356): silt, a weak and blurred echo, where rock
    /// draws a hard line. Absent when it is hard.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub floor_soft: bool,
}

/// Which way a vertical echo came back from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EchoSurface {
    /// Rock above the sub.
    Ceiling,
    /// Rock below the sub.
    Floor,
}

/// A heard vertical echo of an own ping. Mirrors `pinger::perception::EchoBlip`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FathometerBlip {
    /// Up or down.
    pub surface: EchoSurface,
    /// Depth of the rock that returned it, metres.
    pub depth_m: f32,
    /// A weak, blurred echo: a silt floor's (Q356). Absent when it is hard.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub soft: bool,
    /// When the ping started, game seconds.
    pub ping_t_s: f64,
    /// When the return reached the sub, game seconds.
    pub heard_t_s: f64,
}

/// The fathometer strip (P2-11), during a dive. Mirrors
/// `pinger::perception::FathometerState`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FathometerFrame {
    /// Game time of this state, seconds.
    pub now_s: f64,
    /// Seconds between soundings.
    pub sample_period_s: f32,
    /// Seconds of history the trace spans when full.
    pub history_s: f32,
    /// Soundings, oldest first (empty when `ObsConfig.fathometer_trace` is off).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trace: Vec<FathometerSample>,
    /// The caret: the sub's depth, metres.
    pub depth_m: f32,
    /// Vertical speed, m/s, positive down.
    pub v_z_mps: f32,
    /// Depth at the top of the auto-ranged scale, metres.
    pub range_top_m: f32,
    /// Depth at the bottom of the scale, metres.
    pub range_bottom_m: f32,
    /// The crush line (the hull's depth rating), metres.
    pub crush_depth_m: f32,
    /// Thermocline depths on the scale, metres, shallowest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub thermoclines_m: Vec<f32>,
    /// Which water layer the sub is in: the number of thermoclines above
    /// it (0 = above them all). The strip tints the layers alternately (even
    /// warm, odd cold) and the caret takes its layer's tint.
    pub water_layer: u8,
    /// The nearest thermocline above the strip's top, if within the
    /// marker's range: its depth, metres (an amber marker on the top edge).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer_above_m: Option<f32>,
    /// The nearest thermocline below the strip's bottom, likewise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer_below_m: Option<f32>,
    /// Heard echoes still shown, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blips: Vec<FathometerBlip>,
    /// Rising into the ceiling soon.
    pub ceiling_warning: bool,
    /// Sinking into the floor soon.
    pub floor_warning: bool,
    /// Water between the hull's top and the ceiling over the sub, metres
    /// (Q257); absent when open above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearance_up_m: Option<f32>,
    /// Water between the hull's bottom and the floor under the sub, likewise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearance_down_m: Option<f32>,
    /// The look-ahead of the last own ping (Q257): the ceiling and floor
    /// along its bearing. Absent without a recent ping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<FathometerAhead>,
}

/// The ceiling and floor ahead, as the last own ping saw them (Q257). A
/// ping paints it along its bearing (the heading; a Sweep's own aim) at the
/// ping's depth; samples appear as their returns come back, the next ping
/// replaces it and it is dropped after about 12 s. Mirrors
/// `pinger::perception::fathometer::AheadProfile`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FathometerAhead {
    /// When the ping started, simulation seconds.
    pub ping_t_s: f64,
    /// The compass bearing the profile runs along, degrees `[0, 360)`.
    pub bearing_deg: f32,
    /// How far this ping's profile reaches, metres (a Sweep reaches farthest).
    pub reach_m: f32,
    /// How far the sub has come along the bearing since the ping, metres:
    /// the sample at `range_m` is `range_m - advanced_m` ahead now.
    pub advanced_m: f32,
    /// Rock closes the way at the ping's depth this far along, metres:
    /// nothing beyond is seen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_m: Option<f32>,
    /// The samples whose returns are back, nearest first.
    pub samples: Vec<FathometerAheadSample>,
}

/// One sample of a [`FathometerAhead`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FathometerAheadSample {
    /// Metres along the bearing from where the ping was made.
    pub range_m: f32,
    /// Depth of the ceiling there, metres; absent if open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ceiling_m: Option<f32>,
    /// Depth of the floor there, metres; absent if open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor_m: Option<f32>,
    /// That floor is soft: silt (Q356). Absent when it is hard.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub floor_soft: bool,
}

/// Whether a hit hurt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactSeverity {
    /// No hull damage.
    Scrape,
    /// The hull lost integrity.
    Damaging,
}

/// Which way the sub went through a thermocline (P5-04).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrossingDirection {
    /// Down through it (deeper).
    Down,
    /// Up through it.
    Up,
}

/// The side of the hull that hit, in the sub's own frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HullSide {
    /// Ahead.
    Bow,
    /// Behind.
    Stern,
    /// Right.
    Starboard,
    /// Left.
    Port,
    /// Underneath.
    Keel,
    /// Above.
    Top,
}

/// One hull impact as the pilot feels it (P2-13). Mirrors
/// `pinger::perception::ImpactFeel`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImpactFelt {
    /// Fixed tick of the hit.
    pub tick: u64,
    /// Closing speed into the wall, m/s (how hard it felt).
    pub speed_mps: f32,
    /// Whether it hurt.
    pub severity: ImpactSeverity,
    /// Which side hit.
    pub side: HullSide,
}

/// The impacts of this dive as felt (P2-13).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ImpactReadout {
    /// The most recent hit, if any this dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<ImpactFelt>,
    /// Hits felt this dive (scrapes included).
    pub count: u32,
}

/// One ping that did not fire for lack of capacitor charge (P2-17): the
/// pilot heard a dry click instead.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PingRefusal {
    /// The fixed tick of the refusal.
    pub tick: u64,
    /// The ping kind that did not fire.
    pub kind: PingKind,
}

/// Refused pings this dive, as the pilot perceives them (P2-17). The
/// capacitor gauge itself is [`HudFrame::sonar`]; the exact charge is oracle
/// data ([`OracleSonar`]).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SonarReadout {
    /// The most recent refusal this dive, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_refused: Option<PingRefusal>,
    /// Pings refused this dive.
    pub refused_count: u32,
}

/// One dot of the passive ambient sweep as the scope shows it (P2-18):
/// where it is relative to the sub, already jittered and quantised, and how
/// bright.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PassiveDot {
    /// Metres east of the sub (west negative), to 0.5 m.
    pub east_m: f32,
    /// Metres north of the sub (south negative), to 0.5 m.
    pub north_m: f32,
    /// Displayed brightness `1..=255` (the CRT's tone of its fading glow;
    /// even a fresh dot on rock stays far below a ping's glow).
    pub intensity: u8,
}

/// The passive ambient sweep (P2-18), during a dive: a slow, silent beam
/// (one turn every ~10 s, clockwise from north) that faintly paints walls
/// near the sub between pings. The sub's own noise masks it: the louder the
/// sub, the shorter the beam and the grainier the dots. Dots are world-
/// anchored and fade before the beam comes round again. Never the material
/// or the true wall position, never anything beyond the range.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PassiveReadout {
    /// Beam bearing, whole degrees `0..=359` (0 north, clockwise).
    pub bearing_deg: u16,
    /// How far the beam reaches now (the length of its line on the scope),
    /// metres, to 0.5 m.
    pub range_m: f32,
    /// Visible dots, oldest first (absent with `ObsConfig.passive_dots` off).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dots: Vec<PassiveDot>,
}

/// Coarse frequency band of a heard sound (P3-10): `low` hums, thuds and
/// groans; `mid` whines and rushing water; `high` clicks, hisses and
/// crackle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SoundBand {
    /// Hums, thuds, groans; carries furthest.
    #[default]
    Low,
    /// Whines, rushing water.
    Mid,
    /// Clicks, hisses, crackle; absorbed fastest.
    High,
}

/// Where a heard sound seems to come from vertically (P3-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CueElevation {
    /// Clearly above the sub (more than about 10° up).
    Above,
    /// Roughly level.
    #[default]
    Level,
    /// Clearly below.
    Below,
}

/// One sound the sub's hydrophone hears (P3-10, ADR 0008 R3): what a human
/// in the sub would hear, at a human's precision. Never the true origin,
/// the range, or which creature made it beyond its signature.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct HeardCue {
    /// Unique within the dive, increasing with onset. An ongoing cue keeps
    /// its id while it lasts.
    pub id: u64,
    /// What it sounds like: `scrubber`, `thrusters`, `cavitation`,
    /// `pump`, `vent_hiss`, `flood`, `hull_creak`, `impact`,
    /// `ping.tick`, `ping.sweep`, `manipulator.whine` (the arm
    /// at work), the creatures' `latcher.scrape`, `listener.presence` and
    /// `siltback.rush` (something big pouring up out of silt), and
    /// the contract's locator beacons `recorder.beacon` and `buoy.beacon`
    /// (P6-02; the signature sheet of P5-05 adds more; skip unknown ones).
    pub signature_id: String,
    /// Its band.
    pub band: SoundBand,
    /// Level at the hydrophone, whole dB.
    pub level_db: i16,
    /// How far it stands above the noise in its band, whole dB (the noise
    /// includes the sub's own running systems).
    pub snr_db: i16,
    /// Compass bearing it seems to come from, degrees `0..=359` (0 north,
    /// clockwise), jittered and rounded to the hydrophone's precision (5°
    /// steps by default). Absent for `is_self` cues.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bearing_deg: Option<u16>,
    /// Above, level or below.
    pub elevation: CueElevation,
    /// How muffled it sounds, whole dB (`>= 0`; 0 in open water and for
    /// `is_self` cues): the part of its loss on the way spent in rock and
    /// across thermoclines. A human hears it as a duller, darker sound (the
    /// audio lowers its cutoff by it); it never says which, or where.
    pub muffle_db: i16,
    /// It came through at least one thermocline (never for `is_self` cues).
    /// The scope draws such a sound's bearing dashed, in the fathometer's
    /// tint of the water layers next to the sub's own, instead of green.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub across_layer: bool,
    /// The tick it was first heard (after its travel time).
    pub onset_tick: u64,
    /// Ticks it has lasted (so far, if ongoing); at least 1.
    pub duration_ticks: u32,
    /// One of the sub's own sounds (its systems, pings, impacts), heard the
    /// way a pilot hears their own scrubber: never masked, no bearing.
    pub is_self: bool,
}

/// What the hydrophone hears (P3-10), during a dive: the cues sounding now
/// and those that ended in the last ~10 s. A sound appears only once its
/// front has reached the sub and only if it is audible over the ambient and
/// the sub's own noise: running dark lets quieter contacts through.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct HearingReadout {
    /// Cues being heard now, oldest onset first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub active: Vec<HeardCue>,
    /// Cues that ended recently (at most 32), oldest end first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<HeardCue>,
}

/// Why a dive ended (fair: the pilot knows the dive is over, and why).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiveEndCause {
    /// The hull's integrity reached its failure level (0 %: B3, P3-06), by
    /// rock, depth or a Latcher.
    HullBreached,
    /// The O2 supply reached its failure level (`resources.ron`
    /// `oxygen_alarms.failure`, 0 %; P6-01).
    O2Exhausted,
    /// Cabin CO2 reached its failure level (`co2_alarms.failure`, 5 %): the
    /// pilot blacked out (P6-01).
    Co2Blackout,
    /// The battery went flat (`battery_alarms.failure`, 0 %): no thrusters,
    /// scrubber, no way up (P6-01).
    BatteryDead,
    /// The hull breached from a Listener's hit: its contact took hull within
    /// `flow.ron` `listener_blame_s` before the breach (P6-01, open question
    /// Q109).
    Listener,
}

/// The dive is over (P3-06): from this tick on the sub takes no more
/// commands (it drifts dark, its levers ignored). Present only once it has
/// happened, through the death sequence and on the debrief (P6-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiveEnd {
    /// Fixed tick it ended on.
    pub tick: u64,
    /// Why.
    pub cause: DiveEndCause,
}

/// The sonar capacitor's hidden state (oracle only, P2-17).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleSonar {
    /// Exact charge, `[0, 1]`.
    pub charge: f64,
    /// This recharge cycle's jittered duration factor (`1 ± rate_jitter`).
    pub cycle_factor: f64,
}

/// The sub's true state (oracle only).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleVessel {
    /// Hull centre, metres east.
    pub x_m: f32,
    /// Hull centre, metres north.
    pub y_m: f32,
    /// Hull centre depth, metres (positive down).
    pub z_m: f32,
    /// Velocity east, m/s.
    pub vx_mps: f32,
    /// Velocity north, m/s.
    pub vy_mps: f32,
    /// Velocity down, m/s.
    pub vz_mps: f32,
    /// Heading, compass radians (exact).
    pub heading_rad: f32,
    /// Ballast fill fraction, `[0, 1]`.
    pub ballast: f32,
    /// The fill the trim computer takes as neutral.
    pub neutral_trim: f32,
    /// Yaw rate, radians per second, clockwise positive (P3-11).
    pub yaw_rate_rps: f32,
    /// Effective throttle of the last tick, `[-1, 1]` (P3-11).
    pub throttle: f32,
    /// The propeller cavitated in the last tick (P3-11).
    pub cavitating: bool,
    /// The trim lever as the trim computer last saw it (P3-11).
    pub trim: TrimSetting,
    /// Pump flow over the last tick, fill per second, positive = flooding
    /// (P3-11).
    pub pump_flow: f32,
    /// The hull touched rock in the last tick (P3-11).
    pub in_contact: bool,
    /// Exact resource levels (P3-11).
    pub resources: OracleResources,
    /// The system switches as last commanded (P3-11).
    pub switches: OracleSwitches,
    /// The systems actually running (switched on and powered) (P3-11).
    pub powered: OracleSwitches,
}

/// The sector being dived (oracle only).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleSector {
    /// Sector width (east), metres.
    pub width_m: f32,
    /// Sector height (north), metres.
    pub height_m: f32,
    /// Depth of the top slice, metres.
    pub top_m: f32,
    /// Depth of the bottom slice, metres.
    pub bottom_m: f32,
    /// Every thermocline depth, metres, shallowest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub thermoclines_m: Vec<f32>,
    /// Rock density at the sub's hull centre, `[0, 1]`.
    pub density_at_sub: f32,
    /// Depth of the nearest rock above the sub in its column, unlimited range.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ceiling_m: Option<f32>,
    /// Depth of the nearest rock below the sub in its column, unlimited range.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor_m: Option<f32>,
}

//! Oracle-only world truth beyond the sub and the sector (P3-11): the sub's
//! hidden systems, the creatures, and the navigation graph they route on.
//!
//! These types only ever appear inside
//! [`OracleObservation`](crate::OracleObservation), which a session sends
//! only on [`Channel::Oracle`](crate::Channel::Oracle), beside (never inside)
//! the fair [`Observation`](crate::Observation). See
//! [`ObservationMsg`](crate::ObservationMsg) for why a fair bot cannot read
//! them.
//!
//! Kinds that later phases extend (species, brain states, node and edge
//! kinds) are strings, not enums, so an older agent reads a newer game's
//! observations (unknown values are data, not decode errors).
//!
//! The acoustic recorders and the extraction buoy (P6-02) are oracle data
//! too: [`OracleRecorder`] and `OracleObservation.buoy`. A fair observation
//! never says where they are; the pilot finds them by ear (their beacons)
//! and by the metal wreckage around them on the scope (open question Q122).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Three on/off systems: as switched, or as running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleSwitches {
    /// CO2 scrubber.
    pub scrubber: bool,
    /// Cabin heater.
    pub heater: bool,
    /// Thrusters.
    pub thrusters: bool,
}

/// The sub's exact resource levels (oracle only; the gauges round them).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleResources {
    /// Battery charge, Wh.
    pub battery_wh: f64,
    /// Battery charge, percent of capacity.
    pub battery_pct: f64,
    /// O2 supply left, percent.
    pub o2_pct: f64,
    /// Cabin CO2, percent of the air.
    pub co2_pct: f64,
    /// Cabin and hull temperature, °C.
    pub temp_c: f64,
    /// Hull integrity, percent.
    pub hull_pct: f64,
    /// Average electrical draw over the last tick, W.
    pub power_w: f64,
}

/// A point in the trench, metres (`z` depth, positive down).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OraclePoint {
    /// Metres east.
    pub x_m: f32,
    /// Metres north.
    pub y_m: f32,
    /// Depth, metres (positive down).
    pub z_m: f32,
}

/// Where a creature believes a sound came from, and how sure it is.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleEstimate {
    /// Estimated origin, metres east.
    pub x_m: f32,
    /// Estimated origin, metres north.
    pub y_m: f32,
    /// Estimated origin depth, metres.
    pub z_m: f32,
    /// Its standard deviation per horizontal axis, metres.
    pub sigma_m: f32,
    /// When the (last) sound behind it arrived, game seconds.
    pub t_s: f64,
}

/// The Listener's horizontal footprint (P3-06a): an ellipse centred on
/// `(x_m, y_m)` with its long axis along `heading_rad`, between two depths.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleFootprint {
    /// Centre, metres east.
    pub x_m: f32,
    /// Centre, metres north.
    pub y_m: f32,
    /// Direction of the long axis, compass radians (0 north, clockwise).
    pub heading_rad: f32,
    /// Half the length (along the heading), metres.
    pub semi_major_m: f32,
    /// Half the width, metres.
    pub semi_minor_m: f32,
    /// Depth of the top face, metres.
    pub top_m: f32,
    /// Depth of the bottom face, metres.
    pub bottom_m: f32,
}

/// One creature as it truly is (oracle only, P3-11).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleCreature {
    /// Stable id in the dive (1, 2, … in spawn order).
    pub id: u32,
    /// Species: `latcher`, `listener` (later phases add more).
    pub kind: String,
    /// Body centre, metres east.
    pub x_m: f32,
    /// Body centre, metres north.
    pub y_m: f32,
    /// Body centre depth, metres (positive down).
    pub z_m: f32,
    /// Velocity east, m/s.
    pub vx_mps: f32,
    /// Velocity north, m/s.
    pub vy_mps: f32,
    /// Velocity down, m/s.
    pub vz_mps: f32,
    /// Heading, compass radians.
    pub heading_rad: f32,
    /// Brain state: `idle`, `patrol`, `investigate`, `hunt`, `attack`,
    /// `lose_interest`, `feed` (eating prey it caught, P6-12); `attached`
    /// while holding on to the hull. `body`: a
    /// Listener body with no brain (scripted, e.g. in tests).
    pub state: String,
    /// Seconds in the current brain state.
    pub state_s: f32,
    /// Where an investigating or hunting brain is heading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<OraclePoint>,
    /// What it attends to (P6-12): `sub` (anything not prey: the sub, its
    /// decoys) or `prey`. `interest`, `since_heard_s`, `last_heard`,
    /// `track` and `target` are that quarry's.
    pub quarry: String,
    /// Interest, `[0, 1]` (investigates and hunts above thresholds in
    /// `fauna.ron`).
    pub interest: f32,
    /// Seconds since the last sound that counted.
    pub since_heard_s: f32,
    /// The origin estimate of the last sound that counted, with its σ.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_heard: Option<OracleEstimate>,
    /// The fused origin estimate it chases (P3-04 track), with its σ.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<OracleEstimate>,
    /// Holding on to the sub's hull.
    pub attached: bool,
    /// Home (where it rests, and returns to after losing interest).
    pub home: OraclePoint,
    /// The body's footprint, for a creature with a Listener body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footprint: Option<OracleFootprint>,
}

/// One prey swarm as it truly is (oracle only, P6-12): listed apart from
/// the creatures (`OracleObservation.prey`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OraclePrey {
    /// Stable id in the dive (1, 2, … in spawn order; its own numbering).
    pub id: u32,
    /// Species: `chatterer`.
    pub kind: String,
    /// Swarm centre, metres east.
    pub x_m: f32,
    /// Swarm centre, metres north.
    pub y_m: f32,
    /// Swarm centre depth, metres (positive down).
    pub z_m: f32,
    /// Brain state: `graze` (clicking), `flee`, `hide`; `gone` while eaten
    /// out (regrowing).
    pub state: String,
    /// Members alive.
    pub members: u32,
    /// Times a Listener caught it this dive.
    pub caught: u32,
    /// Home (where it regrows).
    pub home: OraclePoint,
}

/// One clatter charge thrown this dive, as it truly is (oracle only,
/// P3-07).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleDecoy {
    /// Launch order in the dive, from 0.
    pub index: u32,
    /// Metres east.
    pub x_m: f32,
    /// Metres north.
    pub y_m: f32,
    /// Depth, metres (positive down).
    pub z_m: f32,
    /// Velocity east, m/s.
    pub vx_mps: f32,
    /// Velocity north, m/s.
    pub vy_mps: f32,
    /// Velocity down, m/s.
    pub vz_mps: f32,
    /// `sinking` (not armed yet), `armed` (clicking) or `spent`.
    pub state: String,
    /// It lies against rock.
    pub landed: bool,
    /// The fixed tick it was thrown on.
    pub launched_tick: u64,
    /// Clicks still to come (0 until it arms).
    pub clicks_left: u32,
    /// The fixed tick of its next click, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_click_tick: Option<u64>,
}

/// An acoustic recorder placed in the sector (P6-02), as it truly is.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleRecorder {
    /// Its index in the sector's placements, from 0.
    pub index: u32,
    /// Metres east.
    pub x_m: f32,
    /// Metres north.
    pub y_m: f32,
    /// Depth, metres (positive down).
    pub z_m: f32,
    /// The arm has recovered it (it is aboard; it no longer beacons).
    pub recovered: bool,
    /// The arm is working on it now.
    pub being_recovered: bool,
}

/// One node of the navigation graph.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleNavNode {
    /// Index in [`OracleNav::nodes`] (edges refer to it).
    pub id: u32,
    /// Name, e.g. `A`, `A-B.mid`.
    pub name: String,
    /// `chamber` (a chamber centre) or `passage` (a waypoint along one).
    pub kind: String,
    /// Metres east.
    pub x_m: f32,
    /// Metres north.
    pub y_m: f32,
    /// Depth, metres.
    pub z_m: f32,
    /// Shallowest depth of the open water around it, metres.
    pub top_m: f32,
    /// Deepest depth of the open water around it, metres.
    pub bottom_m: f32,
    /// Thermoclines above it (0: above all of them).
    pub layer: u32,
}

/// One (undirected) edge of the navigation graph.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleNavEdge {
    /// One end's node id.
    pub a: u32,
    /// The other end's node id.
    pub b: u32,
    /// `chamber` (open water in a chamber), `tunnel` (a mostly horizontal
    /// passage), `chimney` (a mostly vertical one) or `squeeze` (a passage
    /// the Listener does not fit).
    pub kind: String,
    /// Straight-line length, metres.
    pub length_m: f32,
    /// Thermocline planes between its ends.
    pub thermocline_crossings: u32,
}

/// The dive's navigation graph: public map data the creatures route on
/// (P3-04), in graph order.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleNav {
    /// Nodes, by id.
    pub nodes: Vec<OracleNavNode>,
    /// Edges, in the graph's order.
    pub edges: Vec<OracleNavEdge>,
}

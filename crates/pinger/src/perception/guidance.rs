//! Moss's directions (Q255, Q259): the surface calls the dive one **leg**
//! at a time, and the scope shows one mark on its rim, the way the leg runs.
//!
//! The pilot's request (2026-12-17): "Moss calls the next leg, with one
//! marker on the scope". So there is no chart and no route on the screen:
//! only where to go next.
//!
//! # What Moss knows (Q259: the chart, not the sub)
//!
//! The survey of the sector (its passages, as the sub's nav graph,
//! [`SectorLayout::sub_nav`]), where the recorders were lost and where the
//! buoy hangs. Nothing about creatures, and **not where the sub is**: only
//! where it last was **fixed** ([`SubFix`]). The surface fixes the sub
//!
//! * when the dive starts (it lowered the sub there),
//! * on each of the sub's own pings (it hears them), and
//! * when a recorder comes aboard (the sub is at a charted site),
//!
//! and only while the acoustic link is up. So a ping buys directions, and
//! a silent sub flies on a call that grows old. (Before Q259 Moss tracked
//! the sub every tick, and a pilot could fly a whole dive on the live
//! bearing and range without one ping.)
//!
//! # The leg
//!
//! [`next_leg`], worked **from the fix**, not from the sub:
//!
//! 1. The goal is a waiting recorder, or the buoy once none waits. The first
//!    pick is the recorder with the shortest way to it through the graph (the
//!    lowest index on a tie), and Moss **keeps to it** until it is aboard
//!    ([`choose_site`], Q324): he changes only when another is far nearer
//!    (its way at most `switch_ratio` of the way to his, and shorter by at
//!    least `switch_gain_m`), and then says so (`comms.ron`
//!    `other_recorder`, before the call). (On the lead's fourth dive he took
//!    the nearest one afresh at every ping, and turned the sub from one
//!    recorder to another, and back, without a word.)
//! 2. The way is the graph's path from the node nearest the fix to the node
//!    nearest the goal, then the goal itself. A node with rock between it
//!    and its end is passed over for the next nearest (Q315).
//! 3. A point is dropped when the fix has reached it (`arrive_m`), when it
//!    is within `arrive_m` of the one after it, when the fix is already on
//!    the stretch from it to the one after it, or when a sub at the fix
//!    could go **straight to the one after it** ([`clear_way`]: no rock on
//!    the line, nor within `clearance_m` to either side or
//!    `clearance_vertical_m` above and below). The first point left is the
//!    leg's end.
//! 4. A point already called stays the leg's end while a sub at the fix
//!    could still go straight to it, so a sight line that flickers at a
//!    corner does not take a leg back.
//! 5. Nor does straying off the line (Q294): while the fix is within
//!    `keep_leg_m` of a stretch of the way that ends at the point already
//!    called, or at one before it, the leg never ends before that stretch's
//!    end. (Getting onto a stretch takes `arrive_m`; falling off it takes
//!    `keep_leg_m`. Before this a sub 16 m from the point it had just
//!    reached, and 13 m above the line to the next, was sent back to it,
//!    and forward again from there, for three minutes.)
//!
//! # The call
//!
//! [`Called`]: what Moss says of a leg. From the fix to the leg's end, the
//! **compass point** (one of `compass_points`: "NORTH-EAST") and the
//! distance over the ground to the nearest `distance_round_m`; and the
//! end's charted depth, in whole metres (the chart's own figure, which does
//! not depend on where the sub is).
//!
//! **A recorder leg is called in relative terms** (Q291: on the lead's
//! second dive the sub circled a recorder for minutes, 20 m above it, on
//! "ABOUT 10 METRES. DEPTH 3064"). In place of the charted depth Moss gives
//! how far the recorder lies **below or above the fix**, to the nearest
//! `height_round_m` ("ABOUT 20 METRES BELOW YOU", or level with it). Within
//! `close_within_m` over the ground the distance is to the nearest
//! `close_round_m` and may be 0: the recorder is then right under or above
//! the fix, or the sub is on it. It is still the fix that is spoken of,
//! never the sub. `Observation.guidance` carries the same (`down_m`), and
//! keeps the charted `depth_m`.
//!
//! When what Moss would say changes (a new
//! end, or a new fix that reads differently), Moss calls it (the line from
//! `assets/text/comms.ron`), at most once every `min_call_s`. Between fixes
//! nothing changes: the call does **not** follow the sub.
//!
//! While the link is down ([`CommsDropout`], after a thermocline crossing)
//! nothing updates and no fix is taken: `link` is false, and the mark is
//! not drawn.
//!
//! # The turn for the buoy (Q300)
//!
//! Moss sends the sub to the buoy when its air only just covers the way
//! ([`Guidance::turn`]). He measures the way from the last fix to the buoy
//! through the passages, reckons it at `turn_back_speed_mps` with
//! `turn_back_margin` and `turn_back_reserve_s` to spare
//! ([`GuidanceTuning::air_needed_s`]), and compares it with the air left
//! (the O2 gauge over `resources.ron` `o2_use_pct_per_min`). So the call
//! comes early when the buoy is far and late when it is near, and at the
//! latest when the oxygen alarm goes critical. From then on, for the rest
//! of the dive, the legs lead to the buoy whatever recorders wait
//! ([`TurnBack`]). Only while the link is up: a sub in a dropout gets the
//! call when the link returns.
//!
//! **The CO2 and the battery turn them too** (Q306): while either alarm is
//! critical (`resources.ron`, latched with its hysteresis), the legs lead to
//! the buoy, as Moss's line for it says. That turn lasts only as long as the
//! alarm: with the scrubber back on the CO2 recovers, and the legs go back to
//! the recorders. Air that runs short meanwhile takes over, for good.
//!
//! (On the lead's third dive the legs led to the buoy only once no
//! recorder waited. With one aboard and five minutes of air Moss said
//! "return to the buoy" twice while his legs led to the next recorder, and
//! the sub followed them from 172 m to 301 m from the buoy.)
//!
//! **None of that since Q326** ([`RecorderTuning::exit_in_recorders`]): there
//! is no buoy to turn to until the whole contract is aboard, and then the
//! legs lead there anyway. A sub short of air calls the bottle instead
//! ([`crate::drone`]), and once the drone waits with it **the legs lead to
//! the drone** ([`GuidanceGoal::Air`], called in relative terms as a recorder
//! is) until the arm has it. The surface takes a fix from the call for it,
//! and from taking it.
//!
//! [`RecorderTuning::exit_in_recorders`]: crate::recorders::RecorderTuning::exit_in_recorders
//!
//! # The buoy's mark (Q301)
//!
//! Besides the leg, the surface says where the **buoy** hangs
//! ([`BuoyMark`]): the compass point and the rough distance straight from
//! the fix (not along the passages), and how far below or above the fix it
//! is, refreshed on every fix. The scope shows it as a ring on its rim. (On
//! the lead's third dive the buoy hung 171 m from the start in a chamber the
//! sub never entered, nothing marked it, and "return to the buoy" could not
//! be followed.) Since Q326 there is a buoy only once the recorders are
//! aboard ([`RecorderState::exit`]).
//!
//! **Only on the leg that ends at the buoy** (Q358), where the ring takes
//! the place of the leg's mark: one mark at a time. Until then Moss's legs
//! are the way, and the straight line to the buoy runs through rock. (With
//! all three recorders aboard the lead had both marks on the scope, pointing
//! different ways, and could not tell which to follow.)
//!
//! All of the call is built in [`Called::of`] and [`Called::text`]. A later
//! rule that makes Moss say less with depth (the option kept open in Q259:
//! direction only below a thermocline) belongs there.
//!
//! # State
//!
//! [`Guidance`] is perception data, stepped in `FixedUpdate`
//! ([`PerceptionSystems::Guidance`](super::PerceptionSystems::Guidance)).
//! It carries a little history (the fix, the leg count, the last call), but
//! every bit of it follows from hashed state (the sub's track and pings,
//! the recorders, the dropout) and no rule reads it, so it adds nothing to
//! the checksum, like the [`BearingWaterfall`](super::BearingWaterfall).
//! Agents get it as `Observation.guidance`; `crate::guidance` draws it.
//! Moss's voice is not in yet: the calls are text.

use bevy::prelude::*;
use pinger_agent_protocol::{BuoyBearing, GuidanceFrame, GuidanceGoal};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{DensityField, Emission, EmissionKind, TrenchPos};
use pinger_fauna::nav::{NavGraph, distance};
use pinger_vessel::{ResourceKind, ResourceTuning};
use serde::{Deserialize, Serialize};

use super::thermocline::CommsDropout;
use crate::emission::SoundEmitted;
use crate::flow::{CommsText, GameText};
use crate::recorders::{AirLamp, RecorderState};
use crate::sim::SimTick;
use crate::trench::SectorLayout;
use crate::tuning::Tuned;
use crate::vessel::Vessel;

/// `assets/tuning/guidance.ron`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuidanceTuning {
    /// The sub has reached a point of the way within this, metres.
    pub arrive_m: f32,
    /// A fix within this of a stretch already called is still on it
    /// (Q294), metres.
    pub keep_leg_m: f32,
    /// Room a straight leg needs to either side of its line, metres.
    pub clearance_m: f32,
    /// Room it needs above and below its line, metres.
    pub clearance_vertical_m: f32,
    /// How finely a straight leg is checked for rock, metres.
    pub sight_step_m: f32,
    /// Least seconds between two calls.
    pub min_call_s: f32,
    /// Calls give the direction as one of this many compass points: 4, 8
    /// or 16.
    pub compass_points: u8,
    /// Calls give the distance to the nearest this, metres (and never less
    /// than it).
    pub distance_round_m: f32,
    /// On a recorder leg (Q291), a fix within this of the recorder over the
    /// ground is called more finely, metres.
    pub close_within_m: f32,
    /// ... to the nearest this, metres; nearer than half of it is "right
    /// under you".
    pub close_round_m: f32,
    /// On a recorder leg, how far it lies below or above the fix is called
    /// to the nearest this, metres; within half of it is "level".
    pub height_round_m: f32,
    /// Q324: Moss leaves the recorder he is leading the sub to for another
    /// only when the way to that one is at most this share of the way to
    /// his, in `(0, 1]` ...
    pub switch_ratio: f32,
    /// ... and shorter by at least this, metres.
    pub switch_gain_m: f32,
    /// A fix older than this is shown as old (dim), seconds.
    pub stale_s: f32,
    /// The mark's side, as a share of the screen height.
    pub marker_size: f32,
    /// The mark sits this share of the scope's radius inside its rim.
    pub rim_inset: f32,
    /// Seconds a new call's text stays bright.
    pub call_bright_s: f32,
    /// Q300: the speed Moss reckons the way to the buoy at, m/s (> 0).
    pub turn_back_speed_mps: f32,
    /// ... times this to spare (>= 1) ...
    pub turn_back_margin: f32,
    /// ... plus this for the dock itself, seconds.
    pub turn_back_reserve_s: f32,
}

impl Default for GuidanceTuning {
    fn default() -> Self {
        Self {
            arrive_m: 8.0,
            keep_leg_m: 25.0,
            clearance_m: 2.5,
            clearance_vertical_m: 1.5,
            sight_step_m: 1.5,
            min_call_s: 4.0,
            compass_points: 8,
            distance_round_m: 10.0,
            close_within_m: 20.0,
            close_round_m: 5.0,
            height_round_m: 5.0,
            switch_ratio: 0.5,
            switch_gain_m: 40.0,
            stale_s: 30.0,
            marker_size: 0.022,
            rim_inset: 0.05,
            call_bright_s: 6.0,
            turn_back_speed_mps: 1.0,
            turn_back_margin: 1.25,
            turn_back_reserve_s: 20.0,
        }
    }
}

impl GuidanceTuning {
    /// Checks the values.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("arrive_m", self.arrive_m),
            ("sight_step_m", self.sight_step_m),
            ("distance_round_m", self.distance_round_m),
            ("close_round_m", self.close_round_m),
            ("height_round_m", self.height_round_m),
            ("marker_size", self.marker_size),
            ("turn_back_speed_mps", self.turn_back_speed_mps),
        ];
        for (name, v) in positive {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{name} {v} must be > 0"));
            }
        }
        for (name, v) in [
            ("min_call_s", self.min_call_s),
            ("close_within_m", self.close_within_m),
            ("keep_leg_m", self.keep_leg_m),
            ("clearance_m", self.clearance_m),
            ("clearance_vertical_m", self.clearance_vertical_m),
            ("call_bright_s", self.call_bright_s),
            ("stale_s", self.stale_s),
            ("switch_gain_m", self.switch_gain_m),
            ("turn_back_reserve_s", self.turn_back_reserve_s),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if !matches!(self.compass_points, 4 | 8 | 16) {
            return Err(format!(
                "compass_points {} must be 4, 8 or 16",
                self.compass_points
            ));
        }
        if !(self.turn_back_margin.is_finite() && self.turn_back_margin >= 1.0) {
            return Err(format!(
                "turn_back_margin {} must be >= 1",
                self.turn_back_margin
            ));
        }
        if !(self.switch_ratio > 0.0 && self.switch_ratio <= 1.0) {
            return Err(format!(
                "switch_ratio {} must be in (0, 1]",
                self.switch_ratio
            ));
        }
        if !(0.0..0.5).contains(&self.rim_inset) {
            return Err(format!("rim_inset {} must be in [0, 0.5)", self.rim_inset));
        }
        Ok(())
    }

    /// Q300: the air a sub needs for a way of `way_m` to the buoy, seconds.
    pub fn air_needed_s(&self, way_m: f32) -> f32 {
        way_m / self.turn_back_speed_mps.max(1e-3) * self.turn_back_margin
            + self.turn_back_reserve_s
    }

    /// `min_call_s` in ticks.
    pub fn min_call_ticks(&self) -> u64 {
        (self.min_call_s * FIXED_TICK_HZ as f32).round() as u64
    }
}

/// The end of a leg.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
    /// Where it ends, metres.
    pub pos: TrenchPos,
    /// What is there.
    pub goal: GuidanceGoal,
}

/// Compass bearing from `from` to `to`, whole degrees `0..360` (0 north,
/// clockwise; `y` is north). 0 when they are one above the other.
pub fn bearing_deg(from: TrenchPos, to: TrenchPos) -> u16 {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    if dx.hypot(dy) < 0.5 {
        return 0;
    }
    (dx.atan2(dy).to_degrees().rem_euclid(360.0).round() as u16) % 360
}

/// The sixteen compass points, clockwise from north: (short, spoken).
const COMPASS: [(&str, &str); 16] = [
    ("N", "NORTH"),
    ("NNE", "NORTH-NORTH-EAST"),
    ("NE", "NORTH-EAST"),
    ("ENE", "EAST-NORTH-EAST"),
    ("E", "EAST"),
    ("ESE", "EAST-SOUTH-EAST"),
    ("SE", "SOUTH-EAST"),
    ("SSE", "SOUTH-SOUTH-EAST"),
    ("S", "SOUTH"),
    ("SSW", "SOUTH-SOUTH-WEST"),
    ("SW", "SOUTH-WEST"),
    ("WSW", "WEST-SOUTH-WEST"),
    ("W", "WEST"),
    ("WNW", "WEST-NORTH-WEST"),
    ("NW", "NORTH-WEST"),
    ("NNW", "NORTH-NORTH-WEST"),
];

/// `bearing_deg` to the nearest of `points` compass points (4, 8 or 16;
/// anything else counts as 16), as that point's own bearing in whole
/// degrees `0..360`.
pub fn compass_point_deg(bearing_deg: u16, points: u8) -> u16 {
    let points = if matches!(points, 4 | 8) { points } else { 16 };
    let step = 360.0 / f32::from(points);
    let index = (f32::from(bearing_deg % 360) / step).round() as u16 % u16::from(points);
    (f32::from(index) * step).round() as u16
}

/// The name of the compass point at `point_deg` (a value of
/// [`compass_point_deg`]): `(short, spoken)`, `("NE", "NORTH-EAST")`.
pub fn compass_name(point_deg: u16) -> (&'static str, &'static str) {
    let index = (f32::from(point_deg % 360) / 22.5).round() as usize % 16;
    COMPASS[index]
}

/// Range over the ground from `from` to `to`, metres.
pub fn ground_range_m(from: TrenchPos, to: TrenchPos) -> f32 {
    (to.x - from.x).hypot(to.y - from.y)
}

/// How many of the nodes round a point are tried for one with open water to it.
const NODE_TRIES: usize = 8;

/// The way from `sub` to `site`: the graph's path between the nodes nearest
/// them with open water to them (`clear`; a tunnel behind the wall can be
/// nearer than the room), then the site. `(points, length in metres)`; just
/// the site when the graph is empty or has no path.
pub(crate) fn way(
    nav: &NavGraph,
    sub: TrenchPos,
    site: TrenchPos,
    clear: &dyn Fn(TrenchPos, TrenchPos, bool) -> bool,
) -> (Vec<TrenchPos>, f32) {
    let straight = || (vec![site], distance(sub, site));
    let node = |p| nav.nearest_seen(p, NODE_TRIES, |n| clear(n, p, false));
    let Some(path) = node(sub).zip(node(site)).and_then(|(a, b)| nav.path(a, b)) else {
        return straight();
    };
    let mut points: Vec<TrenchPos> = path
        .nodes
        .iter()
        .filter_map(|&id| nav.node(id).map(|n| n.pos))
        .collect();
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return straight();
    };
    let length = distance(sub, first) + path.length_m + distance(last, site);
    points.push(site);
    (points, length)
}

/// Room a straight leg needs round its line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clearance {
    /// To either side (level with the line), metres.
    pub side_m: f32,
    /// Above and below, metres.
    pub vertical_m: f32,
}

impl Clearance {
    /// The bare line.
    pub const NONE: Self = Self {
        side_m: 0.0,
        vertical_m: 0.0,
    };
}

/// Whether a sub can go straight from `a` to `b` through `field`: no rock
/// on the line, nor on the lines `room` to either side of it, above it and
/// below it, sampled every `step_m`.
pub fn clear_way(
    field: &dyn DensityField,
    a: TrenchPos,
    b: TrenchPos,
    room: Clearance,
    step_m: f32,
) -> bool {
    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
    let length = distance(a, b);
    let ground = dx.hypot(dy);
    // Level, square to the line (east for a vertical one).
    let (sx, sy) = if ground > 1e-3 {
        (-dy / ground, dx / ground)
    } else {
        (1.0, 0.0)
    };
    // (to the side, down) of each line checked.
    let mut lines = vec![(0.0, 0.0)];
    if room.side_m > 0.0 {
        lines.extend([(-room.side_m, 0.0), (room.side_m, 0.0)]);
    }
    if room.vertical_m > 0.0 {
        lines.extend([(0.0, -room.vertical_m), (0.0, room.vertical_m)]);
    }
    let steps = (length / step_m.max(0.1)).ceil().max(1.0) as u32;
    (0..=steps).all(|i| {
        let t = i as f32 / steps as f32;
        lines.iter().all(|&(side, down)| {
            !field.is_solid(TrenchPos::new(
                a.x + dx * t + sx * side,
                a.y + dy * t + sy * side,
                a.z + dz * t + down,
            ))
        })
    })
}

/// [`clear_way`] with the room Moss gives a leg (`wide`), or the bare line.
pub(crate) fn clear_for_sub(
    field: &dyn DensityField,
    a: TrenchPos,
    b: TrenchPos,
    wide: bool,
    tuning: &GuidanceTuning,
) -> bool {
    let room = if wide {
        Clearance {
            side_m: tuning.clearance_m,
            vertical_m: tuning.clearance_vertical_m,
        }
    } else {
        Clearance::NONE
    };
    clear_way(field, a, b, room, tuning.sight_step_m)
}

/// Whether `p` is on the way from `a` to `b`: past `a`, short of `b`, and
/// within `within_m` of the straight line between them.
fn between(p: TrenchPos, a: TrenchPos, b: TrenchPos, within_m: f32) -> bool {
    let ab = (b.x - a.x, b.y - a.y, b.z - a.z);
    let ap = (p.x - a.x, p.y - a.y, p.z - a.z);
    let len_sq = ab.0 * ab.0 + ab.1 * ab.1 + ab.2 * ab.2;
    if len_sq < 1e-6 {
        return false;
    }
    let t = (ap.0 * ab.0 + ap.1 * ab.1 + ap.2 * ab.2) / len_sq;
    if t <= 0.0 || t >= 1.0 {
        return false;
    }
    let foot = TrenchPos::new(a.x + ab.0 * t, a.y + ab.1 * t, a.z + ab.2 * t);
    distance(p, foot) <= within_m
}

/// How far `p` is from the stretch `a` to `b` (its nearest point, ends
/// included), metres.
fn off_stretch_m(p: TrenchPos, a: TrenchPos, b: TrenchPos) -> f32 {
    let ab = (b.x - a.x, b.y - a.y, b.z - a.z);
    let ap = (p.x - a.x, p.y - a.y, p.z - a.z);
    let len_sq = ab.0 * ab.0 + ab.1 * ab.1 + ab.2 * ab.2;
    if len_sq < 1e-6 {
        return distance(p, a);
    }
    let t = ((ap.0 * ab.0 + ap.1 * ab.1 + ap.2 * ab.2) / len_sq).clamp(0.0, 1.0);
    distance(
        p,
        TrenchPos::new(a.x + ab.0 * t, a.y + ab.1 * t, a.z + ab.2 * t),
    )
}

/// The recorder Moss leads a sub at `sub` to (Q324): the one he is on
/// (`held`) while it waits, unless another is far nearer (`switch_ratio`,
/// `switch_gain_m`); without one, the nearest by the way. `recorders` are
/// the waiting ones, in index order; `None` when none waits. See the
/// [module docs](self).
pub fn choose_site(
    nav: &NavGraph,
    sub: TrenchPos,
    recorders: &[TrenchPos],
    held: Option<TrenchPos>,
    tuning: &GuidanceTuning,
    clear: &dyn Fn(TrenchPos, TrenchPos, bool) -> bool,
) -> Option<TrenchPos> {
    let mut nearest: Option<(TrenchPos, f32)> = None;
    let mut kept: Option<f32> = None;
    for &site in recorders {
        let (_, way_m) = way(nav, sub, site, clear);
        if held == Some(site) {
            kept = Some(way_m);
        }
        if nearest.is_none_or(|(_, m)| way_m < m) {
            nearest = Some((site, way_m));
        }
    }
    let (site, way_m) = nearest?;
    match kept {
        Some(kept_m)
            if way_m > tuning.switch_ratio * kept_m || kept_m - way_m < tuning.switch_gain_m =>
        {
            held
        }
        _ => Some(site),
    }
}

/// The current leg for a sub at `sub`: see the [module docs](self).
/// `recorders` are the waiting ones, in index order. `held` is the end of
/// the leg already called, if any, and `keep_m` how far the sub may stray
/// from a stretch that leads to it. `clear(a, b, wide)` says whether the sub
/// can go straight from `a` to `b` (`wide`: with room to either side).
/// `None` when there is nowhere to send the sub (no recorder waits and the
/// sector has no buoy).
pub fn next_leg(
    nav: &NavGraph,
    sub: TrenchPos,
    recorders: &[TrenchPos],
    buoy: Option<TrenchPos>,
    arrive_m: f32,
    keep_m: f32,
    held: Option<TrenchPos>,
    clear: &dyn Fn(TrenchPos, TrenchPos, bool) -> bool,
) -> Option<Leg> {
    let mut best: Option<(Vec<TrenchPos>, f32)> = None;
    for &site in recorders {
        let candidate = way(nav, sub, site, clear);
        if best.as_ref().is_none_or(|b| candidate.1 < b.1) {
            best = Some(candidate);
        }
    }
    let (points, end_goal) = match best {
        Some((points, _)) => (points, GuidanceGoal::Recorder),
        None => (way(nav, sub, buoy?, clear).0, GuidanceGoal::Buoy),
    };
    let held_at = held.and_then(|h| points.iter().position(|&p| p == h));
    // Q294: still on a stretch that leads to the point already called (or
    // to one before it): never back to that stretch's start.
    let mut at = held_at
        .and_then(|k| {
            (1..=k)
                .rev()
                .find(|&j| off_stretch_m(sub, points[j - 1], points[j]) <= keep_m)
        })
        .unwrap_or(0);
    while at + 1 < points.len() {
        let (here, next) = (points[at], points[at + 1]);
        let reached = distance(sub, here) <= arrive_m;
        // No leg ends a few metres short of the next point.
        let merged = distance(here, next) <= arrive_m;
        // Never back to a point the sub is already leaving for the next.
        let leaving = between(sub, here, next, arrive_m);
        if !(reached || merged || leaving || clear(sub, next, true)) {
            break;
        }
        at += 1;
    }
    // A point already called stays called while the sub can still go
    // straight to it: a sight line that flickers at a corner does not make
    // Moss take a leg back.
    if let Some(k) = held_at
        && k > at
        && clear(sub, points[k], false)
    {
        at = k;
    }
    Some(Leg {
        pos: points[at],
        goal: if at + 1 == points.len() {
            end_goal
        } else {
            GuidanceGoal::Waypoint
        },
    })
}

/// Where the surface last fixed the sub. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubFix {
    /// Where the sub was, metres.
    pub pos: TrenchPos,
    /// The tick of the fix.
    pub tick: u64,
}

/// What Moss says of a leg, worked from a fix: nothing here follows the
/// sub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Called {
    /// The compass point from the fix to the leg's end, as its bearing in
    /// whole degrees ([`compass_point_deg`]).
    pub point_deg: u16,
    /// The distance over the ground from the fix to the end, to the nearest
    /// `distance_round_m`, metres. On a recorder leg within
    /// `close_within_m` it is to the nearest `close_round_m`, and 0 when
    /// the recorder is right under or above the fix (Q291).
    pub distance_m: u32,
    /// The end's charted depth, whole metres.
    pub depth_m: i32,
    /// On a recorder leg (Q291), or one to the bottle of air (Q326): how far the recorder lies **below** the
    /// fix, to the nearest `height_round_m`, metres. Negative: above it.
    /// 0: level with it. `None` on every other leg.
    pub down_m: Option<i32>,
}

impl Called {
    /// The call for `leg` from a sub fixed at `from`.
    pub fn of(from: TrenchPos, leg: Leg, tuning: &GuidanceTuning) -> Self {
        let range = ground_range_m(from, leg.pos);
        let recorder = matches!(leg.goal, GuidanceGoal::Recorder | GuidanceGoal::Air);
        let rounded = if recorder && range < tuning.close_within_m {
            // Close to a recorder: finer, and 0 is "right under you".
            let step = tuning.close_round_m.max(1.0);
            (range / step).round() * step
        } else {
            let step = tuning.distance_round_m.max(1.0);
            (range / step).round().max(1.0) * step
        };
        let down_m = recorder.then(|| {
            let step = tuning.height_round_m.max(1.0);
            (((leg.pos.z - from.z) / step).round() * step).round() as i32
        });
        Self {
            point_deg: compass_point_deg(bearing_deg(from, leg.pos), tuning.compass_points),
            distance_m: rounded.round() as u32,
            depth_m: leg.pos.z.round() as i32,
            down_m,
        }
    }

    /// The line Moss speaks for a leg that ends at `goal`.
    pub fn text(&self, goal: GuidanceGoal, text: &CommsText) -> String {
        let direction = compass_name(self.point_deg).1;
        let template = match (goal, self.down_m) {
            (GuidanceGoal::Recorder, Some(down_m)) => {
                return text.recorder_call(direction, self.distance_m, self.depth_m, down_m);
            }
            (GuidanceGoal::Air, down_m) => {
                return text.air_call(
                    direction,
                    self.distance_m,
                    self.depth_m,
                    down_m.unwrap_or(0),
                );
            }
            (GuidanceGoal::Recorder, None) => &text.leg_recorder,
            (GuidanceGoal::Waypoint, _) => &text.leg_waypoint,
            (GuidanceGoal::Buoy, _) => &text.leg_buoy,
        };
        CommsText::fill(template, direction, self.distance_m, self.depth_m)
    }
}

/// Moss's current call: what the mark and the comms readout show, and what
/// `Observation.guidance` carries.
#[derive(Debug, Clone, PartialEq)]
pub struct GuidanceFix {
    /// How many legs Moss has called this dive, from 1. A call that only
    /// reads the same leg from a newer fix does not count.
    pub leg: u32,
    /// The leg's end. Never shown: only [`called`](Self::called) is.
    pub target: Leg,
    /// What Moss said of it.
    pub called: Called,
    /// The tick of the fix the call stands on (the newest fix that reads
    /// this way).
    pub fix_tick: u64,
    /// The acoustic link is up. `false`: the values above are the last ones
    /// before it dropped.
    pub link: bool,
    /// Moss's last call.
    pub call: String,
    /// The tick of that call.
    pub call_tick: u64,
}

impl GuidanceFix {
    /// The fair observation of it.
    pub fn frame(&self) -> GuidanceFrame {
        GuidanceFrame {
            leg: self.leg,
            goal: self.target.goal,
            bearing_deg: self.called.point_deg,
            distance_m: self.called.distance_m,
            depth_m: self.called.depth_m,
            down_m: self.called.down_m,
            fix_tick: self.fix_tick,
            link: self.link,
            call: self.call.clone(),
            call_tick: self.call_tick,
            buoy_mark: None,
            turn_back: false,
        }
    }

    /// Seconds since the fix the call stands on, at `tick`.
    pub fn fix_age_s(&self, tick: u64) -> f32 {
        tick.saturating_sub(self.fix_tick) as f32 / FIXED_TICK_HZ as f32
    }
}

/// The sub's air, as the surface reads it over the link (Q300).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AirLeft {
    /// Seconds of oxygen left at the rate it is used.
    pub left_s: f32,
    /// The oxygen alarm is critical.
    pub critical: bool,
}

/// Why Moss turned the legs to the buoy (Q300).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnBackCause {
    /// The air left only just covers the way.
    Air,
    /// The oxygen alarm went critical first (the buoy is near).
    Critical,
    /// The CO2 alarm is critical (Q306).
    Co2,
    /// The battery alarm is critical (Q306).
    Battery,
}

impl TurnBackCause {
    /// Whether the turn holds for the rest of the dive: oxygen does not come
    /// back. The others last as long as their alarm.
    pub fn for_good(self) -> bool {
        matches!(self, Self::Air | Self::Critical)
    }
}

/// Moss turned the legs to the buoy (Q300, Q306): for the rest of the dive
/// if its cause is [for good](TurnBackCause::for_good).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnBack {
    /// The tick he did.
    pub tick: u64,
    /// Why.
    pub cause: TurnBackCause,
}

/// Where the buoy hangs, read from a fix (Q301): the scope's ring mark. See
/// the [module docs](self#the-buoys-mark-q301).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuoyMark {
    /// The compass point from the fix straight to the buoy, as its bearing
    /// in whole degrees ([`compass_point_deg`]).
    pub point_deg: u16,
    /// The distance over the ground from the fix to the buoy, to the
    /// nearest `distance_round_m`, metres. 0: the fix was at it.
    pub distance_m: u32,
    /// How far the buoy hangs **below** the fix, to the nearest
    /// `height_round_m`, metres. Negative: above it.
    pub down_m: i32,
    /// The tick of the fix.
    pub fix_tick: u64,
    /// The acoustic link is up. `false`: the values above are the last
    /// ones before it dropped.
    pub link: bool,
}

impl BuoyMark {
    /// The mark for a buoy at `buoy`, read from `fix`.
    pub fn of(fix: SubFix, buoy: TrenchPos, tuning: &GuidanceTuning) -> Self {
        let step = tuning.distance_round_m.max(1.0);
        let height = tuning.height_round_m.max(1.0);
        Self {
            point_deg: compass_point_deg(bearing_deg(fix.pos, buoy), tuning.compass_points),
            distance_m: ((ground_range_m(fix.pos, buoy) / step).round() * step).round() as u32,
            down_m: (((buoy.z - fix.pos.z) / height).round() * height).round() as i32,
            fix_tick: fix.tick,
            link: true,
        }
    }

    /// The fair observation of it.
    pub fn frame(&self) -> BuoyBearing {
        BuoyBearing {
            bearing_deg: self.point_deg,
            distance_m: self.distance_m,
            down_m: self.down_m,
            fix_tick: self.fix_tick,
        }
    }

    /// Seconds since its fix, at `tick`.
    pub fn fix_age_s(&self, tick: u64) -> f32 {
        tick.saturating_sub(self.fix_tick) as f32 / FIXED_TICK_HZ as f32
    }
}

/// Moss's directions for the dive. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct Guidance {
    /// Where the surface last fixed the sub; `None` outside a dive and
    /// before the first fix.
    pub sub_fix: Option<SubFix>,
    /// Recorders still waiting at the last step (one fewer: a recovery, and
    /// so a fix).
    pub waiting: Option<usize>,
    /// The bottle of air was still to be called, or to be taken, at the last
    /// step (Q326): when one or the other is done the surface has a fix.
    pub air: AirLamp,
    /// The recorder Moss leads the sub to (Q324, [`choose_site`]); kept
    /// while the legs lead to the buoy.
    pub site: Option<TrenchPos>,
    /// He has changed to another recorder while the old one still waits, and
    /// has not said so yet: the next call to a recorder does.
    pub changed_site: bool,
    /// The current call; `None` outside a dive, before the first call and
    /// when there is nowhere to send the sub.
    pub fix: Option<GuidanceFix>,
    /// Where the buoy hangs, from the last fix (Q301); `None` outside a
    /// dive, before the first fix and in a sector without a buoy.
    pub buoy: Option<BuoyMark>,
    /// Moss turned the legs to the buoy (Q300, Q306); `None` while they lead
    /// to recorders.
    pub turn_back: Option<TurnBack>,
}

impl Guidance {
    /// The fair observation: the current call, with the buoy's mark.
    /// `None` while there is no call.
    pub fn frame(&self) -> Option<GuidanceFrame> {
        self.fix.as_ref().map(|f| GuidanceFrame {
            buoy_mark: self.buoy.as_ref().map(BuoyMark::frame),
            turn_back: self.turn_back.is_some(),
            ..f.frame()
        })
    }

    /// One fixed tick of the turn for the buoy (Q300): `way_m` is the way
    /// from the [fix](Self::sub_fix) to the buoy through the passages
    /// (`None`: no fix or no buoy). Once the oxygen turned them they stay
    /// turned; `alarm`, the CO2 or battery alarm that is critical now, turns
    /// them while it lasts (Q306). Returns whether the legs lead to the buoy.
    pub fn turn(
        &mut self,
        air: Option<AirLeft>,
        alarm: Option<TurnBackCause>,
        way_m: Option<f32>,
        link: bool,
        tick: u64,
        tuning: &GuidanceTuning,
    ) -> bool {
        if link && !self.turn_back.is_some_and(|t| t.cause.for_good()) {
            let oxygen = air.zip(way_m).and_then(|(air, way_m)| {
                if air.left_s <= tuning.air_needed_s(way_m) {
                    Some(TurnBackCause::Air)
                } else if air.critical {
                    Some(TurnBackCause::Critical)
                } else {
                    None
                }
            });
            let cause = oxygen.or(alarm.filter(|_| way_m.is_some()));
            if cause != self.turn_back.map(|t| t.cause) {
                self.turn_back = cause.map(|cause| TurnBack { tick, cause });
            }
        }
        self.turn_back.is_some()
    }

    /// Take the recorder [`choose_site`] chose (Q324). A change from one that
    /// still waits (`waiting`) is news for the next call.
    pub fn lead_to(&mut self, site: Option<TrenchPos>, waiting: &[TrenchPos]) {
        if site == self.site {
            return;
        }
        self.changed_site = self.site.is_some_and(|old| waiting.contains(&old));
        self.site = site;
    }

    /// One fixed tick of the buoy's mark (Q301), after [`step`](Self::step):
    /// there only while the leg called ends at the buoy (Q358), read again
    /// from the [fix](Self::sub_fix) while the link is up, held while it is
    /// down.
    pub fn mark_buoy(&mut self, buoy: Option<TrenchPos>, link: bool, tuning: &GuidanceTuning) {
        let last_leg = self
            .fix
            .as_ref()
            .is_some_and(|f| f.target.goal == GuidanceGoal::Buoy);
        self.buoy = match (buoy.filter(|_| last_leg), self.sub_fix) {
            (Some(buoy), Some(fix)) if link => Some(BuoyMark::of(fix, buoy, tuning)),
            (Some(_), _) => self.buoy.map(|m| BuoyMark { link: false, ..m }),
            (None, _) => None,
        };
    }

    /// The surface fixes the sub at `pos`.
    pub fn fix_sub(&mut self, pos: TrenchPos, tick: u64) {
        self.sub_fix = Some(SubFix { pos, tick });
    }

    /// One fixed tick: `leg` is [`next_leg`] for a sub at the
    /// [fix](Self::sub_fix).
    pub fn step(
        &mut self,
        leg: Option<Leg>,
        link: bool,
        tick: u64,
        tuning: &GuidanceTuning,
        text: &CommsText,
    ) {
        if !link {
            if let Some(fix) = &mut self.fix {
                fix.link = false;
            }
            return;
        }
        let (Some(leg), Some(seen)) = (leg, self.sub_fix) else {
            self.fix = None;
            return;
        };
        let called = Called::of(seen.pos, leg, tuning);
        // Q324: another recorder than before, not said yet (a leg to the buoy
        // is no place to say it).
        let news = self.changed_site && self.turn_back.is_none();
        match &mut self.fix {
            // The newest fix reads as the call does: the call stands on it.
            Some(fix) if fix.target == leg && fix.called == called && !news => {
                fix.fix_tick = seen.tick;
                fix.link = true;
            }
            // Something new to say, but too soon after the last call.
            Some(fix) if tick.saturating_sub(fix.call_tick) < tuning.min_call_ticks() => {
                fix.link = true;
            }
            prev => {
                let leg_no = match prev {
                    Some(fix) if fix.target == leg => fix.leg,
                    Some(fix) => fix.leg + 1,
                    None => 1,
                };
                let call = called.text(leg.goal, text);
                let call = if news {
                    format!("{} {call}", text.other_recorder)
                } else {
                    call
                };
                self.changed_site &= !news;
                self.fix = Some(GuidanceFix {
                    leg: leg_no,
                    target: leg,
                    called,
                    fix_tick: seen.tick,
                    link: true,
                    call,
                    call_tick: tick,
                });
            }
        }
    }
}

/// `FixedUpdate` ([`PerceptionSystems::Guidance`](super::PerceptionSystems::Guidance),
/// in a dive): step the [`Guidance`].
pub(super) fn derive_guidance(
    tick: Res<SimTick>,
    tuning: Res<Tuned<GuidanceTuning>>,
    text: Option<Res<GameText>>,
    layout: Option<Res<SectorLayout>>,
    recorders: Option<Res<RecorderState>>,
    dropout: Res<CommsDropout>,
    resources: Option<Res<Tuned<ResourceTuning>>>,
    vessels: Query<&Vessel>,
    mut sounds: MessageReader<SoundEmitted>,
    mut guidance: ResMut<Guidance>,
) {
    // Only this tick's own pings (a message can outlive one update).
    let tick_start = tick.0.saturating_sub(1) as f64 / FIXED_TICK_HZ;
    let pinged = sounds
        .read()
        .map(|s| -> Emission { s.0 })
        .filter(|e| matches!(e.kind, EmissionKind::Ping(_)) && e.t >= tick_start)
        .count()
        > 0;
    let (Some(layout), Some(recorders), Some(vessel)) = (layout, recorders, vessels.iter().next())
    else {
        if *guidance != Guidance::default() {
            *guidance = Guidance::default();
        }
        return;
    };
    let sub = vessel.state.pos;
    let waiting: Vec<TrenchPos> = recorders
        .recorders
        .iter()
        .filter(|r| r.waiting())
        .map(|r| r.pos)
        .collect();
    let field: &dyn DensityField = layout.volume.as_ref();
    let clear = |a: TrenchPos, b: TrenchPos, wide: bool| clear_for_sub(field, a, b, wide, &tuning);
    // While the link is down nothing is worked out (and nothing is shown),
    // and the surface takes no fix.
    let link = !dropout.active(tick.0);
    let mut next = guidance.clone();
    let recovered = next.waiting.is_some_and(|n| waiting.len() < n);
    next.waiting = Some(waiting.len());
    // Q326: the call for air says where the sub is, and so does taking it.
    let air = AirLamp::of(&recorders.drone);
    let air_fix = matches!(
        (next.air, air),
        (AirLamp::Ready, AirLamp::Coming | AirLamp::Waiting) | (AirLamp::Waiting, AirLamp::Spent)
    );
    next.air = air;
    let fixed = link && (next.sub_fix.is_none() || pinged || recovered || air_fix);
    if fixed {
        next.fix_sub(sub, tick.0);
    }
    // Q324: which recorder to lead to is looked at again at each fix, and
    // when the one he leads to came aboard without one (in a dropout).
    let aboard = next.site.is_some_and(|s| !waiting.contains(&s));
    if link
        && (fixed || aboard)
        && let Some(fix) = next.sub_fix
    {
        let site = choose_site(
            &layout.sub_nav,
            fix.pos,
            &waiting,
            next.site,
            &tuning,
            &clear,
        );
        next.lead_to(site, &waiting);
    }
    // Q300: once the air only just covers the way to the buoy, the legs
    // lead there whatever recorders wait.
    let air_left = resources.as_deref().map(|r| AirLeft {
        left_s: vessel.resources.o2_pct as f32 / r.o2_use_pct_per_min.max(1e-6) * 60.0,
        critical: vessel.resources.o2_pct as f32 <= r.oxygen_alarms.critical,
    });
    let way_m = next
        .sub_fix
        .zip(recorders.buoy)
        .map(|(fix, buoy)| way(&layout.sub_nav, fix.pos, buoy, &clear).1);
    // Q306: the CO2 or the battery critical turns them while it lasts.
    let critical = |kind| vessel.resources.latch(kind).critical;
    let alarm = if critical(ResourceKind::Co2) {
        Some(TurnBackCause::Co2)
    } else if critical(ResourceKind::Battery) {
        Some(TurnBackCause::Battery)
    } else {
        None
    };
    // One recorder to lead to, or none: then the buoy.
    // Q326: with the exit still unknown there is nowhere to turn to, and once
    // it is known the legs lead there anyway.
    let to_buoy =
        !recorders.exit_hidden && next.turn(air_left, alarm, way_m, link, tick.0, &tuning);
    let bottle = recorders.drone.waiting_at();
    let site = bottle.or(next.site.filter(|_| !to_buoy));
    let leg = link
        .then(|| {
            next_leg(
                &layout.sub_nav,
                next.sub_fix?.pos,
                site.as_slice(),
                recorders.exit(),
                tuning.arrive_m,
                tuning.keep_leg_m,
                guidance.fix.as_ref().map(|f| f.target.pos),
                &clear,
            )
        })
        .flatten()
        .map(|leg| match leg.goal {
            GuidanceGoal::Recorder if bottle.is_some() => Leg {
                goal: GuidanceGoal::Air,
                ..leg
            },
            _ => leg,
        });
    let fallback;
    let comms = match text.as_deref() {
        Some(t) => &t.comms,
        None => {
            fallback = GameText::default().comms;
            &fallback
        }
    };
    next.step(leg, link, tick.0, &tuning, comms);
    next.mark_buoy(recorders.exit(), link, &tuning);
    if *guidance != next {
        *guidance = next;
    }
}

/// `OnExit(Dive)`: no directions.
pub(super) fn clear_guidance(mut guidance: ResMut<Guidance>) {
    *guidance = Guidance::default();
}

#[cfg(test)]
mod tests {
    use pinger_fauna::nav::{DepthBand, EdgeKind, NodeKind};

    use super::*;

    fn p(x: f32, y: f32, z: f32) -> TrenchPos {
        TrenchPos::new(x, y, z)
    }

    /// A corridor north from (0, 0) to (0, 100), then east to (100, 100).
    fn corridor() -> NavGraph {
        let mut g = NavGraph::new(&[]);
        let band = DepthBand::new(2990.0, 3010.0);
        let a = g.add_node("a", p(0.0, 0.0, 3000.0), band, NodeKind::Chamber);
        let b = g.add_node("b", p(0.0, 100.0, 3000.0), band, NodeKind::Chamber);
        let c = g.add_node("c", p(100.0, 100.0, 3000.0), band, NodeKind::Chamber);
        g.add_edge(a, b, EdgeKind::Tunnel).expect("a-b");
        g.add_edge(b, c, EdgeKind::Tunnel).expect("b-c");
        g
    }

    /// Rock everywhere but the corridor's two arms (5 m to either side).
    fn walls(a: TrenchPos, b: TrenchPos, wide: bool) -> bool {
        struct Rock;
        impl DensityField for Rock {
            fn gradient(&self, _: TrenchPos) -> Vec3 {
                Vec3::ZERO
            }

            fn density(&self, p: TrenchPos) -> f32 {
                let north_arm = p.x.abs() <= 5.0 && (-5.0..=105.0).contains(&p.y);
                let east_arm = (p.y - 100.0).abs() <= 5.0 && (-5.0..=115.0).contains(&p.x);
                if north_arm || east_arm { 0.0 } else { 1.0 }
            }
        }
        let room = if wide {
            Clearance {
                side_m: 2.5,
                vertical_m: 1.5,
            }
        } else {
            Clearance::NONE
        };
        clear_way(&Rock, a, b, room, 1.5)
    }

    fn open(_: TrenchPos, _: TrenchPos, _: bool) -> bool {
        true
    }

    const SITE: TrenchPos = TrenchPos {
        x: 110.0,
        y: 100.0,
        z: 3004.0,
    };

    /// Q306: the CO2 and the battery turn the legs while their alarm is
    /// critical; oxygen running short meanwhile takes over for good.
    #[test]
    fn a_critical_alarm_turns_the_legs_while_it_lasts() {
        let t = GuidanceTuning::default();
        let air = |left_s| {
            Some(AirLeft {
                left_s,
                critical: false,
            })
        };
        let (co2, battery) = (Some(TurnBackCause::Co2), Some(TurnBackCause::Battery));
        let mut g = Guidance::default();
        assert!(!g.turn(air(900.0), co2, None, true, 1, &t), "no buoy");
        assert!(
            !g.turn(air(900.0), co2, Some(200.0), false, 2, &t),
            "no link"
        );
        assert!(g.turn(air(900.0), co2, Some(200.0), true, 3, &t));
        assert!(g.turn(air(900.0), co2, Some(200.0), true, 4, &t));
        assert_eq!(g.turn_back.map(|b| b.tick), Some(3), "one turn");
        // With the link down nothing changes; then it is over.
        assert!(g.turn(air(900.0), None, Some(200.0), false, 5, &t));
        assert!(!g.turn(air(900.0), None, Some(200.0), true, 6, &t));
        assert_eq!(g.turn_back, None);
        // The air runs short during the turn, and it holds.
        assert!(g.turn(air(900.0), battery, Some(200.0), true, 7, &t));
        assert!(g.turn(air(270.0), battery, Some(200.0), true, 8, &t));
        assert!(g.turn(air(269.0), None, Some(10.0), true, 9, &t));
        let turned = TurnBack {
            tick: 8,
            cause: TurnBackCause::Air,
        };
        assert_eq!(g.turn_back, Some(turned));
    }

    /// Q300: Moss turns the legs to the buoy when the air left only just
    /// covers the way, at the latest when the oxygen goes critical, only
    /// with the link up, and for good.
    #[test]
    fn the_legs_turn_to_the_buoy_when_the_air_just_covers_the_way() {
        let t = GuidanceTuning::default();
        // 200 m at 1 m/s, a quarter to spare, 20 s for the dock.
        assert_eq!(t.air_needed_s(200.0), 270.0);
        let air = |left_s: f32, critical: bool| Some(AirLeft { left_s, critical });
        let mut g = Guidance::default();
        assert!(!g.turn(air(271.0, false), None, Some(200.0), true, 10, &t));
        assert!(
            !g.turn(air(100.0, false), None, None, true, 11, &t),
            "no buoy"
        );
        assert!(!g.turn(None, None, Some(200.0), true, 12, &t), "no gauges");
        assert!(
            !g.turn(air(100.0, true), None, Some(200.0), false, 13, &t),
            "no link"
        );
        assert_eq!(g.turn_back, None);
        assert!(g.turn(air(270.0, false), None, Some(200.0), true, 14, &t));
        let turned = TurnBack {
            tick: 14,
            cause: TurnBackCause::Air,
        };
        assert_eq!(g.turn_back, Some(turned));
        // For good: a shorter way or the link down does not take it back.
        assert!(g.turn(air(269.0, false), None, Some(10.0), true, 15, &t));
        assert!(g.turn(air(268.0, true), None, Some(10.0), false, 16, &t));
        assert_eq!(g.turn_back, Some(turned));
        assert!(g.frame().is_none(), "no call yet, no frame");
        // Near the buoy the critical alarm comes first.
        let mut g = Guidance::default();
        assert!(!g.turn(air(181.0, false), None, Some(40.0), true, 20, &t));
        assert!(g.turn(air(180.0, true), None, Some(40.0), true, 21, &t));
        assert_eq!(
            g.turn_back,
            Some(TurnBack {
                tick: 21,
                cause: TurnBackCause::Critical
            })
        );
    }

    /// Q301: the buoy's mark is read straight from the fix, rounded like a
    /// call, refreshed on a new fix and held while the link is down.
    #[test]
    fn the_buoys_mark_is_read_from_the_fix_and_held_without_a_link() {
        let t = GuidanceTuning::default();
        let text = GameText::default().comms;
        let buoy = p(120.0, 118.0, 3046.0);
        let leg = |goal| Some(Leg { pos: buoy, goal });
        let mut g = Guidance::default();
        g.mark_buoy(Some(buoy), true, &t);
        assert_eq!(g.buoy, None, "no fix yet");
        g.fix_sub(p(0.0, 0.0, 3000.0), 60);
        // Q358: no mark on a leg that only leads towards it.
        g.step(leg(GuidanceGoal::Waypoint), true, 60, &t, &text);
        g.mark_buoy(Some(buoy), true, &t);
        assert_eq!(g.buoy, None, "one mark at a time");
        g.step(leg(GuidanceGoal::Buoy), true, 6000, &t, &text);
        g.mark_buoy(Some(buoy), true, &t);
        let first = g.buoy.expect("a mark");
        // North-east, 168 m over the ground, 46 m down.
        assert_eq!(
            (first.point_deg, first.distance_m, first.down_m),
            (45, 170, 45)
        );
        assert_eq!((first.fix_tick, first.link), (60, true));
        let frame = g.frame().expect("a call");
        assert_eq!(frame.buoy_mark, Some(first.frame()));
        // The sub moves on in silence: the mark stays. A new fix moves it.
        g.mark_buoy(Some(buoy), true, &t);
        assert_eq!(g.buoy, Some(first));
        g.fix_sub(p(120.0, 0.0, 3050.0), 600);
        g.mark_buoy(Some(buoy), true, &t);
        let second = g.buoy.expect("a mark");
        assert_eq!(
            (second.point_deg, second.distance_m, second.down_m),
            (0, 120, -5)
        );
        assert_eq!(second.fix_tick, 600);
        // The link down: held as it was, flagged; a fix at the buoy reads 0.
        g.fix_sub(p(0.0, 0.0, 3000.0), 900);
        g.mark_buoy(Some(buoy), false, &t);
        assert_eq!(
            g.buoy,
            Some(BuoyMark {
                link: false,
                ..second
            })
        );
        g.fix_sub(p(121.0, 119.0, 3044.0), 1200);
        g.mark_buoy(Some(buoy), true, &t);
        let at_it = g.buoy.expect("a mark");
        assert_eq!((at_it.distance_m, at_it.down_m), (0, 0));
        // A sector without a buoy has no mark.
        g.mark_buoy(None, true, &t);
        assert_eq!(g.buoy, None);
    }

    #[test]
    fn bearings_are_compass_bearings() {
        let o = p(0.0, 0.0, 0.0);
        assert_eq!(bearing_deg(o, p(0.0, 10.0, 0.0)), 0);
        assert_eq!(bearing_deg(o, p(10.0, 0.0, 0.0)), 90);
        assert_eq!(bearing_deg(o, p(0.0, -10.0, 0.0)), 180);
        assert_eq!(bearing_deg(o, p(-10.0, 0.0, 0.0)), 270);
        assert_eq!(bearing_deg(o, p(-0.01, 10.0, 0.0)), 0, "359.9 rounds to 0");
        assert_eq!(bearing_deg(o, p(0.1, 0.1, 50.0)), 0, "straight below");
    }

    #[test]
    fn the_way_ends_from_a_node_with_open_water_to_the_site() {
        // A second tunnel's node lies nearer the site than `c`, behind rock.
        let mut nav = corridor();
        let band = DepthBand::new(2990.0, 3010.0);
        let behind = nav.add_node("d", p(110.0, 108.0, 3000.0), band, NodeKind::Passage);
        let a = nav.nearest(p(0.0, 0.0, 3000.0)).expect("a");
        nav.add_edge(a, behind, EdgeKind::Tunnel).expect("a-d");
        let (points, _) = way(&nav, p(0.0, 0.0, 3000.0), SITE, &walls);
        assert!(points.contains(&p(100.0, 100.0, 3000.0)), "{points:?}");
        assert!(!points.contains(&p(110.0, 108.0, 3000.0)), "{points:?}");
        // With nothing in between, the nearest one.
        let (points, _) = way(&nav, p(0.0, 0.0, 3000.0), SITE, &open);
        assert!(points.contains(&p(110.0, 108.0, 3000.0)), "{points:?}");
    }

    #[test]
    fn the_leg_is_the_next_point_of_the_way_round_the_corner() {
        let g = corridor();
        // Past the first node, heading north: the corner is next, not the
        // recorder behind the rock to the north-east.
        let leg = next_leg(
            &g,
            p(0.0, 20.0, 3000.0),
            &[SITE],
            None,
            8.0,
            25.0,
            None,
            &walls,
        )
        .expect("a leg");
        assert_eq!(leg.goal, GuidanceGoal::Waypoint);
        assert_eq!(leg.pos, p(0.0, 100.0, 3000.0));
        // Round the corner the east arm is open all the way: the recorder
        // itself, not the node in front of it.
        let leg = next_leg(
            &g,
            p(1.0, 99.0, 3000.0),
            &[SITE],
            None,
            8.0,
            25.0,
            None,
            &walls,
        )
        .expect("a leg");
        assert_eq!((leg.goal, leg.pos), (GuidanceGoal::Recorder, SITE));
        // In open water the leg is the goal, from anywhere.
        let leg = next_leg(
            &g,
            p(0.0, 20.0, 3000.0),
            &[SITE],
            None,
            8.0,
            25.0,
            None,
            &open,
        )
        .expect("a leg");
        assert_eq!((leg.goal, leg.pos), (GuidanceGoal::Recorder, SITE));
    }

    #[test]
    fn the_sub_is_never_sent_back_to_a_point_it_is_leaving() {
        // A corridor that bends out of sight between its nodes: no sight
        // line helps, so only the sub's place on the stretch does.
        let blind = |_: TrenchPos, _: TrenchPos, _: bool| false;
        let g = corridor();
        let far = [p(100.0, 108.0, 3000.0)];
        let (a, b) = (p(0.0, 0.0, 3000.0), p(0.0, 100.0, 3000.0));
        // 30 m up the north arm: nearest `a`, but on the way to `b`.
        let leg = next_leg(
            &g,
            p(2.0, 30.0, 3000.0),
            &far,
            None,
            8.0,
            25.0,
            None,
            &blind,
        )
        .expect("leg");
        assert_eq!(leg.pos, b);
        // Short of `a` (south of it): `a` first.
        let leg = next_leg(
            &g,
            p(0.0, -20.0, 3000.0),
            &far,
            None,
            8.0,
            25.0,
            None,
            &blind,
        )
        .expect("leg");
        assert_eq!(leg.pos, a);
        // Level with the stretch but 20 m off it: not on it.
        let leg = next_leg(
            &g,
            p(20.0, 30.0, 3000.0),
            &far,
            None,
            8.0,
            25.0,
            None,
            &blind,
        )
        .expect("leg");
        assert_eq!(leg.pos, a);
    }

    #[test]
    fn a_called_point_is_kept_while_the_sub_can_still_go_straight_to_it() {
        let g = corridor();
        let (b, c) = (p(0.0, 100.0, 3000.0), p(100.0, 100.0, 3000.0));
        let far = [p(100.0, 108.0, 3000.0)];
        // Cutting the corner: the line to `c` is open, but not with room to
        // either side of it.
        let sub = p(4.0, 96.0, 3000.0);
        assert!(walls(sub, c, false) && !walls(sub, c, true));
        let fresh = next_leg(&g, sub, &far, None, 3.0, 25.0, None, &walls).expect("a leg");
        assert_eq!(fresh.pos, b, "not called yet: the corner first");
        let held = next_leg(&g, sub, &far, None, 3.0, 25.0, Some(c), &walls).expect("a leg");
        assert_eq!(held.pos, c, "already called: kept");
        // Back down the north arm `c` is behind rock: the leg goes back.
        let back = next_leg(
            &g,
            p(0.0, 60.0, 3000.0),
            &far,
            None,
            3.0,
            25.0,
            Some(c),
            &walls,
        )
        .expect("a leg");
        assert_eq!(back.pos, b);
    }

    #[test]
    fn straying_off_a_called_leg_does_not_take_it_back() {
        // Q294. No sight line helps (a way that climbs out of sight).
        let blind = |_: TrenchPos, _: TrenchPos, _: bool| false;
        let g = corridor();
        let far = [p(100.0, 108.0, 3000.0)];
        let (a, b) = (p(0.0, 0.0, 3000.0), p(0.0, 100.0, 3000.0));
        // The fix reached `a`, and `b` was called. The next fix is 10 m up
        // the arm but 13 m above its line and 5 m to the side: more than
        // `arrive_m` off the stretch, well within `keep_leg_m`.
        let strayed = p(5.0, 10.0, 2987.0);
        let fresh = next_leg(&g, strayed, &far, None, 8.0, 25.0, None, &blind).expect("leg");
        assert_eq!(fresh.pos, a, "never called: `a` first, as before");
        let kept = next_leg(&g, strayed, &far, None, 8.0, 25.0, Some(b), &blind).expect("leg");
        assert_eq!(kept.pos, b, "called and still near the stretch: kept");
        // Hanging back beside `a` (behind it along the stretch) is the same.
        let beside = p(-12.0, -6.0, 2990.0);
        let kept = next_leg(&g, beside, &far, None, 8.0, 25.0, Some(b), &blind).expect("leg");
        assert_eq!(kept.pos, b);
        // 40 m off the stretch the sub has left it: back to `a`.
        let gone = p(40.0, 30.0, 3000.0);
        let back = next_leg(&g, gone, &far, None, 8.0, 25.0, Some(b), &blind).expect("leg");
        assert_eq!(back.pos, a);
        // A later point was called (the corner `b` is behind): near the
        // first stretch the leg is at least `b`, not `a`.
        let c = p(100.0, 100.0, 3000.0);
        let kept = next_leg(&g, strayed, &far, None, 8.0, 25.0, Some(c), &blind).expect("leg");
        assert_eq!(kept.pos, b);
        // With nothing to keep (keep_leg_m 0) the old rule stands.
        let old = next_leg(&g, strayed, &far, None, 8.0, 0.0, Some(b), &blind).expect("leg");
        assert_eq!(old.pos, a);
    }

    #[test]
    fn the_nearest_recorder_by_the_way_comes_first_then_the_buoy() {
        let g = corridor();
        let sub = p(0.0, 50.0, 3000.0);
        // As the crow flies `far` is nearer the sub (71 m against 150 m by
        // the corridor), but `near` is 51 m by the way.
        let near = p(0.0, -1.0, 3000.0);
        let leg = next_leg(&g, sub, &[SITE, near], None, 8.0, 25.0, None, &walls).expect("a leg");
        assert_eq!(leg.pos, near, "the shorter way");
        let buoy = p(-5.0, 100.0, 2995.0);
        let leg = next_leg(&g, sub, &[], Some(buoy), 8.0, 25.0, None, &walls).expect("a leg");
        assert_eq!((leg.goal, leg.pos), (GuidanceGoal::Buoy, buoy));
        assert_eq!(next_leg(&g, sub, &[], None, 8.0, 25.0, None, &walls), None);
    }

    /// Q324, the lead's fourth dive: every ping took the nearest recorder
    /// afresh, and the legs turned from one to another without a word.
    #[test]
    fn moss_keeps_to_one_recorder_until_another_is_far_nearer() {
        let g = NavGraph::new(&[]);
        let t = GuidanceTuning::default();
        let (west, east) = (p(0.0, 0.0, 3000.0), p(300.0, 0.0, 3000.0));
        let choose = |x: f32, waiting: &[TrenchPos], held| {
            choose_site(&g, p(x, 0.0, 3000.0), waiting, held, &t, &|_, _, _| true)
        };
        let both = [west, east];
        // The first pick is the nearest.
        assert_eq!(choose(140.0, &both, None), Some(west));
        // Past the middle the other is nearer, but not far nearer: he stays.
        assert_eq!(choose(160.0, &both, Some(west)), Some(west));
        assert_eq!(choose(190.0, &both, Some(west)), Some(west));
        // 210 m from his and 90 m from the other: he changes, and stays there.
        assert_eq!(choose(210.0, &both, Some(west)), Some(east));
        assert_eq!(choose(190.0, &both, Some(east)), Some(east));
        // Close in, half the way is no reason: the gain must be worth it.
        let near = [west, p(40.0, 0.0, 3000.0)];
        assert_eq!(choose(28.0, &near, Some(west)), Some(west));
        // Aboard: the nearest of the rest. None left: nowhere.
        assert_eq!(choose(10.0, &[east], Some(west)), Some(east));
        assert_eq!(choose(10.0, &[], Some(west)), None);
    }

    #[test]
    fn a_change_of_recorder_is_said_once_and_a_recovery_is_no_change() {
        let (t, text) = (GuidanceTuning::default(), GameText::default().comms);
        let (one, two) = (p(0.0, 0.0, 3000.0), p(300.0, 0.0, 3000.0));
        let leg = |pos| {
            Some(Leg {
                pos,
                goal: GuidanceGoal::Recorder,
            })
        };
        let said = |g: &Guidance| {
            g.fix
                .as_ref()
                .expect("a call")
                .call
                .contains(&text.other_recorder)
        };
        let mut g = Guidance::default();
        g.fix_sub(p(150.0, 0.0, 3000.0), 0);
        g.lead_to(Some(one), &[one, two]);
        g.step(leg(one), true, 0, &t, &text);
        assert!(!said(&g), "the first recorder is no change");
        // Another one, with the first still down there. Too soon after the
        // last call, so it waits, and is said with the next.
        g.lead_to(Some(two), &[one, two]);
        g.step(leg(two), true, 60, &t, &text);
        assert!(!said(&g));
        g.step(leg(two), true, 600, &t, &text);
        assert!(said(&g), "{:?}", g.fix);
        // The next call does not repeat it.
        g.fix_sub(p(250.0, 0.0, 3000.0), 1200);
        g.step(leg(two), true, 1200, &t, &text);
        assert_eq!(g.fix.as_ref().map(|f| f.call_tick), Some(1200));
        assert!(!said(&g));
        // Aboard, so on to the other: no news.
        g.lead_to(Some(one), &[one]);
        g.step(leg(one), true, 1800, &t, &text);
        assert_eq!(g.fix.as_ref().map(|f| f.call_tick), Some(1800));
        assert!(!said(&g));
    }

    #[test]
    fn without_a_graph_the_leg_is_the_goal() {
        let leg = next_leg(
            &NavGraph::new(&[]),
            p(0.0, 0.0, 0.0),
            &[SITE],
            None,
            8.0,
            25.0,
            None,
            &walls,
        );
        assert_eq!(leg.map(|l| l.pos), Some(SITE));
    }

    #[test]
    fn compass_points_round_a_bearing() {
        assert_eq!(compass_point_deg(22, 8), 0);
        assert_eq!(compass_point_deg(23, 8), 45);
        assert_eq!(compass_point_deg(350, 8), 0, "wraps to north");
        assert_eq!(compass_point_deg(200, 4), 180);
        assert_eq!(compass_point_deg(200, 16), 203, "202.5, rounded");
        assert_eq!(compass_name(45), ("NE", "NORTH-EAST"));
        assert_eq!(compass_name(203).0, "SSW");
        assert_eq!(compass_name(0).1, "NORTH");
        for points in [4u8, 8, 16] {
            for b in 0..360u16 {
                let point = compass_point_deg(b, points);
                let off = (i32::from(b) - i32::from(point) + 540).rem_euclid(360) - 180;
                assert!(
                    off.abs() as f32 <= 180.0 / f32::from(points) + 1.0,
                    "{b} -> {point} of {points}"
                );
            }
        }
    }

    #[test]
    fn a_call_is_a_compass_point_a_rough_distance_and_the_charted_depth() {
        let (t, text) = (GuidanceTuning::default(), GameText::default().comms);
        let point = Leg {
            pos: SITE,
            goal: GuidanceGoal::Waypoint,
        };
        // 110 m east and 63 m north: bearing 060, 126.8 m.
        let called = Called::of(p(0.0, 37.0, 3050.0), point, &t);
        assert_eq!(
            called,
            Called {
                point_deg: 45,
                distance_m: 130,
                depth_m: 3004,
                down_m: None,
            }
        );
        let said = called.text(point.goal, &text);
        assert!(
            said.contains("NORTH-EAST") && said.contains("130") && said.contains("3004"),
            "{said}"
        );
        assert!(!said.contains("060") && !said.contains("127"), "{said}");
        // Right on top of it: never "0 metres".
        assert_eq!(Called::of(p(110.0, 99.0, 3004.0), point, &t).distance_m, 10);
        let buoy = Leg {
            pos: SITE,
            goal: GuidanceGoal::Buoy,
        };
        assert_eq!(Called::of(p(110.0, 99.0, 3004.0), buoy, &t).down_m, None);
    }

    /// Q291, the lead's second dive: three and a half minutes within 8 to
    /// 45 m of a recorder over the ground and 20 m above it, on "ABOUT 10
    /// METRES. DEPTH 3064". A recorder is called from the fix in relative
    /// terms, finely close in.
    #[test]
    fn a_recorder_is_called_below_or_above_the_fix_and_finely_close_in() {
        let (t, text) = (GuidanceTuning::default(), GameText::default().comms);
        let site = Leg {
            pos: SITE,
            goal: GuidanceGoal::Recorder,
        };
        let call = |from: TrenchPos| {
            let c = Called::of(from, site, &t);
            (c, c.text(site.goal, &text))
        };
        // Far off and 46 m above it: the rough distance, and how far down.
        let (far, said) = call(p(0.0, 37.0, 2958.0));
        assert_eq!(
            (far.point_deg, far.distance_m, far.down_m),
            (45, 130, Some(45))
        );
        assert!(
            said.contains("130") && said.contains("45 METRES BELOW"),
            "{said}"
        );
        assert!(!said.contains("3004") && !said.contains("DEPTH"), "{said}");
        // The second dive's first visit: 11 m off over the ground, 19.6 m above.
        let (above, said) = call(p(110.0, 89.0, 2984.4));
        assert_eq!(
            (above.point_deg, above.distance_m, above.down_m),
            (0, 10, Some(20))
        );
        assert!(
            said.contains("NORTH") && said.contains("20 METRES BELOW"),
            "{said}"
        );
        // Within 20 m the distance is to the nearest 5 m ...
        assert_eq!(call(p(110.0, 83.0, 3004.0)).0.distance_m, 15);
        assert_eq!(call(p(110.0, 94.0, 3004.0)).0.distance_m, 5);
        // ... but not beyond it.
        assert_eq!(call(p(110.0, 76.0, 3004.0)).0.distance_m, 20);
        assert_eq!(call(p(110.0, 66.0, 3004.0)).0.distance_m, 30);
        // Right over it: no compass point, only how far down.
        let (over, said) = call(p(111.0, 99.0, 2987.0));
        assert_eq!((over.distance_m, over.down_m), (0, Some(15)));
        assert!(
            said.contains("RIGHT UNDER YOU") && said.contains("15"),
            "{said}"
        );
        assert!(!said.contains("NORTH") && !said.contains("EAST"), "{said}");
        // Under it (a recorder on a ledge above).
        let (under, said) = call(p(110.0, 100.0, 3016.0));
        assert_eq!((under.distance_m, under.down_m), (0, Some(-10)));
        assert!(
            said.contains("RIGHT ABOVE YOU") && said.contains("10"),
            "{said}"
        );
        // Beside it at its depth, and on it.
        let (level, said) = call(p(110.0, 92.0, 3005.5));
        assert_eq!((level.distance_m, level.down_m), (10, Some(0)));
        assert!(said.contains("LEVEL WITH YOU"), "{said}");
        let (on_it, said) = call(p(110.5, 99.0, 3002.5));
        assert_eq!((on_it.distance_m, on_it.down_m), (0, Some(0)));
        assert!(
            said.contains("ON THE RECORDER") && said.contains("ARM"),
            "{said}"
        );
    }

    #[test]
    fn the_call_stands_on_the_fix_and_does_not_follow_the_sub() {
        let (t, text) = (GuidanceTuning::default(), GameText::default().comms);
        let corner = Leg {
            pos: p(0.0, 100.0, 3000.0),
            goal: GuidanceGoal::Waypoint,
        };
        let mut g = Guidance::default();
        // No fix yet: nothing to say.
        g.step(Some(corner), true, 5, &t, &text);
        assert_eq!(g.fix, None);
        g.fix_sub(p(0.0, 20.0, 3010.0), 10);
        g.step(Some(corner), true, 10, &t, &text);
        let first = g.fix.clone().expect("called");
        assert_eq!((first.leg, first.call_tick, first.fix_tick), (1, 10, 10));
        assert_eq!((first.called.point_deg, first.called.distance_m), (0, 80));
        assert!(
            first.call.contains("NORTH") && first.call.contains("80"),
            "{}",
            first.call
        );
        // Later, with no new fix: wherever the sub is now, nothing changes.
        g.step(Some(corner), true, 400, &t, &text);
        assert_eq!(g.fix.as_ref(), Some(&first));
        assert_eq!(first.fix_age_s(400), 6.5);
        // A fix that reads the same: no new call, a younger fix.
        g.fix_sub(p(1.0, 22.0, 3000.0), 500);
        g.step(Some(corner), true, 500, &t, &text);
        let same = g.fix.clone().expect("still there");
        assert_eq!(
            (same.leg, same.call_tick, same.fix_tick),
            (1, 10, 500),
            "{same:?}"
        );
        // A fix half way along: the same leg, called again with the new
        // distance.
        g.fix_sub(p(0.0, 60.0, 3000.0), 900);
        g.step(Some(corner), true, 900, &t, &text);
        let nearer = g.fix.clone().expect("called");
        assert_eq!((nearer.leg, nearer.call_tick), (1, 900));
        assert_eq!(nearer.called.distance_m, 40);
        assert_ne!(nearer.call, first.call);
        // A new end: the next leg.
        let site = Leg {
            pos: SITE,
            goal: GuidanceGoal::Recorder,
        };
        g.fix_sub(p(0.0, 98.0, 3000.0), 1500);
        g.step(Some(site), true, 1500, &t, &text);
        let second = g.fix.clone().expect("called");
        assert_eq!((second.leg, second.call_tick), (2, 1500));
        let frame = second.frame();
        assert_eq!(
            (
                frame.goal,
                frame.bearing_deg,
                frame.distance_m,
                frame.depth_m,
                frame.down_m,
            ),
            (GuidanceGoal::Recorder, 90, 110, 3004, Some(5))
        );
        assert_eq!(frame.fix_tick, 1500);
    }

    #[test]
    fn calls_keep_their_distance_and_wait_for_the_link() {
        let (t, text) = (GuidanceTuning::default(), GameText::default().comms);
        let a = Leg {
            pos: p(0.0, 100.0, 3000.0),
            goal: GuidanceGoal::Waypoint,
        };
        let b = Leg {
            pos: p(100.0, 100.0, 3000.0),
            goal: GuidanceGoal::Waypoint,
        };
        let mut g = Guidance::default();
        g.fix_sub(p(0.0, 95.0, 3000.0), 0);
        g.step(Some(a), true, 0, &t, &text);
        // Too soon after the last call: still leg 1.
        g.step(Some(b), true, 30, &t, &text);
        assert_eq!(g.fix.as_ref().map(|f| (f.leg, f.target)), Some((1, a)));
        // The link drops: nothing moves, and the call says so.
        g.step(Some(b), false, 1000, &t, &text);
        let held = g.fix.clone().expect("held");
        assert!(!held.link);
        assert_eq!(
            (held.leg, held.target, held.called.distance_m),
            (1, a, 10),
            "frozen"
        );
        // It returns: the leg is called.
        g.step(Some(b), true, 1001, &t, &text);
        let back = g.fix.clone().expect("called");
        assert!(back.link);
        assert_eq!((back.leg, back.target, back.call_tick), (2, b, 1001));
        // Nowhere left to go.
        g.step(None, true, 1002, &t, &text);
        assert_eq!(g.fix, None);
    }

    #[test]
    fn the_tunables_are_checked() {
        let bad = GuidanceTuning {
            compass_points: 6,
            ..Default::default()
        };
        assert!(bad.validate().is_err());
        let bad = GuidanceTuning {
            distance_round_m: 0.0,
            ..Default::default()
        };
        assert!(bad.validate().is_err());
        for bad in [
            GuidanceTuning {
                close_round_m: 0.0,
                ..Default::default()
            },
            GuidanceTuning {
                height_round_m: -5.0,
                ..Default::default()
            },
            GuidanceTuning {
                close_within_m: f32::NAN,
                ..Default::default()
            },
            GuidanceTuning {
                switch_ratio: 1.5,
                ..Default::default()
            },
            GuidanceTuning {
                switch_gain_m: -1.0,
                ..Default::default()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_shipped_tunables_are_the_defaults() {
        let shipped: GuidanceTuning =
            ron::from_str(include_str!("../../../../assets/tuning/guidance.ron"))
                .expect("guidance.ron");
        assert_eq!(shipped, GuidanceTuning::default());
        shipped.validate().expect("valid");
    }
}

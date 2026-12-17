//! Moss's directions (Q255): the surface calls the dive one **leg** at a
//! time, and the scope shows one marker, the end of the current leg.
//!
//! The pilot's request (2026-12-17): "Moss calls the next leg, with one
//! marker on the scope". So there is no chart and no route on the screen:
//! only where to go next, as a compass bearing, a range and a depth.
//!
//! # What Moss knows
//!
//! The survey of the sector (its passages, as the sub's nav graph,
//! [`SectorLayout::sub_nav`]), where the recorders were lost and where the
//! buoy hangs, and the sub's own position, tracked over the acoustic link.
//! Nothing about creatures. This is information the fair observation did not
//! carry before Q255: a pilot who follows the legs no longer has to find a
//! recorder by its beacon alone.
//!
//! # The leg
//!
//! [`next_leg`], once per fixed tick:
//!
//! 1. The goal is the waiting recorder with the shortest way to it through
//!    the graph (the lowest index on a tie), or the buoy once none waits.
//! 2. The way is the graph's path from the node nearest the sub to the node
//!    nearest the goal, then the goal itself.
//! 3. A point is dropped when the sub has reached it (`arrive_m`), when it
//!    is within `arrive_m` of the one after it, when the sub is already on
//!    the stretch from it to the one after it, or when the sub can go
//!    **straight to the one after it** ([`clear_way`]: no rock on the line,
//!    nor within `clearance_m` to either side or `clearance_vertical_m`
//!    above and below). The first point left is the leg's
//!    end: the furthest point of the way the sub can make for in a straight
//!    line. So in open water Moss sends the sub straight to a recorder it
//!    could reach, never round by the middle of the chamber.
//! 4. A point already called stays the leg's end while the sub can still go
//!    straight to it, so a sight line that flickers at a corner does not
//!    take a leg back.
//!
//! # The call
//!
//! When the leg's end changes, Moss calls it ([`Guidance::call`], the line
//! from `assets/text/comms.ron` with the bearing, range and depth of that
//! moment), at most once every `min_call_s`. Between calls the **fix**
//! (bearing, range) follows the sub.
//!
//! While the link is down ([`CommsDropout`], after a thermocline crossing)
//! nothing updates: the fix keeps its last values, `link` is false, and the
//! marker is not drawn. The leg is called when the link returns.
//!
//! # State
//!
//! [`Guidance`] is perception data, stepped in `FixedUpdate`
//! ([`PerceptionSystems::Guidance`](super::PerceptionSystems::Guidance)).
//! It carries a little history (the leg count, the last call), but every bit
//! of it follows from hashed state (the sub's track, the recorders, the
//! dropout) and no rule reads it, so it adds nothing to the checksum, like
//! the [`BearingWaterfall`](super::BearingWaterfall). Agents get it as
//! `Observation.guidance`; `crate::guidance` draws it. Moss's voice is not
//! in yet: the calls are text.

use bevy::prelude::*;
use pinger_agent_protocol::{GuidanceFrame, GuidanceGoal};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{DensityField, TrenchPos};
use pinger_fauna::nav::{NavGraph, distance};
use serde::{Deserialize, Serialize};

use super::thermocline::CommsDropout;
use crate::flow::{CommsText, GameText};
use crate::recorders::RecorderState;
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
    /// Room a straight leg needs to either side of its line, metres.
    pub clearance_m: f32,
    /// Room it needs above and below its line, metres.
    pub clearance_vertical_m: f32,
    /// How finely a straight leg is checked for rock, metres.
    pub sight_step_m: f32,
    /// Least seconds between two calls.
    pub min_call_s: f32,
    /// The marker reads `UP` / `DN` when the leg's end is more than this
    /// above or below the sub, metres.
    pub level_band_m: f32,
    /// The marker's side, as a share of the screen height.
    pub marker_size: f32,
    /// A marker beyond the scope's range sits this share of the scope's
    /// radius inside its rim.
    pub rim_inset: f32,
    /// Seconds a new call's text stays bright.
    pub call_bright_s: f32,
}

impl Default for GuidanceTuning {
    fn default() -> Self {
        Self {
            arrive_m: 8.0,
            clearance_m: 2.5,
            clearance_vertical_m: 1.5,
            sight_step_m: 1.5,
            min_call_s: 4.0,
            level_band_m: 5.0,
            marker_size: 0.022,
            rim_inset: 0.05,
            call_bright_s: 6.0,
        }
    }
}

impl GuidanceTuning {
    /// Checks the values.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("arrive_m", self.arrive_m),
            ("sight_step_m", self.sight_step_m),
            ("level_band_m", self.level_band_m),
            ("marker_size", self.marker_size),
        ];
        for (name, v) in positive {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{name} {v} must be > 0"));
            }
        }
        for (name, v) in [
            ("min_call_s", self.min_call_s),
            ("clearance_m", self.clearance_m),
            ("clearance_vertical_m", self.clearance_vertical_m),
            ("call_bright_s", self.call_bright_s),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if !(0.0..0.5).contains(&self.rim_inset) {
            return Err(format!("rim_inset {} must be in [0, 0.5)", self.rim_inset));
        }
        Ok(())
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

/// Range over the ground from `from` to `to`, metres.
pub fn ground_range_m(from: TrenchPos, to: TrenchPos) -> f32 {
    (to.x - from.x).hypot(to.y - from.y)
}

/// The way from `sub` to `site`: the graph's path between their nearest
/// nodes, then the site. `(points, length in metres)`; just the site when
/// the graph is empty or has no path.
fn way(nav: &NavGraph, sub: TrenchPos, site: TrenchPos) -> (Vec<TrenchPos>, f32) {
    let straight = || (vec![site], distance(sub, site));
    let Some(path) = nav.path_toward(sub, site) else {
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

/// The current leg for a sub at `sub`: see the [module docs](self).
/// `recorders` are the waiting ones, in index order. `held` is the end of
/// the leg already called, if any. `clear(a, b, wide)` says whether the sub
/// can go straight from `a` to `b` (`wide`: with room to either side).
/// `None` when there is nowhere to send the sub (no recorder waits and the
/// sector has no buoy).
pub fn next_leg(
    nav: &NavGraph,
    sub: TrenchPos,
    recorders: &[TrenchPos],
    buoy: Option<TrenchPos>,
    arrive_m: f32,
    held: Option<TrenchPos>,
    clear: &dyn Fn(TrenchPos, TrenchPos, bool) -> bool,
) -> Option<Leg> {
    let mut best: Option<(Vec<TrenchPos>, f32)> = None;
    for &site in recorders {
        let candidate = way(nav, sub, site);
        if best.as_ref().is_none_or(|b| candidate.1 < b.1) {
            best = Some(candidate);
        }
    }
    let (points, end_goal) = match best {
        Some((points, _)) => (points, GuidanceGoal::Recorder),
        None => (way(nav, sub, buoy?).0, GuidanceGoal::Buoy),
    };
    let mut at = 0;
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
    if let Some(k) = held.and_then(|h| points.iter().position(|&p| p == h))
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

/// Moss's fix on the current leg: what the marker and the comms readout
/// show, and what `Observation.guidance` carries.
#[derive(Debug, Clone, PartialEq)]
pub struct GuidanceFix {
    /// How many legs Moss has called this dive, from 1.
    pub leg: u32,
    /// The leg's end.
    pub target: Leg,
    /// Compass bearing from the sub to it, degrees.
    pub bearing_deg: u16,
    /// Range over the ground, metres.
    pub distance_m: f32,
    /// The end's depth below the sub, metres (negative: above it).
    pub below_m: f32,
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
            bearing_deg: self.bearing_deg,
            distance_m: self.distance_m.round() as u32,
            depth_m: self.target.pos.z.round() as i32,
            link: self.link,
            call: self.call.clone(),
            call_tick: self.call_tick,
        }
    }
}

/// Moss's directions for the dive. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct Guidance {
    /// The current fix; `None` outside a dive, before the first call and
    /// when there is nowhere to send the sub.
    pub fix: Option<GuidanceFix>,
}

impl Guidance {
    /// One fixed tick: `leg` is [`next_leg`] for the sub at `sub`.
    pub fn step(
        &mut self,
        leg: Option<Leg>,
        sub: TrenchPos,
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
        let Some(leg) = leg else {
            self.fix = None;
            return;
        };
        let bearing = bearing_deg(sub, leg.pos);
        let range = ground_range_m(sub, leg.pos);
        let due = self.fix.as_ref().is_none_or(|f| {
            f.target != leg && tick.saturating_sub(f.call_tick) >= tuning.min_call_ticks()
        });
        if due {
            let template = match leg.goal {
                GuidanceGoal::Waypoint => &text.leg_waypoint,
                GuidanceGoal::Recorder => &text.leg_recorder,
                GuidanceGoal::Buoy => &text.leg_buoy,
            };
            self.fix = Some(GuidanceFix {
                leg: self.fix.as_ref().map_or(1, |f| f.leg + 1),
                target: leg,
                bearing_deg: bearing,
                distance_m: range,
                below_m: leg.pos.z - sub.z,
                link: true,
                call: CommsText::fill(
                    template,
                    bearing,
                    range.round() as u32,
                    leg.pos.z.round() as i32,
                ),
                call_tick: tick,
            });
        } else if let Some(fix) = &mut self.fix {
            // Between calls the fix follows the sub towards the called end.
            fix.bearing_deg = bearing_deg(sub, fix.target.pos);
            fix.distance_m = ground_range_m(sub, fix.target.pos);
            fix.below_m = fix.target.pos.z - sub.z;
            fix.link = true;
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
    vessels: Query<&Vessel>,
    mut guidance: ResMut<Guidance>,
) {
    let (Some(layout), Some(recorders), Some(vessel)) = (layout, recorders, vessels.iter().next())
    else {
        if guidance.fix.is_some() {
            guidance.fix = None;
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
    let clear = |a: TrenchPos, b: TrenchPos, wide: bool| {
        let room = if wide {
            Clearance {
                side_m: tuning.clearance_m,
                vertical_m: tuning.clearance_vertical_m,
            }
        } else {
            Clearance::NONE
        };
        clear_way(field, a, b, room, tuning.sight_step_m)
    };
    // While the link is down nothing is worked out (and nothing is shown).
    let link = !dropout.active(tick.0);
    let leg = link
        .then(|| {
            next_leg(
                &layout.sub_nav,
                sub,
                &waiting,
                recorders.buoy,
                tuning.arrive_m,
                guidance.fix.as_ref().map(|f| f.target.pos),
                &clear,
            )
        })
        .flatten();
    let fallback;
    let comms = match text.as_deref() {
        Some(t) => &t.comms,
        None => {
            fallback = GameText::default().comms;
            &fallback
        }
    };
    let mut next = guidance.clone();
    next.step(leg, sub, link, tick.0, &tuning, comms);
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
    fn the_leg_is_the_next_point_of_the_way_round_the_corner() {
        let g = corridor();
        // Past the first node, heading north: the corner is next, not the
        // recorder behind the rock to the north-east.
        let leg =
            next_leg(&g, p(0.0, 20.0, 3000.0), &[SITE], None, 8.0, None, &walls).expect("a leg");
        assert_eq!(leg.goal, GuidanceGoal::Waypoint);
        assert_eq!(leg.pos, p(0.0, 100.0, 3000.0));
        // Round the corner the east arm is open all the way: the recorder
        // itself, not the node in front of it.
        let leg =
            next_leg(&g, p(1.0, 99.0, 3000.0), &[SITE], None, 8.0, None, &walls).expect("a leg");
        assert_eq!((leg.goal, leg.pos), (GuidanceGoal::Recorder, SITE));
        // In open water the leg is the goal, from anywhere.
        let leg =
            next_leg(&g, p(0.0, 20.0, 3000.0), &[SITE], None, 8.0, None, &open).expect("a leg");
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
        let leg = next_leg(&g, p(2.0, 30.0, 3000.0), &far, None, 8.0, None, &blind).expect("leg");
        assert_eq!(leg.pos, b);
        // Short of `a` (south of it): `a` first.
        let leg = next_leg(&g, p(0.0, -20.0, 3000.0), &far, None, 8.0, None, &blind).expect("leg");
        assert_eq!(leg.pos, a);
        // Level with the stretch but 20 m off it: not on it.
        let leg = next_leg(&g, p(20.0, 30.0, 3000.0), &far, None, 8.0, None, &blind).expect("leg");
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
        let fresh = next_leg(&g, sub, &far, None, 3.0, None, &walls).expect("a leg");
        assert_eq!(fresh.pos, b, "not called yet: the corner first");
        let held = next_leg(&g, sub, &far, None, 3.0, Some(c), &walls).expect("a leg");
        assert_eq!(held.pos, c, "already called: kept");
        // Back down the north arm `c` is behind rock: the leg goes back.
        let back =
            next_leg(&g, p(0.0, 60.0, 3000.0), &far, None, 3.0, Some(c), &walls).expect("a leg");
        assert_eq!(back.pos, b);
    }

    #[test]
    fn the_nearest_recorder_by_the_way_comes_first_then_the_buoy() {
        let g = corridor();
        let sub = p(0.0, 50.0, 3000.0);
        // As the crow flies `far` is nearer the sub (71 m against 150 m by
        // the corridor), but `near` is 51 m by the way.
        let near = p(0.0, -1.0, 3000.0);
        let leg = next_leg(&g, sub, &[SITE, near], None, 8.0, None, &walls).expect("a leg");
        assert_eq!(leg.pos, near, "the shorter way");
        let buoy = p(-5.0, 100.0, 2995.0);
        let leg = next_leg(&g, sub, &[], Some(buoy), 8.0, None, &walls).expect("a leg");
        assert_eq!((leg.goal, leg.pos), (GuidanceGoal::Buoy, buoy));
        assert_eq!(next_leg(&g, sub, &[], None, 8.0, None, &walls), None);
    }

    #[test]
    fn without_a_graph_the_leg_is_the_goal() {
        let leg = next_leg(
            &NavGraph::new(&[]),
            p(0.0, 0.0, 0.0),
            &[SITE],
            None,
            8.0,
            None,
            &walls,
        );
        assert_eq!(leg.map(|l| l.pos), Some(SITE));
    }

    #[test]
    fn moss_calls_a_leg_once_and_the_fix_follows_the_sub() {
        let (t, text) = (GuidanceTuning::default(), GameText::default().comms);
        let corner = Leg {
            pos: p(0.0, 100.0, 3000.0),
            goal: GuidanceGoal::Waypoint,
        };
        let mut g = Guidance::default();
        g.step(Some(corner), p(0.0, 20.0, 3010.0), true, 10, &t, &text);
        let first = g.fix.clone().expect("called");
        assert_eq!((first.leg, first.call_tick), (1, 10));
        assert_eq!((first.bearing_deg, first.distance_m), (0, 80.0));
        assert_eq!(first.below_m, -10.0);
        assert!(
            first.call.contains("000") && first.call.contains("80"),
            "{}",
            first.call
        );
        // The same leg later: no new call, a nearer fix.
        g.step(Some(corner), p(0.0, 60.0, 3000.0), true, 400, &t, &text);
        let later = g.fix.clone().expect("still there");
        assert_eq!(
            (later.leg, later.call_tick, &later.call),
            (1, 10, &first.call)
        );
        assert_eq!(later.distance_m, 40.0);
        // A new end: the next call.
        let site = Leg {
            pos: SITE,
            goal: GuidanceGoal::Recorder,
        };
        g.step(Some(site), p(0.0, 98.0, 3000.0), true, 600, &t, &text);
        let second = g.fix.clone().expect("called");
        assert_eq!((second.leg, second.call_tick), (2, 600));
        assert_eq!(second.frame().goal, GuidanceGoal::Recorder);
        assert_eq!(second.frame().depth_m, 3004);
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
        let sub = p(0.0, 95.0, 3000.0);
        let mut g = Guidance::default();
        g.step(Some(a), sub, true, 0, &t, &text);
        // Too soon after the last call: still leg 1.
        g.step(Some(b), sub, true, 30, &t, &text);
        assert_eq!(g.fix.as_ref().map(|f| (f.leg, f.target)), Some((1, a)));
        // The link drops: nothing moves, and the fix says so.
        let moved = p(40.0, 100.0, 3000.0);
        g.step(Some(b), moved, false, 1000, &t, &text);
        let held = g.fix.clone().expect("held");
        assert!(!held.link);
        assert_eq!(
            (held.leg, held.target, held.distance_m),
            (1, a, 5.0),
            "frozen"
        );
        // It returns: the leg is called.
        g.step(Some(b), moved, true, 1001, &t, &text);
        let back = g.fix.clone().expect("called");
        assert!(back.link);
        assert_eq!((back.leg, back.target, back.call_tick), (2, b, 1001));
        // Nowhere left to go.
        g.step(None, moved, true, 1002, &t, &text);
        assert_eq!(g.fix, None);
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

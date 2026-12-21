//! The oracle channel (P2-14, P3-11, ADR 0008 R4): the true world state as a
//! protocol [`OracleObservation`], read from a `&World` (building one never
//! changes the game). Sent only to sessions created with
//! [`Channel::Oracle`](pinger_agent_protocol::Channel::Oracle), beside the
//! fair observation, never in it
//! ([`ObservationMsg`](pinger_agent_protocol::ObservationMsg)).
//!
//! * `vessel`: the sub's true pose, velocity, heading, yaw rate, effective
//!   throttle, cavitation, trim lever and ballast, pump flow, rock contact,
//!   exact resources, and its switches as commanded and as running.
//! * `sector`: sector bounds, thermoclines, the density and the
//!   unlimited-range rock column at the sub.
//! * `sonar`: the capacitor's exact charge and cycle factor (P2-17).
//! * `creatures`: every [`Creature`] in [`CreatureId`] order: species, body
//!   (position, velocity, heading), brain state label and time in it, its
//!   target, interest, last heard origin estimate and fused track (each with
//!   σ), whether it is attached, its home, and the footprint of its
//!   [`ListenerBody`] (on the same entity, or the body with the same id). A
//!   `ListenerBody` that belongs to no creature (scripted, e.g. in tests)
//!   is listed too, with state `body`.
//! * `prey` (P6-12): every prey swarm ([`Prey`]) in [`PreyId`](crate::ai::PreyId)
//!   order, apart from the creatures: position, state (`graze`, `flee`,
//!   `hide`, `gone`), members alive, times caught, home. Creatures also say
//!   which quarry they attend to (`quarry`: `sub` or `prey`).
//! * `decoys`: every clatter charge thrown this dive (P3-07), in launch
//!   order: position, velocity, `sinking` / `armed` / `spent`, landed, the
//!   launch tick, the clicks to come and the next one's tick.
//! * `nav`: the dive's nav graph ([`CreatureNav`]), with
//!   `ObsConfig.oracle_nav` (default on). The same in every observation of a
//!   dive; sent each time so any one observation stands alone (Q56).
//! * `sub_nav` (P4-11): with `nav`, the sub's graph
//!   ([`SectorLayout::sub_nav`]): every link of the sector, the tunnels
//!   across a thermocline that the Listener's graph leaves out too.
//!
//! * `recorders` and `buoy` (P6-02): every recorder of the dive in
//!   placement order (position, recovered, being recovered) and the
//!   extraction buoy.

use bevy::prelude::*;
use pinger_agent_protocol::{
    ObsConfig, OracleCreature, OracleDecoy, OracleEstimate, OracleFootprint, OracleNav,
    OracleNavEdge, OracleNavNode, OracleObservation, OraclePoint, OraclePrey, OracleRecorder,
    OracleResources, OracleSector, OracleSonar, OracleSwitches, OracleVessel, TrimSetting,
};
use pinger_core::DensityField;
use pinger_core::TrenchPos;
use pinger_core::units::CELL_SIZE_M;
use pinger_fauna::nav::NodeKind;
use pinger_fauna::{Brain, BrainState, EdgeKind, NavGraph};
use pinger_vessel::{ResourceTuning, SystemSwitches, TrimState};

use super::observe::the_sub;
use crate::ai::{Creature, CreatureNav, ListenerBody, Prey};
use crate::recorders::{Arm, RecorderState};
use crate::trench::{CurrentSector, SectorLayout};
use crate::tuning::Tuned;
use crate::vessel::{ClatterCharge, ClatterState, Vessel};

/// The oracle data (true state) of `world` (see the [module docs](self)).
pub fn oracle(world: &World, cfg: &ObsConfig) -> OracleObservation {
    let sub = the_sub(world);
    let resources = world.get_resource::<Tuned<ResourceTuning>>();
    let vessel = sub.map(|v| oracle_vessel(v, resources.map(|r| &r.0)));
    let sector = world
        .get_resource::<CurrentSector>()
        .map(|sector| oracle_sector(sector, sub));
    let sonar = sub.map(|v| {
        let o = v.sonar.oracle();
        OracleSonar {
            charge: o.charge,
            cycle_factor: o.cycle_factor,
        }
    });
    let creature_nav = cfg
        .oracle_nav
        .then(|| world.get_resource::<CreatureNav>())
        .flatten();
    let nav = creature_nav.map(|n| oracle_nav(&n.0));
    // The sub's graph: the layout's (every link), else the creatures'.
    let sub_nav = creature_nav.map(|n| {
        world
            .get_resource::<SectorLayout>()
            .map_or_else(|| oracle_nav(&n.0), |l| oracle_nav(&l.sub_nav))
    });
    OracleObservation {
        vessel,
        sector,
        sonar,
        creatures: creatures(world),
        prey: prey(world),
        nav,
        sub_nav,
        decoys: world
            .get_resource::<ClatterState>()
            .map_or_else(Vec::new, |s| s.charges.iter().map(oracle_decoy).collect()),
        recorders: world
            .get_resource::<RecorderState>()
            .map_or_else(Vec::new, oracle_recorders),
        buoy: world
            .get_resource::<RecorderState>()
            .and_then(|s| s.buoy)
            .map(point),
    }
}

/// The dive's recorders as they truly are.
pub fn oracle_recorders(state: &RecorderState) -> Vec<OracleRecorder> {
    state
        .recorders
        .iter()
        .map(|r| OracleRecorder {
            index: r.index,
            x_m: r.pos.x,
            y_m: r.pos.y,
            z_m: r.pos.z,
            recovered: !r.waiting(),
            being_recovered: matches!(state.arm, Arm::Working { target, .. } if target == r.index),
        })
        .collect()
}

/// One clatter charge as it truly is.
pub fn oracle_decoy(c: &ClatterCharge) -> OracleDecoy {
    OracleDecoy {
        index: c.index,
        x_m: c.pos.x,
        y_m: c.pos.y,
        z_m: c.pos.z,
        vx_mps: c.vel.x,
        vy_mps: c.vel.y,
        vz_mps: c.vel.z,
        state: c.state_label().into(),
        landed: c.landed,
        launched_tick: c.launched_tick,
        clicks_left: c.clicks_left(),
        next_click_tick: c.clicks.get(c.clicked as usize).copied(),
    }
}

fn point(p: TrenchPos) -> OraclePoint {
    OraclePoint {
        x_m: p.x,
        y_m: p.y,
        z_m: p.z,
    }
}

fn switches(s: SystemSwitches) -> OracleSwitches {
    OracleSwitches {
        scrubber: s.scrubber,
        heater: s.heater,
        thrusters: s.thrusters,
    }
}

/// The sub's true state (`tuning`: for the battery percentage).
pub fn oracle_vessel(v: &Vessel, tuning: Option<&ResourceTuning>) -> OracleVessel {
    let s = &v.state;
    let r = &v.resources;
    OracleVessel {
        x_m: s.pos.x,
        y_m: s.pos.y,
        z_m: s.pos.z,
        vx_mps: s.vel.x,
        vy_mps: s.vel.y,
        vz_mps: s.vel.z,
        heading_rad: s.heading,
        ballast: s.ballast,
        neutral_trim: s.neutral_trim,
        yaw_rate_rps: s.yaw_rate,
        throttle: s.throttle,
        cavitating: s.cavitating,
        trim: match s.trim {
            TrimState::Positive => TrimSetting::Positive,
            TrimState::Neutral => TrimSetting::Neutral,
            TrimState::Negative => TrimSetting::Negative,
        },
        pump_flow: s.pump_flow,
        in_contact: s.in_contact,
        resources: OracleResources {
            battery_wh: r.battery_wh,
            battery_pct: tuning.map_or(0.0, |t| r.battery_pct(t)),
            o2_pct: r.o2_pct,
            co2_pct: r.co2_pct,
            temp_c: r.temp_c,
            hull_pct: r.hull_pct,
            power_w: r.power_w,
        },
        switches: switches(v.switches),
        powered: switches(r.powered_switches(v.switches)),
    }
}

fn oracle_sector(sector: &CurrentSector, sub: Option<&Vessel>) -> OracleSector {
    let vol = &*sector.volume;
    let mut out = OracleSector {
        width_m: vol.width() as f32 * CELL_SIZE_M,
        height_m: vol.height() as f32 * CELL_SIZE_M,
        top_m: vol.z_origin(),
        bottom_m: vol.z_bottom(),
        thermoclines_m: vol.thermoclines().iter().map(|t| t.depth_m).collect(),
        ..Default::default()
    };
    if let Some(v) = sub {
        let pos = v.state.pos;
        let col = pinger_trench::column(vol, pos.cell());
        out.density_at_sub = vol.density(pos);
        out.ceiling_m = col.ceiling_depth(pos.z);
        out.floor_m = col.floor_depth(pos.z);
    }
    out
}

fn footprint(b: &ListenerBody) -> OracleFootprint {
    let f = b.footprint();
    OracleFootprint {
        x_m: f.centre.x,
        y_m: f.centre.y,
        heading_rad: b.heading,
        semi_major_m: f.semi_major,
        semi_minor_m: f.semi_minor,
        top_m: b.top_m(),
        bottom_m: b.bottom_m(),
    }
}

fn estimate(estimate: TrenchPos, sigma_m: f32, t_s: f64) -> OracleEstimate {
    OracleEstimate {
        x_m: estimate.x,
        y_m: estimate.y,
        z_m: estimate.z,
        sigma_m,
        t_s,
    }
}

/// One creature as it truly is; `body`: its Listener body, if it has one.
pub fn oracle_creature(c: &Creature, body: Option<&ListenerBody>) -> OracleCreature {
    let memory = c.brain.memory();
    let target = match c.brain.state() {
        BrainState::Investigate { target } | BrainState::Hunt { target } => Some(point(target)),
        _ => None,
    };
    OracleCreature {
        id: c.id.0,
        kind: c.species.label().into(),
        x_m: c.body.pos.x,
        y_m: c.body.pos.y,
        z_m: c.body.pos.z,
        vx_mps: c.body.vel.x,
        vy_mps: c.body.vel.y,
        vz_mps: c.body.vel.z,
        heading_rad: c.body.heading,
        state: c.state_label().into(),
        state_s: c.brain.state_time_s(),
        target,
        quarry: memory.quarry.label().into(),
        interest: memory.interest,
        since_heard_s: memory.since_heard_s,
        last_heard: memory
            .last_heard
            .as_ref()
            .map(|h| estimate(h.origin_estimate, h.sigma_m, h.t_arrival_s)),
        track: memory
            .track
            .as_ref()
            .map(|t| estimate(t.estimate, t.sigma_m, t.t_s)),
        attached: c.attached.is_some(),
        home: point(memory.territory.home),
        footprint: body.map(footprint),
    }
}

/// Every prey swarm, by id (P6-12). Never in `Entity` order.
pub fn prey(world: &World) -> Vec<OraclePrey> {
    let mut list: Vec<&Prey> = world
        .try_query::<&Prey>()
        .map(|mut q| q.iter(world).collect())
        .unwrap_or_default();
    list.sort_by_key(|p| p.id);
    list.into_iter()
        .map(|p| OraclePrey {
            id: p.id.0,
            kind: "chatterer".into(),
            x_m: p.body.pos.x,
            y_m: p.body.pos.y,
            z_m: p.body.pos.z,
            state: p.state_label().into(),
            members: p.members,
            caught: p.caught,
            home: point(p.home),
        })
        .collect()
}

/// A Listener body that belongs to no creature (scripted).
fn bare_body(b: &ListenerBody) -> OracleCreature {
    OracleCreature {
        id: b.id,
        kind: crate::ai::Species::Listener.label().into(),
        x_m: b.pos.x,
        y_m: b.pos.y,
        z_m: b.pos.z,
        heading_rad: b.heading,
        state: "body".into(),
        home: point(b.pos),
        footprint: Some(footprint(b)),
        ..Default::default()
    }
}

/// Every creature (and bare Listener body), by id. Never in `Entity` order.
pub fn creatures(world: &World) -> Vec<OracleCreature> {
    let mut bodies: Vec<(Entity, ListenerBody)> = world
        .try_query::<(Entity, &ListenerBody)>()
        .map(|mut q| q.iter(world).map(|(e, b)| (e, *b)).collect())
        .unwrap_or_default();
    bodies.sort_by_key(|(_, b)| b.id);
    let mut used = vec![false; bodies.len()];
    let mut list: Vec<(Entity, &Creature)> = world
        .try_query::<(Entity, &Creature)>()
        .map(|mut q| q.iter(world).collect())
        .unwrap_or_default();
    list.sort_by_key(|(_, c)| c.id);
    let mut out = Vec::with_capacity(list.len() + bodies.len());
    for (entity, c) in list {
        let own = bodies.iter().position(|(e, _)| *e == entity);
        let by_id = || {
            bodies
                .iter()
                .enumerate()
                .position(|(i, (_, b))| !used[i] && b.id == c.id.0)
        };
        let body = own.or_else(by_id).map(|i| {
            used[i] = true;
            &bodies[i].1
        });
        out.push(oracle_creature(c, body));
    }
    out.extend(
        bodies
            .iter()
            .zip(&used)
            .filter(|(_, used)| !**used)
            .map(|((_, b), _)| bare_body(b)),
    );
    out.sort_by_key(|c| c.id);
    out
}

/// The nav graph on the wire.
pub fn oracle_nav(nav: &NavGraph) -> OracleNav {
    OracleNav {
        nodes: nav
            .nodes()
            .iter()
            .enumerate()
            .map(|(i, n)| OracleNavNode {
                id: i as u32,
                name: n.name.clone(),
                kind: match n.kind {
                    NodeKind::Chamber => "chamber",
                    NodeKind::Passage => "passage",
                }
                .into(),
                x_m: n.pos.x,
                y_m: n.pos.y,
                z_m: n.pos.z,
                top_m: n.band.top_m,
                bottom_m: n.band.bottom_m,
                layer: n.layer,
            })
            .collect(),
        edges: nav
            .edges()
            .iter()
            .map(|e| OracleNavEdge {
                a: e.a.0,
                b: e.b.0,
                kind: match e.kind {
                    EdgeKind::Chamber => "chamber",
                    EdgeKind::Tunnel => "tunnel",
                    EdgeKind::Chimney => "chimney",
                    EdgeKind::Squeeze => "squeeze",
                }
                .into(),
                length_m: e.length_m,
                thermocline_crossings: e.thermocline_crossings,
            })
            .collect(),
    }
}

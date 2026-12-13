//! The spectator log (sim side of the replay viewer): the sub's **true**
//! track and where it pinged, hit walls and dry-clicked, where the
//! creatures are and what they are doing (P3-05), and where the recorders
//! and the extraction buoy lie (P6-02), collected tick by tick from world
//! truth for the spectator map.
//!
//! **Oracle presentation, human viewer only** (see the [`viewer`](super)
//! module docs): this reads the true sub position and the game-internal
//! [`HullImpact`] (contact point), which no fair observation may carry. It is
//! added only by the replay viewer ([`super::ReplaySimPlugin`]), is never
//! hashed into the checksum (it only reads the world, so a replay checksums
//! the same with or without it) and nothing in `perception`, `agent` or the
//! protocol reads it (a test greps for that).

use bevy::prelude::*;
use pinger_core::PingKind;

use crate::ai::{Creature, Prey, Species};
use crate::recorders::{Arm, RecorderState};
use crate::sim::SimTick;
use crate::vessel::{ClatterState, DryClick, HullImpact};
use crate::wave::{PingRequest, WaveFocus};

/// A new track point once the sub has moved this far (metres, 3D).
pub const TRACK_STEP_M: f32 = 0.25;

/// One point of the true track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackPoint {
    /// Fixed tick.
    pub tick: u64,
    /// World metres, `x` east, `y` north.
    pub pos: Vec2,
    /// Depth, metres, positive down.
    pub depth: f32,
}

/// What happened at a [`Marker`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarkerKind {
    /// A ping that reached the water, fired along `heading` (the Sweep's axis).
    Ping {
        /// Tick, Sweep or Pulse.
        kind: PingKind,
        /// Firing direction, unit vector (`y` north).
        heading: Vec2,
    },
    /// The hull hit rock.
    Impact {
        /// Speed into the wall, m/s.
        speed: f32,
        /// Hull lost, percent.
        damage_pct: f32,
    },
    /// A ping refused for lack of capacitor charge (P2-17 "dry click").
    DryClick {
        /// The refused kind.
        kind: PingKind,
    },
}

/// An event on the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marker {
    /// Fixed tick.
    pub tick: u64,
    /// World metres.
    pub pos: Vec2,
    /// Depth, metres.
    pub depth: f32,
    /// What it was.
    pub kind: MarkerKind,
}

/// A creature on the map now (oracle presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreatureMark {
    /// Its id.
    pub id: u32,
    /// What it is.
    pub species: Species,
    /// World metres.
    pub pos: Vec2,
    /// Depth, metres.
    pub depth: f32,
    /// Its state label (`idle`, `hunt`, `attached`, ...).
    pub state: &'static str,
}

/// A prey swarm on the map now (oracle presentation, P6-12).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreyMark {
    /// Its id.
    pub id: u32,
    /// World metres.
    pub pos: Vec2,
    /// Depth, metres.
    pub depth: f32,
    /// `graze`, `flee`, `hide` or `gone` (eaten, waiting to respawn).
    pub state: &'static str,
    /// Members left.
    pub members: u32,
}

/// A clatter charge on the map now (oracle presentation, P3-07).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChargeMark {
    /// Launch order in the dive.
    pub index: u32,
    /// World metres.
    pub pos: Vec2,
    /// Depth, metres.
    pub depth: f32,
    /// `sinking`, `armed` or `spent`.
    pub state: &'static str,
}

/// A flight recorder on the map now (oracle presentation, P6-02).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecorderMark {
    /// Its index in the dive's placements.
    pub index: u32,
    /// World metres.
    pub pos: Vec2,
    /// Depth, metres.
    pub depth: f32,
    /// `waiting`, `working` (the arm is on it) or `recovered`.
    pub state: &'static str,
}

/// Everything the spectator map draws besides the walls, in tick order.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct SpectatorLog {
    /// The true track: a point whenever the sub moved [`TRACK_STEP_M`].
    pub track: Vec<TrackPoint>,
    /// Pings, impacts and dry clicks.
    pub markers: Vec<Marker>,
    /// The focus now (position, facing, depth), if there is one.
    pub now: Option<WaveFocus>,
    /// The creatures now, in id order.
    pub creatures: Vec<CreatureMark>,
    /// The prey swarms now, in id order (P6-12).
    pub prey: Vec<PreyMark>,
    /// The clatter charges thrown this dive, in launch order.
    pub charges: Vec<ChargeMark>,
    /// The dive's recorders, in index order.
    pub recorders: Vec<RecorderMark>,
    /// The extraction buoy (world metres, depth), if the dive has one.
    pub buoy: Option<(Vec2, f32)>,
    /// Bumped whenever anything above changes (redraw trigger).
    pub generation: u64,
}

impl SpectatorLog {
    /// Pings of `kind` so far.
    pub fn pings(&self, kind: PingKind) -> usize {
        self.markers
            .iter()
            .filter(|m| matches!(m.kind, MarkerKind::Ping { kind: k, .. } if k == kind))
            .count()
    }

    /// Hull impacts so far.
    pub fn impacts(&self) -> usize {
        self.markers
            .iter()
            .filter(|m| matches!(m.kind, MarkerKind::Impact { .. }))
            .count()
    }

    /// Refused pings so far.
    pub fn dry_clicks(&self) -> usize {
        self.markers
            .iter()
            .filter(|m| matches!(m.kind, MarkerKind::DryClick { .. }))
            .count()
    }

    /// One line per creature for the map's key: `latcher #1 hunt 3150 m`.
    pub fn creature_lines(&self) -> String {
        self.creatures
            .iter()
            .map(|c| {
                format!(
                    "{} #{} {} {:.0} m",
                    c.species.label(),
                    c.id,
                    c.state,
                    c.depth
                )
            })
            .collect::<Vec<_>>()
            .join("   ")
    }

    /// One line for the prey swarms: `chatterers #1 graze 24 #2 gone 0`.
    pub fn prey_lines(&self) -> String {
        let swarms = self
            .prey
            .iter()
            .map(|p| format!("#{} {} {}", p.id, p.state, p.members))
            .collect::<Vec<_>>()
            .join("   ");
        format!("chatterers {swarms}")
    }

    /// Smallest and largest depth on the track.
    pub fn depth_range(&self) -> Option<(f32, f32)> {
        self.track.iter().fold(None, |r, p| match r {
            None => Some((p.depth, p.depth)),
            Some((lo, hi)) => Some((lo.min(p.depth), hi.max(p.depth))),
        })
    }
}

/// `FixedPostUpdate`: append this tick's truth to the [`SpectatorLog`].
pub(super) fn record_spectator_log(
    tick: Res<SimTick>,
    focus: Query<&WaveFocus>,
    mut pings: MessageReader<PingRequest>,
    mut impacts: MessageReader<HullImpact>,
    mut dry: MessageReader<DryClick>,
    creatures: Query<&Creature>,
    prey: Query<&Prey>,
    rack: Option<Res<ClatterState>>,
    cargo: Option<Res<RecorderState>>,
    mut log: ResMut<SpectatorLog>,
) {
    let now = focus.iter().next().copied();
    let depth = now.map_or(0.0, |f| f.depth);
    let mut changed = log.now != now;
    log.now = now;
    if let Some(f) = now {
        let moved = log.track.last().is_none_or(|last| {
            (last.pos - f.pos).length_squared() + (last.depth - f.depth).powi(2)
                >= TRACK_STEP_M * TRACK_STEP_M
        });
        if moved {
            log.track.push(TrackPoint {
                tick: tick.0,
                pos: f.pos,
                depth: f.depth,
            });
            changed = true;
        }
    }
    for p in pings.read() {
        log.markers.push(Marker {
            tick: tick.0,
            pos: p.pos,
            depth,
            kind: MarkerKind::Ping {
                kind: p.kind,
                heading: p.heading.try_normalize().unwrap_or(Vec2::Y),
            },
        });
        changed = true;
    }
    for hit in impacts.read() {
        log.markers.push(Marker {
            tick: hit.tick,
            pos: Vec2::new(hit.point.x, hit.point.y),
            depth: hit.point.z,
            kind: MarkerKind::Impact {
                speed: hit.speed,
                damage_pct: hit.damage_pct,
            },
        });
        changed = true;
    }
    for click in dry.read() {
        log.markers.push(Marker {
            tick: click.tick,
            pos: now.map_or(Vec2::ZERO, |f| f.pos),
            depth,
            kind: MarkerKind::DryClick { kind: click.kind },
        });
        changed = true;
    }
    let mut marks: Vec<CreatureMark> = creatures
        .iter()
        .map(|c| CreatureMark {
            id: c.id.0,
            species: c.species,
            pos: Vec2::new(c.body.pos.x, c.body.pos.y),
            depth: c.body.pos.z,
            state: c.state_label(),
        })
        .collect();
    marks.sort_by_key(|m| m.id);
    if marks != log.creatures {
        log.creatures = marks;
        changed = true;
    }
    let mut swarms: Vec<PreyMark> = prey
        .iter()
        .map(|p| PreyMark {
            id: p.id.0,
            pos: Vec2::new(p.body.pos.x, p.body.pos.y),
            depth: p.body.pos.z,
            state: p.state_label(),
            members: p.members,
        })
        .collect();
    swarms.sort_by_key(|m| m.id);
    if swarms != log.prey {
        log.prey = swarms;
        changed = true;
    }
    let charges: Vec<ChargeMark> = rack.map_or_else(Vec::new, |r| {
        r.charges
            .iter()
            .map(|c| ChargeMark {
                index: c.index,
                pos: Vec2::new(c.pos.x, c.pos.y),
                depth: c.pos.z,
                state: c.state_label(),
            })
            .collect()
    });
    if charges != log.charges {
        log.charges = charges;
        changed = true;
    }
    let (recorders, buoy) = cargo.map_or_else(
        || (Vec::new(), None),
        |c| {
            (
                recorder_marks(&c),
                c.buoy.map(|b| (Vec2::new(b.x, b.y), b.z)),
            )
        },
    );
    if recorders != log.recorders || buoy != log.buoy {
        log.recorders = recorders;
        log.buoy = buoy;
        changed = true;
    }
    if changed {
        log.generation += 1;
    }
}

/// The recorders of `state` as map marks.
fn recorder_marks(state: &RecorderState) -> Vec<RecorderMark> {
    state
        .recorders
        .iter()
        .map(|r| RecorderMark {
            index: r.index,
            pos: Vec2::new(r.pos.x, r.pos.y),
            depth: r.pos.z,
            state: match state.arm {
                _ if !r.waiting() => "recovered",
                Arm::Working { target, .. } if target == r.index => "working",
                _ => "waiting",
            },
        })
        .collect()
}

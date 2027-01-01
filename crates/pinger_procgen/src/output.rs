//! What the generator produces (P4-01): [`GeneratedSector`] and its parts.
//!
//! [`SectorMetrics`] gathers every stage's numbers, readability (P4-07)
//! included; [`GeneratedSector::content_hash`] covers everything, the
//! volume's cells too (P4-09).

use pinger_acoustics::ledger::SofarChannel;
use pinger_core::{Seed, StableHasher};
use pinger_trench::{Thermocline, TrenchSectorVolume};
use serde::{Deserialize, Serialize};

use crate::carve::{CarveMetrics, Carving};
use crate::graph::{MacroGraph, PassageKind, PassageWidth};
use crate::materials::{Faults, MaterialMetrics};
use crate::nav::SectorNav;
use crate::placement::{PlacementMetrics, Placements};
use crate::readability::{ReadabilityFailure, ReadabilityMetrics};
use crate::thermal::ThermalMetrics;

/// Why a sector could not be generated. A rejected seed is retried by the
/// caller with a derived seed (P4-10).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum GenError {
    /// The configuration cannot be used (bad RON, or values out of range).
    #[error("procgen config: {0}")]
    Config(String),
    /// Rejection sampling could not fit enough chambers in the band.
    #[error("placed only {placed} of the {wanted} chambers the config requires")]
    ChamberPlacement {
        /// Chambers that fit.
        placed: u32,
        /// The configured minimum.
        wanted: u32,
    },
    /// A thermocline slot got no chimney pair (no stacked chambers fit).
    #[error("no room for the chimney across thermocline slot {slot}")]
    ChimneyPlacement {
        /// Index into `GenConfig::thermoclines`.
        slot: usize,
    },
    /// The carved water does not connect the entry to this chamber (P4-03).
    #[error("chamber {chamber} cannot be reached from the entry")]
    Unreachable {
        /// Index into `MacroGraph::chambers`.
        chamber: usize,
    },
    /// No allowed depth for a thermocline in this slot (P4-05).
    #[error("no allowed thermocline depth in slot {slot}")]
    ThermoclinePlacement {
        /// Index into `GenConfig::thermoclines`.
        slot: usize,
    },
    /// A material's share of the surface cells is outside its configured
    /// range (P4-04).
    #[error("{material} covers {fraction} of the surface, outside its configured range")]
    MaterialProportion {
        /// `silt`, `vent`, `metal` or `rock`.
        material: String,
        /// Its fraction of the surface cells.
        fraction: f32,
    },
    /// No set of chambers holds the recorders far enough apart, with enough
    /// of them below the thermocline (P4-06).
    #[error("no recorder chambers far enough apart, with enough below the thermocline")]
    RecorderPlacement,
    /// Recorder sets would exist, but not with every site at least
    /// `recorder_rating_margin_m` above the vessel's depth rating (P4-12).
    #[error("no recorder chambers far enough apart with sites above the depth rating")]
    RecorderDepth,
    /// No recorder set and buoy admit a Listener patrol that keeps out of
    /// the buoy's chamber and off enough recorder chambers (P4-12).
    #[error("no Listener patrol clear of the buoy and of a quiet recorder chamber")]
    PatrolObjectives,
    /// Every recorder set and buoy makes a contract too long for the air
    /// (Q315: `buoy_max_path_m`, `contract_max_path_m`).
    #[error("every contract is too long for the air")]
    LongContract,
    /// Rock lies between a recorder or the buoy and its nearest nav node,
    /// so a way over the graph would end in a wall (Q315: a tunnel behind a
    /// room's wall can be nearer than the room's own node).
    #[error("rock between a recorder or the buoy and its nearest nav node")]
    HiddenSite,
    /// No open water near the upper thermocline for the extraction buoy (P4-06).
    #[error("no place for the extraction buoy near the upper thermocline")]
    ExtractionPlacement,
    /// No Listener patrol satisfies review B8 (P4-06).
    #[error("no Listener patrol: {qualifying} chambers pass review B8")]
    ListenerPatrol {
        /// Chambers that pass `listener_ok` (and may be patrolled).
        qualifying: u32,
    },
    /// No silt basin for the Latcher (P4-06).
    #[error("no silt basin for the Latcher")]
    LatcherTerritory,
    /// The threat dial (Q245): no placement tried brings the sector's fast
    /// exposure inside the span wanted for its index.
    #[error("fast exposure {exposure_s} s is outside the wanted {min_s}..{max_s} s")]
    Threat {
        /// The nearest placement's exposure, seconds.
        exposure_s: f32,
        /// The wanted span's low end, seconds.
        min_s: f32,
        /// Its high end, seconds.
        max_s: f32,
    },
    /// A chamber fails the headless readability check (P4-07).
    #[error("chamber {chamber} is unreadable: {metric} {value}")]
    Unreadable {
        /// Index into `MacroGraph::chambers`.
        chamber: usize,
        /// The threshold it failed.
        metric: ReadabilityFailure,
        /// The failing value.
        value: f32,
    },
}

/// One generated sector: everything the game needs to play it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeneratedSector {
    /// The campaign seed it came from.
    pub campaign: Seed,
    /// Which sector of the campaign.
    pub sector: u32,
    /// The carved volume (P4-03). Its thermocline list equals
    /// [`thermoclines`](Self::thermoclines).
    pub volume: TrenchSectorVolume,
    /// Chambers, tunnels and chimneys (P4-02).
    pub graph: MacroGraph,
    /// Spawn, recorders, extraction, wreckage, creatures (P4-06).
    pub placements: Placements,
    /// The navigation graph over the carved passages (P4-06).
    pub nav: SectorNav,
    /// The fault lines the vents follow (P4-04).
    pub faults: Faults,
    /// The passages' carved centrelines and their guaranteed open radius
    /// (P4-03), for the nav graph (P4-06).
    pub carving: Carving,
    /// Thermoclines, shallowest first (P4-05).
    pub thermoclines: Vec<Thermocline>,
    /// SOFAR channels, shallowest first (P4-05; none unless enabled).
    pub sofar: Vec<SofarChannel>,
    /// Numbers for batch statistics and rejection (P4-07, P4-08).
    pub metrics: SectorMetrics,
}

impl GeneratedSector {
    /// A stable hash (FNV-1a, `StableHasher`) of everything: the volume's
    /// cells ([`volume_hash`](Self::volume_hash)), graph, carving,
    /// placements, nav graph, faults, thermoclines, SOFAR and metrics. The
    /// P4-09 snapshots pin it.
    pub fn content_hash(&self) -> u64 {
        let mut h = StableHasher::new();
        h.write_u64(self.campaign.0)
            .write_u64(u64::from(self.sector))
            .write_u64(self.volume_hash());
        self.graph.hash_into(&mut h);
        h.write_f32(self.carving.core_radius_m)
            .write_u64(self.carving.paths.len() as u64);
        for path in &self.carving.paths {
            h.write_u64(path.passage as u64)
                .write_u64(path.points.len() as u64);
            for (p, r) in path.points.iter().zip(&path.radii_m) {
                h.write_f32(p.x).write_f32(p.y).write_f32(p.z).write_f32(*r);
            }
        }
        h.write_u64(self.carving.spurs.len() as u64);
        for spur in &self.carving.spurs {
            h.write_u64(spur.points.len() as u64)
                .write_f32(spur.pocket_radius_m);
            for (p, r) in spur.points.iter().zip(&spur.radii_m) {
                h.write_f32(p.x).write_f32(p.y).write_f32(p.z).write_f32(*r);
            }
        }
        h.write_u64(self.carving.clefts.len() as u64);
        for cleft in &self.carving.clefts {
            h.write_u64(cleft.passage as u64)
                .write_f32(cleft.radius_m)
                .write_f32(cleft.half_height_m);
            for p in [cleft.root, cleft.mouth, cleft.elbow, cleft.end] {
                h.write_f32(p.x).write_f32(p.y).write_f32(p.z);
            }
        }
        self.placements.hash_into(&mut h);
        self.nav.hash_into(&mut h);
        h.write_u64(self.faults.lines.len() as u64);
        for line in &self.faults.lines {
            h.write_u64(line.anchor_chamber as u64);
            for p in &line.points {
                h.write_f32(p.x).write_f32(p.y);
            }
        }
        for t in &self.thermoclines {
            h.write_f32(t.depth_m).write_f32(t.energy_loss);
        }
        h.write_u64(self.sofar.len() as u64);
        for c in &self.sofar {
            h.write_f32(c.top_m).write_f32(c.bottom_m);
        }
        self.metrics.hash_into(&mut h);
        h.finish()
    }

    /// A stable hash of the volume: its dimensions, its thermoclines and
    /// every cell (material and density bytes, slice by slice, row by row).
    pub fn volume_hash(&self) -> u64 {
        let v = &self.volume;
        let mut h = StableHasher::new();
        h.write_u64(u64::from(v.width()))
            .write_u64(u64::from(v.height()))
            .write_u64(u64::from(v.slice_count()))
            .write_f32(v.z_origin());
        for t in v.thermoclines() {
            h.write_f32(t.depth_m).write_f32(t.energy_loss);
        }
        let mut row = vec![pinger_core::Cell::WATER; v.width() as usize];
        let mut bytes = vec![0u8; 2 * row.len()];
        for s in 0..v.slice_count() as i32 {
            for y in 0..v.height() as i32 {
                v.read_row(0, y, s, &mut row);
                for (b, c) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(&row) {
                    b[0] = c.material;
                    b[1] = c.density;
                }
                h.write(&bytes);
            }
        }
        h.finish()
    }
}

/// Numbers about a generated sector.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SectorMetrics {
    /// The kind of cave it is (Q315: a
    /// [`CharacterConfig::name`](crate::CharacterConfig::name)).
    #[serde(default)]
    pub character: String,
    /// Shape of the macro graph.
    pub graph: GraphMetrics,
    /// The carved volume (P4-03).
    pub carve: CarveMetrics,
    /// Thermoclines and the Listener constraint (P4-05).
    pub thermal: ThermalMetrics,
    /// Surface materials (P4-04).
    pub materials: MaterialMetrics,
    /// Placement (P4-06).
    pub placement: PlacementMetrics,
    /// What the threat dial did (Q245).
    #[serde(default)]
    pub threat: crate::threat::ThreatMetrics,
    /// Sonar readability of every chamber (P4-07).
    pub readability: ReadabilityMetrics,
}

impl SectorMetrics {
    fn hash_into(&self, h: &mut StableHasher) {
        h.write_str(&self.character);
        self.graph.hash_into(h);
        let c = &self.carve;
        h.write_u64(c.open_cells)
            .write_f32(c.open_fraction)
            .write_u64(c.ca_flips)
            .write_u64(c.sealed_cells)
            .write_f32(c.min_vertical_clearance_m)
            .write_f32(c.min_horizontal_clearance_m);
        let t = &self.thermal;
        h.write_u64(t.listener_chambers.len() as u64);
        for &i in &t.listener_chambers {
            h.write_u64(u64::from(i));
        }
        let m = &self.materials;
        for v in [
            m.surface_cells,
            m.silt_cells,
            m.vent_cells,
            m.metal_cells,
            u64::from(m.fault_lines),
        ] {
            h.write_u64(v);
        }
        self.placement.hash_into(h);
        self.threat.hash_into(h);
        self.readability.hash_into(h);
    }
}

/// Shape of a [`MacroGraph`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphMetrics {
    /// Number of chambers.
    pub chambers: u32,
    /// Number of mostly horizontal passages.
    pub tunnels: u32,
    /// Number of mostly vertical passages.
    pub chimneys: u32,
    /// Independent cycles (passages − chambers + components).
    pub loops: u32,
    /// Passages whose removal would disconnect the graph (0 when generated).
    pub bridges: u32,
    /// Connected components (1 when generated).
    pub components: u32,
    /// Summed centreline length of all passages, metres.
    pub passage_length_m: f32,
    /// The narrowest passage's open width, metres.
    pub min_clearance_m: f32,
    /// Passages too narrow for the Listener (Q315).
    #[serde(default)]
    pub squeezes: u32,
    /// Wide passages.
    #[serde(default)]
    pub galleries: u32,
}

impl GraphMetrics {
    /// Measure a graph.
    pub fn of(graph: &MacroGraph) -> Self {
        let components = graph.component_count() as u32;
        let count = |k: PassageKind| graph.passages.iter().filter(|p| p.kind == k).count() as u32;
        let wide = |w: PassageWidth| graph.passages.iter().filter(|p| p.width == w).count() as u32;
        let chambers = graph.chambers.len() as u32;
        let passages = graph.passages.len() as u32;
        Self {
            chambers,
            tunnels: count(PassageKind::Tunnel),
            chimneys: count(PassageKind::Chimney),
            loops: (passages + components).saturating_sub(chambers),
            bridges: graph.bridges().len() as u32,
            components,
            passage_length_m: graph.passages.iter().map(|p| p.length_m()).sum(),
            min_clearance_m: graph
                .passages
                .iter()
                .map(|p| p.clearance_m())
                .fold(f32::INFINITY, f32::min),
            squeezes: wide(PassageWidth::Squeeze),
            galleries: wide(PassageWidth::Gallery),
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        for v in [
            self.chambers,
            self.tunnels,
            self.chimneys,
            self.loops,
            self.bridges,
            self.components,
            self.squeezes,
            self.galleries,
        ] {
            h.write_u64(u64::from(v));
        }
        h.write_f32(self.passage_length_m)
            .write_f32(self.min_clearance_m);
    }
}

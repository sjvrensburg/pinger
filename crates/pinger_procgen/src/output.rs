//! What the generator produces (P4-01): [`GeneratedSector`] and its parts.
//!
//! Stages not built yet fill their part with empty-but-valid data:
//! [`Placements`] is empty until P4-06, and [`SectorMetrics`] carries no
//! readability numbers until P4-07.

use pinger_acoustics::ledger::SofarChannel;
use pinger_core::{Seed, StableHasher, TrenchPos};
use pinger_trench::{Thermocline, TrenchSectorVolume};
use serde::{Deserialize, Serialize};

use crate::carve::{CarveMetrics, Carving};
use crate::graph::{MacroGraph, PassageKind};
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
    /// Chambers, tunnels and chimneys (P4-02). P4-06 derives the creature
    /// navigation graph from it.
    pub graph: MacroGraph,
    /// Spawn, recorders, extraction, creature territories (P4-06).
    pub placements: Placements,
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
    /// A stable hash of everything except the volume's cells (graph,
    /// carving, placements, thermoclines, metrics, volume dimensions). P4-09
    /// adds the cells.
    pub fn content_hash(&self) -> u64 {
        let mut h = StableHasher::new();
        h.write_u64(self.campaign.0)
            .write_u64(u64::from(self.sector));
        let v = &self.volume;
        h.write_u64(u64::from(v.width()))
            .write_u64(u64::from(v.height()))
            .write_u64(u64::from(v.slice_count()))
            .write_f32(v.z_origin());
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
        self.placements.hash_into(&mut h);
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
}

/// Where things go in the sector (P4-06 fills it; empty until then).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Placements {
    /// Where the sub starts (in the entry chamber).
    pub spawn: Option<TrenchPos>,
    /// The acoustic recorders to recover.
    pub recorders: Vec<TrenchPos>,
    /// The extraction buoy.
    pub extraction: Option<TrenchPos>,
}

impl Placements {
    fn hash_into(&self, h: &mut StableHasher) {
        let mut pos = |p: &TrenchPos| {
            h.write_f32(p.x).write_f32(p.y).write_f32(p.z);
        };
        for p in self
            .spawn
            .iter()
            .chain(&self.recorders)
            .chain(&self.extraction)
        {
            pos(p);
        }
        h.write_u64(u64::from(self.spawn.is_some()))
            .write_u64(self.recorders.len() as u64)
            .write_u64(u64::from(self.extraction.is_some()));
    }
}

/// Numbers about a generated sector.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SectorMetrics {
    /// Shape of the macro graph.
    pub graph: GraphMetrics,
    /// The carved volume (P4-03).
    pub carve: CarveMetrics,
    /// Thermoclines and the Listener constraint (P4-05).
    pub thermal: ThermalMetrics,
}

impl SectorMetrics {
    fn hash_into(&self, h: &mut StableHasher) {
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
}

impl GraphMetrics {
    /// Measure a graph.
    pub fn of(graph: &MacroGraph) -> Self {
        let components = graph.component_count() as u32;
        let count = |k: PassageKind| graph.passages.iter().filter(|p| p.kind == k).count() as u32;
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
        ] {
            h.write_u64(u64::from(v));
        }
        h.write_f32(self.passage_length_m)
            .write_f32(self.min_clearance_m);
    }
}

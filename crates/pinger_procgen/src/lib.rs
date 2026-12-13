//! Procedural generation of trench sectors (GDD section 9, plan phase 4).
//!
//! [`generate`] runs the pipeline, one function per stage, each a pure
//! function of its inputs and its own [`stage_seed`] sub-stream (`ChaCha8Rng`):
//!
//! 1. [`graph`] *(P4-02)*: 3D macro graph of chambers, tunnels and chimneys
//!    with guaranteed loops ([`build_graph`]).
//! 2. `carve` *(P4-03)*: SDF + noise + cellular automata carving into slices.
//!    Until then the volume is solid rock.
//! 3. `materials` *(P4-04)*: silt basins, vent faults, wreckage near waypoints.
//!    A no-op until then.
//! 4. `thermal` *(P4-05)*: thermocline and SOFAR channel placement. Until
//!    then each configured slot gets a thermocline at its middle.
//! 5. `placement` *(P4-06)*: spawn, recorders, extraction buoy, creature
//!    territories, nav graph. Empty until then.
//! 6. `readability` *(P4-07)*: headless CPU FDTD pings; reject unreadable
//!    seeds. Until then the metrics hold only the graph's shape.
//!
//! Configuration: [`GenConfig`], from `assets/tuning/procgen.ron`.
//! Output: [`GeneratedSector`]. Nothing here uses threads yet, so the output
//! cannot depend on the thread count; P4-03 adds rayon over slices.

pub mod config;
pub mod dump;
pub mod graph;
pub mod output;

use pinger_core::Seed;
use pinger_trench::{Thermocline, TrenchSectorVolume};

pub use config::{BandConfig, ChamberConfig, GenConfig, PassageConfig, Span, ThermoclineSlot};
pub use graph::{Chamber, MacroGraph, Passage, PassageKind, build_graph};
pub use output::{GenError, GeneratedSector, GraphMetrics, Placements, SectorMetrics};

/// Stage labels, in pipeline order. Each gets its own [`stage_seed`].
pub const STAGES: [&str; 6] = [
    "graph",
    "carve",
    "materials",
    "thermal",
    "placement",
    "readability",
];

/// The labelled seed sub-stream for one stage of one sector.
pub fn stage_seed(campaign: Seed, sector: u32, stage: &str) -> Seed {
    campaign.derive_index(sector as u64).derive(stage)
}

/// Generate sector `sector` of the campaign `campaign`.
///
/// Deterministic: the same seed, sector and config give the same sector,
/// bit for bit. An `Err` rejects the seed; the caller retries with a derived
/// seed (P4-10).
pub fn generate(campaign: Seed, sector: u32, cfg: &GenConfig) -> Result<GeneratedSector, GenError> {
    cfg.validate()?;
    let seed = |stage: &str| stage_seed(campaign, sector, stage);
    let graph = build_graph(seed("graph"), cfg)?;
    let mut volume = carve(seed("carve"), cfg, &graph);
    paint_materials(seed("materials"), cfg, &graph, &mut volume);
    let thermoclines = place_thermoclines(seed("thermal"), cfg, &graph);
    for t in &thermoclines {
        volume.add_thermocline(*t);
    }
    let placements = place(seed("placement"), cfg, &graph, &thermoclines);
    let metrics = measure(seed("readability"), cfg, &graph, &volume);
    Ok(GeneratedSector {
        campaign,
        sector,
        volume,
        graph,
        placements,
        thermoclines,
        metrics,
    })
}

/// P4-03 stand-in: the band as solid rock, the right size and depth.
fn carve(_seed: Seed, cfg: &GenConfig, _graph: &MacroGraph) -> TrenchSectorVolume {
    let b = &cfg.band;
    TrenchSectorVolume::solid(b.width_cells, b.height_cells, b.slice_count, b.top_m)
}

/// P4-04 stand-in: everything stays rock.
fn paint_materials(
    _seed: Seed,
    _cfg: &GenConfig,
    _graph: &MacroGraph,
    _volume: &mut TrenchSectorVolume,
) {
}

/// P4-05 stand-in: one thermocline in the middle of each slot, at the
/// slot's smallest energy loss. The graph already put a chimney across
/// each whole slot.
fn place_thermoclines(_seed: Seed, cfg: &GenConfig, _graph: &MacroGraph) -> Vec<Thermocline> {
    cfg.thermoclines
        .iter()
        .map(|slot| Thermocline {
            depth_m: slot.depth_m.mid(),
            energy_loss: slot.energy_loss.min,
        })
        .collect()
}

/// P4-06 stand-in: nothing placed yet.
fn place(
    _seed: Seed,
    _cfg: &GenConfig,
    _graph: &MacroGraph,
    _thermoclines: &[Thermocline],
) -> Placements {
    Placements::default()
}

/// P4-07 stand-in: graph metrics only, no readability check.
fn measure(
    _seed: Seed,
    _cfg: &GenConfig,
    graph: &MacroGraph,
    _volume: &TrenchSectorVolume,
) -> SectorMetrics {
    SectorMetrics {
        graph: GraphMetrics::of(graph),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_seeds_are_independent() {
        let c = Seed(7);
        assert_ne!(stage_seed(c, 0, "graph"), stage_seed(c, 0, "carve"));
        assert_ne!(stage_seed(c, 0, "graph"), stage_seed(c, 1, "graph"));
        assert_eq!(stage_seed(c, 2, "graph"), stage_seed(c, 2, "graph"));
        for (i, a) in STAGES.iter().enumerate() {
            for b in &STAGES[i + 1..] {
                assert_ne!(stage_seed(c, 0, a), stage_seed(c, 0, b), "{a} vs {b}");
            }
        }
    }

    #[test]
    fn skeleton_returns_a_valid_sector() {
        let cfg = GenConfig::default();
        let s = generate(Seed(1), 0, &cfg).expect("default config generates");
        let b = &cfg.band;
        assert_eq!(s.volume.width(), b.width_cells);
        assert_eq!(s.volume.height(), b.height_cells);
        assert_eq!(s.volume.slice_count(), b.slice_count);
        assert_eq!(s.volume.z_origin(), b.top_m);
        assert_eq!(s.volume.thermoclines(), s.thermoclines.as_slice());
        assert_eq!(s.thermoclines.len(), cfg.thermoclines.len());
        for (t, slot) in s.thermoclines.iter().zip(&cfg.thermoclines) {
            assert!(slot.depth_m.contains(t.depth_m));
            assert!(slot.energy_loss.contains(t.energy_loss));
        }
        assert_eq!(s.placements, Placements::default());
        assert_eq!(s.metrics.graph, GraphMetrics::of(&s.graph));
        assert_eq!((s.campaign, s.sector), (Seed(1), 0));
    }

    #[test]
    fn invalid_config_is_an_error() {
        let mut cfg = GenConfig::default();
        cfg.chambers.count = Span::new(2, 2);
        assert!(matches!(
            generate(Seed(1), 0, &cfg),
            Err(GenError::Config(_))
        ));
    }

    #[test]
    fn sectors_of_one_campaign_differ() {
        let cfg = GenConfig::default();
        let a = generate(Seed(5), 0, &cfg).expect("sector 0");
        let b = generate(Seed(5), 1, &cfg).expect("sector 1");
        assert_ne!(a.graph, b.graph);
        assert_ne!(a.content_hash(), b.content_hash());
    }
}

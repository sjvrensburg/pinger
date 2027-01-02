//! Procedural generation of trench sectors (GDD section 9, plan phase 4).
//!
//! [`generate`] runs the pipeline, one function per stage, each a pure
//! function of its inputs and its own [`stage_seed`] sub-stream (`ChaCha8Rng`):
//!
//! 1. [`graph`] *(P4-02)*: 3D macro graph of chambers, tunnels and chimneys
//!    with guaranteed loops ([`build_graph`]).
//! 2. [`carve`](mod@carve) *(P4-03)*: SDF + noise + cellular automata carving
//!    into slices, rayon over slices ([`carve()`]). The [`spurs`] (Q315),
//!    blind side passages, are placed here, and the [`clefts`] (Q353), cracks
//!    only the sub fits into, are cut into the finished walls.
//! 3. [`thermal`] *(P4-05)*: thermocline and SOFAR channel placement, and the
//!    Listener constraint ([`place_thermoclines`], [`listener_ok`]).
//! 4. [`materials`] *(P4-04)*: silt floors and vent faults
//!    ([`paint_materials`]).
//! 5. [`nav`](mod@nav) and [`placement`] *(P4-06)*: the navigation graph
//!    ([`build_nav`]), then spawn, recorders, extraction buoy, wreckage and
//!    creatures ([`place`]). The wreckage is painted metal
//!    ([`paint_wrecks`]) and the material proportions are checked
//!    ([`check_proportions`]); then the Siltbacks are laid in the silt
//!    ([`place_siltbacks`], Q356).
//! 6. [`readability`] *(P4-07)*: the game's pings, run headless on the CPU
//!    wave solver from every chamber's centre; seeds with a chamber the
//!    player could not read are rejected ([`readability::measure`],
//!    [`readability::check`]).
//!
//! [`mapscore`] *(Q241)* scores a sector's layout for quiet play and
//! wayfinding with the game's hearing model (`mapscore` binary).
//!
//! [`heatmap`] *(P6-05)* draws a dive's playtest telemetry summary over the
//! sector's slices (`trenchgen --heatmap`).
//!
//! Configuration: [`GenConfig`], from `assets/tuning/procgen.ron`. Each sector
//! is made as one of its characters ([`GenConfig::for_sector`], Q315).
//! Output: [`GeneratedSector`]. Carving and the material pass use threads
//! (rayon over slices, each slice a pure function of its index) and the
//! readability check runs its (chamber, ping) simulations in parallel (each
//! one serial and pure), so the output does not depend on the thread count
//! (`tests/snapshots.rs`, P4-09).

pub mod carve;
pub mod chart;
pub mod clefts;
pub mod config;
pub mod dump;
pub mod graph;
pub mod heatmap;
pub mod mapscore;
pub mod materials;
pub mod nav;
mod noise;
pub mod output;
pub mod placement;
pub mod readability;
pub mod spurs;
pub mod thermal;
pub mod threat;

use pinger_core::Seed;
use pinger_vessel::ResourceTuning;

pub use carve::{CarveMetrics, Carving, Clearance, PassagePath, carve, path_clearance};
pub use clefts::Cleft;
pub use config::{
    BandConfig, CarveConfig, ChamberConfig, CharacterConfig, CleftConfig, GenConfig,
    MaterialConfig, NoiseOctave, PassageConfig, PlacementConfig, ReadabilityConfig, RoomMix,
    SofarConfig, Span, SpurConfig, ThermalConfig, ThermoclineSlot, WidthMix,
};
pub use graph::{Chamber, MacroGraph, Passage, PassageKind, PassageWidth, Room, build_graph};
pub use materials::{
    EntryZone, FaultLine, Faults, MaterialMetrics, Wreck, WreckPiece, check_proportions,
    paint_materials, paint_wrecks,
};
pub use nav::{LinkKind, NavLink, NavPoint, SectorNav, build_nav, open_band};
pub use output::{GenError, GeneratedSector, GraphMetrics, SectorMetrics};
pub use placement::{
    CreatureKind, CreaturePlacement, PlacementMetrics, Placements, Site, material_at, place,
    place_siltbacks,
};
pub use readability::{
    ChamberReadability, ReadabilityAcoustics, ReadabilityFailure, ReadabilityMetrics,
};
pub use spurs::{Spur, SpurRoot};
pub use thermal::{Thermal, ThermalMetrics, listener_chambers, listener_ok, place_thermoclines};
pub use threat::{ThreatConfig, ThreatMetrics};

/// Stage labels, in pipeline order. Each gets its own [`stage_seed`].
pub const STAGES: [&str; 6] = [
    "graph",
    "carve",
    "thermal",
    "materials",
    "placement",
    "readability",
];

/// The vessel's depth rating the recorders stay above (P4-12): the shipped
/// `resources.ron` `depth_rating_m` ([`ResourceTuning::default`], which the
/// game crate's tests pin to that file), like the acoustic tunables of
/// [`generate`]. A rating changed for a playtest does not reach the
/// generator (open question Q160).
pub fn rated_depth_m() -> f32 {
    ResourceTuning::default().depth_rating_m
}

/// The labelled seed sub-stream for one stage of one sector.
pub fn stage_seed(campaign: Seed, sector: u32, stage: &str) -> Seed {
    campaign.derive_index(sector as u64).derive(stage)
}

/// Generate sector `sector` of the campaign `campaign`, checking
/// readability with the shipped acoustic tunables
/// ([`ReadabilityAcoustics::default`]).
///
/// Deterministic: the same seed, sector and config give the same sector,
/// bit for bit, on any number of threads. An `Err` rejects the seed; the
/// caller retries with a derived seed (P4-10).
///
/// The sector is one of `cfg`'s characters ([`GenConfig::for_sector`]). A
/// caller that retries resolves `cfg` itself first, so the retries keep the
/// character.
pub fn generate(campaign: Seed, sector: u32, cfg: &GenConfig) -> Result<GeneratedSector, GenError> {
    generate_with(campaign, sector, cfg, &ReadabilityAcoustics::default())
}

/// [`generate`] with the game's acoustic tunables in force (the game passes
/// its `Tuned` values from P4-10, so "readable" means readable as tuned).
pub fn generate_with(
    campaign: Seed,
    sector: u32,
    cfg: &GenConfig,
    acoustics: &ReadabilityAcoustics,
) -> Result<GeneratedSector, GenError> {
    cfg.validate()?;
    let cfg = &cfg.for_sector(campaign, sector);
    let seed = |stage: &str| stage_seed(campaign, sector, stage);
    let graph = build_graph(seed("graph"), cfg)?;
    let (mut volume, carving, carve_metrics) = carve(seed("carve"), cfg, &graph)?;
    let thermal = place_thermoclines(seed("thermal"), cfg, &graph)?;
    for t in &thermal.thermoclines {
        volume.add_thermocline(*t);
    }
    let (mut materials, faults) = paint_materials(seed("materials"), cfg, &graph, &mut volume);
    let nav = build_nav(&graph, &carving, &volume, &thermal.thermoclines);
    let (mut placements, placement_metrics, threat) = threat::place_for_threat(
        &seed,
        sector,
        cfg,
        rated_depth_m(),
        &threat::Cave {
            graph: &graph,
            nav: &nav,
            volume: &volume,
            thermoclines: &thermal.thermoclines,
            sofar: &thermal.sofar,
        },
    )?;
    if !nav::sites_in_sight(&nav, &volume, &placements) {
        return Err(GenError::HiddenSite);
    }
    paint_wrecks(&mut volume, &placements.wrecks, &mut materials);
    check_proportions(&cfg.materials, &materials)?;
    volume.compact();
    let siltbacks = place_siltbacks(
        seed("siltbacks"),
        sector,
        cfg,
        &graph,
        &nav,
        &volume,
        &placements,
    );
    placements.creatures.extend(siltbacks);
    // The last stage: it needs no randomness (its stage seed is unused).
    let readability = readability::measure(
        &cfg.readability,
        acoustics,
        &graph,
        &carving.clefts,
        &volume,
    );
    if cfg.readability.reject {
        readability::check(&cfg.readability, &readability)?;
    }
    let metrics = SectorMetrics {
        character: cfg.character_name().to_owned(),
        graph: GraphMetrics::of(&graph),
        carve: carve_metrics,
        thermal: thermal.metrics,
        materials,
        placement: placement_metrics,
        threat,
        readability,
    };
    Ok(GeneratedSector {
        campaign,
        sector,
        volume,
        graph,
        carving,
        placements,
        nav,
        faults,
        thermoclines: thermal.thermoclines,
        sofar: thermal.sofar,
        metrics,
    })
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
        let s = generate(Seed(2), 0, &cfg).expect("default config generates");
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
        assert_eq!(s.placements.spawn.chamber, Some(s.graph.entry));
        assert_eq!(
            s.placements.recorders.len(),
            cfg.placement.recorders as usize
        );
        assert_eq!(s.placements.creatures.len(), 2);
        assert!(s.metrics.materials.surface_cells > 0);
        assert!(s.sofar.is_empty(), "SOFAR is off by default");
        assert_eq!(s.carving.paths.len(), s.graph.passages.len());
        assert!(s.metrics.carve.open_cells > 0);
        assert_eq!(s.metrics.graph, GraphMetrics::of(&s.graph));
        assert_eq!((s.campaign, s.sector), (Seed(2), 0));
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
    fn a_recorder_behind_the_wall_of_its_nearest_node_is_rejected() {
        // Q315: campaign 42's first sector put a recorder where the nearest
        // node was a tunnel's, behind 19 m of rock; Moss's way and the bots
        // ended in the wall.
        assert!(matches!(
            generate(Seed(42), 0, &GenConfig::default()),
            Err(GenError::HiddenSite)
        ));
    }

    #[test]
    fn sectors_of_one_campaign_differ() {
        // Not about the threat dial: keep whatever it finds.
        let mut cfg = GenConfig::default();
        cfg.threat.reject = false;
        let (a, b) = (0..40)
            .map(Seed)
            .find_map(|s| Some((generate(s, 0, &cfg).ok()?, generate(s, 1, &cfg).ok()?)))
            .expect("a campaign whose first two sectors are accepted");
        assert_ne!(a.graph, b.graph);
        assert_ne!(a.content_hash(), b.content_hash());
    }
}

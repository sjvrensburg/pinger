//! Procedural generation of trench sectors (GDD section 9, plan phase 4).
//!
//! Pipeline, one module per stage, each a pure function of its inputs and a
//! [`pinger_core::Seed`] sub-stream:
//!
//! 1. `graph` *(P4-02)*: 3D macro graph of chambers and chimneys with guaranteed loops.
//! 2. `carve` *(P4-03)*: SDF + noise + cellular automata carving into slices.
//! 3. `materials` *(P4-04)*: silt basins, vent faults, wreckage near waypoints.
//! 4. `thermal` *(P4-05)*: thermocline and SOFAR channel placement.
//! 5. `placement` *(P4-06)*: recorders, extraction buoy, creature territories.
//! 6. `readability` *(P4-07)*: headless CPU FDTD pings; reject unreadable seeds.

use pinger_core::Seed;

/// The labelled seed sub-stream for one stage of one sector.
pub fn stage_seed(campaign: Seed, sector: u32, stage: &str) -> Seed {
    campaign.derive_index(sector as u64).derive(stage)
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
    }
}

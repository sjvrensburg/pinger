//! P4-02 acceptance: over 256 seeds the macro graph is connected, has no
//! bridges, has a chamber count within the config and at least one chimney
//! across every thermocline. Plus determinism of the whole pipeline.
//!
//! The sweeps run the graph and thermal stages only ([`layout`]); carving
//! has its own tests (`carve_props.rs`).

use pinger_core::Seed;
use pinger_procgen::{
    GenConfig, MacroGraph, PassageKind, Thermal, build_graph, generate, place_thermoclines,
    stage_seed,
};
use pinger_trench::Thermocline;
use proptest::prelude::*;

/// The graph and thermal stages of `generate`, with the same stage seeds.
fn layout(seed: u64, sector: u32, cfg: &GenConfig) -> Result<(MacroGraph, Thermal), String> {
    let s = |stage: &str| stage_seed(Seed(seed), sector, stage);
    let graph = build_graph(s("graph"), cfg).map_err(|e| e.to_string())?;
    let thermal = place_thermoclines(s("thermal"), cfg, &graph).map_err(|e| e.to_string())?;
    Ok((graph, thermal))
}

fn check(g: &MacroGraph, thermoclines: &[Thermocline], cfg: &GenConfig) -> Result<(), String> {
    let n = g.chambers.len() as u32;
    let count = cfg.chambers.count;
    if n < count.min || n > count.max {
        return Err(format!("{n} chambers, config {count:?}"));
    }
    if !g.is_connected() {
        return Err(format!("{} components", g.component_count()));
    }
    let bridges = g.bridges();
    if !bridges.is_empty() {
        return Err(format!("bridges {bridges:?}"));
    }
    if thermoclines.len() != cfg.thermoclines.len() {
        return Err("thermocline count".into());
    }
    for (slot, t) in cfg.thermoclines.iter().zip(thermoclines) {
        // A chimney across the placed thermocline, and one across its whole slot
        // (so P4-05 may move it anywhere inside).
        if g.chimneys_across(t.depth_m).next().is_none() {
            return Err(format!(
                "no chimney across the thermocline at {}",
                t.depth_m
            ));
        }
        let spanning = g.passages.iter().find(|p| p.spans_slot(slot));
        let Some(chimney) = spanning else {
            return Err(format!("no chimney across slot {:?}", slot.depth_m));
        };
        if chimney.clearance_m() < 15.0 || chimney.drop_m() <= chimney.run_m() {
            return Err(format!(
                "thermocline chimney not vertical or too narrow: {chimney:?}"
            ));
        }
    }
    for p in &g.passages {
        if p.kind == PassageKind::Chimney && p.clearance_m() < 15.0 {
            return Err(format!("narrow chimney {p:?}"));
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn macro_graph_invariants(seed in any::<u64>(), sector in 0u32..16) {
        let cfg = GenConfig::default();
        let (g, t) = layout(seed, sector, &cfg)
            .map_err(|e| TestCaseError::fail(format!("seed {seed}/{sector}: {e}")))?;
        check(&g, &t.thermoclines, &cfg)
            .map_err(|e| TestCaseError::fail(format!("seed {seed}/{sector}: {e}")))?;
    }
}

/// The same check over a fixed run of seeds, so the gate does not depend on
/// proptest's random draws, and the loop counts stay in a sensible range.
#[test]
fn fixed_seeds_0_to_255() {
    let cfg = GenConfig::default();
    let mut loops = Vec::new();
    for seed in 0..256 {
        let (g, t) = layout(seed, 0, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        check(&g, &t.thermoclines, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        loops.push(pinger_procgen::GraphMetrics::of(&g).loops);
    }
    let min = loops.iter().min().copied().unwrap_or(0);
    // 2-edge-connected on >= 3 chambers means at least one cycle; the extra
    // loops add at least extra_loops.min more (unless the degree cap stops them).
    assert!(min >= 1, "a sector without loops");
}

#[test]
fn same_seed_same_sector_bit_for_bit() {
    // Not about the threat dial (its own tests are in `threat.rs`): keep
    // whatever placement it finds.
    let mut cfg = GenConfig::default();
    cfg.threat.reject = false;
    let mut made = 0;
    for seed in [0, 1, 2, 3, 4, 5, 6, 7] {
        let (a, b) = (generate(Seed(seed), 3, &cfg), generate(Seed(seed), 3, &cfg));
        let (a, b) = match (a, b) {
            (Ok(a), Ok(b)) => (a, b),
            // Rejected: the same way both times.
            (a, b) => {
                assert_eq!(a, b);
                continue;
            }
        };
        made += 1;
        assert_eq!(a, b);
        assert_eq!(a.content_hash(), b.content_hash());
    }
    assert!(made >= 3, "only {made} sectors made");
}

/// Generating on another thread (so another rayon caller) changes nothing.
/// `carve_props.rs` checks rayon pools of 1 and 8 threads.
#[test]
fn calling_thread_does_not_matter() {
    let cfg = GenConfig::default();
    let here = generate(Seed(99), 0, &cfg).expect("main thread");
    let there = std::thread::scope(|s| {
        s.spawn(|| generate(Seed(99), 0, &cfg).expect("other thread"))
            .join()
            .expect("join")
    });
    assert_eq!(here.content_hash(), there.content_hash());
    assert_eq!(here, there);
}

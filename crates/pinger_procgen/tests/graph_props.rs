//! P4-02 acceptance: over 256 seeds the macro graph is connected, has no
//! bridges, has a chamber count within the config and at least one chimney
//! across every thermocline. Plus determinism of the whole pipeline.

use pinger_core::Seed;
use pinger_procgen::{GenConfig, GeneratedSector, PassageKind, generate};
use proptest::prelude::*;

fn check(sector: &GeneratedSector, cfg: &GenConfig) -> Result<(), String> {
    let g = &sector.graph;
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
    if sector.thermoclines.len() != cfg.thermoclines.len() {
        return Err("thermocline count".into());
    }
    for (slot, t) in cfg.thermoclines.iter().zip(&sector.thermoclines) {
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
        let s = generate(Seed(seed), sector, &cfg)
            .map_err(|e| TestCaseError::fail(format!("seed {seed}/{sector}: {e}")))?;
        check(&s, &cfg).map_err(|e| TestCaseError::fail(format!("seed {seed}/{sector}: {e}")))?;
    }
}

/// The same check over a fixed run of seeds, so the gate does not depend on
/// proptest's random draws, and the loop counts stay in a sensible range.
#[test]
fn fixed_seeds_0_to_255() {
    let cfg = GenConfig::default();
    let mut loops = Vec::new();
    for seed in 0..256 {
        let s = generate(Seed(seed), 0, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        check(&s, &cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        loops.push(s.metrics.graph.loops);
    }
    let min = loops.iter().min().copied().unwrap_or(0);
    // 2-edge-connected on >= 3 chambers means at least one cycle; the extra
    // loops add at least extra_loops.min more (unless the degree cap stops them).
    assert!(min >= 1, "a sector without loops");
}

#[test]
fn same_seed_same_sector_bit_for_bit() {
    let cfg = GenConfig::default();
    for seed in [0, 7, 1234, u64::MAX] {
        let a = generate(Seed(seed), 3, &cfg).expect("a");
        let b = generate(Seed(seed), 3, &cfg).expect("b");
        assert_eq!(a, b);
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        assert_eq!(a.content_hash(), b.content_hash());
    }
}

/// Generation is serial today; this guards the promise for when P4-03 adds
/// rayon: the result must not depend on the thread count.
#[test]
fn thread_count_does_not_matter() {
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

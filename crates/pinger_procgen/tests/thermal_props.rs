//! P4-05 acceptance over 256 seeds: one thermocline per slot, inside its slot,
//! with an energy loss of 0.95–0.98, never inside a chamber's middle third,
//! crossed by a chimney; the Listener constraint (review B8) is reported and
//! leaves P4-06 enough chambers; SOFAR channels only when enabled.

use pinger_core::Seed;
use pinger_procgen::{
    GenConfig, MacroGraph, Span, Thermal, ThermoclineSlot, build_graph, listener_chambers,
    listener_ok, place_thermoclines, stage_seed,
};

fn layout(seed: u64, sector: u32, cfg: &GenConfig) -> (MacroGraph, Thermal) {
    let s = |stage: &str| stage_seed(Seed(seed), sector, stage);
    let graph = build_graph(s("graph"), cfg).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
    let thermal = place_thermoclines(s("thermal"), cfg, &graph)
        .unwrap_or_else(|e| panic!("seed {seed}: {e}"));
    (graph, thermal)
}

#[test]
fn thermocline_constraints_hold_over_256_seeds() {
    let cfg = GenConfig::default();
    let reach = cfg.thermal.listener_reach_m;
    let mut histogram = [0u32; 9];
    for seed in 0..256 {
        let (g, t) = layout(seed, 0, &cfg);
        assert_eq!(t.thermoclines.len(), 1, "the vertical slice has one");
        for (layer, slot) in t.thermoclines.iter().zip(&cfg.thermoclines) {
            assert!(
                slot.depth_m.contains(layer.depth_m),
                "seed {seed}: {layer:?}"
            );
            assert!(
                (0.95..=0.98).contains(&layer.energy_loss),
                "seed {seed}: {layer:?}"
            );
            for (i, c) in g.chambers.iter().enumerate() {
                assert!(
                    !c.middle_third().contains(layer.depth_m),
                    "seed {seed}: thermocline {} m in chamber {i}'s middle third",
                    layer.depth_m
                );
            }
            assert!(
                g.chimneys_across(layer.depth_m).next().is_some(),
                "seed {seed}"
            );
        }
        assert!(t.sofar.is_empty(), "SOFAR is off by default");
        let ok: Vec<u32> = (0..g.chambers.len())
            .filter(|&i| listener_ok(&g, &t.thermoclines, reach, i))
            .map(|i| i as u32)
            .collect();
        assert_eq!(t.metrics.listener_chambers, ok, "seed {seed}");
        // The thermocline chimney's two chambers always qualify.
        assert!(
            ok.len() >= 2,
            "seed {seed}: only {ok:?} can host a Listener"
        );
        histogram[ok.len().min(8)] += 1;
    }
    println!("chambers able to host a Listener (B8), count: seeds = {histogram:?}");
}

#[test]
fn placement_is_deterministic_and_seeded() {
    let cfg = GenConfig::default();
    let (_, a) = layout(9, 2, &cfg);
    let (_, b) = layout(9, 2, &cfg);
    assert_eq!(a, b);
    let depths: Vec<f32> = (0..32)
        .map(|s| layout(s, 0, &cfg).1.thermoclines[0].depth_m)
        .collect();
    let distinct = depths
        .iter()
        .filter(|d| depths.iter().filter(|e| e == d).count() == 1)
        .count();
    assert!(distinct > 24, "depths barely vary: {depths:?}");
}

#[test]
fn choosing_the_depth_never_loses_listener_chambers() {
    // The chosen depth is the best of the candidates; one candidate is just
    // the first draw, so more candidates never give fewer qualifying chambers.
    let mut one = GenConfig::default();
    one.thermal.depth_candidates = 1;
    let many = GenConfig::default();
    for seed in 0..64 {
        let (g, a) = layout(seed, 0, &one);
        let (_, b) = layout(seed, 0, &many);
        let r = many.thermal.listener_reach_m;
        assert!(
            listener_chambers(&g, &b.thermoclines, r).len()
                >= listener_chambers(&g, &a.thermoclines, r).len(),
            "seed {seed}"
        );
    }
}

#[test]
fn sofar_channel_between_two_close_thermoclines_when_enabled() {
    let mut cfg = GenConfig::default();
    cfg.chambers.count = Span::new(5, 8);
    cfg.thermoclines.push(ThermoclineSlot {
        depth_m: Span::new(3140.0, 3150.0),
        ..ThermoclineSlot::default()
    });
    cfg.thermal.sofar.enabled = true;
    cfg.thermal.sofar.max_thickness_m = 60.0;
    let mut checked = 0;
    for seed in 0..64 {
        let s = |stage: &str| stage_seed(Seed(seed), 0, stage);
        let Ok(graph) = build_graph(s("graph"), &cfg) else {
            continue; // two stacked pairs do not always fit; P4-10 retries
        };
        let t = place_thermoclines(s("thermal"), &cfg, &graph).expect("thermal");
        assert_eq!(t.thermoclines.len(), 2);
        let (a, b) = (t.thermoclines[0], t.thermoclines[1]);
        assert!(a.depth_m < b.depth_m);
        if b.depth_m - a.depth_m <= 60.0 {
            assert_eq!(t.sofar.len(), 1, "seed {seed}");
            assert_eq!(
                (t.sofar[0].top_m, t.sofar[0].bottom_m),
                (a.depth_m, b.depth_m)
            );
        } else {
            assert!(t.sofar.is_empty());
        }
        cfg.thermal.sofar.enabled = false;
        let off = place_thermoclines(s("thermal"), &cfg, &graph).expect("thermal");
        assert!(off.sofar.is_empty());
        assert_eq!(
            off.thermoclines, t.thermoclines,
            "the flag changes nothing else"
        );
        cfg.thermal.sofar.enabled = true;
        checked += 1;
    }
    assert!(checked >= 16, "only {checked} two-slot seeds generated");
}

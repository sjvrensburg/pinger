use super::*;
use crate::config::GenConfig;

fn chamber(x: f32, y: f32, z: f32, r: f32, h: f32) -> Chamber {
    Chamber {
        centre: TrenchPos::new(x, y, z),
        radius_m: r,
        half_height_m: h,
        room: Room::Cavern,
    }
}

fn graph(seed: u64) -> MacroGraph {
    build_graph(Seed(seed), &GenConfig::default()).expect("default config builds")
}

#[test]
fn separation_is_horizontal_or_vertical_rock() {
    let a = chamber(100.0, 100.0, 3050.0, 40.0, 20.0);
    // Side by side: 40 + 40 + 30 m apart is enough, a metre less is not.
    assert!(a.separated(&chamber(210.0, 100.0, 3050.0, 40.0, 20.0), 30.0, 15.0));
    assert!(!a.separated(&chamber(209.0, 100.0, 3050.0, 40.0, 20.0), 30.0, 15.0));
    // Stacked: floor 3070, ceiling 3085 is 15 m of rock.
    let below = chamber(100.0, 100.0, 3105.0, 40.0, 20.0);
    assert_eq!(a.vertical_gap(&below), 15.0);
    assert_eq!(below.vertical_gap(&a), 15.0);
    assert!(a.separated(&below, 30.0, 15.0));
    assert!(!a.separated(&chamber(100.0, 100.0, 3104.0, 40.0, 20.0), 30.0, 15.0));
}

#[test]
fn shaft_site_is_inside_both_footprints() {
    let upper = chamber(100.0, 100.0, 3050.0, 40.0, 20.0);
    let lower = chamber(150.0, 100.0, 3120.0, 30.0, 20.0);
    // Overlap along x: [max(-40, 50 - 30), min(40, 80)] = [20, 40] → x 120..140.
    let (xy, len) = shaft_site(&upper, &lower);
    assert_eq!(len, 20.0);
    assert_eq!(xy, Vec2::new(130.0, 100.0));
    // Concentric: the shaft goes down the middle of the smaller one.
    let (xy, len) = shaft_site(&upper, &chamber(100.0, 100.0, 3120.0, 30.0, 20.0));
    assert_eq!((xy, len), (Vec2::new(100.0, 100.0), 60.0));
}

#[test]
fn segment_cut_test_uses_the_grown_ellipsoid() {
    let c = chamber(0.0, 0.0, 3100.0, 40.0, 10.0);
    let across = |z: f32| {
        segment_cuts(
            &c,
            5.0,
            TrenchPos::new(-100.0, 0.0, z),
            TrenchPos::new(100.0, 0.0, z),
        )
    };
    assert!(across(3100.0));
    assert!(across(3114.0)); // within h + 5
    assert!(!across(3116.0));
    let beside = segment_cuts(
        &c,
        5.0,
        TrenchPos::new(-100.0, 46.0, 3100.0),
        TrenchPos::new(100.0, 46.0, 3100.0),
    );
    assert!(!beside);
}

#[test]
fn passage_kind_follows_drop_over_run() {
    let p = |a: TrenchPos, b: TrenchPos| Passage {
        from: 0,
        to: 1,
        a,
        b,
        radius_m: 9.0,
        kind: PassageKind::Tunnel,
        width: PassageWidth::Tunnel,
    };
    let steep = p(
        TrenchPos::new(0.0, 0.0, 3000.0),
        TrenchPos::new(30.0, 40.0, 3060.0),
    );
    assert_eq!((steep.run_m(), steep.drop_m()), (50.0, 60.0));
    assert!(steep.crosses(3030.0) && !steep.crosses(3060.0));
    assert_eq!(steep.clearance_m(), 18.0);
}

#[test]
fn entry_is_chamber_zero_near_the_top() {
    let cfg = GenConfig::default();
    for seed in 0..32 {
        let g = graph(seed);
        assert_eq!(g.entry, 0);
        let e = &g.chambers[0];
        let below_top = e.centre.z - cfg.band.top_m;
        let limit = cfg
            .chambers
            .entry_centre_below_top_m
            .max
            .max(cfg.band.roof_margin_m + e.half_height_m);
        assert!(below_top <= limit, "seed {seed}: entry {below_top} m down");
        // Above every thermocline slot.
        assert!(e.bottom_m() < cfg.thermoclines[0].depth_m.min);
    }
}

#[test]
fn chambers_keep_their_rock_and_fit_the_band() {
    let cfg = GenConfig::default();
    let c = &cfg.chambers;
    for seed in 0..32 {
        let g = graph(seed);
        for (i, a) in g.chambers.iter().enumerate() {
            assert!(a.top_m() >= cfg.band.top_m + cfg.band.roof_margin_m);
            assert!(a.bottom_m() <= cfg.band.bottom_m() - cfg.band.roof_margin_m);
            assert!(c.radius_m.contains(a.radius_m));
            let heights = match a.room {
                Room::Cavern => c.half_height_m,
                Room::Rift { axis, aspect } => {
                    assert!((axis.length() - 1.0).abs() < 1e-5);
                    assert!(c.rift_aspect.contains(aspect));
                    c.rift_half_height_m
                }
                Room::Low => c.low_half_height_m,
                Room::Hall => c.hall_half_height_m,
            };
            assert!(heights.contains(a.half_height_m));
            for b in &g.chambers[i + 1..] {
                // The stacked pairs keep chimney_rock_m between them instead.
                let rock_v = c.min_rock_vertical_m.min(cfg.passages.chimney_rock_m.min);
                assert!(
                    a.separated(b, c.min_rock_horizontal_m, rock_v - 1e-3),
                    "seed {seed}"
                );
            }
            for t in &cfg.thermoclines {
                let m = a.middle_third();
                assert!(
                    m.max < t.depth_m.min || t.depth_m.max < m.min,
                    "seed {seed}"
                );
            }
        }
    }
}

#[test]
fn passages_are_simple_and_wide_enough() {
    let cfg = GenConfig::default();
    for seed in 0..32 {
        let g = graph(seed);
        for (k, p) in g.passages.iter().enumerate() {
            assert_ne!(p.from, p.to);
            assert!(p.clearance_m() >= p.guaranteed_clearance_m(&cfg));
            let expect = if p.drop_m() > p.run_m() {
                PassageKind::Chimney
            } else {
                PassageKind::Tunnel
            };
            assert_eq!(p.kind, expect, "seed {seed} passage {k}");
            for q in &g.passages[k + 1..] {
                assert!(
                    !((p.from == q.from && p.to == q.to) || (p.from == q.to && p.to == q.from)),
                    "seed {seed}: duplicate passage {}-{}",
                    p.from,
                    p.to
                );
            }
        }
    }
}

#[test]
fn bridges_and_components_on_hand_built_graphs() {
    let c = chamber(100.0, 100.0, 3050.0, 30.0, 15.0);
    let tunnel = |from, to| Passage {
        from,
        to,
        a: c.centre,
        b: c.centre,
        radius_m: 9.0,
        kind: PassageKind::Tunnel,
        width: PassageWidth::Tunnel,
    };
    // Triangle 0-1-2 with a tail 2-3, and 4 on its own.
    let g = MacroGraph {
        entry: 0,
        chambers: vec![c; 5],
        passages: vec![tunnel(0, 1), tunnel(1, 2), tunnel(2, 0), tunnel(2, 3)],
    };
    assert_eq!(g.bridges(), vec![3]);
    assert_eq!(g.component_count(), 2);
    assert!(!g.is_connected());
    assert_eq!(g.degree(2), 3);
    assert!(g.joined(3, 2) && !g.joined(0, 3));
    let side = g.side_of(0, 3);
    assert_eq!(side, vec![true, true, true, false, false]);
}

#[test]
fn same_seed_same_graph() {
    let cfg = GenConfig::default();
    for seed in [0, 1, 42, u64::MAX] {
        let a = build_graph(Seed(seed), &cfg).expect("a");
        let b = build_graph(Seed(seed), &cfg).expect("b");
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        let (mut ha, mut hb) = (StableHasher::new(), StableHasher::new());
        a.hash_into(&mut ha);
        b.hash_into(&mut hb);
        assert_eq!(ha.finish(), hb.finish());
    }
    assert_ne!(graph(1), graph(2));
}

/// Squeezes never cut the cave in two for the Listener, are never chimneys,
/// and every kind of room and width turns up.
#[test]
fn widths_and_rooms_are_mixed_and_squeezes_are_never_the_only_way() {
    let base = GenConfig::default();
    for character in &base.characters {
        let cfg = base.with_character(character);
        let (mut widths, mut rooms) = ([0; 3], [0; 4]);
        for seed in 0..48 {
            let Ok(g) = build_graph(Seed(seed), &cfg) else {
                continue;
            };
            assert!(g.is_connected_without_squeezes(), "seed {seed}");
            for p in &g.passages {
                widths[p.width as usize] += 1;
                if p.kind == PassageKind::Chimney {
                    assert_eq!(p.width, PassageWidth::Tunnel);
                }
            }
            for c in &g.chambers {
                rooms[match c.room {
                    Room::Cavern => 0,
                    Room::Rift { .. } => 1,
                    Room::Low => 2,
                    Room::Hall => 3,
                }] += 1;
            }
        }
        let w = character.widths;
        for (n, weight) in widths.iter().zip([w.squeeze, w.tunnel, w.gallery]) {
            assert_eq!(*n > 0, weight > 0.0, "{}: {widths:?}", character.name);
        }
        let r = character.rooms;
        for (n, weight) in rooms.iter().zip([r.cavern, r.rift, r.low, r.hall]) {
            assert_eq!(*n > 0, weight > 0.0, "{}: {rooms:?}", character.name);
        }
    }
}

#[test]
fn weighted_draws_follow_the_weights() {
    let mut draw = Draw::new(Seed(1));
    let mut n = [0; 3];
    for _ in 0..4000 {
        n[draw.weighted(&[1.0, 0.0, 3.0])] += 1;
    }
    assert_eq!(n[1], 0);
    assert!((900..1100).contains(&n[0]), "{n:?}");
}

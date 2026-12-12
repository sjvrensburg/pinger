use super::*;
use proptest::prelude::*;

const WATER: Cell = Cell::WATER;
const ROCK: Cell = TrenchSectorVolume::OUTSIDE;

fn silt(density: u8) -> Cell {
    Cell {
        material: MaterialId::Silt as u8,
        density,
    }
}

/// Every cell of the volume, in (slice, y, x) order.
fn all_cells(v: &TrenchSectorVolume) -> Vec<Cell> {
    let mut out = Vec::new();
    for s in 0..v.slice_count() as i32 {
        for y in 0..v.height() as i32 {
            for x in 0..v.width() as i32 {
                out.push(v.get(x, y, s));
            }
        }
    }
    out
}

#[test]
fn new_volume_reads_its_fill_and_has_no_dense_tiles() {
    let v = TrenchSectorVolume::new(70, 40, 3, 3000.0, WATER);
    assert_eq!(v.get(0, 0, 0), WATER);
    assert_eq!(v.get(69, 39, 2), WATER);
    assert_eq!(v.tile_stats().stored(), 0);
    assert_eq!(v.slice_depth(2), 3010.0);
    assert_eq!(v.z_bottom(), 3010.0);
}

#[test]
fn out_of_bounds_reads_are_rock_and_writes_are_rejected() {
    let mut v = TrenchSectorVolume::new(33, 33, 2, 0.0, WATER);
    for (x, y, s) in [
        (-1, 0, 0),
        (0, -1, 0),
        (0, 0, -1),
        (33, 0, 0),
        (0, 33, 0),
        (0, 0, 2),
        (i32::MIN, i32::MAX, 0),
    ] {
        assert_eq!(v.get(x, y, s), ROCK, "({x}, {y}, {s})");
        assert_eq!(
            v.set(x, y, s, WATER),
            Err(OutOfBounds {
                at: IVec3::new(x, y, s)
            })
        );
    }
    // Padding cells of a partial edge tile are outside too.
    assert_eq!(v.get(40, 5, 0), ROCK);
}

#[test]
fn setting_the_existing_value_does_not_promote() {
    let mut v = TrenchSectorVolume::solid(64, 64, 1, 0.0);
    v.set(3, 3, 0, ROCK).expect("in bounds");
    assert_eq!(v.tile_stats().stored(), 0);
    v.set(3, 3, 0, WATER).expect("in bounds");
    assert_eq!(v.tile_stats().stored(), 1);
    v.set(4, 3, 0, ROCK).expect("in bounds");
    assert_eq!(v.tile_stats().stored(), 1);
}

#[test]
fn fill_box_covering_tiles_keeps_them_uniform() {
    let mut v = TrenchSectorVolume::solid(128, 128, 4, 0.0);
    // Exactly tiles (1..3, 1..3) on slices 1..3.
    v.fill_box(IVec3::new(32, 32, 1), IVec3::new(96, 96, 3), WATER);
    assert_eq!(v.tile_stats().stored(), 0);
    assert_eq!(v.get(32, 32, 1), WATER);
    assert_eq!(v.get(95, 95, 2), WATER);
    assert_eq!(v.get(31, 32, 1), ROCK);
    assert_eq!(v.get(32, 32, 0), ROCK);
    assert_eq!(v.get(32, 32, 3), ROCK);

    // A box straddling tile edges makes only the partly covered tiles dense.
    v.fill_box(IVec3::new(10, 10, 0), IVec3::new(70, 20, 1), silt(9));
    assert_eq!(v.tile_stats().stored(), 3);
    assert_eq!(v.get(10, 10, 0), silt(9));
    assert_eq!(v.get(69, 19, 0), silt(9));
    assert_eq!(v.get(70, 19, 0), ROCK);
    assert_eq!(v.get(9, 10, 0), ROCK);
}

#[test]
fn fill_box_clips_and_whole_slices_collapse() {
    let mut v = TrenchSectorVolume::new(50, 20, 3, 0.0, WATER);
    v.fill_box(IVec3::splat(-100), IVec3::new(100, 100, 2), ROCK);
    assert_eq!(v.tile_stats().stored(), 0);
    assert!(matches!(v.slices[0], Slice::Uniform(c) if c == ROCK));
    assert_eq!(v.get(49, 19, 1), ROCK);
    assert_eq!(v.get(0, 0, 2), WATER);
    // Empty or fully outside boxes do nothing.
    v.fill_box(IVec3::new(5, 5, 0), IVec3::new(5, 9, 3), WATER);
    v.fill_box(IVec3::new(60, 0, 0), IVec3::new(70, 9, 3), WATER);
    assert_eq!(v.get(5, 5, 0), ROCK);
}

#[test]
fn compact_demotes_partial_edge_tiles_ignoring_padding() {
    // 40 wide: tile 1 covers x 32..40 only.
    let mut v = TrenchSectorVolume::solid(40, 32, 1, 0.0);
    v.set(35, 0, 0, WATER).expect("in bounds");
    v.fill_box(IVec3::new(32, 0, 0), IVec3::new(40, 32, 1), silt(1));
    // The box covered the whole in-sector part of the edge tile.
    assert_eq!(v.tile_stats().stored(), 0);

    v.set(0, 0, 0, WATER).expect("in bounds");
    v.set(0, 0, 0, ROCK).expect("in bounds");
    assert_eq!(v.tile_stats().stored(), 1);
    assert_eq!(v.compact(), 1);
    assert_eq!(v.tile_stats().stored(), 0);
}

#[test]
fn compact_collapses_slices_of_equal_uniform_tiles() {
    let mut v = TrenchSectorVolume::solid(64, 64, 1, 0.0);
    v.set(1, 1, 0, WATER).expect("in bounds");
    v.set(1, 1, 0, ROCK).expect("in bounds");
    v.compact();
    assert!(matches!(v.slices[0], Slice::Uniform(c) if c == ROCK));
}

#[test]
fn tiles_go_palette_then_dense_and_compact_back() {
    let mut v = TrenchSectorVolume::solid(32, 32, 1, 0.0);
    // 15 more values fit the 16-entry palette alongside rock.
    for i in 0..15u8 {
        v.set(i32::from(i), 0, 0, silt(i)).expect("in bounds");
    }
    let st = v.tile_stats();
    assert_eq!((st.palette_tiles, st.dense_tiles), (1, 0));
    // The 17th distinct value needs dense storage.
    v.set(20, 0, 0, silt(200)).expect("in bounds");
    let st = v.tile_stats();
    assert_eq!((st.palette_tiles, st.dense_tiles), (0, 1));
    for i in 0..15u8 {
        assert_eq!(v.get(i32::from(i), 0, 0), silt(i));
    }
    assert_eq!(v.get(20, 0, 0), silt(200));
    assert_eq!(v.get(31, 31, 0), ROCK);
    // Three values left (rock, water, silt 200): compact repacks a palette.
    v.fill_box(IVec3::new(0, 0, 0), IVec3::new(16, 1, 1), WATER);
    assert_eq!(v.compact(), 1);
    let st = v.tile_stats();
    assert_eq!((st.palette_tiles, st.dense_tiles), (1, 0));
    assert_eq!(v.get(3, 0, 0), WATER);
    assert_eq!(v.get(20, 0, 0), silt(200));
    assert_eq!(v.compact(), 0);
    // One value left: the tile, then the slice, become uniform.
    v.fill_box(IVec3::new(0, 0, 0), IVec3::new(32, 1, 1), ROCK);
    assert_eq!(v.compact(), 1);
    assert_eq!(v.tile_stats().uniform_slices, 1);
}

#[test]
fn thermoclines_stay_sorted() {
    let mut v = TrenchSectorVolume::solid(8, 8, 1, 0.0);
    for depth_m in [3200.0, 3100.0, 3300.0] {
        v.add_thermocline(Thermocline {
            depth_m,
            energy_loss: 0.95,
        });
    }
    let depths: Vec<f32> = v.thermoclines().iter().map(|t| t.depth_m).collect();
    assert_eq!(depths, [3100.0, 3200.0, 3300.0]);
}

#[test]
fn round_trips_through_ron() {
    let mut v = TrenchSectorVolume::solid(40, 33, 3, 3000.0);
    v.fill_box(IVec3::new(2, 3, 0), IVec3::new(37, 30, 2), WATER);
    v.set(5, 5, 2, silt(77)).expect("in bounds");
    v.add_thermocline(Thermocline {
        depth_m: 3005.0,
        energy_loss: 0.95,
    });
    let text = ron::to_string(&v).expect("serialise");
    let back: TrenchSectorVolume = ron::from_str(&text).expect("deserialise");
    assert_eq!(back, v);
    assert_eq!(all_cells(&back), all_cells(&v));
}

#[test]
fn deserialising_rejects_wrong_tile_counts() {
    let mut v = TrenchSectorVolume::solid(64, 32, 1, 0.0);
    v.set(0, 0, 0, WATER).expect("in bounds");
    let text = ron::to_string(&v).expect("serialise");
    // Claim a narrower sector: the tiled slice now has too many tiles.
    let bad = text.replacen("width:64", "width:32", 1);
    assert_ne!(bad, text, "fixture must change the width");
    assert!(ron::from_str::<TrenchSectorVolume>(&bad).is_err());
}

#[test]
fn all_rock_full_size_sector_is_under_one_megabyte() {
    let v = TrenchSectorVolume::solid(1024, 1024, 100, 3000.0);
    assert!(v.memory_bytes() < 1 << 20, "{} bytes", v.memory_bytes());

    // Still under 1 MB after touching and restoring a cell in every slice.
    let mut v = v;
    for s in 0..100 {
        v.set(500, 500, s, WATER).expect("in bounds");
        v.set(500, 500, s, ROCK).expect("in bounds");
    }
    v.compact();
    assert!(v.memory_bytes() < 1 << 20, "{} bytes", v.memory_bytes());
}

/// Carve a 1024 x 1024 x 100 sector with a lattice of spheres taking about
/// 30 % of the volume. Small spheres (radius ~21 m) give a lot of wall per
/// carved cell, so this is a pessimistic case for the tile store.
///
/// With `soft_walls`, the wall cells get a signed-distance density ramp over
/// `ramp_m` metres (`density = 0.5 + sdf / ramp_m`, quantised to `levels`
/// steps), as an SDF-based generator would write them; otherwise walls are a
/// hard rock/water step.
fn carved_sector(soft_walls: Option<(f32, u8)>) -> (TrenchSectorVolume, f64) {
    let mut v = TrenchSectorVolume::solid(1024, 1024, 100, 3000.0);
    let spacing = 50.0_f32;
    let radius = 0.415 * spacing; // (0.3 * 3 / 4π)^(1/3) of the lattice spacing
    let n_xy = (1024.0 / spacing) as i32;
    let n_z = (500.0 / spacing) as i32;
    let pad = soft_walls.map_or(0.0, |(ramp, _)| ramp);
    for s in 0..100 {
        let z = s as f32 * SLICE_SPACING_M;
        let kz = ((z / spacing) as i32).min(n_z - 1);
        let dz = z - (kz as f32 + 0.5) * spacing;
        for ky in 0..n_xy {
            let cy = (ky as f32 + 0.5) * spacing;
            for kx in 0..n_xy {
                let cx = (kx as f32 + 0.5) * spacing;
                match soft_walls {
                    None => {
                        let r2 = radius * radius - dz * dz;
                        if r2 <= 0.0 {
                            continue;
                        }
                        let r = r2.sqrt();
                        for y in (cy - r).ceil() as i32..=(cy + r).floor() as i32 {
                            let dy = y as f32 + 0.5 - cy;
                            let half = (r2 - dy * dy).max(0.0).sqrt();
                            let x0 = (cx - half).round() as i32;
                            let x1 = (cx + half).round() as i32;
                            v.fill_box(IVec3::new(x0, y, s), IVec3::new(x1, y + 1, s + 1), WATER);
                        }
                    }
                    Some((ramp, levels)) => {
                        let reach = radius + pad;
                        for y in (cy - reach) as i32..=(cy + reach) as i32 {
                            for x in (cx - reach) as i32..=(cx + reach) as i32 {
                                let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy).hypot(dz);
                                let density = (0.5 + (d - radius) / ramp).clamp(0.0, 1.0);
                                if density >= 1.0 {
                                    continue;
                                }
                                let q = (density * levels as f32).round() / levels as f32;
                                let cell = if q == 0.0 {
                                    WATER
                                } else {
                                    Cell {
                                        material: MaterialId::Rock as u8,
                                        density: (q * 255.0).round() as u8,
                                    }
                                };
                                if cell.density < v.get(x, y, s).density {
                                    v.set(x, y, s, cell).expect("sphere inside sector");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    v.compact();
    let mut water = 0u64;
    for s in 0..100 {
        for y in 0..1024 {
            for x in 0..1024 {
                water += u64::from(v.get(x, y, s).density_f32() < 0.5);
            }
        }
    }
    (v, water as f64 / (1024.0 * 1024.0 * 100.0))
}

fn report(name: &str, v: &TrenchSectorVolume, carved: f64) -> f64 {
    let mb = v.memory_bytes() as f64 / 1e6;
    let st = v.tile_stats();
    println!(
        "{name}: carved {:.1} %, {} uniform slices, {} uniform / {} palette / {} dense tiles, {mb:.1} MB",
        carved * 100.0,
        st.uniform_slices,
        st.uniform_tiles,
        st.palette_tiles,
        st.dense_tiles,
    );
    mb
}

#[test]
fn thirty_percent_carved_sector_is_at_most_100_megabytes() {
    let (v, carved) = carved_sector(None);
    assert!((0.25..0.35).contains(&carved), "carved fraction {carved}");
    let mb = report("hard walls", &v, carved);
    assert!(mb <= 100.0, "{mb:.1} MB");
}

/// Memory figures and read cost for the P2-01 acceptance.
/// `cargo test --release -p pinger_trench -- --ignored perf_ --nocapture`.
#[test]
#[ignore = "perf measurement; run in --release"]
fn perf_volume_memory_and_reads() {
    for (ramp, levels) in [(2.5, 8), (2.5, 255), (5.0, 255)] {
        let (soft, carved) = carved_sector(Some((ramp, levels)));
        report(
            &format!("perf_volume soft walls {ramp} m / {levels} levels"),
            &soft,
            carved,
        );
    }
    let (v, carved) = carved_sector(None);
    report("perf_volume hard walls", &v, carved);

    // Pseudo-random reads (an LCG, so the access pattern is not prefetchable).
    let reads = 20_000_000u64;
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut acc = 0u64;
    let start = std::time::Instant::now();
    for _ in 0..reads {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let x = (state >> 33) as i32 & 1023;
        let y = (state >> 43) as i32 & 1023;
        let s = ((state >> 53) % 100) as i32;
        acc += u64::from(std::hint::black_box(&v).get(x, y, s).density);
    }
    let random_ns = start.elapsed().as_nanos() as f64 / reads as f64;

    // Row-order reads of one slice, as window sampling does.
    let start = std::time::Instant::now();
    for _ in 0..20 {
        for y in 0..1024 {
            for x in 0..1024 {
                acc += u64::from(std::hint::black_box(&v).get(x, y, 50).density);
            }
        }
    }
    let row_ns = start.elapsed().as_nanos() as f64 / (20.0 * 1024.0 * 1024.0);
    println!("perf_volume: random get {random_ns:.2} ns, row-order get {row_ns:.2} ns ({acc})");
    // Random reads over a ~50 MB store are bound by DRAM latency, so only the
    // access pattern that sampling actually uses is held to the 10 ns budget.
    assert!(row_ns <= 10.0, "row-order reads {row_ns:.2} ns");
}

/// One edit for the model-based proptests.
#[derive(Debug, Clone)]
enum Op {
    Set(i32, i32, i32, Cell),
    Fill(IVec3, IVec3, Cell),
    /// Write a 5 x 5 block of 25 distinct values, forcing dense tiles.
    Scatter(i32, i32, i32, u8),
    Compact,
}

fn cell_strategy() -> impl Strategy<Value = Cell> {
    // Few distinct values, so tiles often become uniform again.
    prop_oneof![Just(WATER), Just(ROCK), (0u8..3).prop_map(silt)]
}

fn op_strategy(w: i32, h: i32, d: i32) -> impl Strategy<Value = Op> {
    let coord = move || (-3..w + 3, -3..h + 3, -1..d + 1);
    prop_oneof![
        4 => (coord(), cell_strategy()).prop_map(|((x, y, s), c)| Op::Set(x, y, s, c)),
        2 => (coord(), coord(), cell_strategy()).prop_map(|(a, b, c)| {
            let (a, b) = (IVec3::new(a.0, a.1, a.2), IVec3::new(b.0, b.1, b.2));
            Op::Fill(a.min(b), a.max(b) + IVec3::ONE, c)
        }),
        1 => (coord(), 0u8..200).prop_map(|((x, y, s), base)| Op::Scatter(x, y, s, base)),
        1 => Just(Op::Compact),
    ]
}

/// Dimensions (deliberately not multiples of the tile size) plus an edit list.
fn scenario() -> impl Strategy<Value = ((i32, i32, i32), Vec<Op>)> {
    (1i32..80, 1i32..80, 1i32..4).prop_flat_map(|(w, h, d)| {
        (
            Just((w, h, d)),
            prop::collection::vec(op_strategy(w, h, d), 1..40),
        )
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// The volume behaves like a plain dense array (the model) under any mix
    /// of set, fill_box and compact, including out-of-bounds coordinates.
    #[test]
    fn get_after_set_matches_a_dense_model(((w, h, d), ops) in scenario()) {
        let mut v = TrenchSectorVolume::new(w as u32, h as u32, d as u32, 0.0, WATER);
        let mut model = vec![WATER; (w * h * d) as usize];
        let idx = |x: i32, y: i32, s: i32| ((s * h + y) * w + x) as usize;
        let inside = |x: i32, y: i32, s: i32| (0..w).contains(&x) && (0..h).contains(&y) && (0..d).contains(&s);
        for op in ops {
            match op {
                Op::Set(x, y, s, c) => {
                    let r = v.set(x, y, s, c);
                    prop_assert_eq!(r.is_ok(), inside(x, y, s));
                    if inside(x, y, s) {
                        model[idx(x, y, s)] = c;
                    }
                    prop_assert_eq!(v.get(x, y, s), if inside(x, y, s) { c } else { ROCK });
                }
                Op::Fill(lo, hi, c) => {
                    v.fill_box(lo, hi, c);
                    for s in lo.z.max(0)..hi.z.min(d) {
                        for y in lo.y.max(0)..hi.y.min(h) {
                            for x in lo.x.max(0)..hi.x.min(w) {
                                model[idx(x, y, s)] = c;
                            }
                        }
                    }
                }
                Op::Scatter(x0, y0, s, base) => {
                    for (i, (x, y)) in (0..5).flat_map(|dy| (0..5).map(move |dx| (x0 + dx, y0 + dy))).enumerate() {
                        let c = silt(base + i as u8);
                        let _ = v.set(x, y, s, c);
                        if inside(x, y, s) {
                            model[idx(x, y, s)] = c;
                        }
                    }
                }
                Op::Compact => {
                    v.compact();
                }
            }
        }
        for s in -1..=d {
            for y in -2..h + 2 {
                for x in -2..w + 2 {
                    let want = if inside(x, y, s) { model[idx(x, y, s)] } else { ROCK };
                    prop_assert_eq!(v.get(x, y, s), want, "({}, {}, {})", x, y, s);
                }
            }
        }
    }

    /// `compact` never changes what any cell reads as, never grows the
    /// store, and is idempotent.
    #[test]
    fn compact_preserves_contents(((w, h, d), ops) in scenario()) {
        let mut v = TrenchSectorVolume::new(w as u32, h as u32, d as u32, 0.0, WATER);
        for op in ops {
            match op {
                Op::Set(x, y, s, c) => { let _ = v.set(x, y, s, c); }
                Op::Fill(lo, hi, c) => v.fill_box(lo, hi, c),
                Op::Scatter(x0, y0, s, base) => {
                    for i in 0..25 {
                        let _ = v.set(x0 + i % 5, y0 + i / 5, s, silt(base + i as u8));
                    }
                }
                Op::Compact => {}
            }
        }
        let before = all_cells(&v);
        let bytes_before = v.memory_bytes();
        v.compact();
        prop_assert_eq!(all_cells(&v), before);
        prop_assert!(v.memory_bytes() <= bytes_before);
        prop_assert_eq!(v.compact(), 0);
    }
}

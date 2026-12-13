use super::*;
use glam::IVec3;
use glam::Vec2;
use pinger_core::MaterialId;
use pinger_core::units::{
    GHOST_WINDOW_CELLS, SIM_WINDOW_CELLS, SLICE_SPACING_M, SOLID_DENSITY_THRESHOLD,
};
use proptest::prelude::*;

const WATER: Cell = Cell::WATER;
const ROCK: Cell = TrenchSectorVolume::OUTSIDE;
const Z0: f32 = 3000.0;

fn cell(material: MaterialId, density: u8) -> Cell {
    Cell {
        material: material as u8,
        density,
    }
}

/// A small sector with every storage form: uniform slices, uniform, palette
/// and dense tiles, partial edge tiles, and soft (fractional density) cells.
fn mixed_volume() -> TrenchSectorVolume {
    let mut v = TrenchSectorVolume::new(90, 70, 6, Z0, WATER);
    // Slice 0 stays uniform water; slice 5 becomes uniform rock.
    v.fill_box(IVec3::new(0, 0, 5), IVec3::new(90, 70, 6), ROCK);
    v.fill_box(IVec3::new(10, 5, 1), IVec3::new(60, 40, 4), ROCK);
    v.fill_box(
        IVec3::new(20, 30, 2),
        IVec3::new(85, 66, 5),
        cell(MaterialId::Silt, 90),
    );
    v.fill_box(
        IVec3::new(40, 12, 3),
        IVec3::new(47, 50, 4),
        cell(MaterialId::Metal, 200),
    );
    // Pseudo-random scatter (an LCG), forcing dense tiles.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..3000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let x = (state >> 33) as i32 % 90;
        let y = (state >> 41) as i32 % 70;
        let s = 1 + (state >> 49) as i32 % 4;
        let c = cell(
            MaterialId::ALL[(state >> 13) as usize % MaterialId::COUNT],
            (state >> 21) as u8,
        );
        v.set(x, y, s, c).expect("inside the sector");
    }
    v.compact();
    v
}

/// Reference: one interpolated world cell, through `get`, as ramp water
/// when it is neither solid nor water.
fn ref_cell(v: &TrenchSectorVolume, c: CellCoord, z: f32) -> Cell {
    let s = SliceSample::at_depth(z, v.z_origin(), v.slice_count());
    let lo = v.get(c.0.x, c.0.y, s.lower as i32);
    let hi = v.get(c.0.x, c.0.y, s.upper as i32);
    ramp_water(lerp_cell(lo, hi, s.t))
}

/// Reference: one ghost cell, the densest (first on ties) of its 2 x 2 block.
fn ref_ghost(v: &TrenchSectorVolume, g: CellCoord, z: f32, layer: GhostLayer) -> Cell {
    let zg = layer.depth(z);
    let mut best: Option<Cell> = None;
    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let c = ref_cell(v, CellCoord::new(2 * g.0.x + dx, 2 * g.0.y + dy), zg);
        if best.is_none_or(|b| c.density > b.density) {
            best = Some(c);
        }
    }
    best.expect("four cells")
}

/// Every cell of the `n x n` window at `origin`.
fn window_cells(origin: CellCoord, n: u32) -> impl Iterator<Item = CellCoord> {
    (0..n as i32).flat_map(move |dy| {
        (0..n as i32).map(move |dx| CellCoord::new(origin.0.x + dx, origin.0.y + dy))
    })
}

#[test]
fn lerp_cell_at_t_zero_half_and_one() {
    let silt = cell(MaterialId::Silt, 100);
    let rock = cell(MaterialId::Rock, 200);
    // The ends reproduce the slices exactly, whatever their densities.
    assert_eq!(lerp_cell(silt, rock, 0.0), silt);
    assert_eq!(lerp_cell(silt, rock, 1.0), rock);
    assert_eq!(lerp_cell(rock, silt, 0.0), rock);
    assert_eq!(lerp_cell(rock, silt, 1.0), silt);
    assert_eq!(lerp_cell(WATER, ROCK, 0.0), WATER);
    assert_eq!(lerp_cell(ROCK, WATER, 1.0), WATER);
    // Halfway: mean density (halves round up), material of the denser slice.
    assert_eq!(lerp_cell(silt, rock, 0.5), cell(MaterialId::Rock, 150));
    assert_eq!(lerp_cell(rock, silt, 0.5), cell(MaterialId::Rock, 150));
    assert_eq!(lerp_cell(WATER, ROCK, 0.5), cell(MaterialId::Rock, 128));
    assert_eq!(lerp_cell(ROCK, WATER, 0.5), cell(MaterialId::Rock, 128));
    assert_eq!(
        lerp_cell(cell(MaterialId::Silt, 1), WATER, 0.5),
        cell(MaterialId::Silt, 1)
    );
    // Any solid contribution beats water; ties go to the nearer slice.
    assert_eq!(lerp_cell(WATER, ROCK, 0.1), cell(MaterialId::Rock, 26));
    let metal = cell(MaterialId::Metal, 100);
    assert_eq!(lerp_cell(silt, metal, 0.5), silt);
    assert_eq!(lerp_cell(silt, metal, 0.51), metal);
    assert_eq!(lerp_cell(metal, silt, 0.5), metal);
    // Weighted by distance: a thin lower slice loses to the upper one near t = 1.
    assert_eq!(lerp_cell(rock, silt, 0.9).material, MaterialId::Silt as u8);
}

#[test]
fn window_interpolates_between_slices_by_depth() {
    let mut v = TrenchSectorVolume::new(16, 16, 4, Z0, WATER);
    v.fill_box(
        IVec3::new(0, 0, 1),
        IVec3::new(16, 16, 2),
        cell(MaterialId::Silt, 40),
    );
    v.fill_box(IVec3::new(0, 0, 2), IVec3::new(16, 16, 3), ROCK);
    let at = |z: f32| sample_window(&v, CellCoord::new(0, 0), 16, z)[17];
    // t = 0 on a slice, t = 0.5 between, and the next slice (t = 1 of the pair).
    // Non-solid silt is ramp water (Q98): the density stays, rock's material.
    assert_eq!(at(Z0 + SLICE_SPACING_M), cell(MaterialId::Rock, 40));
    assert_eq!(at(Z0 + 1.5 * SLICE_SPACING_M), cell(MaterialId::Rock, 148));
    assert_eq!(at(Z0 + 2.0 * SLICE_SPACING_M), ROCK);
    assert_eq!(at(Z0 + 0.5 * SLICE_SPACING_M), cell(MaterialId::Rock, 20));
    // Clamped above and below the stack.
    assert_eq!(at(Z0 - 100.0), WATER);
    assert_eq!(at(Z0 + 100.0), WATER);
}

#[test]
fn solid_density_min_is_the_first_solid_byte() {
    // The definition of the wave solver's `solid_density_min()`.
    let solid = |d: u8| f32::from(d) / 255.0 >= SOLID_DENSITY_THRESHOLD;
    assert!(solid(SOLID_DENSITY_MIN));
    assert!(!solid(SOLID_DENSITY_MIN - 1));
}

#[test]
fn ramp_water_takes_rock_and_solid_cells_keep_their_material() {
    // A silt floor's wall ramp, one level per slice: water, then the ramp's
    // three open levels, then solid (Q14 levels).
    let levels = [0, 48, 80, 112, 143, 255];
    let mut v = TrenchSectorVolume::new(8, 8, levels.len() as u32, Z0, WATER);
    for (s, &d) in levels.iter().enumerate().skip(1) {
        v.fill_box(
            IVec3::new(0, 0, s as i32),
            IVec3::new(8, 8, s as i32 + 1),
            cell(MaterialId::Silt, d),
        );
    }
    assert_eq!(RAMP_WATER_MATERIAL, MaterialId::Rock);
    assert_eq!(
        ramp_water(cell(MaterialId::Silt, 127)),
        cell(MaterialId::Rock, 127)
    );
    assert_eq!(
        ramp_water(cell(MaterialId::Vent, 0)),
        cell(MaterialId::Rock, 0)
    );
    assert_eq!(
        ramp_water(cell(MaterialId::Silt, 128)),
        cell(MaterialId::Silt, 128)
    );
    assert_eq!(ramp_water(ROCK), ROCK);
    assert_eq!(ramp_water(WATER), WATER);
    assert_eq!(
        ramp_water(cell(MaterialId::Rock, 48)),
        cell(MaterialId::Rock, 48)
    );
    for k in 0..=(levels.len() as u32 - 1) * 8 {
        let z = Z0 + k as f32 * SLICE_SPACING_M / 8.0;
        let w = sample_window(&v, CellCoord::new(0, 0), 8, z);
        let s = SliceSample::at_depth(z, Z0, v.slice_count());
        let lerp = lerp_cell(
            v.get(0, 0, s.lower as i32),
            v.get(0, 0, s.upper as i32),
            s.t,
        );
        for c in &w {
            assert_eq!(c.density, lerp.density, "z {z}");
            let expected = if c.density >= SOLID_DENSITY_MIN {
                MaterialId::Silt
            } else if lerp.material == MaterialId::Water as u8 {
                MaterialId::Water
            } else {
                MaterialId::Rock
            };
            assert_eq!(c.material, expected as u8, "z {z}: {c:?}");
        }
    }
}

/// The hand-built silt basin (chamber C, silt from 3152 m): the slice 2 m
/// and 5 m above the silt is all ramp water (silt's density ramp reaches
/// 4.5 m up, interpolation one slice more). It must damp like the water in
/// front of rock, not like silt (Q98). Inside the silt the solid cells stay
/// silt.
#[test]
fn the_test_sector_silt_basin_is_ramp_water_above_its_floor() {
    let t = crate::shared_test_sector();
    let c = &t.chambers[2];
    assert_eq!(c.name, "C silt basin");
    let n = 128u32;
    let origin = CellCoord::new(c.centre.x as i32 - 64, c.centre.y as i32 - 64);
    let near = |k: CellCoord| {
        let d = Vec2::new(
            k.0.x as f32 + 0.5 - c.centre.x,
            k.0.y as f32 + 0.5 - c.centre.y,
        );
        d.length() < c.radius_m - 5.0
    };
    let silt_top = c.floor_m;
    for above in [1.0, 2.0, 3.0, 5.0, 8.0] {
        let w = sample_window(&t.volume, origin, n, silt_top - above);
        let mut ramp = 0;
        for k in window_cells(origin, n).filter(|&k| near(k)) {
            let cell = w[k.toroidal_index(n)];
            assert!(
                cell.density < SOLID_DENSITY_MIN,
                "{above} m above: {k:?} {cell:?}"
            );
            let expected = if cell.density == 0 {
                MaterialId::Water
            } else {
                MaterialId::Rock
            };
            assert_eq!(cell.material, expected as u8, "{above} m above: {cell:?}");
            ramp += usize::from(cell.density > 0);
        }
        if above <= 5.0 {
            assert!(
                ramp > 1000,
                "{above} m above: the floor's ramp is in the slice"
            );
        }
    }
    let w = sample_window(&t.volume, origin, n, silt_top + 3.0);
    let silt = window_cells(origin, n)
        .filter(|&k| near(k))
        .map(|k| w[k.toroidal_index(n)])
        .filter(|c| c.density >= SOLID_DENSITY_MIN && c.material == MaterialId::Silt as u8)
        .count();
    assert!(silt > 1000, "3 m into the silt: {silt} solid silt cells");
}

#[test]
fn window_is_toroidal_and_reads_rock_outside_the_sector() {
    let v = mixed_volume();
    for origin in [
        CellCoord::new(0, 0),
        CellCoord::new(-30, -20),
        CellCoord::new(50, 40),
        CellCoord::new(-1000, 7),
        CellCoord::new(33, -64),
    ] {
        for z in [Z0 + 5.0, Z0 + 7.5, Z0 + 13.1, Z0 + 21.0] {
            let n = 64;
            let w = sample_window(&v, origin, n, z);
            assert_eq!(w.len(), (n * n) as usize);
            for c in window_cells(origin, n) {
                let expected = ref_cell(&v, c, z);
                assert_eq!(
                    w[c.toroidal_index(n)],
                    expected,
                    "{c:?} at {origin:?}, z {z}"
                );
                if !v.contains(c.0.x, c.0.y, 0) {
                    assert_eq!(expected, ROCK);
                }
            }
        }
    }
}

#[test]
fn read_row_matches_get() {
    let v = mixed_volume();
    let mut row = vec![WATER; 150];
    for s in -1..7 {
        for y in [-1, 0, 13, 31, 32, 69, 70] {
            for x0 in [-200, -40, 0, 5, 31, 89, 90] {
                v.read_row(x0, y, s, &mut row);
                for (i, c) in row.iter().enumerate() {
                    assert_eq!(*c, v.get(x0 + i as i32, y, s), "({x0}+{i}, {y}, {s})");
                }
            }
        }
    }
}

#[test]
fn exposed_rects_cover_exactly_the_new_cells() {
    let n = 8;
    for (old, new) in [
        ((0, 0), (0, 0)),
        ((0, 0), (3, 0)),
        ((0, 0), (0, -5)),
        ((2, 3), (-1, 7)),
        ((0, 0), (8, 0)),
        ((0, 0), (2, -9)),
    ] {
        let (old, new) = (CellCoord::new(old.0, old.1), CellCoord::new(new.0, new.1));
        let rects: Vec<_> = exposed_rects(old, new, n).collect();
        assert!(rects.len() <= 2);
        let (wo, wn) = (CellRect::window(old, n), CellRect::window(new, n));
        for c in window_cells(new, n) {
            let hits = rects.iter().filter(|r| r.contains(c)).count();
            assert_eq!(
                hits,
                usize::from(!wo.contains(c)),
                "{c:?}, {old:?} -> {new:?}"
            );
        }
        for r in &rects {
            assert!(r.width > 0 && r.height > 0);
            assert!(wn.contains(r.min));
        }
    }
}

#[test]
fn ghost_takes_the_densest_cell_and_its_material() {
    let mut v = TrenchSectorVolume::new(8, 8, 3, Z0, WATER);
    let silt = cell(MaterialId::Silt, 100);
    let metal = cell(MaterialId::Metal, 200);
    let rock = cell(MaterialId::Rock, 200);
    // Ghost cell (0, 0) on slice 0: two cells tie at 200, (1, 0) comes first.
    v.set(0, 0, 0, silt).expect("inside");
    v.set(1, 0, 0, metal).expect("inside");
    v.set(0, 1, 0, rock).expect("inside");
    // Ghost cell (1, 0): one silt cell in open water.
    v.set(3, 1, 0, silt).expect("inside");
    // Ghost cell (0, 1): all water.
    let z = Z0 + GHOST_OFFSET_M; // the Above ghost sits on slice 0
    let g = sample_ghost_window(&v, CellCoord::new(0, 0), 4, z, GhostLayer::Above);
    assert_eq!(g[0], metal);
    // Not solid: ramp water with the silt's density (Q98).
    assert_eq!(g[1], cell(MaterialId::Rock, 100));
    assert_eq!(g[4], WATER);
    // Ties between rock and metal go to the first in (x, y) order.
    v.set(1, 0, 0, rock).expect("inside");
    v.set(0, 1, 0, metal).expect("inside");
    let g = sample_ghost_window(&v, CellCoord::new(0, 0), 4, z, GhostLayer::Above);
    assert_eq!(g[0], rock);
    // Max of the interpolated cells: halfway to a water slice halves density.
    let z_half = Z0 + 0.5 * SLICE_SPACING_M + GHOST_OFFSET_M;
    let g = sample_ghost_window(&v, CellCoord::new(0, 0), 4, z_half, GhostLayer::Above);
    assert_eq!(g[0], cell(MaterialId::Rock, 100));
    // The Below ghost of an active slice 30 m higher is the same slice.
    let below = sample_ghost_window(
        &v,
        CellCoord::new(0, 0),
        4,
        z - 2.0 * GHOST_OFFSET_M,
        GhostLayer::Below,
    );
    assert_eq!(
        below,
        sample_ghost_window(&v, CellCoord::new(0, 0), 4, z, GhostLayer::Above)
    );
}

#[test]
fn ghost_window_matches_reference_in_toroidal_order() {
    let v = mixed_volume();
    let m = 24;
    for active in [
        CellCoord::new(0, 0),
        CellCoord::new(-31, 17),
        CellCoord::new(40, -9),
    ] {
        let origin = ghost_coord(active);
        for layer in GhostLayer::BOTH {
            for z in [Z0 + 10.0, Z0 + 16.0, Z0 + 23.75] {
                let g = sample_ghost_window(&v, origin, m, z, layer);
                for k in window_cells(origin, m) {
                    assert_eq!(
                        g[k.toroidal_index(m)],
                        ref_ghost(&v, k, z, layer),
                        "{k:?} {layer:?} z {z}"
                    );
                }
            }
        }
    }
}

#[test]
fn ghost_coord_floors_and_odd_origins_shift_coverage() {
    assert_eq!(ghost_coord(CellCoord::new(5, -5)), CellCoord::new(2, -3));
    assert_eq!(ghost_coord(CellCoord::new(-1, 0)), CellCoord::new(-1, 0));
    // An odd active origin: the ghost window starts one world cell lower.
    let (n, m) = (16, 8);
    let active = CellCoord::new(7, -3);
    let g = ghost_coord(active);
    assert_eq!((2 * g.0.x, 2 * g.0.y), (6, -4));
    let last = CellCoord::new(active.0.x + n - 1, active.0.y + n - 1);
    assert!(!CellRect::window(g, m as u32).contains(ghost_coord(last)));
}

#[test]
fn ghost_cells_keep_their_slot_when_the_origin_moves_evenly() {
    let v = mixed_volume();
    let (n, m) = (64u32, 32u32);
    let z = Z0 + 9.0;
    let a = CellCoord::new(-12, 4);
    for step in [(2, 0), (0, -6), (10, 14), (-30, 22)] {
        let b = CellCoord::new(a.0.x + step.0, a.0.y + step.1);
        let (ga, gb) = (ghost_coord(a), ghost_coord(b));
        let wa = sample_ghost_window(&v, ga, m, z, GhostLayer::Below);
        let wb = sample_ghost_window(&v, gb, m, z, GhostLayer::Below);
        let (ra, rb) = (CellRect::window(ga, m), CellRect::window(gb, m));
        let mut shared = 0;
        for k in window_cells(ga, m).filter(|k| rb.contains(*k)) {
            assert!(ra.contains(k));
            assert_eq!(wa[k.toroidal_index(m)], wb[k.toroidal_index(m)], "{k:?}");
            shared += 1;
        }
        assert!(shared > 0);
        // Every world cell of the active window at `b` has its ghost cell.
        for c in window_cells(b, n) {
            assert!(rb.contains(ghost_coord(c)));
        }
    }
}

#[test]
fn parallel_windows_equal_serial() {
    let v = mixed_volume();
    for origin in [
        CellCoord::new(0, 0),
        CellCoord::new(-77, 13),
        CellCoord::new(41, -200),
    ] {
        for z in [Z0, Z0 + 2.5, Z0 + 11.0, Z0 + 40.0] {
            assert_eq!(
                sample_window(&v, origin, 128, z),
                sample_window_par(&v, origin, 128, z)
            );
            let g = ghost_coord(origin);
            for layer in GhostLayer::BOTH {
                assert_eq!(
                    sample_ghost_window(&v, g, 64, z, layer),
                    sample_ghost_window_par(&v, g, 64, z, layer)
                );
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn strips_after_a_move_match_the_full_window(
        ox in -120i32..120, oy in -120i32..120,
        dx in -60i32..60, dy in -60i32..60,
        z in 2990.0f32..3030.0,
        ghost in any::<bool>(),
    ) {
        let v = mixed_volume();
        let n = 40;
        let sampler = if ghost {
            SliceSampler::ghost(&v, z, GhostLayer::Above)
        } else {
            SliceSampler::active(&v, z)
        };
        let (old, new) = (CellCoord::new(ox, oy), CellCoord::new(ox + dx, oy + dy));
        let full = sampler.window(new, n);
        for rect in exposed_rects(old, new, n) {
            let strip = sampler.strip(rect);
            prop_assert_eq!(strip.len(), rect.area());
            for (i, c) in strip.iter().enumerate() {
                let w = CellCoord::new(
                    rect.min.0.x + (i % rect.width as usize) as i32,
                    rect.min.0.y + (i / rect.width as usize) as i32,
                );
                prop_assert!(CellRect::window(new, n).contains(w));
                prop_assert!(!CellRect::window(old, n).contains(w));
                prop_assert_eq!(*c, full[w.toroidal_index(n)]);
            }
        }
        let mut scrolled = sampler.window(old, n);
        sampler.scroll(&mut scrolled, old, new, n);
        prop_assert_eq!(scrolled, full);
    }

    #[test]
    fn active_window_matches_reference(
        ox in -150i32..150, oy in -150i32..150, n in 1u32..50, z in 2980.0f32..3040.0,
    ) {
        let v = mixed_volume();
        let origin = CellCoord::new(ox, oy);
        let w = sample_window(&v, origin, n, z);
        for c in window_cells(origin, n) {
            prop_assert_eq!(w[c.toroidal_index(n)], ref_cell(&v, c, z));
        }
        let strip = sample_strip(&v, CellRect::window(origin, n), z);
        for (i, c) in window_cells(origin, n).enumerate() {
            prop_assert_eq!(strip[i], w[c.toroidal_index(n)]);
        }
    }
}

/// A 1024 x 1024 x 100 sector with ~30 % carved out as a lattice of spheres
/// (radius 21 m, 50 m apart), hard rock/water walls, compacted: the P2-01
/// memory fixture.
fn carved_sector() -> TrenchSectorVolume {
    let mut v = TrenchSectorVolume::solid(1024, 1024, 100, Z0);
    let spacing = 50.0_f32;
    let radius = 0.415 * spacing;
    let n_xy = (1024.0 / spacing) as i32;
    let n_z = (500.0 / spacing) as i32;
    for s in 0..100 {
        let z = s as f32 * SLICE_SPACING_M;
        let kz = ((z / spacing) as i32).min(n_z - 1);
        let dz = z - (kz as f32 + 0.5) * spacing;
        let r2 = radius * radius - dz * dz;
        if r2 <= 0.0 {
            continue;
        }
        let r = r2.sqrt();
        for ky in 0..n_xy {
            let cy = (ky as f32 + 0.5) * spacing;
            for kx in 0..n_xy {
                let cx = (kx as f32 + 0.5) * spacing;
                for y in (cy - r).ceil() as i32..=(cy + r).floor() as i32 {
                    let dy = y as f32 + 0.5 - cy;
                    let half = (r2 - dy * dy).max(0.0).sqrt();
                    let x0 = (cx - half).round() as i32;
                    let x1 = (cx + half).round() as i32;
                    v.fill_box(IVec3::new(x0, y, s), IVec3::new(x1, y + 1, s + 1), WATER);
                }
            }
        }
    }
    v.compact();
    v
}

/// Best of `reps` runs of `f`, in milliseconds.
fn best_ms<T>(reps: usize, mut f: impl FnMut() -> T) -> f64 {
    (0..reps)
        .map(|_| {
            let start = std::time::Instant::now();
            std::hint::black_box(f());
            start.elapsed().as_secs_f64() * 1e3
        })
        .fold(f64::INFINITY, f64::min)
}

/// Window sampling cost for the P2-02 acceptance.
/// `cargo test --release -p pinger_trench -- --ignored perf_ --nocapture`.
#[test]
#[ignore = "perf measurement; run in --release"]
fn perf_window_sampling() {
    let v = carved_sector();
    let (n, m) = (SIM_WINDOW_CELLS, GHOST_WINDOW_CELLS);
    let origin = CellCoord::new(250, 300);
    let g = ghost_coord(origin);
    // Through the sphere centres (slice 55): between slices (two reads per
    // cell) and on a slice (one read).
    for z in [Z0 + 272.5, Z0 + 275.0] {
        let active = best_ms(30, || sample_window(&v, origin, n, z));
        let active_par = best_ms(30, || sample_window_par(&v, origin, n, z));
        let ghost = best_ms(30, || sample_ghost_window(&v, g, m, z, GhostLayer::Above));
        let ghost_par = best_ms(30, || {
            sample_ghost_window_par(&v, g, m, z, GhostLayer::Above)
        });
        let strip = best_ms(30, || {
            sample_strip(&v, CellRect::new(origin, 4, n), z);
        });
        println!(
            "perf_window z {z}: active {n}² {active:.3} ms serial / {active_par:.3} ms par; \
             ghost {m}² {ghost:.3} ms serial / {ghost_par:.3} ms par; 4 x {n} strip {strip:.4} ms"
        );
        assert!(
            active.max(active_par) <= 2.0,
            "active window {active:.3} ms"
        );
        assert!(ghost_par <= 0.5, "ghost window {ghost_par:.3} ms");
    }
}

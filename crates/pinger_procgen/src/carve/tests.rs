use super::*;

#[test]
fn ellipsoid_is_zero_on_its_surface_and_shears_with_depth() {
    let e = Shape::Ellipsoid {
        centre: Vec3::new(100.0, 100.0, 3050.0),
        axis: Vec2::X,
        radii: Vec3::new(40.0, 40.0, 20.0),
        pivot: 3050.0,
        shear_h: 20.0,
        lean: Vec2::ZERO,
        bend: Vec2::ZERO,
    };
    assert!(e.sdf(Vec3::new(140.0, 100.0, 3050.0)).abs() < 1e-3);
    assert!(e.sdf(Vec3::new(100.0, 100.0, 3070.0)).abs() < 1e-3);
    assert!(e.sdf(Vec3::new(100.0, 100.0, 3050.0)) < -19.0);
    assert!((e.sdf(Vec3::new(150.0, 100.0, 3050.0)) - 10.0).abs() < 0.5);
    let Shape::Ellipsoid {
        centre,
        radii,
        pivot,
        shear_h,
        ..
    } = e
    else {
        unreachable!()
    };
    let leaning = Shape::Ellipsoid {
        centre,
        axis: Vec2::X,
        radii,
        pivot,
        shear_h,
        lean: Vec2::new(10.0, 0.0),
        bend: Vec2::ZERO,
    };
    // Unchanged at the pivot depth, shifted 5 m east half-way down.
    let p = Vec3::new(140.0, 100.0, 3050.0);
    assert_eq!(leaning.sdf(p), e.sdf(p));
    let q = Vec3::new(130.0, 100.0, 3060.0);
    assert!((leaning.sdf(q + Vec3::X * 5.0) - e.sdf(q)).abs() < 1e-4);
}

#[test]
fn cone_tapers_between_its_ends() {
    let c = Shape::Cone {
        a: Vec3::new(0.0, 0.0, 3000.0),
        b: Vec3::new(100.0, 0.0, 3000.0),
        ra: 10.0,
        rb: 20.0,
    };
    assert!((c.sdf(Vec3::new(0.0, 10.0, 3000.0))).abs() < 1e-4);
    assert!((c.sdf(Vec3::new(50.0, 15.0, 3000.0))).abs() < 1e-4);
    assert!((c.sdf(Vec3::new(100.0, 0.0, 3020.0))).abs() < 1e-4);
    // A zero-length cone is a sphere.
    let dot = Shape::Cone {
        a: Vec3::ZERO,
        b: Vec3::ZERO,
        ra: 5.0,
        rb: 5.0,
    };
    assert_eq!(dot.sdf(Vec3::new(0.0, 8.0, 0.0)), 3.0);
}

#[test]
fn smooth_min_only_ever_lowers_and_blends_within_k() {
    assert_eq!(smin(3.0, 20.0, 8.0), 3.0);
    assert_eq!(smin(3.0, 5.0, 0.0), 3.0);
    let m = smin(3.0, 3.0, 8.0);
    assert!((m - 1.0).abs() < 1e-6, "{m}");
    assert_eq!(smin(f32::INFINITY, 2.0, 8.0), 2.0);
}

#[test]
fn cellular_automata_fill_specks_clear_spurs_and_respect_protection() {
    // 8 x 8 of water with one rock speck at (2, 2) and one water hole in a
    // rock block at (6, 6).
    let (w, h) = (8u32, 8u32);
    let mut sdf = vec![-3.0f32; 64];
    sdf[2 * 8 + 2] = 3.0;
    for y in 5..8 {
        for x in 5..8 {
            sdf[y * 8 + x] = 3.0;
        }
    }
    sdf[6 * 8 + 6] = -3.0;
    let cfg = crate::CarveConfig::default();
    let protect = vec![false; 64];
    let mut a = sdf.clone();
    let flips = smooth(&mut a, &protect, w, h, (0, 0, w, h), &cfg);
    assert!(a[2 * 8 + 2] < 0.0, "the speck clears");
    assert!(a[6 * 8 + 6] > 0.0, "the hole fills");
    assert!(flips >= 2);
    assert_eq!(a[2 * 8 + 2], -CA_FLIP_M);
    // Protected, the hole stays open.
    let mut protect = vec![false; 64];
    protect[6 * 8 + 6] = true;
    let mut b = sdf.clone();
    smooth(&mut b, &protect, w, h, (0, 0, w, h), &cfg);
    assert!(b[6 * 8 + 6] < 0.0);
    // No passes, no change.
    let mut c = sdf.clone();
    let none = crate::CarveConfig {
        ca_passes: 0,
        ..cfg
    };
    assert_eq!(smooth(&mut c, &protect, w, h, (0, 0, w, h), &none), 0);
    assert_eq!(c, sdf);
}

#[test]
fn written_slices_read_back_cell_for_cell() {
    let mut v = TrenchSectorVolume::solid(70, 40, 2, 3000.0);
    let cells: Vec<Cell> = (0..70 * 40)
        .map(|i| match (i % 70, i / 70) {
            (x, _) if x < 33 => Cell::WATER,
            (x, y) if (x + y) % 3 == 0 => wall_cell(MaterialId::Rock, -1.0),
            _ => TrenchSectorVolume::OUTSIDE,
        })
        .collect();
    write_slice(&mut v, &cells, 1);
    for y in 0..40 {
        for x in 0..70 {
            assert_eq!(v.get(x, y, 1), cells[(y * 70 + x) as usize], "({x}, {y})");
            assert_eq!(v.get(x, y, 0), TrenchSectorVolume::OUTSIDE);
        }
    }
}

#[test]
fn flood_follows_water_through_slices_only_face_to_face() {
    let (w, h) = (4usize, 3usize);
    let water = Cell::WATER;
    let rock = TrenchSectorVolume::OUTSIDE;
    // Slice 0: a corridor along y = 1 (x 0..3); slice 1: water at (3, 1) only;
    // slice 2: water at (3, 2) and at (1, 1), which touches slice 1 only diagonally.
    let mut s0 = vec![rock; w * h];
    for x in 0..3 {
        s0[w + x] = water;
    }
    let mut s1 = vec![rock; w * h];
    s1[w + 3] = water;
    s1[w + 2] = water;
    let mut s2 = vec![rock; w * h];
    s2[2 * w + 3] = water;
    s2[w + 1] = water;
    let slices: Vec<SliceOut> = [s0, s1, s2]
        .into_iter()
        .map(|cells| SliceOut { cells, flips: 0 })
        .collect();
    let r = flood(&slices, w, h, (0, w));
    let at = |s: usize, x: usize, y: usize| r[s * w * h + y * w + x];
    assert!(at(0, 2, 1) && at(1, 2, 1) && at(1, 3, 1));
    assert!(
        !at(2, 3, 2),
        "(3, 2) on slice 2 touches nothing face to face"
    );
    assert!(!at(2, 1, 1));
    // Starting in rock reaches nothing.
    assert!(!flood(&slices, w, h, (0, 0)).contains(&true));
}

#[test]
fn clearance_measures_a_known_tunnel() {
    // A box tunnel along x: open y 40..52 (12 m), z 3010..3030 (20 m).
    let mut v = TrenchSectorVolume::solid(100, 100, 9, 3000.0);
    v.fill_box(IVec3::new(0, 40, 2), IVec3::new(100, 52, 7), Cell::WATER);
    let path = PassagePath {
        passage: 0,
        points: vec![
            TrenchPos::new(10.0, 46.0, 3020.0),
            TrenchPos::new(90.0, 46.0, 3020.0),
        ],
        radii_m: vec![6.0, 6.0],
    };
    let c = path_clearance(&v, &path, 2.0);
    // Cell centres 40.5..51.5 are water; the trilinear field crosses 0.5
    // half a cell beyond them, so 12 m across. Slices 2..6 (3010..3030) are
    // water; the crossing is half a slice beyond, so 25 m down.
    assert!((c.horizontal_m - 12.0).abs() <= 0.5, "{c:?}");
    assert!((c.vertical_m - 25.0).abs() <= 0.5, "{c:?}");
    // A rock plug at x 50 closes it.
    v.fill_box(
        IVec3::new(50, 0, 0),
        IVec3::new(51, 100, 9),
        TrenchSectorVolume::OUTSIDE,
    );
    assert_eq!(path_clearance(&v, &path, 2.0).vertical_m, 0.0);
}

#[test]
fn vertical_segments_measure_both_horizontal_axes() {
    // A shaft 30 m (x) by 10 m (y): the narrow axis counts.
    let mut v = TrenchSectorVolume::solid(100, 100, 20, 3000.0);
    v.fill_box(IVec3::new(35, 45, 0), IVec3::new(65, 55, 20), Cell::WATER);
    let path = PassagePath {
        passage: 0,
        points: vec![
            TrenchPos::new(50.0, 50.0, 3020.0),
            TrenchPos::new(50.0, 50.0, 3070.0),
        ],
        radii_m: vec![5.0, 5.0],
    };
    let c = path_clearance(&v, &path, 5.0);
    assert!((c.horizontal_m - 10.0).abs() <= 0.5, "{c:?}");
}

#[test]
fn a_rift_is_long_along_its_axis() {
    let rift = Shape::Ellipsoid {
        centre: Vec3::new(100.0, 100.0, 3050.0),
        axis: Vec2::new(0.6, 0.8),
        radii: Vec3::new(50.0, 15.0, 25.0),
        pivot: 3050.0,
        shear_h: 25.0,
        lean: Vec2::ZERO,
        bend: Vec2::ZERO,
    };
    let centre = Vec3::new(100.0, 100.0, 3050.0);
    let along = Vec3::new(0.6, 0.8, 0.0);
    let across = Vec3::new(-0.8, 0.6, 0.0);
    assert!(rift.sdf(centre + along * 50.0).abs() < 1e-3);
    assert!(rift.sdf(centre + across * 15.0).abs() < 1e-3);
    assert!(rift.sdf(centre + along * 40.0) < 0.0);
    assert!(rift.sdf(centre + across * 40.0) > 0.0);
    let (min, max) = rift.bounds();
    assert!(min.y <= 100.0 - 0.8 * 50.0 && max.y >= 100.0 + 0.8 * 50.0);
}

#[test]
fn a_pillar_is_rock_and_widens_to_the_roof_and_floor() {
    let p = Pillar {
        at: Vec2::new(50.0, 50.0),
        radius_m: 6.0,
        flare: 0.5,
        mid: 3050.0,
        half_height: 20.0,
    };
    assert!((p.sdf(Vec3::new(56.0, 50.0, 3050.0))).abs() < 1e-4);
    assert!((p.sdf(Vec3::new(59.0, 50.0, 3070.0))).abs() < 1e-4);
    assert!((p.sdf(Vec3::new(59.0, 50.0, 3030.0))).abs() < 1e-4);
    assert!(p.sdf(Vec3::new(50.0, 50.0, 3050.0)) < 0.0);
    assert!(p.touches(32, 64, 32, 64, 3050.0, 4.0));
    assert!(!p.touches(64, 96, 32, 64, 3050.0, 4.0));
    assert!(!p.touches(32, 64, 32, 64, 3090.0, 4.0));
}

/// Halls keep their pillars: with the noise off, rock stands inside the room.
#[test]
fn halls_have_pillars_standing_in_them() {
    let mut cfg = GenConfig::default();
    cfg.characters.clear();
    cfg.chambers.rooms = crate::RoomMix {
        cavern: 0.0,
        rift: 0.0,
        low: 0.0,
        hall: 1.0,
    };
    cfg.carve.noise.clear();
    cfg.carve.warp_m = 0.0;
    let (mut standing, mut rooms) = (0, 0);
    for seed in 0..4 {
        let graph = crate::build_graph(Seed(seed), &cfg).expect("graph");
        let (plan, _) = Plan::new(Seed(seed), &cfg, &graph);
        let (v, _, _) = carve(Seed(seed), &cfg, &graph).expect("carve");
        rooms += graph.chambers.len();
        standing += plan
            .pillars
            .iter()
            .filter(|p| v.is_solid(TrenchPos::new(p.at.x, p.at.y, p.mid)))
            .count();
    }
    assert!(standing >= rooms, "{standing} pillars in {rooms} halls");
}

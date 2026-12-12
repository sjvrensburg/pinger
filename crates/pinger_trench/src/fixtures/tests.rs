use std::sync::OnceLock;
use std::time::Instant;

use pinger_core::units::SOLID_DENSITY_THRESHOLD;

use super::*;

/// Smallest stored density that reads as solid.
const SOLID_MIN: u8 = 128;

fn sector() -> &'static TestSector {
    shared_test_sector()
}

fn is_solid(c: Cell) -> bool {
    c.density_f32() >= SOLID_DENSITY_THRESHOLD
}

/// The slice whose depth is nearest `z`.
fn slice_of(v: &TrenchSectorVolume, z: f32) -> i32 {
    ((z - v.z_origin()) / 5.0).round() as i32
}

fn cell_at(v: &TrenchSectorVolume, p: TrenchPos) -> Cell {
    let c = p.cell();
    v.get(c.0.x, c.0.y, slice_of(v, p.z))
}

/// The sector's densities as a flat grid, for flood fills.
struct Grid {
    w: usize,
    h: usize,
    slices: usize,
    density: Vec<u8>,
}

impl Grid {
    fn new(v: &TrenchSectorVolume) -> Self {
        let (w, h, slices) = (
            v.width() as usize,
            v.height() as usize,
            v.slice_count() as usize,
        );
        let mut density = Vec::with_capacity(w * h * slices);
        for s in 0..slices as i32 {
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    density.push(v.get(x, y, s).density);
                }
            }
        }
        Self {
            w,
            h,
            slices,
            density,
        }
    }

    fn index(&self, x: usize, y: usize, s: usize) -> usize {
        (s * self.h + y) * self.w + x
    }

    fn index_of(&self, v: &TrenchSectorVolume, p: TrenchPos) -> usize {
        let c = p.cell();
        self.index(c.0.x as usize, c.0.y as usize, slice_of(v, p.z) as usize)
    }

    fn coords(&self, i: usize) -> (usize, usize, usize) {
        (i % self.w, (i / self.w) % self.h, i / (self.w * self.h))
    }

    /// Cells that are water (density < 0.5).
    fn water(&self) -> Vec<bool> {
        self.density.iter().map(|&d| d < SOLID_MIN).collect()
    }

    /// Cells where the sub's hull fits with its centre at the cell centre:
    ///
    /// * vertically, the hull is 3 m tall, so its top and bottom (1.5 m
    ///   above and below the slice) must be in water after interpolating
    ///   density with the neighbouring slice (weight 0.3 = 1.5 m / 5 m);
    /// * horizontally, the hull is 6 m long and turns, so every cell within
    ///   3 m of the centre must pass the vertical test.
    fn hull_clear(&self) -> Vec<bool> {
        // `w(dy) = floor(sqrt(9 - dy^2))`: half-width of the radius-3 disk.
        const HALF: [usize; 7] = [0, 2, 2, 3, 2, 2, 0];
        let d = |x: usize, y: usize, s: isize| -> u32 {
            if s < 0 || s as usize >= self.slices {
                255
            } else {
                u32::from(self.density[self.index(x, y, s as usize)])
            }
        };
        let mut out = vec![false; self.density.len()];
        let mut reach = vec![0usize; self.w * self.h];
        for s in 0..self.slices {
            let si = s as isize;
            // Horizontal run of vertically clear cells through each cell.
            for y in 0..self.h {
                let row = &mut reach[y * self.w..(y + 1) * self.w];
                let mut run = 0;
                for (x, r) in row.iter_mut().enumerate() {
                    let c = d(x, y, si);
                    let clear = c < u32::from(SOLID_MIN)
                        && 7 * c + 3 * d(x, y, si - 1) < 1275
                        && 7 * c + 3 * d(x, y, si + 1) < 1275;
                    run = if clear { run + 1 } else { 0 };
                    *r = run;
                }
                let mut run = 0;
                for r in row.iter_mut().rev() {
                    run = if *r > 0 { run + 1 } else { 0 };
                    *r = (*r).min(run);
                }
            }
            for y in 3..self.h - 3 {
                for x in 0..self.w {
                    out[self.index(x, y, s)] =
                        (0..7).all(|k| reach[(y + k - 3) * self.w + x] > HALF[k]);
                }
            }
        }
        out
    }

    /// 6-neighbour flood fill over `passable` cells from `start`, skipping
    /// cells where `blocked(x, y, slice)` holds.
    fn flood(
        &self,
        passable: &[bool],
        start: usize,
        blocked: impl Fn(usize, usize, usize) -> bool,
    ) -> Vec<bool> {
        let mut seen = vec![false; passable.len()];
        assert!(passable[start], "flood fill starts in a blocked cell");
        seen[start] = true;
        let mut stack = vec![start];
        let plane = self.w * self.h;
        while let Some(i) = stack.pop() {
            let (x, y, s) = self.coords(i);
            let mut visit = |j: usize| {
                if !seen[j] && passable[j] {
                    let (x, y, s) = self.coords(j);
                    if !blocked(x, y, s) {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < self.w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - self.w);
            }
            if y + 1 < self.h {
                visit(i + self.w);
            }
            if s > 0 {
                visit(i - plane);
            }
            if s + 1 < self.slices {
                visit(i + plane);
            }
        }
        seen
    }
}

struct Analysis {
    grid: Grid,
    hull_clear: Vec<bool>,
}

fn analysis() -> &'static Analysis {
    static A: OnceLock<Analysis> = OnceLock::new();
    A.get_or_init(|| {
        let grid = Grid::new(&sector().volume);
        let hull_clear = grid.hull_clear();
        Analysis { grid, hull_clear }
    })
}

/// Points that must be reachable: every chamber centre and the middle of
/// every passage.
fn checkpoints(t: &TestSector) -> Vec<(&'static str, TrenchPos)> {
    let mut out: Vec<_> = t.chambers.iter().map(|c| (c.name, c.centre)).collect();
    out.extend(t.passages().iter().map(|p| (p.name, p.point(0.5))));
    out.push(("under shelf", t.under_shelf));
    out
}

#[test]
fn wall_ramp_uses_eight_levels_split_at_the_surface() {
    let levels: Vec<u8> = (1..=WALL_LEVELS)
        .map(|k| {
            if k == WALL_LEVELS {
                255
            } else {
                ((k as f32 + 0.5) * 255.0 / WALL_LEVELS as f32).round() as u8
            }
        })
        .collect();
    assert_eq!(&LEVEL_DENSITY[1..], levels.as_slice());
    assert!(LEVEL_DENSITY.windows(2).all(|w| w[0] < w[1]));
    for (k, &d) in LEVEL_DENSITY.iter().enumerate() {
        assert_eq!(
            d >= SOLID_MIN,
            k >= WALL_LEVELS / 2,
            "level {k}: solid from level 4 up"
        );
    }
    assert_eq!(wall_level(0.0), 4);
    assert_eq!(wall_level(-0.01), 3);
    assert_eq!(wall_level(WALL_RAMP_M), 8);
    assert_eq!(wall_level(1e9), 8);
    assert_eq!(wall_level(-0.75 * WALL_RAMP_M - 0.01), 0);
    assert_eq!(wall_level(f32::NAN), 0);
    assert_eq!(wall_cell(MaterialId::Silt, -100.0), Cell::WATER);
    assert!(is_solid(wall_cell(MaterialId::Rock, 0.0)));
    assert!(!is_solid(wall_cell(MaterialId::Rock, -0.01)));
}

#[test]
fn ramp_interpolates_a_sloped_floor_smoothly() {
    // A horizontal floor at depth `f`, sampled on slices 5 m apart and lerped
    // like `SliceSample`, puts the 0.5 crossing within 1 m of the true floor.
    for i in 0..50 {
        let f = 3010.0 + i as f32 * 0.1;
        let (z0, z1) = (3010.0, 3015.0);
        let d0 = LEVEL_DENSITY[wall_level(z0 - f)] as f32 / 255.0;
        let d1 = LEVEL_DENSITY[wall_level(z1 - f)] as f32 / 255.0;
        let t = (0.5 - d0) / (d1 - d0);
        let crossing = z0 + t * (z1 - z0);
        assert!(
            (crossing - f).abs() <= 1.0,
            "floor {f}: crossing {crossing}"
        );
    }
}

#[test]
fn dimensions_and_thermocline() {
    let t = sector();
    let v = &t.volume;
    assert_eq!((v.width(), v.height(), v.slice_count()), (512, 512, 40));
    assert_eq!(v.z_origin(), 3000.0);
    assert_eq!(v.z_bottom(), 3195.0);
    assert_eq!(v.thermoclines(), &[t.thermocline]);
    assert_eq!(t.thermocline.depth_m, 3100.0);
    let db = t.thermocline.transmission_loss_db();
    assert!((13.0..=17.0).contains(&db), "{db} dB");
}

#[test]
fn chambers_differ_in_depth_and_sit_on_both_sides_of_the_thermocline() {
    let t = sector();
    let z = t.thermocline.depth_m;
    let above = t.chambers.iter().filter(|c| c.floor_m < z).count();
    let below = t.chambers.iter().filter(|c| c.ceiling_m > z).count();
    assert_eq!((above, below), (2, 2));
    for (i, a) in t.chambers.iter().enumerate() {
        assert!(a.ceiling_m < a.floor_m, "{}", a.name);
        assert!(!is_solid(cell_at(&t.volume, a.centre)), "{} centre", a.name);
        for b in &t.chambers[i + 1..] {
            assert_ne!(a.centre.z, b.centre.z, "{} and {}", a.name, b.name);
        }
    }
    assert_eq!(t.spawn, t.chambers[0].centre);
}

#[test]
fn spawn_has_room_to_manoeuvre() {
    let t = sector();
    let v = &t.volume;
    let s = slice_of(v, t.spawn.z);
    let c = t.spawn.cell().0;
    // 30 m of open water in every horizontal direction, and a slice of water
    // above and below.
    for (dx, dy) in [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
    ] {
        for r in 0..30 {
            let cell = v.get(c.x + dx * r, c.y + dy * r, s);
            assert!(!is_solid(cell), "solid {r} m along ({dx}, {dy})");
        }
    }
    for ds in [-1, 1] {
        assert!(!is_solid(v.get(c.x, c.y, s + ds)));
    }
    let a = analysis();
    assert!(a.hull_clear[a.grid.index_of(v, t.spawn)]);
}

#[test]
fn every_chamber_is_reachable_by_the_hull() {
    let t = sector();
    let a = analysis();
    let start = a.grid.index_of(&t.volume, t.spawn);
    let seen = a.grid.flood(&a.hull_clear, start, |_, _, _| false);
    for (name, p) in checkpoints(t) {
        assert!(seen[a.grid.index_of(&t.volume, p)], "{name} unreachable");
    }
    let reached = seen.iter().filter(|&&s| s).count();
    let clear = a.hull_clear.iter().filter(|&&s| s).count();
    println!("hull flood fill: {reached} of {clear} hull-clear cells reached");
}

#[test]
fn all_water_is_one_connected_region() {
    let t = sector();
    let a = analysis();
    let water = a.grid.water();
    let start = a.grid.index_of(&t.volume, t.spawn);
    let seen = a.grid.flood(&water, start, |_, _, _| false);
    for (name, p) in checkpoints(t) {
        assert!(seen[a.grid.index_of(&t.volume, p)], "{name} unreachable");
    }
    let sealed: Vec<_> = (0..water.len())
        .filter(|&i| water[i] && !seen[i])
        .take(5)
        .map(|i| a.grid.coords(i))
        .collect();
    assert!(sealed.is_empty(), "sealed water pockets at {sealed:?}");
    let count = water.iter().filter(|&&w| w).count();
    println!(
        "water cells: {count} ({:.1} % of the sector)",
        100.0 * count as f64 / water.len() as f64
    );
}

#[test]
fn chimney_is_at_least_15_m_across_on_every_slice() {
    let t = sector();
    let v = &t.volume;
    let ch = &t.chimney;
    assert_eq!(
        (ch.a.x, ch.a.y),
        (ch.b.x, ch.b.y),
        "the chimney is vertical"
    );
    // The open shaft: from B's floor to C's ceiling.
    let top = t.chambers[ch.from].floor_m;
    let bottom = t.chambers[ch.to].ceiling_m;
    assert!(top < t.thermocline.depth_m && bottom > t.thermocline.depth_m);
    let (s0, s1) = (slice_of(v, top), slice_of(v, bottom));
    assert!(s1 - s0 >= 4, "the shaft spans several slices");
    let axis = ch.a.cell().0;
    for s in s0..=s1 {
        // Every cell within 7.5 m of the axis is water: a 15 m disk fits.
        for dy in -8..=8 {
            for dx in -8..=8 {
                let (cx, cy) = (axis.x + dx, axis.y + dy);
                let centre = Vec2::new(cx as f32 + 0.5, cy as f32 + 0.5);
                if centre.distance(Vec2::new(ch.a.x, ch.a.y)) <= 7.5 {
                    assert!(
                        !is_solid(v.get(cx, cy, s)),
                        "solid at ({cx}, {cy}) slice {s}"
                    );
                }
            }
        }
        // And the measured diameter along x and y.
        for (dx, dy) in [(1, 0), (0, 1)] {
            let run = |sign: i32| {
                (1..100)
                    .find(|&r| is_solid(v.get(axis.x + sign * dx * r, axis.y + sign * dy * r, s)))
                    .expect("the chimney has walls")
            };
            let diameter = run(1) + run(-1) - 1;
            assert!(diameter >= 15, "slice {s}: {diameter} m along ({dx}, {dy})");
        }
    }
}

#[test]
fn the_ring_is_a_loop_with_two_routes_across_the_thermocline() {
    let t = sector();
    let a = analysis();
    let v = &t.volume;
    let start = a.grid.index_of(v, t.spawn);
    // Plug the chimney's shaft between B and C.
    let ch = t.chimney;
    let plug_chimney = move |x: usize, y: usize, s: usize| {
        let z = v.slice_depth(s as u32);
        let r = Vec2::new(x as f32 + 0.5 - ch.a.x, y as f32 + 0.5 - ch.a.y).length();
        r <= ch.radius_m + 5.0 && (3100.0..=3115.0).contains(&z)
    };
    // Plug the middle of the ramp.
    let ramp = t.ramp;
    let (m0, m1) = (to_vec(ramp.point(0.45)), to_vec(ramp.point(0.55)));
    let plug_ramp = move |x: usize, y: usize, s: usize| {
        let p = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, v.slice_depth(s as u32));
        let seg = Shape::Capsule {
            a: m0,
            b: m1,
            r: ramp.radius_m + 5.0,
        };
        seg.sdf(p) <= 0.0
    };
    let reaches = |blocked: &dyn Fn(usize, usize, usize) -> bool| -> [bool; 4] {
        let seen = a.grid.flood(&a.hull_clear, start, blocked);
        t.chambers.map(|c| seen[a.grid.index_of(v, c.centre)])
    };
    assert_eq!(reaches(&plug_chimney), [true; 4], "without the chimney");
    assert_eq!(reaches(&plug_ramp), [true; 4], "without the ramp");
    let both = |x, y, s| plug_chimney(x, y, s) || plug_ramp(x, y, s);
    assert_eq!(
        reaches(&both),
        [true, true, false, false],
        "the chimney and the ramp are the only ways below the thermocline"
    );
}

#[test]
fn shelf_is_rock_with_open_water_above_and_below() {
    let t = sector();
    let v = &t.volume;
    let sh = t.shelf;
    let top = sh.centre.z - sh.half_extents.z;
    let bottom = sh.centre.z + sh.half_extents.z;
    // The free (southern) part of the shelf, clear of B's wall.
    let mut checked = 0;
    for y in (sh.centre.y - sh.half_extents.y + 4.0) as i32..(sh.centre.y - 4.0) as i32 {
        for x in (sh.centre.x - 20.0) as i32..(sh.centre.x + 20.0) as i32 {
            let solid_slices: Vec<i32> = (0..v.slice_count() as i32)
                .filter(|&s| {
                    let z = v.slice_depth(s as u32);
                    z > top && z < bottom
                })
                .collect();
            assert!(!solid_slices.is_empty());
            for &s in &solid_slices {
                let c = v.get(x, y, s);
                assert!(is_solid(c), "shelf cell ({x}, {y}, {s}) is water");
                assert_eq!(c.material_id(), Some(MaterialId::Rock));
            }
            let below = *solid_slices.last().expect("non-empty") + 1;
            // Open water within 15 m (3 slices) under the shelf...
            assert!(
                (below..below + 3).any(|s| !is_solid(v.get(x, y, s))),
                "no water under the shelf at ({x}, {y})"
            );
            // ...and above it, so it is an overhang rather than a ceiling.
            assert!(!is_solid(v.get(x, y, solid_slices[0] - 1)));
            checked += 1;
        }
    }
    assert!(checked > 100);
    // The shelf lies 10–15 m above the under-shelf point (P2-10 ghost slice).
    let gap = t.under_shelf.z - bottom;
    assert!((10.0..=15.0).contains(&gap), "{gap} m");
    assert!(!is_solid(cell_at(v, t.under_shelf)));
    let ghost = TrenchPos::new(t.under_shelf.x, t.under_shelf.y, t.under_shelf.z - 15.0);
    assert!(
        is_solid(cell_at(v, ghost)),
        "the upper ghost slice cuts the shelf"
    );
}

#[test]
fn wreck_is_metal() {
    let t = sector();
    let v = &t.volume;
    let w = t.wreck;
    let (lo, hi) = (
        to_vec(w.centre) - w.half_extents,
        to_vec(w.centre) + w.half_extents,
    );
    let mut metal = 0;
    for s in 0..v.slice_count() as i32 {
        for y in 0..v.height() as i32 {
            for x in 0..v.width() as i32 {
                let c = v.get(x, y, s);
                if c.material_id() != Some(MaterialId::Metal) {
                    continue;
                }
                // Metal only around the wreck (plus the density ramp).
                let p = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, v.slice_depth(s as u32));
                let margin = Vec3::splat(WALL_RAMP_M);
                assert!(
                    p.cmpge(lo - margin).all() && p.cmple(hi + margin).all(),
                    "metal at {p}"
                );
                if is_solid(c) {
                    metal += 1;
                }
            }
        }
    }
    assert!(metal > 300, "{metal} solid metal cells");
    // The hull's axis is solid metal on the slices it crosses.
    for x in [380, 390, 400] {
        for z in [3175.0, 3180.0] {
            let c = cell_at(v, TrenchPos::new(x as f32, 118.0, z));
            assert!(is_solid(c), "({x}, 118, {z})");
            assert_eq!(c.material_id(), Some(MaterialId::Metal), "({x}, 118, {z})");
        }
    }
    // The tower stands out on the slice above.
    let tower = cell_at(v, TrenchPos::new(394.0, 118.0, 3170.0));
    assert_eq!(tower.material_id(), Some(MaterialId::Metal));
    assert!(is_solid(tower));
    // It lies in chamber D.
    let d = &t.chambers[3];
    assert!(w.centre.xy().distance(d.centre.xy()) < d.radius_m);
}

#[test]
fn silt_basins_have_silt_floors() {
    let t = sector();
    let v = &t.volume;
    for (basin, chamber) in t.silt_basins.iter().zip([&t.chambers[2], &t.chambers[3]]) {
        assert_eq!(basin.material, MaterialId::Silt);
        let silt_top = basin.centre.z - basin.half_extents.z;
        assert_eq!(silt_top, chamber.floor_m, "{}", chamber.name);
        let s = (0..v.slice_count())
            .find(|&s| v.slice_depth(s) > silt_top)
            .expect("silt lies inside the sector") as i32;
        let c = chamber.centre.cell().0;
        let r = (chamber.radius_m - 10.0) as i32;
        let mut cells = 0;
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy > r * r {
                    continue;
                }
                let cell = v.get(c.x + dx, c.y + dy, s);
                assert_eq!(
                    cell.material_id(),
                    Some(MaterialId::Silt),
                    "{}",
                    chamber.name
                );
                assert!(is_solid(cell));
                cells += 1;
            }
        }
        assert!(cells > 1000);
        // Water just above the silt.
        assert!(!is_solid(v.get(c.x, c.y, s - 2)));
    }
}

#[test]
fn build_is_deterministic() {
    assert_eq!(test_sector(), *sector());
}

#[test]
fn culling_matches_evaluating_every_primitive() {
    let layout = Layout::new();
    let v = &sector().volume;
    for s in 0..v.slice_count() {
        let z = v.slice_depth(s);
        for y in (0..v.height()).step_by(3) {
            for x in (0..v.width()).step_by(5) {
                let p = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z);
                assert_eq!(
                    v.get(x as i32, y as i32, s as i32),
                    sample(&layout.primitives, p),
                    "cell ({x}, {y}, {s})"
                );
            }
        }
    }
}

#[test]
fn memory_and_build_time() {
    let start = Instant::now();
    let t = test_sector();
    let elapsed = start.elapsed();
    let bytes = t.volume.memory_bytes();
    let stats = t.volume.tile_stats();
    println!(
        "test_sector: built in {elapsed:?}, {:.2} MB, {stats:?}",
        bytes as f64 / 1e6
    );
    assert!(bytes < 4_000_000, "{bytes} bytes");
    // Q14: wall tiles stay in palette tiles, bar a few where two ramps meet.
    assert!(stats.dense_tiles * 20 < stats.palette_tiles, "{stats:?}");
}

/// Writes a montage of every slice to `target/test-sector/slices.ppm` for
/// eyeballing the layout: water black, rock grey, silt brown, metal cyan,
/// brightness by density. Slice 0 is top left, rows of 8, north up.
#[test]
#[ignore = "debug dump; run by hand"]
fn dump_slices_ppm() {
    use std::io::Write;
    let v = &sector().volume;
    let (cols, rows, scale) = (8u32, 5u32, 2u32);
    let tile = v.width() / scale;
    let (iw, ih) = (cols * (tile + 4), rows * (tile + 4));
    let mut img = vec![40u8; (iw * ih * 3) as usize];
    for s in 0..v.slice_count() {
        let (ox, oy) = ((s % cols) * (tile + 4), (s / cols) * (tile + 4));
        for py in 0..tile {
            for px in 0..tile {
                let c = v.get(
                    (px * scale) as i32,
                    (v.height() - 1 - py * scale) as i32,
                    s as i32,
                );
                let k = u16::from(c.density);
                let rgb: [u16; 3] = match c.material_id() {
                    _ if c.density == 0 => [0, 0, 0],
                    Some(MaterialId::Silt) => [k, k * 3 / 4, k / 2],
                    Some(MaterialId::Metal) => [k / 4, k, k],
                    _ => [k * 3 / 5, k * 3 / 5, k * 3 / 5],
                };
                let i = (((oy + py) * iw + ox + px) * 3) as usize;
                for (o, ch) in img[i..i + 3].iter_mut().zip(rgb) {
                    *o = ch.min(255) as u8;
                }
            }
        }
    }
    let dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
        .join("test-sector");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("slices.ppm");
    let mut f = std::fs::File::create(&path).unwrap();
    write!(f, "P6\n{iw} {ih}\n255\n").unwrap();
    f.write_all(&img).unwrap();
    println!("wrote {}", path.display());
}

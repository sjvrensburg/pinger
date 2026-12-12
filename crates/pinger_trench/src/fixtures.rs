//! Hand-built trench sectors for tests, bots and scripted scenarios (P2-04).
//!
//! [`test_sector`] is the phase-2 regression fixture. It stays the regression
//! fixture after procgen exists, so its layout must not change casually: tests,
//! the `waypoint_pilot` briefing (P2-16) and phase-3 scenarios refer to its
//! landmarks through [`TestSector`].
//!
//! # Layout
//!
//! 512 x 512 cells (x east, y north, 1 m each) and 40 slices from 3000 m to
//! 3195 m. The sector is solid rock with four chambers carved out of it,
//! joined in a ring. Depths are metres, positive down; the thermocline is at
//! 3100 m.
//!
//! | Landmark | Where (x, y) | Open water | Notes |
//! |---|---|---|---|
//! | A *Antechamber* | (110, 256), r 45 | 3020–3060 | spawn at its centre, 3040 m |
//! | B *Shelf gallery* | (300, 370), r 55 | 3045–3095 | rock shelf 3058–3068 on the north side |
//! | C *Silt basin* | (320, 310), r 50 | 3120–3152 | silt floor 3152–3160, under B |
//! | D *Wreck hall* | (390, 130), r 50 | 3145–3185 | silt floor, metal wreck at 3166–3184 |
//!
//! Passages (capsules, so 18–20 m wide):
//!
//! * `tunnel_ab`: A to B, rising gently (3045 to 3072 m).
//! * `chimney`: B's floor straight down to C's ceiling at (310, 335), 20 m
//!   across, open 3095–3120 m: it crosses the thermocline.
//! * `tunnel_cd`: C to D, sloping down (3140 to 3165 m).
//! * `ramp`: D back up to A, a long 25-degree incline (3166 to 3048 m) that
//!   also crosses the thermocline.
//!
//! The ring A-B-C-D-A is the loop: A and C are joined by two distinct routes
//! (through B and the chimney, or through the ramp and D). A tour of all four
//! chambers, across the thermocline and back, never retraces a passage.
//!
//! The overhang shelf is a 10 m slab of rock jutting about 35 m from B's north
//! wall, with open water above (3045–3058 m) and below (3068–3095 m). A sub
//! under it at 3080 m sees the shelf in its upper ghost slice (z − 15 m,
//! P2-10) and has 12 m of rise before hitting it (P2-11).
//!
//! # Density ramp
//!
//! Each cell holds the quantised signed distance to the nearest surface
//! (see [`wall_level`]): fully solid [`WALL_RAMP_M`] inside a wall, open water
//! from 0.75 x [`WALL_RAMP_M`] outside it, with [`WALL_LEVELS`] non-zero
//! steps in between (open question Q14, so wall tiles stay in palette tiles).
//! The ramp is wider than the 5 m slice spacing, so interpolating density
//! between two slices (`SliceSample`) moves a sloped floor or ceiling smoothly
//! with depth instead of in 5 m jumps.
//!
//! # Construction
//!
//! The world is a set of signed-distance primitives: water carved by chambers
//! and passages (a hard union), then solid shelf, silt slabs and wreck added on
//! top. Each cell takes the material that is deepest at its centre. Rasterising
//! visits only tiles near a carved primitive (an exact cull, since the
//! distance functions are 1-Lipschitz) and then [`compacts`] the volume.
//!
//! [`compacts`]: TrenchSectorVolume::compact

use std::sync::OnceLock;

use glam::{IVec3, Vec2, Vec3};
use pinger_core::{Cell, MaterialId, TrenchPos};

use crate::{TILE_CELLS, TILE_SIZE, Thermocline, TrenchSectorVolume};

/// Width and height of [`test_sector`], cells (1 m each).
pub const TEST_SECTOR_CELLS: u32 = 512;

/// Number of slices in [`test_sector`] (5 m apart).
pub const TEST_SECTOR_SLICES: u32 = 40;

/// Depth of slice 0 of [`test_sector`], metres.
pub const TEST_SECTOR_Z_ORIGIN: f32 = 3000.0;

/// Depth of the one thermocline in [`test_sector`], metres.
pub const TEST_SECTOR_THERMOCLINE_M: f32 = 3100.0;

/// Fraction of acoustic energy lost crossing the thermocline of
/// [`test_sector`] (GDD range 0.95–0.98; about 13 dB).
pub const TEST_SECTOR_THERMOCLINE_LOSS: f32 = 0.95;

/// Half-width of the wall density ramp, metres: a cell this far inside a wall
/// is fully solid (see [`wall_level`]).
pub const WALL_RAMP_M: f32 = 6.0;

/// Non-zero density levels a wall ramp uses, per material (open question Q14).
pub const WALL_LEVELS: usize = 8;

/// Stored density for each ramp level. Level `k` in `1..8` covers the signed
/// distances whose ramp value `4 + 4 d / WALL_RAMP_M` lies in `[k, k + 1)`
/// and stores the middle of that range, `(k + 0.5) / 8`, so interpolated
/// density crosses 0.5 at the true surface. Level 8 is fully solid.
const LEVEL_DENSITY: [u8; WALL_LEVELS + 1] = [0, 48, 80, 112, 143, 175, 207, 239, 255];

/// Ramp level (`0..=WALL_LEVELS`) of a point `depth_m` metres inside solid
/// (negative: in water). Level 0 is open water; levels 4 and up read as solid
/// (density ≥ [`SOLID_DENSITY_THRESHOLD`]), so the solid surface is exactly
/// `depth_m = 0`.
///
/// [`SOLID_DENSITY_THRESHOLD`]: pinger_core::units::SOLID_DENSITY_THRESHOLD
pub fn wall_level(depth_m: f32) -> usize {
    let half = (WALL_LEVELS / 2) as f32;
    let u = half + half * depth_m / WALL_RAMP_M;
    // `as` saturates, and maps NaN to 0 (water).
    (u.floor().max(0.0) as usize).min(WALL_LEVELS)
}

/// The cell for a point `depth_m` metres inside `material` (negative: in
/// water), quantised by [`wall_level`]. Level 0 is always [`Cell::WATER`].
pub fn wall_cell(material: MaterialId, depth_m: f32) -> Cell {
    match wall_level(depth_m) {
        0 => Cell::WATER,
        k => Cell {
            material: material as u8,
            density: LEVEL_DENSITY[k],
        },
    }
}

/// A chamber of a hand-built sector: a vertical cylinder of open water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chamber {
    /// Short name for logs and briefings.
    pub name: &'static str,
    /// A point in open water in the middle of the chamber, on a slice depth.
    pub centre: TrenchPos,
    /// Horizontal radius, metres (the walls are rounded near floor and ceiling).
    pub radius_m: f32,
    /// Depth of the ceiling, metres.
    pub ceiling_m: f32,
    /// Depth of the floor (top of the silt where there is silt), metres.
    pub floor_m: f32,
}

/// A passage between two chambers: a capsule of open water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Passage {
    /// Short name for logs and briefings.
    pub name: &'static str,
    /// Index into [`TestSector::chambers`] of the chamber at `a`.
    pub from: usize,
    /// Index into [`TestSector::chambers`] of the chamber at `b`.
    pub to: usize,
    /// Centreline end inside chamber `from`.
    pub a: TrenchPos,
    /// Centreline end inside chamber `to`.
    pub b: TrenchPos,
    /// Radius, metres.
    pub radius_m: f32,
}

impl Passage {
    /// The centreline point at `t` (0 at `a`, 1 at `b`).
    pub fn point(&self, t: f32) -> TrenchPos {
        from_vec(to_vec(self.a).lerp(to_vec(self.b), t))
    }
}

/// A solid feature of a hand-built sector, with its axis-aligned bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feature {
    /// Short name for logs and briefings.
    pub name: &'static str,
    /// Centre of the bounding box.
    pub centre: TrenchPos,
    /// Half extents of the bounding box (x, y, depth), metres.
    pub half_extents: Vec3,
    /// What it is made of.
    pub material: MaterialId,
}

/// The phase-2 test sector and its named landmarks. See the
/// [module docs](self) for the layout.
#[derive(Debug, Clone, PartialEq)]
pub struct TestSector {
    /// The rasterised, compacted sector.
    pub volume: TrenchSectorVolume,
    /// Where the sub starts: the centre of chamber A, with room to manoeuvre.
    pub spawn: TrenchPos,
    /// A, B, C, D in tour order: two above the thermocline, two below.
    pub chambers: [Chamber; 4],
    /// A to B.
    pub tunnel_ab: Passage,
    /// B straight down to C, across the thermocline.
    pub chimney: Passage,
    /// C to D.
    pub tunnel_cd: Passage,
    /// D back up to A, across the thermocline.
    pub ramp: Passage,
    /// The rock overhang in chamber B.
    pub shelf: Feature,
    /// Open water 12 m below the shelf.
    pub under_shelf: TrenchPos,
    /// The metal wreck on the floor of chamber D.
    pub wreck: Feature,
    /// Silt floors of chambers C and D (the boxes cover the silt slabs).
    pub silt_basins: [Feature; 2],
    /// The thermocline (also stored on the volume).
    pub thermocline: Thermocline,
}

impl TestSector {
    /// All passages: `tunnel_ab`, `chimney`, `tunnel_cd`, `ramp`.
    pub fn passages(&self) -> [&Passage; 4] {
        [&self.tunnel_ab, &self.chimney, &self.tunnel_cd, &self.ramp]
    }
}

/// Build the phase-2 test sector. Deterministic; takes about 30 ms in a dev
/// (opt-level 1) build. Tests that only read it should use
/// [`shared_test_sector`].
pub fn test_sector() -> TestSector {
    let layout = Layout::new();
    let mut volume = TrenchSectorVolume::solid(
        TEST_SECTOR_CELLS,
        TEST_SECTOR_CELLS,
        TEST_SECTOR_SLICES,
        TEST_SECTOR_Z_ORIGIN,
    );
    rasterise(&mut volume, &layout.primitives);
    volume.add_thermocline(layout.sector.thermocline);
    volume.compact();
    TestSector {
        volume,
        ..layout.sector
    }
}

/// A process-wide [`test_sector`], built on first use.
pub fn shared_test_sector() -> &'static TestSector {
    static SECTOR: OnceLock<TestSector> = OnceLock::new();
    SECTOR.get_or_init(test_sector)
}

// --- Layout ---------------------------------------------------------------

/// Rounding of chamber rims (where walls meet floor and ceiling), metres.
const CHAMBER_ROUNDING_M: f32 = 6.0;
/// Half-thickness of a silt slab, metres. Solid primitives must stay thinner
/// than `2 * CULL_MARGIN_M` (see [`rasterise`]).
const SILT_HALF_M: f32 = 6.0;
/// How far a silt slab reaches past its chamber wall, metres.
const SILT_OVERHANG_M: f32 = 2.0;

struct ChamberSpec {
    name: &'static str,
    centre: Vec2,
    radius: f32,
    ceiling: f32,
    /// Depth of the carved rock floor.
    floor: f32,
    /// Depth of the silt surface, if the chamber is a silt basin.
    silt_top: Option<f32>,
}

const CHAMBERS: [ChamberSpec; 4] = [
    ChamberSpec {
        name: "A antechamber",
        centre: Vec2::new(110.0, 256.0),
        radius: 45.0,
        ceiling: 3020.0,
        floor: 3060.0,
        silt_top: None,
    },
    ChamberSpec {
        name: "B shelf gallery",
        centre: Vec2::new(300.0, 370.0),
        radius: 55.0,
        ceiling: 3045.0,
        floor: 3095.0,
        silt_top: None,
    },
    ChamberSpec {
        name: "C silt basin",
        centre: Vec2::new(320.0, 310.0),
        radius: 50.0,
        ceiling: 3120.0,
        floor: 3160.0,
        silt_top: Some(3152.0),
    },
    ChamberSpec {
        name: "D wreck hall",
        centre: Vec2::new(390.0, 130.0),
        radius: 50.0,
        ceiling: 3145.0,
        floor: 3190.0,
        silt_top: Some(3185.0),
    },
];

const fn passage(
    name: &'static str,
    from: usize,
    to: usize,
    a: [f32; 3],
    b: [f32; 3],
    radius_m: f32,
) -> Passage {
    Passage {
        name,
        from,
        to,
        a: TrenchPos::new(a[0], a[1], a[2]),
        b: TrenchPos::new(b[0], b[1], b[2]),
        radius_m,
    }
}

const TUNNEL_AB: Passage = passage(
    "tunnel A-B",
    0,
    1,
    [130.0, 270.0, 3045.0],
    [280.0, 355.0, 3072.0],
    9.0,
);
const CHIMNEY: Passage = passage(
    "chimney B-C",
    1,
    2,
    [310.0, 335.0, 3085.0],
    [310.0, 335.0, 3130.0],
    10.0,
);
const TUNNEL_CD: Passage = passage(
    "tunnel C-D",
    2,
    3,
    [325.0, 290.0, 3140.0],
    [385.0, 150.0, 3165.0],
    9.0,
);
const RAMP: Passage = passage(
    "ramp D-A",
    3,
    0,
    [365.0, 138.0, 3166.0],
    [135.0, 240.0, 3048.0],
    9.0,
);

/// The shelf: a rounded box anchored in chamber B's north wall.
const SHELF_CENTRE: Vec3 = Vec3::new(300.0, 410.0, 3063.0);
const SHELF_HALF: Vec3 = Vec3::new(40.0, 22.0, 5.0);
const SHELF_ROUNDING_M: f32 = 2.0;
const UNDER_SHELF: TrenchPos = TrenchPos::new(300.0, 398.0, 3080.0);

/// The wreck: a hull (capsule along x) with a conning tower, on D's silt.
const WRECK_HULL_A: Vec3 = Vec3::new(376.0, 118.0, 3178.0);
const WRECK_HULL_B: Vec3 = Vec3::new(404.0, 118.0, 3178.0);
const WRECK_HULL_R: f32 = 5.5;
const WRECK_TOWER_CENTRE: Vec3 = Vec3::new(394.0, 118.0, 3170.0);
const WRECK_TOWER_HALF: Vec3 = Vec3::new(3.0, 2.5, 4.0);

/// Signed-distance primitives (negative inside).
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// Segment `a`–`b` swept by radius `r`.
    Capsule { a: Vec3, b: Vec3, r: f32 },
    /// Vertical cylinder with rims rounded by `rounding`.
    Cylinder {
        centre: Vec3,
        radius: f32,
        half_height: f32,
        rounding: f32,
    },
    /// Axis-aligned box with edges rounded by `rounding`.
    RoundedBox {
        centre: Vec3,
        half: Vec3,
        rounding: f32,
    },
}

impl Shape {
    /// Exact Euclidean signed distance (so 1-Lipschitz), metres.
    fn sdf(&self, p: Vec3) -> f32 {
        match *self {
            Shape::Capsule { a, b, r } => {
                let pa = p - a;
                let ab = b - a;
                let h = (pa.dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
                (pa - ab * h).length() - r
            }
            Shape::Cylinder {
                centre,
                radius,
                half_height,
                rounding,
            } => {
                let q = p - centre;
                let d = Vec2::new(
                    q.truncate().length() - radius + rounding,
                    q.z.abs() - half_height + rounding,
                );
                d.max_element().min(0.0) + d.max(Vec2::ZERO).length() - rounding
            }
            Shape::RoundedBox {
                centre,
                half,
                rounding,
            } => {
                let q = (p - centre).abs() - half + Vec3::splat(rounding);
                q.max(Vec3::ZERO).length() + q.max_element().min(0.0) - rounding
            }
        }
    }
}

/// What a primitive contributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fill {
    /// Carves open water out of the rock.
    Water,
    /// Adds solid material, even inside carved water.
    Solid(MaterialId),
}

#[derive(Debug, Clone, Copy)]
struct Primitive {
    shape: Shape,
    fill: Fill,
}

/// The primitives plus the landmark metadata derived from the same numbers.
struct Layout {
    primitives: Vec<Primitive>,
    /// Everything but the volume, which is still empty.
    sector: TestSector,
}

impl Layout {
    fn new() -> Self {
        let mut primitives = Vec::new();
        let mut silt_basins = Vec::new();
        let chambers = CHAMBERS.map(|c| {
            let mid = (c.ceiling + c.floor) * 0.5;
            primitives.push(Primitive {
                shape: Shape::Cylinder {
                    centre: c.centre.extend(mid),
                    radius: c.radius,
                    half_height: (c.floor - c.ceiling) * 0.5,
                    rounding: CHAMBER_ROUNDING_M,
                },
                fill: Fill::Water,
            });
            let floor_m = c.silt_top.unwrap_or(c.floor);
            // Landmark centre: the slice depth nearest the middle of the open water.
            let open_mid = (c.ceiling + floor_m) * 0.5;
            let slice = ((open_mid - TEST_SECTOR_Z_ORIGIN) / 5.0).round();
            Chamber {
                name: c.name,
                centre: TrenchPos::new(c.centre.x, c.centre.y, TEST_SECTOR_Z_ORIGIN + slice * 5.0),
                radius_m: c.radius,
                ceiling_m: c.ceiling,
                floor_m,
            }
        });
        for p in [TUNNEL_AB, CHIMNEY, TUNNEL_CD, RAMP] {
            primitives.push(Primitive {
                shape: Shape::Capsule {
                    a: to_vec(p.a),
                    b: to_vec(p.b),
                    r: p.radius_m,
                },
                fill: Fill::Water,
            });
        }
        for c in &CHAMBERS {
            let Some(top) = c.silt_top else { continue };
            let centre = c.centre.extend(top + SILT_HALF_M);
            let radius = c.radius + SILT_OVERHANG_M;
            primitives.push(Primitive {
                shape: Shape::Cylinder {
                    centre,
                    radius,
                    half_height: SILT_HALF_M,
                    rounding: 1.0,
                },
                fill: Fill::Solid(MaterialId::Silt),
            });
            silt_basins.push(Feature {
                name: c.name,
                centre: from_vec(centre),
                half_extents: Vec3::new(radius, radius, SILT_HALF_M),
                material: MaterialId::Silt,
            });
        }
        primitives.push(Primitive {
            shape: Shape::RoundedBox {
                centre: SHELF_CENTRE,
                half: SHELF_HALF,
                rounding: SHELF_ROUNDING_M,
            },
            fill: Fill::Solid(MaterialId::Rock),
        });
        primitives.push(Primitive {
            shape: Shape::Capsule {
                a: WRECK_HULL_A,
                b: WRECK_HULL_B,
                r: WRECK_HULL_R,
            },
            fill: Fill::Solid(MaterialId::Metal),
        });
        primitives.push(Primitive {
            shape: Shape::RoundedBox {
                centre: WRECK_TOWER_CENTRE,
                half: WRECK_TOWER_HALF,
                rounding: 1.0,
            },
            fill: Fill::Solid(MaterialId::Metal),
        });

        let hull = Vec3::splat(WRECK_HULL_R);
        let wreck_min = (WRECK_HULL_A - hull)
            .min(WRECK_HULL_B - hull)
            .min(WRECK_TOWER_CENTRE - WRECK_TOWER_HALF);
        let wreck_max = (WRECK_HULL_A + hull)
            .max(WRECK_HULL_B + hull)
            .max(WRECK_TOWER_CENTRE + WRECK_TOWER_HALF);
        let silt_basins: [Feature; 2] = silt_basins
            .try_into()
            .expect("the layout has exactly two silt basins");

        let sector = TestSector {
            volume: TrenchSectorVolume::solid(1, 1, 1, TEST_SECTOR_Z_ORIGIN),
            spawn: chambers[0].centre,
            chambers,
            tunnel_ab: TUNNEL_AB,
            chimney: CHIMNEY,
            tunnel_cd: TUNNEL_CD,
            ramp: RAMP,
            shelf: Feature {
                name: "overhang shelf",
                centre: from_vec(SHELF_CENTRE),
                half_extents: SHELF_HALF,
                material: MaterialId::Rock,
            },
            under_shelf: UNDER_SHELF,
            wreck: Feature {
                name: "wreck",
                centre: from_vec((wreck_min + wreck_max) * 0.5),
                half_extents: (wreck_max - wreck_min) * 0.5,
                material: MaterialId::Metal,
            },
            silt_basins,
            thermocline: Thermocline {
                depth_m: TEST_SECTOR_THERMOCLINE_M,
                energy_loss: TEST_SECTOR_THERMOCLINE_LOSS,
            },
        };
        Self { primitives, sector }
    }
}

fn to_vec(p: TrenchPos) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn from_vec(v: Vec3) -> TrenchPos {
    TrenchPos::new(v.x, v.y, v.z)
}

// --- Rasterising ----------------------------------------------------------

/// A primitive whose signed distance is at least this large at a cell cannot
/// change that cell, so tiles farther than this (plus their half-diagonal)
/// from a primitive skip it:
///
/// * a skipped water primitive is at least [`WALL_RAMP_M`] away, where rock
///   is fully solid anyway, and deeper than any solid primitive reaches (they
///   are at most [`SILT_HALF_M`] thick inside), so it cannot change the
///   material either;
/// * a skipped solid primitive is at least [`WALL_RAMP_M`] outside its
///   surface, where it could only win in open water, which stays water.
const CULL_MARGIN_M: f32 = WALL_RAMP_M + 1.0;

/// The cell at `p` given the primitives that can affect it.
fn sample<'a>(primitives: impl IntoIterator<Item = &'a Primitive>, p: Vec3) -> Cell {
    // Rock is everything not carved: its depth is the distance to the water.
    let mut material = MaterialId::Rock;
    let mut depth = f32::INFINITY;
    let mut solid: Option<(MaterialId, f32)> = None;
    for prim in primitives {
        let d = prim.shape.sdf(p);
        match prim.fill {
            Fill::Water => depth = depth.min(d),
            Fill::Solid(m) => {
                if solid.is_none_or(|(_, best)| -d > best) {
                    solid = Some((m, -d));
                }
            }
        }
    }
    if let Some((m, d)) = solid
        && d > depth
    {
        material = m;
        depth = d;
    }
    wall_cell(material, depth)
}

/// Rasterise `primitives` into a solid-rock `volume`, tile by tile, at each
/// cell centre on each slice depth.
fn rasterise(volume: &mut TrenchSectorVolume, primitives: &[Primitive]) {
    let mut near: Vec<&Primitive> = Vec::with_capacity(primitives.len());
    let mut buf = [TrenchSectorVolume::OUTSIDE; TILE_CELLS];
    for s in 0..volume.slice_count() {
        let z = volume.slice_depth(s);
        for y0 in (0..volume.height()).step_by(TILE_SIZE as usize) {
            for x0 in (0..volume.width()).step_by(TILE_SIZE as usize) {
                let w = (volume.width() - x0).min(TILE_SIZE);
                let h = (volume.height() - y0).min(TILE_SIZE);
                let centre = Vec3::new(x0 as f32 + w as f32 * 0.5, y0 as f32 + h as f32 * 0.5, z);
                let reach = CULL_MARGIN_M + 0.5 * (w as f32).hypot(h as f32);
                near.clear();
                near.extend(primitives.iter().filter(|p| p.shape.sdf(centre) < reach));
                if !near.iter().any(|p| p.fill == Fill::Water) {
                    continue; // all solid rock, which the volume already is
                }
                for ly in 0..h {
                    for lx in 0..w {
                        let p = Vec3::new((x0 + lx) as f32 + 0.5, (y0 + ly) as f32 + 0.5, z);
                        buf[(ly * w + lx) as usize] = sample(near.iter().copied(), p);
                    }
                }
                write_tile(volume, &buf[..(w * h) as usize], x0, y0, w, s);
            }
        }
    }
}

/// Write a `w`-wide block of cells at (`x0`, `y0`) on `slice`, in as few
/// `fill_box` calls as its runs allow. Solid rock is skipped: the volume
/// starts as rock.
fn write_tile(
    volume: &mut TrenchSectorVolume,
    cells: &[Cell],
    x0: u32,
    y0: u32,
    w: u32,
    slice: u32,
) {
    let rock = TrenchSectorVolume::OUTSIDE;
    let (x0, y0, w, s) = (x0 as i32, y0 as i32, w as i32, slice as i32);
    let h = cells.len() as i32 / w;
    let first = cells[0];
    if cells.iter().all(|&c| c == first) {
        if first != rock {
            volume.fill_box(
                IVec3::new(x0, y0, s),
                IVec3::new(x0 + w, y0 + h, s + 1),
                first,
            );
        }
        return;
    }
    for (ly, row) in cells.chunks_exact(w as usize).enumerate() {
        let y = y0 + ly as i32;
        let mut start = 0;
        while start < row.len() {
            let c = row[start];
            let end = row[start..]
                .iter()
                .position(|&o| o != c)
                .map_or(row.len(), |n| start + n);
            if c != rock {
                volume.fill_box(
                    IVec3::new(x0 + start as i32, y, s),
                    IVec3::new(x0 + end as i32, y + 1, s + 1),
                    c,
                );
            }
            start = end;
        }
    }
}

#[cfg(test)]
mod tests;

//! The hand-built test cavern (P1-08a), shared by CPU tests, the GPU parity
//! test (P1-09) and the sandbox scene (P1-08b).
//!
//! # Layout
//!
//! World cells `(0, 0)..(512, 512)` (1 cell = 1 m, `x` east, `y` north). All
//! carved features stay inside `32..480` on both axes, so a 512-cell window at
//! the origin keeps them out of its 24-cell sponge. Everything else, and every
//! cell outside the 512² square, is solid rock, so scrolling a window past the
//! edge stays well defined.
//!
//! * **West chamber** around [`TestCavern::WEST_CHAMBER`], with the sub start
//!   ([`TestCavern::START`]) and a solid **metal wreck** ([`TestCavern::WRECK`]).
//! * **Passage**, 24 cells wide (4 Tick wavelengths, 2 survey ping wavelengths),
//!   joining it to the **east chamber** ([`TestCavern::EAST_CHAMBER`]). The
//!   passage is the only water connection between the chambers.
//! * The east chamber holds a **rock pillar** in front of the passage mouth,
//!   a **vent** chimney ([`TestCavern::VENT`], solid `MaterialId::Vent`) and a
//!   **silt** bank on its south wall ([`TestCavern::SILT_PATCH`]).
//! * A **fissure** ([`TestCavern::FISSURE_PATH`]), about
//!   [`TestCavern::FISSURE_WIDTH_CELLS`] wide (2 Tick wavelengths, 1 survey ping
//!   wavelength), zig-zags north from the west chamber to a small pocket
//!   ([`TestCavern::FISSURE_POCKET`]). It is Tick territory.
//!
//! Chamber walls are roughened by smooth value noise (16-cell lattice, ±5
//! cells) hashed from the coordinates with [`StableHasher`], so the walls are
//! irregular at the scale of a wavelength but never single-cell speckle.
//! Everything is plain integer and `f32` arithmetic (no trigonometry, no RNG),
//! so the map is identical on every platform.

use pinger_core::{Cell, CellCoord, MaterialId, StableHasher};

/// Named landmarks of [`test_cavern`], in world cells. Use them to aim pings
/// and place the sub in tests and the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestCavern;

impl TestCavern {
    /// Side of the cavern square in cells; cells outside `0..SIZE` are rock.
    pub const SIZE: i32 = 512;
    /// Window origin that puts the whole cavern in a `SIZE`-cell window.
    pub const WINDOW_ORIGIN: CellCoord = CellCoord::new(0, 0);
    /// Suggested sub start: open water in the west chamber.
    pub const START: CellCoord = CellCoord::new(152, 220);
    /// Centre of the west chamber.
    pub const WEST_CHAMBER: CellCoord = CellCoord::new(WEST_CENTRE.0, WEST_CENTRE.1);
    /// Centre of the east chamber.
    pub const EAST_CHAMBER: CellCoord = CellCoord::new(EAST_CENTRE.0, EAST_CENTRE.1);
    /// Middle of the passage between the chambers.
    pub const PASSAGE: CellCoord = CellCoord::new(PASSAGE_PATH[1].0, PASSAGE_PATH[1].1);
    /// Width of the passage in cells.
    pub const PASSAGE_WIDTH_CELLS: f32 = 2.0 * PASSAGE_HALF_WIDTH;
    /// Centreline vertices of the fissure, from its mouth in the west chamber
    /// to the pocket. Every vertex is water.
    pub const FISSURE_PATH: [CellCoord; 4] = [
        CellCoord::new(FISSURE_LINE[0].0, FISSURE_LINE[0].1),
        CellCoord::new(FISSURE_LINE[1].0, FISSURE_LINE[1].1),
        CellCoord::new(FISSURE_LINE[2].0, FISSURE_LINE[2].1),
        CellCoord::new(FISSURE_LINE[3].0, FISSURE_LINE[3].1),
    ];
    /// Nominal fissure width in cells (water across the crack, measured
    /// perpendicular to the centreline).
    pub const FISSURE_WIDTH_CELLS: f32 = 2.0 * FISSURE_HALF_WIDTH;
    /// Centre of the small pocket at the far end of the fissure.
    pub const FISSURE_POCKET: CellCoord = CellCoord::new(POCKET_CENTRE.0, POCKET_CENTRE.1);
    /// Centre of the metal wreck (a solid hull in the west chamber).
    pub const WRECK: CellCoord = CellCoord::new(WRECK_CENTRE.0, WRECK_CENTRE.1);
    /// Centre of the vent chimney (solid `MaterialId::Vent`) in the east chamber.
    pub const VENT: CellCoord = CellCoord::new(VENT_CENTRE.0, VENT_CENTRE.1);
    /// Centre of the silt bank on the east chamber's south wall.
    pub const SILT_PATCH: CellCoord = CellCoord::new(SILT_MOUND.0, SILT_MOUND.1 + 20);
    /// Centre of the rock pillar facing the passage mouth in the east chamber.
    pub const PILLAR: CellCoord = CellCoord::new(PILLAR_CENTRE.0, PILLAR_CENTRE.1);
}

// Geometry, world cells. Points are (x, y) integer cell coordinates; shapes
// test the cell centre (x + 0.5, y + 0.5).
const WEST_CENTRE: (i32, i32) = (128, 208);
const WEST_RADII: (f32, f32) = (84.0, 100.0);
const EAST_CENTRE: (i32, i32) = (384, 216);
const EAST_RADII: (f32, f32) = (84.0, 100.0);
/// Amplitude of the chamber wall roughness, in cells.
const ROUGHNESS_CELLS: f32 = 5.0;
/// Value-noise lattice spacing, in cells.
const NOISE_LATTICE: i32 = 16;

const PASSAGE_PATH: [(i32, i32); 3] = [(200, 208), (256, 222), (312, 214)];
const PASSAGE_HALF_WIDTH: f32 = 12.0;

const FISSURE_LINE: [(i32, i32); 4] = [(112, 296), (100, 344), (140, 388), (112, 432)];
const FISSURE_HALF_WIDTH: f32 = 6.0;
const POCKET_CENTRE: (i32, i32) = (118, 446);
const POCKET_RADIUS: f32 = 16.0;

const WRECK_CENTRE: (i32, i32) = (104, 168);
/// Hull axis, a unit vector (3-4-5 triangle, about 37 degrees north of east).
const WRECK_AXIS: (f32, f32) = (0.8, 0.6);
/// Half length along the axis and half beam across it, in cells.
const WRECK_HALF: (f32, f32) = (22.0, 6.0);

const VENT_CENTRE: (i32, i32) = (420, 260);
const VENT_RADIUS: f32 = 8.0;

const PILLAR_CENTRE: (i32, i32) = (352, 236);
const PILLAR_RADIUS: f32 = 10.0;

/// Solid silt mound protruding from the east chamber's south wall. Centred on
/// the wall line so it meets the wall steeply: a grazing join would leave a
/// cusp of water cells that touch the chamber only diagonally.
const SILT_MOUND: (i32, i32) = (392, 116);
const SILT_MOUND_RADIUS: f32 = 40.0;
/// Rock inside this ellipse becomes silt, so the wall face around the mound is silt too.
const SILT_ZONE: (i32, i32) = (392, 124);
const SILT_ZONE_RADII: (f32, f32) = (72.0, 44.0);

/// The test cavern as a world function (see the [module docs](self)).
///
/// Deterministic and allocation-free; pass it to
/// [`WaveGrid::with_world`](crate::fdtd::WaveGrid::with_world),
/// [`fill`](crate::fdtd::WaveGrid::fill) or
/// [`scroll_to`](crate::fdtd::WaveGrid::scroll_to). Landmarks are on [`TestCavern`].
pub fn test_cavern() -> impl Fn(CellCoord) -> Cell {
    cavern_cell
}

fn cavern_cell(c: CellCoord) -> Cell {
    let (x, y) = (c.0.x, c.0.y);
    if !(0..TestCavern::SIZE).contains(&x) || !(0..TestCavern::SIZE).contains(&y) {
        return Cell::solid(MaterialId::Rock);
    }
    let p = (x as f32 + 0.5, y as f32 + 0.5);

    // Solid features placed inside the water.
    if in_wreck(p) {
        return Cell::solid(MaterialId::Metal);
    }
    if in_disc(p, VENT_CENTRE, VENT_RADIUS) {
        return Cell::solid(MaterialId::Vent);
    }
    if in_disc(p, SILT_MOUND, SILT_MOUND_RADIUS) {
        return Cell::solid(MaterialId::Silt);
    }
    if in_disc(p, PILLAR_CENTRE, PILLAR_RADIUS) {
        return Cell::solid(MaterialId::Rock);
    }

    if is_carved(c, p) {
        Cell::WATER
    } else if in_ellipse(p, SILT_ZONE, SILT_ZONE_RADII) {
        Cell::solid(MaterialId::Silt)
    } else {
        Cell::solid(MaterialId::Rock)
    }
}

/// Whether the cell is open water before the solid features are placed.
fn is_carved(c: CellCoord, p: (f32, f32)) -> bool {
    in_polyline(p, &PASSAGE_PATH, PASSAGE_HALF_WIDTH)
        || in_polyline(p, &FISSURE_LINE, FISSURE_HALF_WIDTH)
        || in_disc(p, POCKET_CENTRE, POCKET_RADIUS)
        || in_rough_chamber(c, p, WEST_CENTRE, WEST_RADII)
        || in_rough_chamber(c, p, EAST_CENTRE, EAST_RADII)
}

fn in_rough_chamber(c: CellCoord, p: (f32, f32), centre: (i32, i32), radii: (f32, f32)) -> bool {
    let dx = (p.0 - centre.0 as f32) / radii.0;
    let dy = (p.1 - centre.1 as f32) / radii.1;
    let r = (dx * dx + dy * dy).sqrt();
    // Signed distance outside the ellipse, roughly in cells.
    let outside = (r - 1.0) * radii.0.min(radii.1);
    outside < ROUGHNESS_CELLS * value_noise(c)
}

fn in_ellipse(p: (f32, f32), centre: (i32, i32), radii: (f32, f32)) -> bool {
    let dx = (p.0 - centre.0 as f32) / radii.0;
    let dy = (p.1 - centre.1 as f32) / radii.1;
    dx * dx + dy * dy < 1.0
}

fn in_disc(p: (f32, f32), centre: (i32, i32), radius: f32) -> bool {
    let dx = p.0 - centre.0 as f32;
    let dy = p.1 - centre.1 as f32;
    dx * dx + dy * dy < radius * radius
}

fn in_wreck(p: (f32, f32)) -> bool {
    let dx = p.0 - WRECK_CENTRE.0 as f32;
    let dy = p.1 - WRECK_CENTRE.1 as f32;
    let along = dx * WRECK_AXIS.0 + dy * WRECK_AXIS.1;
    let across = dy * WRECK_AXIS.0 - dx * WRECK_AXIS.1;
    along.abs() < WRECK_HALF.0 && across.abs() < WRECK_HALF.1
}

/// Whether `p` lies within `half_width` of the polyline through the cell
/// centres of `path`.
fn in_polyline(p: (f32, f32), path: &[(i32, i32)], half_width: f32) -> bool {
    let hw2 = half_width * half_width;
    path.windows(2)
        .any(|seg| dist_sq_to_segment(p, centre_of(seg[0]), centre_of(seg[1])) < hw2)
}

fn centre_of(c: (i32, i32)) -> (f32, f32) {
    (c.0 as f32 + 0.5, c.1 as f32 + 0.5)
}

fn dist_sq_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let (apx, apy) = (p.0 - a.0, p.1 - a.1);
    let len2 = abx * abx + aby * aby;
    let t = if len2 > 0.0 {
        ((apx * abx + apy * aby) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dy) = (apx - t * abx, apy - t * aby);
    dx * dx + dy * dy
}

/// Smooth value noise in `[-1, 1]`: bilinear interpolation of hashed values
/// on a [`NOISE_LATTICE`]-cell lattice.
fn value_noise(c: CellCoord) -> f32 {
    let (x, y) = (c.0.x, c.0.y);
    let (gx, gy) = (x.div_euclid(NOISE_LATTICE), y.div_euclid(NOISE_LATTICE));
    let tx = x.rem_euclid(NOISE_LATTICE) as f32 / NOISE_LATTICE as f32;
    let ty = y.rem_euclid(NOISE_LATTICE) as f32 / NOISE_LATTICE as f32;
    let v00 = lattice_value(gx, gy);
    let v10 = lattice_value(gx + 1, gy);
    let v01 = lattice_value(gx, gy + 1);
    let v11 = lattice_value(gx + 1, gy + 1);
    let south = v00 + (v10 - v00) * tx;
    let north = v01 + (v11 - v01) * tx;
    south + (north - south) * ty
}

/// A hashed value in `[-1, 1]` for one lattice point.
fn lattice_value(gx: i32, gy: i32) -> f32 {
    let h = StableHasher::new()
        .write_str("test_cavern")
        .write_i64(i64::from(gx))
        .write_i64(i64::from(gy))
        .finish();
    // Top 24 bits are exact in f32.
    let unit = (h >> 40) as f32 / (1u32 << 24) as f32;
    unit * 2.0 - 1.0
}

#[cfg(test)]
mod tests;

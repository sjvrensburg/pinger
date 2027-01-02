//! Vertical and point queries on a [`TrenchSectorVolume`].
//!
//! * [`column()`] reads one horizontal cell through every stored slice into a
//!   [`ColumnProfile`], which the fathometer (P2-11) turns into its ceiling
//!   and floor traces.
//! * [`DensityField`] for [`TrenchSectorVolume`] interpolates the stored cells
//!   trilinearly into a continuous field, which the vessel motion model (P2-05)
//!   collides against.
//!
//! The two treat the space beyond the stored slices differently, on purpose:
//!
//! * The **field is closed**: like [`TrenchSectorVolume::get`], everything
//!   outside the sector (horizontally or vertically) is solid rock, so the
//!   sub can never leave it.
//! * The **column is open**: the profile only knows the stored slices and
//!   holds their end values beyond them, so if no crossing lies in the stored
//!   stack in some direction, the fathometer reports nothing (`None`) rather
//!   than the sector's bounding box.
//!
//! Both interpolate density linearly between slices, so they agree on where a
//! wall is inside the stack. With quantised wall densities (open question
//! Q14) the 0.5 crossing is only as precise as the density ramp allows: a hard
//! water/rock step between two slices puts the wall half-way between them.

use glam::Vec3;
use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M, SOLID_DENSITY_THRESHOLD};
use pinger_core::{Cell, CellCoord, DensityField, MaterialId, TrenchPos};

use crate::window::lerp_cell;
use crate::{Thermocline, TrenchSectorVolume};

/// How far below its surface a floor's material is read, metres.
const FLOOR_PROBE_M: f32 = 0.5;

/// One horizontal cell's density through every stored slice of a sector,
/// plus the sector's thermoclines. Built by [`column()`].
///
/// Between slices the density is interpolated linearly. Above the first and
/// below the last slice it holds the end value (no crossings beyond the
/// stack). Water is density below [`SOLID_DENSITY_THRESHOLD`], rock at or
/// above it, and a **crossing** is a depth where the interpolated density
/// equals the threshold.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnProfile {
    cell: CellCoord,
    z_origin: f32,
    densities: Vec<f32>,
    cells: Vec<Cell>,
    thermoclines: Vec<Thermocline>,
}

/// The column of `volume` at horizontal cell `cell` (the cell the sub is in:
/// [`TrenchPos::cell`]). A cell outside the sector reads as solid rock in
/// every slice, like [`TrenchSectorVolume::get`].
pub fn column(volume: &TrenchSectorVolume, cell: CellCoord) -> ColumnProfile {
    let (x, y) = (cell.0.x, cell.0.y);
    let cells: Vec<Cell> = (0..volume.slice_count() as i32)
        .map(|s| volume.get(x, y, s))
        .collect();
    ColumnProfile {
        cell,
        z_origin: volume.z_origin(),
        densities: cells.iter().map(|c| c.density_f32()).collect(),
        cells,
        thermoclines: volume.thermoclines().to_vec(),
    }
}

impl ColumnProfile {
    /// The horizontal cell this column was read at.
    pub fn cell(&self) -> CellCoord {
        self.cell
    }

    /// Density of each stored slice, `[0, 1]`, shallowest first.
    pub fn densities(&self) -> &[f32] {
        &self.densities
    }

    /// Number of stored slices.
    pub fn slice_count(&self) -> usize {
        self.densities.len()
    }

    /// Depth of slice 0, metres (positive down).
    pub fn z_origin(&self) -> f32 {
        self.z_origin
    }

    /// Depth of slice `slice`, metres (positive down).
    pub fn slice_depth(&self, slice: usize) -> f32 {
        self.z_origin + slice as f32 * SLICE_SPACING_M
    }

    /// Depth of the deepest slice, metres.
    pub fn z_bottom(&self) -> f32 {
        self.slice_depth(self.densities.len() - 1)
    }

    /// The sector's thermoclines, shallowest first.
    pub fn thermoclines(&self) -> &[Thermocline] {
        &self.thermoclines
    }

    /// Depths of the sector's thermoclines, metres, shallowest first.
    pub fn thermocline_depths(&self) -> impl Iterator<Item = f32> + '_ {
        self.thermoclines.iter().map(|t| t.depth_m)
    }

    /// Interpolated density at depth `z`; beyond the stored slices, the
    /// value of the nearest end slice.
    pub fn density_at(&self, z: f32) -> f32 {
        let (k, t) = self.locate(z);
        let a = self.densities[k];
        match self.densities.get(k + 1) {
            Some(&b) => a + t * (b - a),
            None => a,
        }
    }

    /// Whether depth `z` is rock (see [`density_at`](Self::density_at)).
    pub fn is_solid_at(&self, z: f32) -> bool {
        self.density_at(z) >= SOLID_DENSITY_THRESHOLD
    }

    /// Depth of the nearest crossing into rock at or above `z`: the ceiling
    /// over a sub at depth `z`. `Some(z)` if `z` is itself in rock; `None` if
    /// the column is open above `z` (no rock within the stored slices).
    pub fn ceiling_depth(&self, z: f32) -> Option<f32> {
        if self.is_solid_at(z) {
            return Some(z);
        }
        // Walk segments (k, k + 1) upward, starting with the one holding z.
        let (start, _) = self.locate(z);
        let mut k = start.min(self.densities.len().saturating_sub(2));
        loop {
            let (a, b) = (self.densities[k], *self.densities.get(k + 1)?);
            // Water at the segment's lower end (z, or slice k + 1) is known,
            // so a solid upper end means the crossing is in this segment.
            if a >= SOLID_DENSITY_THRESHOLD {
                let t = (SOLID_DENSITY_THRESHOLD - a) / (b - a);
                return Some((self.slice_depth(k) + t * SLICE_SPACING_M).min(z));
            }
            k = k.checked_sub(1)?;
        }
    }

    /// Depth of the nearest crossing into rock at or below `z`: the floor
    /// under a sub at depth `z`. `Some(z)` if `z` is itself in rock; `None` if
    /// the column is open below `z` (no rock within the stored slices).
    pub fn floor_depth(&self, z: f32) -> Option<f32> {
        if self.is_solid_at(z) {
            return Some(z);
        }
        // Walk segments (k, k + 1) downward, starting with the one holding z.
        // Above the stack `locate` clamps to slice 0, whose (water) value the
        // profile holds up there; below it, there is no segment left.
        let (mut k, _) = self.locate(z);
        loop {
            let (a, b) = (self.densities[k], *self.densities.get(k + 1)?);
            // Water at the segment's upper end (z, or slice k) is known, so a
            // solid lower end means the crossing is in this segment.
            if b >= SOLID_DENSITY_THRESHOLD {
                let t = (SOLID_DENSITY_THRESHOLD - a) / (b - a);
                return Some((self.slice_depth(k) + t * SLICE_SPACING_M).max(z));
            }
            k += 1;
        }
    }

    /// What the floor under `z` is made of ([`floor_depth`](Self::floor_depth)):
    /// the material half a metre below it, interpolated between the slices as
    /// the wave window does it ([`lerp_cell`]), so a floor is silt here exactly
    /// where a slice cutting into it would show silt. `None` for an open
    /// column (or a material the game does not know).
    pub fn floor_material(&self, z: f32) -> Option<MaterialId> {
        let (k, t) = self.locate(self.floor_depth(z)? + FLOOR_PROBE_M);
        let above = self.cells[k];
        let below = self.cells.get(k + 1).copied().unwrap_or(above);
        lerp_cell(above, below, t).material_id()
    }

    /// Metres from `z` up to the ceiling ([`ceiling_depth`](Self::ceiling_depth)):
    /// `Some(0.0)` inside rock, `None` for an open column.
    pub fn distance_to_ceiling(&self, z: f32) -> Option<f32> {
        self.ceiling_depth(z).map(|c| z - c)
    }

    /// Metres from `z` down to the floor ([`floor_depth`](Self::floor_depth)):
    /// `Some(0.0)` inside rock, `None` for an open column.
    pub fn distance_to_floor(&self, z: f32) -> Option<f32> {
        self.floor_depth(z).map(|f| f - z)
    }

    /// The segment holding depth `z` (slice index at or above it, clamped to
    /// the stack) and the weight toward the next slice, `[0, 1]`.
    fn locate(&self, z: f32) -> (usize, f32) {
        let last = self.densities.len() - 1;
        let f = ((z - self.z_origin) / SLICE_SPACING_M).clamp(0.0, last as f32);
        // NaN clamps to NaN and casts to 0; the weight stays NaN, and the
        // distances for a NaN depth come out NaN.
        let k = (f.floor() as usize).min(last);
        (k, f - k as f32)
    }
}

/// Trilinear interpolation of the stored densities.
///
/// Horizontal sample points are cell centres, `(x + 0.5, y + 0.5)` m for cell
/// `(x, y)`; vertical sample points are the slice depths. At a sample point
/// the field equals the stored [`Cell::density_f32`](pinger_core::Cell::density_f32).
/// Outside the sector every sample reads solid rock, so the field ramps to
/// `1.0` within half a cell of the sector's sides and within one slice
/// spacing above the first and below the last slice.
///
/// The gradient is the analytic derivative of the trilinear interpolant
/// within the 8-sample cell that holds the point (on a shared face, the cell
/// on the positive side). It is continuous inside a cell and may jump across
/// cell faces, and it is finite for every finite position. Positions are
/// clamped to a band just outside the sector before indexing, which changes
/// nothing (every sample out there is rock) but keeps the integer maths in
/// range for far-away or infinite positions.
impl DensityField for TrenchSectorVolume {
    fn density(&self, p: TrenchPos) -> f32 {
        // Clamped against rounding: a lerp of values in [0, 1] can land an
        // ulp outside.
        trilinear(self, p).0.clamp(0.0, 1.0)
    }

    fn gradient(&self, p: TrenchPos) -> Vec3 {
        trilinear(self, p).1
    }
}

/// Density and its gradient at `p`; see the `DensityField` impl.
fn trilinear(v: &TrenchSectorVolume, p: TrenchPos) -> (f32, Vec3) {
    let (x0, tx) = split(p.x / CELL_SIZE_M - 0.5, v.width());
    let (y0, ty) = split(p.y / CELL_SIZE_M - 0.5, v.height());
    let (s0, tz) = split((p.z - v.z_origin()) / SLICE_SPACING_M, v.slice_count());
    let d = |dx: i32, dy: i32, dz: i32| v.get(x0 + dx, y0 + dy, s0 + dz).density_f32();
    let lerp = |a: f32, b: f32, t: f32| a + t * (b - a);

    // Each z plane: interpolate along x on both rows, then along y.
    let plane = |dz: i32| {
        let row0 = lerp(d(0, 0, dz), d(1, 0, dz), tx);
        let row1 = lerp(d(0, 1, dz), d(1, 1, dz), tx);
        let ddx0 = d(1, 0, dz) - d(0, 0, dz);
        let ddx1 = d(1, 1, dz) - d(0, 1, dz);
        (lerp(row0, row1, ty), lerp(ddx0, ddx1, ty), row1 - row0)
    };
    let (v0, ddx0, ddy0) = plane(0);
    let (v1, ddx1, ddy1) = plane(1);

    let density = lerp(v0, v1, tz);
    let gradient = Vec3::new(
        lerp(ddx0, ddx1, tz) / CELL_SIZE_M,
        lerp(ddy0, ddy1, tz) / CELL_SIZE_M,
        (v1 - v0) / SLICE_SPACING_M,
    );
    (density, gradient)
}

/// Split sample-space coordinate `f` (sample `i` at `f = i`) into the lower
/// sample index and the weight toward the next one. `f` is first clamped to
/// `[-2, len + 1]`: beyond that both neighbouring samples are outside the
/// sector (rock), so the result is unchanged.
fn split(f: f32, len: u32) -> (i32, f32) {
    let f = f.clamp(-2.0, len as f32 + 1.0);
    let i = f.floor();
    (i as i32, f - i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_abs_diff_eq;
    use glam::IVec3;
    use proptest::prelude::*;

    const Z0: f32 = 3000.0;

    fn rock_density(d: f32) -> Cell {
        Cell {
            material: MaterialId::Rock as u8,
            density: (d.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    /// A small water-filled sector, 16 x 16 cells x `slices`, from 3000 m.
    fn water(slices: u32) -> TrenchSectorVolume {
        TrenchSectorVolume::new(16, 16, slices, Z0, Cell::WATER)
    }

    /// Every slice of `v` set to the density `f(depth)`, quantised to u8.
    fn layered(slices: u32, f: impl Fn(f32) -> f32) -> TrenchSectorVolume {
        let mut v = water(slices);
        for s in 0..slices as i32 {
            let cell = rock_density(f(v.slice_depth(s as u32)));
            v.fill_box(IVec3::new(0, 0, s), IVec3::new(16, 16, s + 1), cell);
        }
        v
    }

    /// A flat floor at `depth`: a linear density ramp 20 m wide centred on
    /// it, so the two slices around it are unclamped.
    fn flat_floor(depth: f32) -> TrenchSectorVolume {
        layered(60, |z| 0.5 + (z - depth) / 20.0)
    }

    #[test]
    fn flat_floor_distance_is_within_a_decimetre() {
        let floor = 3123.4;
        let col = column(&flat_floor(floor), CellCoord::new(5, 7));
        let mut worst: f32 = 0.0;
        for z in [
            3000.0, 3050.0, 3100.0, 3110.3, 3119.0, 3120.0, 3122.0, 3123.3,
        ] {
            let d = col.distance_to_floor(z).expect("floor below");
            worst = worst.max((d - (floor - z)).abs());
            // No rock above the floor's ramp: the ceiling is open.
            assert_eq!(col.distance_to_ceiling(z), None, "z = {z}");
        }
        assert!(worst <= 0.1, "flat-floor error {worst} m");
        // Measured: about 2 mm, from the u8 quantisation of the ramp.
        assert!(worst <= 0.01, "flat-floor error {worst} m");
    }

    #[test]
    fn the_floor_knows_what_it_is_made_of() {
        // A ramp labelled rock down to a silt bed on rock, and bare rock.
        let mut v = flat_floor(3100.0);
        let silt = |d: u8| Cell {
            material: MaterialId::Silt as u8,
            density: d,
        };
        let first = (0..60)
            .find(|&s| v.get(3, 3, s).density_f32() >= SOLID_DENSITY_THRESHOLD)
            .expect("a floor");
        v.fill_box(
            IVec3::new(0, 0, first),
            IVec3::new(8, 16, first + 2),
            silt(255),
        );
        let bed = column(&v, CellCoord::new(3, 3));
        let bare = column(&v, CellCoord::new(12, 3));
        for z in [3000.0, 3080.0, 3097.0] {
            assert_eq!(bed.floor_material(z), Some(MaterialId::Silt), "{z}");
            assert_eq!(bare.floor_material(z), Some(MaterialId::Rock), "{z}");
        }
        assert_eq!(
            column(&water(8), CellCoord::new(3, 3)).floor_material(3001.0),
            None
        );
    }

    #[test]
    fn ceiling_overhang_is_measured_from_below() {
        // Rock down to 3047 m (ramp 3042..3052), water below.
        let ceiling = 3047.0;
        let col = column(
            &layered(40, |z| 0.5 - (z - ceiling) / 10.0),
            CellCoord::new(3, 3),
        );
        for z in [3047.5, 3050.0, 3080.0, 3195.0, 3500.0] {
            let d = col.distance_to_ceiling(z).expect("ceiling above");
            assert_abs_diff_eq!(d, z - ceiling, epsilon = 0.05);
            assert_eq!(col.distance_to_floor(z), None, "open below, z = {z}");
        }
    }

    #[test]
    fn hard_wall_crossing_is_half_way_between_slices() {
        // Slices 0..=4 water, 5.. rock: floor half-way, at 3022.5 m.
        let mut v = water(10);
        v.fill_box(
            IVec3::new(0, 0, 5),
            IVec3::new(16, 16, 10),
            Cell::solid(MaterialId::Rock),
        );
        let col = column(&v, CellCoord::new(0, 0));
        assert_abs_diff_eq!(
            col.floor_depth(3000.0).expect("floor"),
            3022.5,
            epsilon = 1e-4
        );
        assert_abs_diff_eq!(
            col.distance_to_floor(3010.0).expect("floor"),
            12.5,
            epsilon = 1e-4
        );
    }

    #[test]
    fn chamber_between_ceiling_and_floor() {
        // Rock, water at slices 3..=6 (3015..3030 m), rock again.
        let mut v = TrenchSectorVolume::solid(16, 16, 10, Z0);
        v.fill_box(IVec3::new(0, 0, 3), IVec3::new(16, 16, 7), Cell::WATER);
        let col = column(&v, CellCoord::new(8, 8));
        let z = 3020.0;
        assert_abs_diff_eq!(
            col.ceiling_depth(z).expect("ceiling"),
            3012.5,
            epsilon = 1e-4
        );
        assert_abs_diff_eq!(col.floor_depth(z).expect("floor"), 3032.5, epsilon = 1e-4);
        assert_abs_diff_eq!(
            col.distance_to_ceiling(z).expect("ceiling"),
            7.5,
            epsilon = 1e-4
        );
        assert_abs_diff_eq!(
            col.distance_to_floor(z).expect("floor"),
            12.5,
            epsilon = 1e-4
        );
    }

    #[test]
    fn open_column_returns_none() {
        let col = column(&water(20), CellCoord::new(4, 4));
        for z in [2900.0, 3000.0, 3047.3, 3095.0, 3200.0] {
            assert_eq!(col.distance_to_ceiling(z), None);
            assert_eq!(col.distance_to_floor(z), None);
        }
        // A one-slice sector has no segments at all.
        let one = column(&water(1), CellCoord::new(0, 0));
        assert_eq!(one.distance_to_floor(3000.0), None);
        assert_eq!(one.distance_to_ceiling(3000.0), None);
    }

    #[test]
    fn inside_rock_distances_are_zero() {
        let col = column(&flat_floor(3123.4), CellCoord::new(1, 1));
        assert_eq!(col.distance_to_floor(3150.0), Some(0.0));
        assert_eq!(col.distance_to_ceiling(3150.0), Some(0.0));
        // Outside the sector horizontally, the column is solid rock.
        let out = column(&water(4), CellCoord::new(-1, 3));
        assert!(out.densities().iter().all(|&d| d == 1.0));
        assert_eq!(out.distance_to_floor(3005.0), Some(0.0));
    }

    #[test]
    fn depths_beyond_the_stack_see_stored_walls() {
        let floor = 3123.4;
        let col = column(&flat_floor(floor), CellCoord::new(2, 2));
        // Above the stack: the profile holds slice 0's water value.
        let z = 2950.0;
        assert_abs_diff_eq!(
            col.distance_to_floor(z).expect("floor"),
            floor - z,
            epsilon = 0.01
        );
    }

    #[test]
    fn thermocline_depths_come_through() {
        let mut v = water(40);
        v.add_thermocline(Thermocline {
            depth_m: 3150.0,
            energy_loss: 0.97,
        });
        v.add_thermocline(Thermocline {
            depth_m: 3100.0,
            energy_loss: 0.95,
        });
        let col = column(&v, CellCoord::new(0, 0));
        assert_eq!(
            col.thermocline_depths().collect::<Vec<_>>(),
            [3100.0, 3150.0]
        );
        assert_eq!(col.thermoclines(), v.thermoclines());
        assert_eq!(col.slice_count(), 40);
        assert_eq!(col.z_bottom(), v.z_bottom());
    }

    /// A sector with distinct densities everywhere, for interpolation checks.
    fn varied() -> TrenchSectorVolume {
        let mut v = water(6);
        for s in 0..6 {
            for y in 0..16 {
                for x in 0..16 {
                    let d = ((x * 7 + y * 13 + s * 29) % 256) as u8;
                    v.set(
                        x,
                        y,
                        s,
                        Cell {
                            material: 0,
                            density: d,
                        },
                    )
                    .expect("in sector");
                }
            }
        }
        v
    }

    #[test]
    fn density_equals_stored_cells_at_sample_points() {
        let v = varied();
        for s in 0..6 {
            for y in 0..16 {
                for x in 0..16 {
                    let p = TrenchPos::new(x as f32 + 0.5, y as f32 + 0.5, v.slice_depth(s as u32));
                    assert_eq!(
                        v.density(p),
                        v.get(x, y, s).density_f32(),
                        "({x}, {y}, {s})"
                    );
                }
            }
        }
    }

    #[test]
    fn density_interpolates_between_samples() {
        let v = varied();
        let d = |x, y, s| v.get(x, y, s).density_f32();
        // Half-way along each axis, and the centre of a sample cube.
        let (x, y, s) = (4, 9, 2);
        let z = v.slice_depth(s as u32);
        let p = |dx: f32, dy: f32, dz: f32| TrenchPos::new(4.5 + dx, 9.5 + dy, z + dz);
        assert_abs_diff_eq!(
            v.density(p(0.5, 0.0, 0.0)),
            (d(x, y, s) + d(x + 1, y, s)) / 2.0,
            epsilon = 1e-6
        );
        assert_abs_diff_eq!(
            v.density(p(0.0, 0.5, 0.0)),
            (d(x, y, s) + d(x, y + 1, s)) / 2.0,
            epsilon = 1e-6
        );
        assert_abs_diff_eq!(
            v.density(p(0.0, 0.0, 2.5)),
            (d(x, y, s) + d(x, y, s + 1)) / 2.0,
            epsilon = 1e-6
        );
        let mut mean = 0.0;
        for (dx, dy, ds) in (0..8).map(|i| (i & 1, (i >> 1) & 1, i >> 2)) {
            mean += d(x + dx, y + dy, s + ds) / 8.0;
        }
        assert_abs_diff_eq!(v.density(p(0.5, 0.5, 2.5)), mean, epsilon = 1e-6);
    }

    #[test]
    fn gradient_matches_finite_differences_inside_a_cell() {
        let v = varied();
        let p = TrenchPos::new(6.3, 2.8, 3013.7);
        let h = 1e-2;
        let g = v.gradient(p);
        let fd = |dp: Vec3| {
            let a = TrenchPos::new(p.x + dp.x, p.y + dp.y, p.z + dp.z);
            let b = TrenchPos::new(p.x - dp.x, p.y - dp.y, p.z - dp.z);
            (v.density(a) - v.density(b)) / (2.0 * h)
        };
        assert_abs_diff_eq!(g.x, fd(Vec3::X * h), epsilon = 1e-3);
        assert_abs_diff_eq!(g.y, fd(Vec3::Y * h), epsilon = 1e-3);
        assert_abs_diff_eq!(g.z, fd(Vec3::Z * h), epsilon = 1e-3);
    }

    #[test]
    fn gradient_points_into_rock() {
        let rock = Cell::solid(MaterialId::Rock);
        // East wall: cells x >= 8 are rock in every slice.
        let mut v = water(10);
        v.fill_box(IVec3::new(8, 0, 0), IVec3::new(16, 16, 10), rock);
        let g = v.gradient(TrenchPos::new(7.8, 5.0, 3020.0));
        assert!(g.x > 0.0 && g.y == 0.0 && g.z == 0.0, "east wall: {g}");

        // Floor: slices >= 6 are rock, so +z (down) is into rock.
        let mut v = water(10);
        v.fill_box(IVec3::new(0, 0, 6), IVec3::new(16, 16, 10), rock);
        let g = v.gradient(TrenchPos::new(5.0, 5.0, 3027.0));
        assert!(g.z > 0.0 && g.x == 0.0 && g.y == 0.0, "floor: {g}");

        // Ceiling: slices <= 2 are rock, so -z (up) is into rock.
        let mut v = water(10);
        v.fill_box(IVec3::new(0, 0, 0), IVec3::new(16, 16, 3), rock);
        let g = v.gradient(TrenchPos::new(5.0, 5.0, 3012.0));
        assert!(g.z < 0.0, "ceiling: {g}");

        // The sector's own sides are rock: west edge pushes back east.
        let v = water(10);
        let g = v.gradient(TrenchPos::new(0.2, 5.0, 3020.0));
        assert!(g.x < 0.0, "west side: {g}");
        assert_eq!(v.density(TrenchPos::new(-3.0, 5.0, 3020.0)), 1.0);
        assert_eq!(v.density(TrenchPos::new(5.0, 5.0, 2990.0)), 1.0);
        assert_eq!(v.gradient(TrenchPos::new(5.0, 5.0, 3020.0)), Vec3::ZERO);
    }

    fn coordinate(lo: f32, hi: f32) -> impl Strategy<Value = f32> {
        prop_oneof![
            6 => lo..hi,
            1 => -1e30f32..1e30,
            1 => Just(f32::INFINITY),
            1 => Just(f32::NEG_INFINITY),
            1 => Just(f32::MAX),
            1 => Just(f32::MIN),
        ]
    }

    proptest! {
        #[test]
        fn field_is_finite_and_in_range_everywhere(
            x in coordinate(-40.0, 56.0),
            y in coordinate(-40.0, 56.0),
            z in coordinate(2900.0, 3100.0),
        ) {
            let v = varied();
            let p = TrenchPos::new(x, y, z);
            let d = v.density(p);
            let g = v.gradient(p);
            prop_assert!((0.0..=1.0).contains(&d), "density {d} at {p:?}");
            prop_assert!(g.is_finite(), "gradient {g} at {p:?}");
        }

        #[test]
        fn column_crossing_is_a_threshold_crossing(
            z in 2950.0f32..3250.0,
            depth in 3010.0f32..3190.0,
        ) {
            let col = column(&flat_floor(depth), CellCoord::new(0, 0));
            let f = col.floor_depth(z).expect("a floor exists");
            prop_assert!(f >= z);
            if f > z {
                prop_assert!((col.density_at(f) - SOLID_DENSITY_THRESHOLD).abs() < 1e-4);
            }
        }
    }
}

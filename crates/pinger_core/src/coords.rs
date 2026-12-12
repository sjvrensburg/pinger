//! Coordinate conventions.
//!
//! * `x` grows east, `y` grows north (screen up), both in metres.
//! * `z` is **depth in metres, positive downward**. `z = 0` is the sea surface.
//! * A trench sector stores horizontal slices every [`SLICE_SPACING_M`]
//!   starting at the sector's `z_origin` (its shallowest depth).

use glam::{IVec2, Vec2};
use serde::{Deserialize, Serialize};

use crate::units::{CELL_SIZE_M, SLICE_SPACING_M};

/// A position inside the trench: horizontal metres plus depth (positive down).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TrenchPos {
    /// East-west, metres.
    pub x: f32,
    /// North-south, metres.
    pub y: f32,
    /// Depth below the surface, metres, positive downward.
    pub z: f32,
}

impl TrenchPos {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// Horizontal component.
    pub fn xy(self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }

    /// The horizontal cell this position falls in.
    pub fn cell(self) -> CellCoord {
        CellCoord::from_world(self.xy())
    }
}

/// Integer horizontal cell coordinate (1 cell = [`CELL_SIZE_M`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct CellCoord(pub IVec2);

impl CellCoord {
    pub const fn new(x: i32, y: i32) -> Self {
        Self(IVec2::new(x, y))
    }

    /// Cell containing a world-space horizontal point (floor, so negatives round down).
    pub fn from_world(p: Vec2) -> Self {
        let c = (p / CELL_SIZE_M).floor();
        Self(IVec2::new(c.x as i32, c.y as i32))
    }

    /// World-space centre of this cell.
    pub fn center(self) -> Vec2 {
        (self.0.as_vec2() + Vec2::splat(0.5)) * CELL_SIZE_M
    }

    /// Index into a toroidal (wrap-around) window of side `n` cells.
    ///
    /// World-anchored: the same world cell always maps to the same window
    /// index, which lets the wave window scroll without copying data
    /// (see `docs/adr/0003-toroidal-wave-window.md`).
    pub fn toroidal_index(self, n: u32) -> usize {
        let n = n as i32;
        let x = self.0.x.rem_euclid(n);
        let y = self.0.y.rem_euclid(n);
        (y * n + x) as usize
    }
}

/// Where a depth falls between two stored slices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceSample {
    /// Index of the slice at or above (shallower than) the depth.
    pub lower: u32,
    /// Index of the slice below; equals `lower` at the clamped ends.
    pub upper: u32,
    /// Interpolation weight toward `upper`, in `[0, 1]`.
    pub t: f32,
}

impl SliceSample {
    /// Locate depth `z` in a stack of `slice_count` slices starting at `z_origin`.
    /// Depths outside the stack clamp to the first/last slice.
    pub fn at_depth(z: f32, z_origin: f32, slice_count: u32) -> Self {
        assert!(slice_count > 0, "a sector needs at least one slice");
        let last = slice_count - 1;
        let f = ((z - z_origin) / SLICE_SPACING_M).clamp(0.0, last as f32);
        let lower = (f.floor() as u32).min(last);
        let upper = (lower + 1).min(last);
        let t = if upper == lower {
            0.0
        } else {
            f - lower as f32
        };
        Self { lower, upper, t }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use proptest::prelude::*;

    #[test]
    fn cell_from_world_floors_negatives() {
        assert_eq!(
            CellCoord::from_world(Vec2::new(-0.1, 0.9)),
            CellCoord::new(-1, 0)
        );
        assert_eq!(
            CellCoord::from_world(Vec2::new(3.0, -3.0)),
            CellCoord::new(3, -3)
        );
    }

    #[test]
    fn slice_sample_interpolates_and_clamps() {
        let s = SliceSample::at_depth(3012.5, 3000.0, 100);
        assert_eq!((s.lower, s.upper), (2, 3));
        assert_relative_eq!(s.t, 0.5);

        let above = SliceSample::at_depth(2000.0, 3000.0, 100);
        assert_eq!((above.lower, above.upper, above.t), (0, 1, 0.0));

        let below = SliceSample::at_depth(9000.0, 3000.0, 100);
        assert_eq!((below.lower, below.upper, below.t), (99, 99, 0.0));
    }

    proptest! {
        #[test]
        fn toroidal_index_is_in_range_and_periodic(x in -100_000i32..100_000, y in -100_000i32..100_000) {
            let n = 512;
            let a = CellCoord::new(x, y).toroidal_index(n);
            let b = CellCoord::new(x + n as i32, y - n as i32).toroidal_index(n);
            prop_assert!(a < (n * n) as usize);
            prop_assert_eq!(a, b);
        }

        #[test]
        fn slice_sample_t_in_unit_range(z in -1000.0f32..10_000.0) {
            let s = SliceSample::at_depth(z, 3000.0, 100);
            prop_assert!((0.0..=1.0).contains(&s.t));
            prop_assert!(s.lower <= s.upper && s.upper < 100);
        }
    }
}

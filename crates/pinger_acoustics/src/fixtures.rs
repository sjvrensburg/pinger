//! Hand-built worlds for solver tests and benchmarks.
//!
//! Each fixture is a world function `Fn(CellCoord) -> Cell`, the same shape
//! [`crate::fdtd::WaveGrid::fill`] and [`crate::fdtd::WaveGrid::scroll_to`]
//! take, so a fixture can be scrolled through like a real trench.
//!
//! [`test_cavern`] is the hand-built map of the phase-1 sandbox (P1-08); its
//! landmarks are on [`TestCavern`].

use pinger_core::{Cell, CellCoord, MaterialId};

mod cavern;

pub use cavern::{TestCavern, test_cavern};

/// Open water everywhere.
pub fn open_water() -> impl Fn(CellCoord) -> Cell {
    |_| Cell::WATER
}

/// Water strictly inside the box `min..max` (half-open, world cells), solid
/// `wall` everywhere else.
pub fn closed_box(min: CellCoord, max: CellCoord, wall: MaterialId) -> impl Fn(CellCoord) -> Cell {
    move |c| {
        let inside = (min.0.x..max.0.x).contains(&c.0.x) && (min.0.y..max.0.y).contains(&c.0.y);
        if inside {
            Cell::WATER
        } else {
            Cell::solid(wall)
        }
    }
}

/// A straight wall running north-south: solid `wall` for `x >= face_x`, water
/// to the west.
pub fn straight_wall(face_x: i32, wall: MaterialId) -> impl Fn(CellCoord) -> Cell {
    move |c| {
        if c.0.x >= face_x {
            Cell::solid(wall)
        } else {
            Cell::WATER
        }
    }
}

/// A small deterministic "cave" for scroll and determinism tests: a few rock,
/// silt and metal blocks and pillars scattered by a fixed integer hash.
pub fn scattered_rocks() -> impl Fn(CellCoord) -> Cell {
    |c| {
        // 16x16 blocks; about one block in seven is solid, material by hash.
        let bx = c.0.x.div_euclid(16);
        let by = c.0.y.div_euclid(16);
        let h = (bx.wrapping_mul(73_856_093) ^ by.wrapping_mul(19_349_663)) as u32;
        let h = h.wrapping_mul(0x9E37_79B9) >> 24;
        let lx = c.0.x.rem_euclid(16);
        let ly = c.0.y.rem_euclid(16);
        let pillar = (4..10).contains(&lx) && (5..12).contains(&ly);
        match h % 7 {
            0 if pillar => Cell::solid(MaterialId::Rock),
            1 if pillar => Cell::solid(MaterialId::Silt),
            2 if lx < 3 && ly < 3 => Cell::solid(MaterialId::Metal),
            _ => Cell::WATER,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_box_is_water_inside_only() {
        let f = closed_box(CellCoord::new(0, 0), CellCoord::new(4, 4), MaterialId::Rock);
        assert_eq!(f(CellCoord::new(0, 0)), Cell::WATER);
        assert_eq!(f(CellCoord::new(3, 3)), Cell::WATER);
        assert_eq!(f(CellCoord::new(4, 3)), Cell::solid(MaterialId::Rock));
        assert_eq!(f(CellCoord::new(-1, 2)), Cell::solid(MaterialId::Rock));
    }

    #[test]
    fn straight_wall_splits_at_face() {
        let f = straight_wall(10, MaterialId::Silt);
        assert_eq!(f(CellCoord::new(9, -5)), Cell::WATER);
        assert_eq!(f(CellCoord::new(10, 99)), Cell::solid(MaterialId::Silt));
    }

    #[test]
    fn scattered_rocks_has_some_of_each() {
        let f = scattered_rocks();
        let mut seen = [0usize; 5];
        for y in -256..256 {
            for x in -256..256 {
                let c = f(CellCoord::new(x, y));
                if c.density > 0 {
                    seen[c.material as usize] += 1;
                }
            }
        }
        assert!(seen[1] > 0 && seen[2] > 0 && seen[3] > 0, "{seen:?}");
    }
}

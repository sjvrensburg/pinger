//! Slice windows: the trench cells the wave simulation and the ghost contours
//! see around the sub (P2-02).
//!
//! # Active window
//! [`sample_window`] samples an `n x n` window of world cells
//! `origin.x .. origin.x + n` by `origin.y .. origin.y + n` at depth `z`. The
//! output is in **toroidal** order (ADR 0003): world cell `c` lands in slot
//! [`CellCoord::toroidal_index`]`(n)`, so a world cell keeps its slot while the
//! window scrolls, and the buffer is laid out exactly like the GPU material
//! texture.
//!
//! Each cell is interpolated between the two stored slices around `z`
//! ([`SliceSample::at_depth`]) by [`lerp_cell`]:
//!
//! * **Density** is the linear blend `lower + (upper - lower) * t`, computed in
//!   fixed point: `t` is quantised to `w = round(t * 256)` (steps of 2 cm of
//!   depth) and the density is `(lower * (256 - w) + upper * w + 128) >> 8`,
//!   i.e. rounded to the nearest `u8`, halves up.
//! * **Material** comes from the slice that contributes more density to that
//!   blend (`lower * (256 - w)` against `upper * w`). At `t = 0.5` that is the
//!   slice with the larger density, as the plan states; weighting by distance
//!   makes `t = 0` reproduce the lower slice and `t = 1` the upper one exactly,
//!   instead of labelling open water over a floor 5 m below as rock. Any solid
//!   contribution beats water (density 0). **Ties** go to the nearer slice,
//!   and to the lower (shallower) one at `t = 0.5`.
//!
//! Then **ramp water** ([`ramp_water`], open question Q98): a sampled cell
//! that is not solid (density below [`SOLID_DENSITY_MIN`], the wave solver's
//! `solid_density_min`) and not water takes [`RAMP_WATER_MATERIAL`] (rock),
//! its density kept. The wall ramp (Q14) gives the water up to 4.5 m in
//! front of a surface that surface's material at a low density, and
//! interpolation spreads it up to one more slice spacing. The solver damps
//! every non-solid cell by its own material's absorption, so a slice cut a
//! few metres above a silt floor (all of it ramp water, labelled silt, 0.15
//! per substep) swallowed every ping within 10-20 m. Now the water in front
//! of any surface damps like the water in front of rock (0.01), as it did
//! before the material pass (P4-04) painted the surface: a floor's or wall's
//! own material shows only where it is solid, in its reflection and glow,
//! which come from the solid cells. Rock-only sectors sample exactly as
//! before. [`lerp_cell`] itself is unchanged (it gives the surface
//! material, which placement reads).
//!
//! # Scrolling
//! When the window origin moves from `old` to `new` (and `z` stays within
//! [`SLICE_RESAMPLE_EPSILON_M`](pinger_core::units::SLICE_RESAMPLE_EPSILON_M)),
//! only the cells that entered the window need sampling. [`exposed_rects`]
//! returns them as at most two disjoint [`CellRect`]s (a column strip, then a
//! row strip; the whole new window when the jump is `n` or more on either
//! axis). For each rect, either:
//!
//! * [`SliceSampler::write_rect`] writes the cells straight into their toroidal
//!   slots of a CPU mirror of the window ([`SliceSampler::scroll`] does both
//!   steps), or
//! * [`sample_strip`] returns them row-major (`y` outer, `x` inner) for an
//!   upload of just that region.
//!
//! The cells that left the window are not cleared: their slots are exactly the
//! ones the new cells overwrite.
//!
//! # Ghost windows
//! The ghost slices sit [`GHOST_OFFSET_M`] above (`z - 15`, shallower) and
//! below (`z + 15`) the sub at half resolution: a **ghost cell** is a 2 x 2
//! block of world cells, and ghost coordinates are world cell coordinates
//! `div_euclid(2)` ([`ghost_coord`]). A ghost cell takes the cell with the
//! **largest interpolated density** of its block, material included; ties go to
//! the first in the order (x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1) with
//! `x`, `y` even.
//!
//! Ghost windows are world-anchored like the active one: an `m x m` ghost window
//! (`m = n / 2`) covers ghost cells `g .. g + m` with `g = ghost_coord(origin)`,
//! and ghost cell `k` lands in slot `k.toroidal_index(m)`. The same world ghost
//! cell therefore stays in the same slot however the sub moves, so the dashes of
//! P2-10 do not crawl. Scrolling works as above, in ghost coordinates:
//! `exposed_rects(ghost_coord(old), ghost_coord(new), m)`.
//!
//! **Odd active origins.** If `origin.x` is odd, the ghost window covers world
//! columns `origin.x - 1 .. origin.x + n - 1`: one column more on the low side,
//! and the active window's last column (`origin.x + n - 1`, in ghost column
//! `g.x + m`) is not covered; its ghost slot holds ghost column `g.x` instead.
//! The same goes for rows. Those cells lie in the sponge border (ADR 0003) and
//! are never displayed, so P2-10 can ignore this. A caller that needs exact
//! coverage must keep active origins even.
//!
//! # Threads
//! [`sample_window_par`] and [`sample_ghost_window_par`] split the window into
//! rows with rayon. Each row is computed by the same code as the serial
//! versions, so the output is identical.

use pinger_core::units::GHOST_OFFSET_M;
use pinger_core::{Cell, CellCoord, MaterialId, SliceSample};
use rayon::prelude::*;

use crate::TrenchSectorVolume;

/// An axis-aligned rectangle of cells, `min.x .. min.x + width` by
/// `min.y .. min.y + height`. World cells for active windows, ghost cells for
/// ghost windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRect {
    /// The lowest-x, lowest-y cell (inclusive).
    pub min: CellCoord,
    /// Extent along x, in cells.
    pub width: u32,
    /// Extent along y, in cells.
    pub height: u32,
}

impl CellRect {
    /// The rectangle `min .. min + (width, height)`.
    pub const fn new(min: CellCoord, width: u32, height: u32) -> Self {
        Self { min, width, height }
    }

    /// The `n x n` window with lowest corner `origin`.
    pub const fn window(origin: CellCoord, n: u32) -> Self {
        Self::new(origin, n, n)
    }

    /// Number of cells inside.
    pub fn area(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// Whether `c` lies inside.
    pub fn contains(&self, c: CellCoord) -> bool {
        let dx = i64::from(c.0.x) - i64::from(self.min.0.x);
        let dy = i64::from(c.0.y) - i64::from(self.min.0.y);
        (0..i64::from(self.width)).contains(&dx) && (0..i64::from(self.height)).contains(&dy)
    }
}

/// Which ghost slice: above (shallower) or below (deeper) the sub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GhostLayer {
    /// [`GHOST_OFFSET_M`] above the sub (smaller `z`).
    Above,
    /// [`GHOST_OFFSET_M`] below the sub (larger `z`).
    Below,
}

impl GhostLayer {
    /// Both layers, above first.
    pub const BOTH: [GhostLayer; 2] = [GhostLayer::Above, GhostLayer::Below];

    /// Depth of this ghost slice when the active slice is at `z`.
    pub fn depth(self, z: f32) -> f32 {
        match self {
            GhostLayer::Above => z - GHOST_OFFSET_M,
            GhostLayer::Below => z + GHOST_OFFSET_M,
        }
    }
}

/// The ghost cell containing world cell `world` (both coordinates
/// `div_euclid(2)`). A ghost window's origin is `ghost_coord(active_origin)`.
pub fn ghost_coord(world: CellCoord) -> CellCoord {
    CellCoord::new(world.0.x.div_euclid(2), world.0.y.div_euclid(2))
}

/// Interpolate between the cell of the lower (shallower) slice and the upper
/// (deeper) one, `t` in `[0, 1]` toward `upper`. See the
/// [module docs](self) for the density rounding and the material rule.
pub fn lerp_cell(lower: Cell, upper: Cell, t: f32) -> Cell {
    lerp_fixed(lower, upper, quantise_t(t))
}

/// The smallest solid density byte: `density / 255 >=`
/// [`SOLID_DENSITY_THRESHOLD`](pinger_core::units::SOLID_DENSITY_THRESHOLD).
/// Equal to the wave solver's `solid_density_min()` (tests here and in
/// `pinger_procgen`'s readability check pin it).
pub const SOLID_DENSITY_MIN: u8 = 128;

/// The material the wave window gives non-solid cells that are not water:
/// the wall ramp in front of a surface (open question Q98). Rock, the
/// material every carved wall starts as, so ramp water damps like the
/// water in front of rock (`absorption` 0.01 per substep in `materials.ron`)
/// whatever the surface is painted with.
pub const RAMP_WATER_MATERIAL: MaterialId = MaterialId::Rock;

/// `cell` as the wave window holds it: a cell that is not solid (density
/// below [`SOLID_DENSITY_MIN`]) and not water is ramp water and takes
/// [`RAMP_WATER_MATERIAL`], keeping its density; water and solid cells are
/// unchanged. See the [module docs](self).
#[inline]
pub fn ramp_water(cell: Cell) -> Cell {
    if cell.density < SOLID_DENSITY_MIN && cell.material != MaterialId::Water as u8 {
        Cell {
            material: RAMP_WATER_MATERIAL as u8,
            density: cell.density,
        }
    } else {
        cell
    }
}

/// `t` in 1/256 steps, clamped to `0..=256`.
fn quantise_t(t: f32) -> u32 {
    (t.clamp(0.0, 1.0) * 256.0).round() as u32
}

#[inline]
fn lerp_fixed(lower: Cell, upper: Cell, w: u32) -> Cell {
    let a = u32::from(lower.density) * (256 - w);
    let b = u32::from(upper.density) * w;
    let material = if a > b || (a == b && w <= 128) {
        lower.material
    } else {
        upper.material
    };
    Cell {
        material,
        density: ((a + b + 128) >> 8) as u8,
    }
}

/// The densest of four cells, the first one on ties.
#[inline]
fn densest(cells: [Cell; 4]) -> Cell {
    let mut best = cells[0];
    for c in &cells[1..] {
        if c.density > best.density {
            best = *c;
        }
    }
    best
}

/// Per-thread scratch rows, reused across rows.
#[derive(Default)]
struct Scratch {
    upper: Vec<Cell>,
    row0: Vec<Cell>,
    row1: Vec<Cell>,
}

/// Samples one slice (active or ghost) of a volume at a fixed depth. Holds the
/// slice pair and weight, so build a new one whenever the depth changes. All
/// coordinates it takes are world cells for an active sampler and ghost cells
/// for a ghost sampler.
#[derive(Debug, Clone, Copy)]
pub struct SliceSampler<'a> {
    volume: &'a TrenchSectorVolume,
    lower: i32,
    upper: i32,
    /// Weight toward `upper`, `0..=256`.
    weight: u32,
    ghost: bool,
}

impl<'a> SliceSampler<'a> {
    /// The active slice at depth `z` (metres, positive down).
    pub fn active(volume: &'a TrenchSectorVolume, z: f32) -> Self {
        Self::at(volume, z, false)
    }

    /// The `layer` ghost slice when the active slice is at depth `z`.
    pub fn ghost(volume: &'a TrenchSectorVolume, z: f32, layer: GhostLayer) -> Self {
        Self::at(volume, layer.depth(z), true)
    }

    fn at(volume: &'a TrenchSectorVolume, z: f32, ghost: bool) -> Self {
        let s = SliceSample::at_depth(z, volume.z_origin(), volume.slice_count());
        Self {
            volume,
            lower: s.lower as i32,
            upper: s.upper as i32,
            weight: if s.upper == s.lower {
                0
            } else {
                quantise_t(s.t)
            },
            ghost,
        }
    }

    /// Whether this samples ghost cells (2 x 2 world-cell blocks).
    pub fn is_ghost(&self) -> bool {
        self.ghost
    }

    /// An `n x n` window with lowest corner `origin`, in toroidal order.
    ///
    /// # Panics
    /// If `n` is zero or above `i32::MAX`.
    pub fn window(&self, origin: CellCoord, n: u32) -> Vec<Cell> {
        let mut out = vec![TrenchSectorVolume::OUTSIDE; checked_area(n)];
        self.write_rect(CellRect::window(origin, n), n, &mut out);
        out
    }

    /// [`Self::window`] with rows sampled in parallel (rayon). Identical output.
    pub fn window_par(&self, origin: CellCoord, n: u32) -> Vec<Cell> {
        let mut out = vec![TrenchSectorVolume::OUTSIDE; checked_area(n)];
        let n_i = n as i32;
        let y_slot0 = origin.0.y.rem_euclid(n_i);
        out.par_chunks_mut(n as usize).enumerate().for_each_init(
            Scratch::default,
            |scratch, (slot_y, row)| {
                // The one world row of the window stored in this slot row.
                let y = origin.0.y + (slot_y as i32 - y_slot0).rem_euclid(n_i);
                self.write_row_span(origin.0.x, n, y, n, row, scratch);
            },
        );
        out
    }

    /// The cells of `rect`, row-major (`y` outer, `x` inner).
    pub fn strip(&self, rect: CellRect) -> Vec<Cell> {
        let mut out = vec![TrenchSectorVolume::OUTSIDE; rect.area()];
        if rect.width == 0 {
            return out;
        }
        let mut scratch = Scratch::default();
        for (dy, row) in out.chunks_mut(rect.width as usize).enumerate() {
            self.row(rect.min.0.x, rect.min.0.y + dy as i32, row, &mut scratch);
        }
        out
    }

    /// Write the cells of `rect` into their toroidal slots of `window`, an
    /// `n x n` buffer in toroidal order.
    ///
    /// # Panics
    /// If `window.len() != n * n` or `rect` is wider or taller than `n`.
    pub fn write_rect(&self, rect: CellRect, n: u32, window: &mut [Cell]) {
        assert_eq!(window.len(), checked_area(n), "window is not n x n");
        assert!(
            rect.width <= n && rect.height <= n,
            "rect {rect:?} does not fit an {n}-cell window"
        );
        let mut scratch = Scratch::default();
        let row_len = n as usize;
        for dy in 0..rect.height as i32 {
            let y = rect.min.0.y + dy;
            let slot_y = y.rem_euclid(n as i32) as usize;
            let row = &mut window[slot_y * row_len..(slot_y + 1) * row_len];
            self.write_row_span(rect.min.0.x, rect.width, y, n, row, &mut scratch);
        }
    }

    /// Update `window` (an `n x n` toroidal buffer sampled by this sampler at
    /// origin `old`) to origin `new`, sampling only the cells that entered.
    /// The result equals [`Self::window`]`(new, n)`.
    pub fn scroll(&self, window: &mut [Cell], old: CellCoord, new: CellCoord, n: u32) {
        for rect in exposed_rects(old, new, n) {
            self.write_rect(rect, n, window);
        }
    }

    /// Sample world (or ghost) row `y`, cells `x0 .. x0 + width`, into slot row
    /// `row` of an `n`-wide toroidal window. The span wraps at most once.
    fn write_row_span(
        &self,
        x0: i32,
        width: u32,
        y: i32,
        n: u32,
        row: &mut [Cell],
        scratch: &mut Scratch,
    ) {
        let slot_x = x0.rem_euclid(n as i32) as usize;
        let first = (width as usize).min(n as usize - slot_x);
        self.row(x0, y, &mut row[slot_x..slot_x + first], scratch);
        let rest = width as usize - first;
        if rest > 0 {
            self.row(x0 + first as i32, y, &mut row[..rest], scratch);
        }
    }

    /// Cells `x0 .. x0 + out.len()` of row `y`, in this sampler's coordinates.
    fn row(&self, x0: i32, y: i32, out: &mut [Cell], scratch: &mut Scratch) {
        if !self.ghost {
            self.lerp_row(x0, y, out, &mut scratch.upper);
            return;
        }
        let Scratch { upper, row0, row1 } = scratch;
        let wx = x0
            .checked_mul(2)
            .expect("ghost coordinates stay within +/- 2^30");
        let wy = y
            .checked_mul(2)
            .expect("ghost coordinates stay within +/- 2^30");
        row0.resize(out.len() * 2, TrenchSectorVolume::OUTSIDE);
        row1.resize(out.len() * 2, TrenchSectorVolume::OUTSIDE);
        self.lerp_row(wx, wy, row0, upper);
        self.lerp_row(wx, wy + 1, row1, upper);
        for ((o, a), b) in out
            .iter_mut()
            .zip(row0.as_chunks::<2>().0)
            .zip(row1.as_chunks::<2>().0)
        {
            *o = densest([a[0], a[1], b[0], b[1]]);
        }
    }

    /// Interpolated world cells `x0 .. x0 + out.len()` of world row `y`,
    /// non-solid ones as [`ramp_water`].
    fn lerp_row(&self, x0: i32, y: i32, out: &mut [Cell], upper: &mut Vec<Cell>) {
        let v = self.volume;
        match self.weight {
            // lerp_fixed returns the lower / upper cell unchanged at the ends.
            w @ (0 | 256) => {
                let slice = if w == 0 { self.lower } else { self.upper };
                v.read_row(x0, y, slice, out);
                for o in out.iter_mut() {
                    *o = ramp_water(*o);
                }
            }
            w => {
                v.read_row(x0, y, self.lower, out);
                upper.resize(out.len(), TrenchSectorVolume::OUTSIDE);
                v.read_row(x0, y, self.upper, upper);
                for (o, u) in out.iter_mut().zip(upper.iter()) {
                    *o = ramp_water(lerp_fixed(*o, *u, w));
                }
            }
        }
    }
}

/// `n * n`, checking `n` is a usable window side.
fn checked_area(n: u32) -> usize {
    assert!(
        n > 0 && n <= i32::MAX as u32,
        "window side {n} must be in 1..=i32::MAX"
    );
    n as usize * n as usize
}

/// Sample the active `n x n` window with lowest corner `origin` at depth `z`,
/// in toroidal order (slot of world cell `c` = `c.toroidal_index(n)`).
pub fn sample_window(volume: &TrenchSectorVolume, origin: CellCoord, n: u32, z: f32) -> Vec<Cell> {
    SliceSampler::active(volume, z).window(origin, n)
}

/// [`sample_window`] with rows in parallel; identical output.
pub fn sample_window_par(
    volume: &TrenchSectorVolume,
    origin: CellCoord,
    n: u32,
    z: f32,
) -> Vec<Cell> {
    SliceSampler::active(volume, z).window_par(origin, n)
}

/// The active-slice cells of `rect` (world cells) at depth `z`, row-major
/// (`y` outer, `x` inner). Use with [`exposed_rects`] to scroll a window.
pub fn sample_strip(volume: &TrenchSectorVolume, rect: CellRect, z: f32) -> Vec<Cell> {
    SliceSampler::active(volume, z).strip(rect)
}

/// Sample an `m x m` ghost window (lowest ghost cell `ghost_origin`, usually
/// [`ghost_coord`] of the active origin) for the `layer` ghost slice of an
/// active slice at depth `z`. Toroidal order on ghost coordinates (slot of
/// ghost cell `k` = `k.toroidal_index(m)`).
pub fn sample_ghost_window(
    volume: &TrenchSectorVolume,
    ghost_origin: CellCoord,
    m: u32,
    z: f32,
    layer: GhostLayer,
) -> Vec<Cell> {
    SliceSampler::ghost(volume, z, layer).window(ghost_origin, m)
}

/// [`sample_ghost_window`] with rows in parallel; identical output.
pub fn sample_ghost_window_par(
    volume: &TrenchSectorVolume,
    ghost_origin: CellCoord,
    m: u32,
    z: f32,
    layer: GhostLayer,
) -> Vec<Cell> {
    SliceSampler::ghost(volume, z, layer).window_par(ghost_origin, m)
}

/// The cells of the `n x n` window at `new` that were not in the one at `old`,
/// as at most two disjoint rects: the column strip (full window height) first,
/// then the row strip (the columns the old window also had). Nothing when the
/// origin did not move; the whole new window when it moved `n` or more on
/// either axis.
pub fn exposed_rects(old: CellCoord, new: CellCoord, n: u32) -> impl Iterator<Item = CellRect> {
    let n_i = i64::from(n);
    let dx = i64::from(new.0.x) - i64::from(old.0.x);
    let dy = i64::from(new.0.y) - i64::from(old.0.y);
    let mut rects = [None, None];
    if dx.abs() >= n_i || dy.abs() >= n_i {
        rects[0] = Some(CellRect::window(new, n));
    } else {
        if dx != 0 {
            let x0 = if dx > 0 { old.0.x + n as i32 } else { new.0.x };
            rects[0] = Some(CellRect::new(
                CellCoord::new(x0, new.0.y),
                dx.unsigned_abs() as u32,
                n,
            ));
        }
        if dy != 0 {
            let y0 = if dy > 0 { old.0.y + n as i32 } else { new.0.y };
            rects[1] = Some(CellRect::new(
                CellCoord::new(old.0.x.max(new.0.x), y0),
                n - dx.unsigned_abs() as u32,
                dy.unsigned_abs() as u32,
            ));
        }
    }
    rects.into_iter().flatten()
}

#[cfg(test)]
mod tests;

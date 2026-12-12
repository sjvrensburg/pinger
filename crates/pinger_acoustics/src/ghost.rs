//! Ghost contours (P2-10): the outlines of the slices 15 m above and below
//! the sub, drawn in amber where a ping's front passes.
//!
//! The trench streams two **ghost slices** with the active one (P2-09,
//! `pinger_trench::window`): `m x m` windows of ghost cells, each a 2 x 2
//! block of world cells ([`GHOST_SCALE`]), ghost coordinates being world cell
//! coordinates `div_euclid(2)`, in toroidal order on ghost coordinates. This
//! module decides which world cells of the active window belong to a dashed
//! ghost contour ([`ghost_contour`]); the phosphor (`phosphor.rs`,
//! `phosphor_display.wgsl`) lights them amber when a ping's front passes.
//!
//! # Contour cells
//!
//! For world cell `w` and layer `L` (above, below), with ghost cell
//! `g = w >> 1` (arithmetic shift, i.e. `div_euclid(2)`) and its position
//! `l = g - ghost_origin` in the ghost window:
//! ```text
//! no ghost slices (ghost_size == 0), or l outside 0..m:   not a contour cell
//! solid(L, g) is false:                                    not a contour cell
//! water(L, q) = q inside 0..m and !solid(L, ghost_origin + q)   (outside the window: unknown, not water)
//! along_x = water(L, l + (0, -1)) || water(L, l + (0, 1))      (water S or N: the edge runs along x)
//! along_y = water(L, l + (-1, 0)) || water(L, l + (1, 0))      (water W or E: the edge runs along y)
//! neither:                                                  not a contour cell (inside the rock)
//! t = along_x ? w.x : w.y
//! lit = t.rem_euclid(dash_L.period) < dash_L.on
//! ```
//! `solid` is `density >= solid_density_min`, the wave solver's rule. So an
//! edge is a solid ghost cell with a water 4-neighbour **at ghost resolution**
//! (2 m thick on the screen), and the dash runs along the edge: an edge with
//! water to the north or south (a horizontal edge, or a corner, or a diagonal
//! staircase) is dashed along `x`, one with water only to the west or east
//! along `y`. The dash phase is a function of the **world** cell only, so the
//! dashes stay put while the window scrolls with the sub (they do not crawl).
//! The two layers use different patterns ([`GhostTuning::dash_above`],
//! [`GhostTuning::dash_below`]: long dashes above, dots below), so a player
//! can tell an overhang from a floor.
//!
//! A world cell whose ghost cell lies outside the ghost window shows no
//! contour: with an odd window origin the active window's last column and row
//! fall in the ghost cell just past the ghost window.
//!
//! # Lighting (in the phosphor)
//!
//! Amber follows the green glow's P1-16 rules (fixed lifetime, first arrival
//! per ping), without extra per-cell state:
//! * **Arm.** A contour cell lights only on a **rising strike** of a ping's
//!   first arrival, the green glow's own test: a ping has armed the cell, it
//!   has not locked yet, and this frame's return is above the highest since
//!   arming (`ret > arm_peak`); and only where the frame's envelope is at or
//!   above [`GhostTuning::threshold`]. So nothing is amber before a ping, a
//!   ping lights only the contours its front passes, and reverberation
//!   cannot relight them (after the lock, and before it only by beating the
//!   first arrival, which also relights green; a cell whose arrival is too
//!   weak to lock would otherwise flicker with the reverb).
//! * **Brightness.** A lit cell shows [`GhostTuning::amber_intensity`],
//!   whatever the envelope (a contour is a line, not an echo strength).
//! * **Fade.** Every frame the amber falls by
//!   `amber_step = amber_intensity * dt / amber_lifetime_s`, clamped at 0, so
//!   it goes dark `amber_lifetime_s` after the last frame that lit it, at any
//!   frame rate (to within a frame).
//!
//! Only water cells of the active slice show it (solid cells are dark, as for
//! green): a ghost contour is never drawn over rock the sub cannot see past.

use glam::{IVec2, UVec2};
use pinger_core::{Cell, CellCoord};
use serde::{Deserialize, Serialize};

use crate::gpu::pack_cell;

/// World cells per ghost cell side (ghost coordinates are world `div_euclid(2)`).
pub const GHOST_SCALE: i32 = 2;

/// Ghost layers, in the order of every two-element array here and of the
/// packed GPU cell: above (shallower) first.
pub const GHOST_ABOVE: usize = 0;
/// See [`GHOST_ABOVE`].
pub const GHOST_BELOW: usize = 1;

/// A dash pattern along an edge, in world cells (metres).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashPattern {
    /// Lit cells at the start of each period (`1..=period_cells`).
    pub on_cells: u32,
    /// Length of one dash plus its gap (`1..=MAX_DASH_PERIOD`).
    pub period_cells: u32,
}

/// Longest dash period accepted, in cells.
pub const MAX_DASH_PERIOD: u32 = 1024;

impl DashPattern {
    /// `(on, period)` as the GPU reads it (`vec2<u32>`).
    pub fn gpu(self) -> UVec2 {
        UVec2::new(self.on_cells, self.period_cells)
    }
}

/// Ghost-contour tunables (`ghost` in `assets/tuning/phosphor.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GhostTuning {
    /// Envelope (max `|p|` over a frame's substeps) at or above which a
    /// ping's front lights a ghost contour cell. Above 0.
    pub threshold: f32,
    /// Amber persistence a lit contour cell shows (the CRT composite maps it
    /// to the screen like green).
    pub amber_intensity: f32,
    /// Seconds the amber takes to fade linearly to 0 after the last frame
    /// that lit it. Above 0.
    pub amber_lifetime_s: f32,
    /// The upper slice's dashes.
    pub dash_above: DashPattern,
    /// The lower slice's dashes.
    pub dash_below: DashPattern,
}

impl Default for GhostTuning {
    fn default() -> Self {
        Self {
            threshold: 0.03,
            amber_intensity: 0.6,
            amber_lifetime_s: 1.5,
            dash_above: DashPattern {
                on_cells: 6,
                period_cells: 10,
            },
            dash_below: DashPattern {
                on_cells: 2,
                period_cells: 6,
            },
        }
    }
}

impl GhostTuning {
    /// Reject values the display cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        if !(self.threshold.is_finite() && self.threshold > 0.0) {
            return Err(format!("ghost threshold {} must be > 0", self.threshold));
        }
        if !(self.amber_intensity.is_finite() && self.amber_intensity >= 0.0) {
            return Err(format!(
                "ghost amber_intensity {} must be finite and >= 0",
                self.amber_intensity
            ));
        }
        if !(self.amber_lifetime_s.is_finite() && self.amber_lifetime_s > 0.0) {
            return Err(format!(
                "ghost amber_lifetime_s {} must be > 0",
                self.amber_lifetime_s
            ));
        }
        for (name, d) in [
            ("dash_above", self.dash_above),
            ("dash_below", self.dash_below),
        ] {
            if !(1..=MAX_DASH_PERIOD).contains(&d.period_cells) {
                return Err(format!(
                    "ghost {name}.period_cells {} outside 1..={MAX_DASH_PERIOD}",
                    d.period_cells
                ));
            }
            if !(1..=d.period_cells).contains(&d.on_cells) {
                return Err(format!(
                    "ghost {name}.on_cells {} outside 1..={}",
                    d.on_cells, d.period_cells
                ));
            }
        }
        Ok(())
    }

    /// The amber lost per frame of `dt` seconds (see the [module docs](self)).
    pub fn amber_step(&self, dt: f32) -> f32 {
        if dt > 0.0 && self.amber_lifetime_s > 0.0 {
            self.amber_intensity * dt / self.amber_lifetime_s
        } else {
            0.0
        }
    }
}

/// Where the ghost slices are this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GhostWindow {
    /// Lowest ghost cell of the window (`ghost_coord(active origin)`).
    pub origin: CellCoord,
    /// Side `m` in ghost cells (`n / 2`).
    pub size: u32,
}

/// The two ghost slices of a frame, `m * m` cells each in toroidal order on
/// ghost coordinates (slot of ghost cell `g` is `g.toroidal_index(m)`).
#[derive(Debug, Clone, Copy)]
pub struct GhostInput<'a> {
    /// The upper slice.
    pub above: &'a [Cell],
    /// The lower slice.
    pub below: &'a [Cell],
}

impl GhostInput<'_> {
    fn layer(&self, layer: usize) -> &[Cell] {
        if layer == GHOST_ABOVE {
            self.above
        } else {
            self.below
        }
    }
}

/// One ghost cell as the GPU stores it: `pack_cell(above) | pack_cell(below) << 16`.
pub fn pack_ghost(above: Cell, below: Cell) -> u32 {
    pack_cell(above) | (pack_cell(below) << 16)
}

/// The ghost window and dash patterns a frame's contour test needs (a view
/// of `PhosphorParams`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GhostContourParams {
    /// Lowest ghost cell.
    pub origin: IVec2,
    /// Side in ghost cells (0: no ghost slices).
    pub size: u32,
    /// Density byte at or above which a cell is solid.
    pub solid_density_min: u32,
    /// `(on, period)` per layer, above first.
    pub dash: [UVec2; 2],
}

/// Which layers' dashed contours cover world cell `at`: bit [`GHOST_ABOVE`]
/// and bit [`GHOST_BELOW`] (see the [module docs](self#contour-cells)).
///
/// # Panics
/// If a slice of `ghost` is shorter than `size * size`.
pub fn ghost_contour(p: &GhostContourParams, ghost: &GhostInput<'_>, at: CellCoord) -> u32 {
    let m = p.size as i32;
    if m == 0 {
        return 0;
    }
    let g = IVec2::new(at.0.x >> 1, at.0.y >> 1);
    let l = g - p.origin;
    let inside = |q: IVec2| q.x >= 0 && q.y >= 0 && q.x < m && q.y < m;
    if !inside(l) {
        return 0;
    }
    let mut mask = 0;
    for layer in [GHOST_ABOVE, GHOST_BELOW] {
        let cells = ghost.layer(layer);
        let solid = |q: IVec2| {
            let c = cells[CellCoord(p.origin + q).toroidal_index(p.size)];
            u32::from(c.density) >= p.solid_density_min
        };
        if !solid(l) {
            continue;
        }
        let water = |d: IVec2| inside(l + d) && !solid(l + d);
        let along_x = water(IVec2::new(0, -1)) || water(IVec2::new(0, 1));
        let along_y = water(IVec2::new(-1, 0)) || water(IVec2::new(1, 0));
        if !(along_x || along_y) {
            continue;
        }
        let t = if along_x { at.0.x } else { at.0.y };
        if dash_lit(t, p.dash[layer]) {
            mask |= 1 << layer;
        }
    }
    mask
}

/// Whether position `t` along an edge is inside a dash of `dash` (`(on, period)`).
#[inline]
pub fn dash_lit(t: i32, dash: UVec2) -> bool {
    (t.rem_euclid(dash.y as i32) as u32) < dash.x
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::MaterialId;

    fn params(origin: IVec2, size: u32) -> GhostContourParams {
        let t = GhostTuning::default();
        GhostContourParams {
            origin,
            size,
            solid_density_min: 128,
            dash: [t.dash_above.gpu(), t.dash_below.gpu()],
        }
    }

    /// Ghost slices of `size` at `origin` from per-layer world functions of
    /// ghost coordinates.
    fn slices(
        origin: IVec2,
        size: u32,
        above: impl Fn(IVec2) -> bool,
        below: impl Fn(IVec2) -> bool,
    ) -> (Vec<Cell>, Vec<Cell>) {
        let mut a = vec![Cell::WATER; (size * size) as usize];
        let mut b = a.clone();
        for y in 0..size as i32 {
            for x in 0..size as i32 {
                let g = origin + IVec2::new(x, y);
                let i = CellCoord(g).toroidal_index(size);
                if above(g) {
                    a[i] = Cell::solid(MaterialId::Rock);
                }
                if below(g) {
                    b[i] = Cell::solid(MaterialId::Rock);
                }
            }
        }
        (a, b)
    }

    #[test]
    fn defaults_validate_and_bad_values_are_rejected() {
        let t = GhostTuning::default();
        assert_eq!(t.validate(), Ok(()));
        assert_ne!(t.dash_above, t.dash_below);
        let dash = |on_cells, period_cells| DashPattern {
            on_cells,
            period_cells,
        };
        for bad in [
            GhostTuning {
                threshold: 0.0,
                ..t
            },
            GhostTuning {
                threshold: f32::NAN,
                ..t
            },
            GhostTuning {
                amber_intensity: -1.0,
                ..t
            },
            GhostTuning {
                amber_lifetime_s: 0.0,
                ..t
            },
            GhostTuning {
                dash_above: dash(0, 4),
                ..t
            },
            GhostTuning {
                dash_below: dash(5, 4),
                ..t
            },
            GhostTuning {
                dash_below: dash(1, 0),
                ..t
            },
            GhostTuning {
                dash_above: dash(1, MAX_DASH_PERIOD + 1),
                ..t
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert_eq!(
            GhostTuning {
                dash_above: dash(3, 3),
                ..t
            }
            .validate(),
            Ok(())
        );
    }

    #[test]
    fn amber_step_fades_over_the_lifetime() {
        let t = GhostTuning::default();
        let dt = 1.0 / 60.0;
        let frames = (t.amber_lifetime_s / dt).round();
        assert!((t.amber_step(dt) * frames - t.amber_intensity).abs() < 1e-5);
        assert_eq!(t.amber_step(0.0), 0.0);
    }

    #[test]
    fn pack_ghost_puts_above_low_and_below_high() {
        let a = Cell {
            material: 3,
            density: 200,
        };
        let b = Cell {
            material: 1,
            density: 17,
        };
        assert_eq!(pack_ghost(a, b), 3 | 200 << 8 | 1 << 16 | 17 << 24);
    }

    /// A solid ghost half-plane `gy >= 10` (above) and `gx >= 12` (below):
    /// only the edge row / column is a contour, inside rock and open water
    /// are not, and the dash runs along the edge in world cells.
    #[test]
    fn edges_are_solid_cells_with_a_water_neighbour_dashed_along_the_edge() {
        let origin = IVec2::new(-3, 2);
        let size = 20;
        let (a, b) = slices(origin, size, |g| g.y >= 10, |g| g.x >= 12);
        let ghost = GhostInput {
            above: &a,
            below: &b,
        };
        let p = params(origin, size);
        let mask = |x, y| ghost_contour(&p, &ghost, CellCoord::new(x, y));
        // Above: the edge is ghost row 10 = world rows 20, 21, dashed along x
        // (6 on, 4 off from x = 0).
        for x in 0..10i32 {
            let want = u32::from(x.rem_euclid(10) < 6);
            for wy in [20, 21] {
                assert_eq!(mask(x, wy) & 1, want, "above at ({x}, {wy})");
            }
            assert_eq!(mask(x, 22) & 1, 0, "inside the rock");
            assert_eq!(mask(x, 19) & 1, 0, "open water");
        }
        // Below: ghost column 12 = world columns 24, 25, dashed along y (2 on, 4 off).
        for y in 4..30i32 {
            let want = u32::from(y.rem_euclid(6) < 2) << 1;
            assert_eq!(mask(24, y) & 2, want, "below at y {y}");
            assert_eq!(mask(25, y) & 2, want, "below at y {y}");
            assert_eq!(mask(26, y) & 2, 0);
            assert_eq!(mask(23, y) & 2, 0);
        }
        // The patterns differ: a long dash above where the dots below are off.
        assert_ne!(p.dash[GHOST_ABOVE], p.dash[GHOST_BELOW]);
    }

    /// Outside the ghost window there is no contour, and a neighbour outside
    /// the window is not water (no false edges along the window border).
    #[test]
    fn window_border() {
        let origin = IVec2::new(0, 0);
        let size = 8;
        let (a, b) = slices(origin, size, |_| true, |_| false);
        let ghost = GhostInput {
            above: &a,
            below: &b,
        };
        let p = params(origin, size);
        for y in -4..20 {
            for x in -4..20 {
                assert_eq!(ghost_contour(&p, &ghost, CellCoord::new(x, y)), 0);
            }
        }
        // No ghost slices at all.
        let none = params(origin, 0);
        assert_eq!(ghost_contour(&none, &ghost, CellCoord::new(1, 1)), 0);
    }

    /// The dash mask is a function of world cells: moving the ghost window
    /// (as the sub moves) leaves every contour cell it still covers unchanged.
    #[test]
    fn dashes_do_not_crawl_when_the_window_moves() {
        let world_above = |g: IVec2| (g - IVec2::new(30, 30)).length_squared() <= 100;
        let world_below = |g: IVec2| g.x + g.y >= 70;
        let size = 40;
        let at_origin = |origin: IVec2| {
            let (a, b) = slices(origin, size, world_above, world_below);
            let p = params(origin, size);
            move |w: CellCoord| {
                ghost_contour(
                    &p,
                    &GhostInput {
                        above: &a,
                        below: &b,
                    },
                    w,
                )
            }
        };
        let base = at_origin(IVec2::new(10, 12));
        let moved = at_origin(IVec2::new(13, 9));
        let mut lit = [0; 2];
        // World cells well inside both windows.
        for y in 50..90 {
            for x in 50..90 {
                let w = CellCoord::new(x, y);
                assert_eq!(base(w), moved(w), "{w:?}");
                lit[0] += base(w) & 1;
                lit[1] += base(w) >> 1;
            }
        }
        assert!(lit[0] > 20 && lit[1] > 20, "{lit:?}");
    }

    #[test]
    fn dash_lit_handles_negative_positions() {
        let d = UVec2::new(2, 5);
        let lit: Vec<bool> = (-6..6).map(|t| dash_lit(t, d)).collect();
        assert_eq!(
            lit,
            [
                false, true, true, false, false, false, true, true, false, false, false, true
            ]
        );
    }
}

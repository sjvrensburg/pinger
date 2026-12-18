//! [`CrtLayout`]: where the scope sits on screen, and screen pixels ↔ the wave
//! window, exactly as the composite draws it (curvature included).
//!
//! For mouse picking and overlays (the P1-08b sandbox: click-to-ping,
//! material overlay) and anything else that must line up with the scope.
//!
//! Pixel convention: `(0, 0)` is the **top-left** of the render target, `y`
//! grows **down**, as `Window::cursor_position()` reports it. Use one unit
//! throughout: pass `Window::size()` (logical pixels) as the viewport together
//! with cursor positions, or physical pixels with physical positions; the
//! mapping only depends on ratios.
//!
//! The layout (with the shipped `crt.ron`): the scope tube fills the left
//! `scope_fraction` (88 %) of the width and the full height; the right strip
//! is the fathometer's ([`CrtLayout::fathometer_rect`]). Inside the tube the
//! round PPI is centred in the scope rect, `2 · ppi_radius · h/2` pixels
//! across, and shows `view_cells` cells across, centred on the focus (or the
//! window centre), north up while `rotation` is 0. It is **not** the largest
//! centred square of the window.
//!
//! In-game, [`CrtPlugin`](super::CrtPlugin) keeps a `Res<CrtLayout>` for the
//! default view up to date every frame (`PostUpdate`, in physical pixels of
//! the target; scale cursor positions by the window's scale factor, or build
//! your own with [`CrtLayout::new`] from `Window::size()`).

use bevy::math::{Rect, Vec2};
use bevy::prelude::Resource;
use pinger_core::{CellCoord, units::CELL_SIZE_M};

use super::mapping::{barrel, ppi_offset, rotate, scope_coords};
use super::params::CrtParams;
use super::tuning::CrtTuning;

/// Barrel inversions ([`CrtLayout::logical_to_screen`]); converges to well
/// under 1e-4 of the scope size for `curvature ≤ 0.5`.
const BARREL_ITERATIONS: usize = 12;

/// The scope's geometry for one render target (pure data; see the module docs).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct CrtLayout {
    /// Render target size, in the unit of the pixel positions you pass.
    pub viewport: Vec2,
    /// Share of the width the scope fills, from the left.
    pub scope_fraction: f32,
    /// PPI radius as a fraction of half the scope height.
    pub ppi_radius: f32,
    /// Cells across the PPI diameter.
    pub view_cells: f32,
    /// Barrel distortion of the tube face.
    pub curvature: f32,
    /// Bearing at the top of the scope, radians counter-clockwise from north.
    pub rotation: f32,
    /// Wave window origin (world cell of logical `(0, 0)`).
    pub origin: CellCoord,
    /// Logical cell position at the PPI centre ([`super::view_centre`]).
    pub view_centre: Vec2,
}

impl Default for CrtLayout {
    fn default() -> Self {
        let n = crate::wave::WAVE_GRID_SIZE;
        Self::new(
            &CrtTuning::default(),
            Vec2::new(1600.0, 900.0),
            CellCoord::new(0, 0),
            Vec2::splat(n as f32 * 0.5),
            0.0,
        )
    }
}

impl CrtLayout {
    /// The layout for a `viewport`-sized target with these tunables, window
    /// origin, PPI centre (logical cells) and rotation.
    pub fn new(
        tuning: &CrtTuning,
        viewport: Vec2,
        origin: CellCoord,
        view_centre: Vec2,
        rotation: f32,
    ) -> Self {
        Self {
            viewport,
            scope_fraction: tuning.scope_fraction,
            ppi_radius: tuning.ppi_radius,
            view_cells: tuning.view_cells,
            curvature: tuning.curvature,
            rotation,
            origin,
            view_centre,
        }
    }

    /// The layout a composite uniform draws (viewport = its `resolution`).
    pub fn from_params(p: &CrtParams, origin: CellCoord) -> Self {
        Self {
            viewport: p.resolution,
            scope_fraction: p.scope_fraction,
            ppi_radius: p.ppi_radius,
            view_cells: p.view_cells,
            curvature: p.curvature,
            rotation: p.rotation,
            origin,
            view_centre: p.view_centre,
        }
    }

    /// The same layout for a target measured in other units, e.g.
    /// `layout.with_viewport(window.size())` to use `cursor_position()`
    /// (logical pixels) with the in-game `Res<CrtLayout>` (physical pixels).
    pub fn with_viewport(self, viewport: Vec2) -> Self {
        Self { viewport, ..self }
    }

    /// Width / height of the scope rect.
    pub fn aspect(&self) -> f32 {
        self.viewport.x * self.scope_fraction / self.viewport.y
    }

    /// The scope tube's rect (the left `scope_fraction` of the target).
    pub fn scope_rect(&self) -> Rect {
        Rect::new(
            0.0,
            0.0,
            self.viewport.x * self.scope_fraction,
            self.viewport.y,
        )
    }

    /// The reserved right strip (fathometer, P2-11).
    pub fn fathometer_rect(&self) -> Rect {
        Rect::new(
            self.viewport.x * self.scope_fraction,
            0.0,
            self.viewport.x,
            self.viewport.y,
        )
    }

    /// Centre of the PPI (and of the scope rect), in pixels.
    pub fn ppi_centre_px(&self) -> Vec2 {
        self.scope_rect().center()
    }

    /// PPI radius in pixels on a flat tube (curvature shrinks the outer rim slightly).
    pub fn ppi_radius_px(&self) -> f32 {
        self.ppi_radius * self.viewport.y * 0.5
    }

    /// Pixels per cell at the PPI centre.
    pub fn px_per_cell(&self) -> f32 {
        2.0 * self.ppi_radius_px() / self.view_cells
    }

    /// Pixel → logical cell position (fractional; `floor` it for the cell),
    /// with curvature. `None` in the fathometer strip, off the curved tube or
    /// outside the PPI. Same chain as the shader's `fragment`.
    pub fn screen_to_logical(&self, px: Vec2) -> Option<Vec2> {
        let uv = px / self.viewport;
        let aspect = self.aspect();
        let c = barrel(
            scope_coords(uv, self.scope_fraction)?,
            self.curvature,
            aspect,
        );
        if c.x.abs() > 1.0 || c.y.abs() > 1.0 {
            return None;
        }
        let off = ppi_offset(c, aspect, self.ppi_radius, self.view_cells, self.rotation)?;
        Some(self.view_centre + off)
    }

    /// Pixel → world position in metres (`x` east, `y` north).
    pub fn screen_to_world(&self, px: Vec2) -> Option<Vec2> {
        self.screen_to_logical(px)
            .map(|l| (l + self.origin.0.as_vec2()) * CELL_SIZE_M)
    }

    /// Logical cell position → pixel, with curvature (inverse of
    /// [`Self::screen_to_logical`]). `None` outside the PPI.
    pub fn logical_to_screen(&self, logical: Vec2) -> Option<Vec2> {
        let aspect = self.aspect();
        let s = rotate(logical - self.view_centre, -self.rotation);
        let p = s / (self.view_cells * 0.5) * self.ppi_radius;
        if p.length() > self.ppi_radius {
            return None;
        }
        let flat = p / Vec2::new(aspect, 1.0);
        // Solve barrel(c) = flat: c = flat / (1 + k·r²(c)), by fixed point.
        let mut c = flat;
        for _ in 0..BARREL_ITERATIONS {
            let d = c * Vec2::new(aspect, 1.0);
            let r2 = d.dot(d) / (aspect * aspect + 1.0);
            c = flat / (1.0 + self.curvature * r2);
        }
        let uv = Vec2::new((c.x + 1.0) * 0.5 * self.scope_fraction, (1.0 - c.y) * 0.5);
        Some(uv * self.viewport)
    }

    /// World position in metres → pixel. `None` outside the PPI.
    pub fn world_to_screen(&self, world: Vec2) -> Option<Vec2> {
        self.logical_to_screen(world / CELL_SIZE_M - self.origin.0.as_vec2())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crt::mapping::{logical_to_storage, screen_to_storage};
    use crate::crt::params::CrtFrameInputs;

    fn layout(curvature: f32, rotation: f32) -> CrtLayout {
        let t = CrtTuning {
            curvature,
            ..CrtTuning::default()
        };
        CrtLayout::new(
            &t,
            Vec2::new(1600.0, 900.0),
            CellCoord::new(-300, 40),
            Vec2::new(250.25, 260.5),
            rotation,
        )
    }

    #[test]
    fn rects_split_the_screen_88_12() {
        let l = layout(0.06, 0.0);
        assert_eq!(l.scope_rect(), Rect::new(0.0, 0.0, 1408.0, 900.0));
        assert_eq!(l.fathometer_rect(), Rect::new(1408.0, 0.0, 1600.0, 900.0));
        assert_eq!(l.ppi_centre_px(), Vec2::new(704.0, 450.0));
        assert!((l.ppi_radius_px() - 432.0).abs() < 1e-3);
        assert!((l.px_per_cell() - 864.0 / 440.0).abs() < 1e-4);
        assert_eq!(l.screen_to_logical(Vec2::new(1500.0, 450.0)), None);
        assert_eq!(
            l.screen_to_logical(Vec2::new(5.0, 450.0)),
            None,
            "outside the PPI"
        );
        // HiDPI: the same point in logical pixels maps to the same cell.
        let half = l.with_viewport(l.viewport * 0.5);
        let a = l
            .screen_to_logical(Vec2::new(500.0, 300.0))
            .expect("inside");
        let b = half
            .screen_to_logical(Vec2::new(250.0, 150.0))
            .expect("inside");
        assert!(a.distance(b) < 1e-3);
    }

    #[test]
    fn centre_pixel_is_the_view_centre_and_up_is_north() {
        let l = layout(0.06, 0.0);
        let c = l.screen_to_logical(l.ppi_centre_px()).expect("centre");
        assert!(c.distance(l.view_centre) < 1e-3);
        let up = l
            .screen_to_logical(l.ppi_centre_px() - Vec2::new(0.0, 100.0))
            .expect("up");
        assert!(up.y > l.view_centre.y + 40.0 && (up.x - l.view_centre.x).abs() < 1e-3);
        let world = l.screen_to_world(l.ppi_centre_px()).expect("world");
        assert!(world.distance(Vec2::new(-49.75, 300.5)) < 1e-3);
    }

    #[test]
    fn screen_and_logical_round_trip_with_curvature_and_rotation() {
        for (k, rot) in [(0.0, 0.0), (0.06, 0.0), (0.3, 1.1), (0.5, -2.0)] {
            let l = layout(k, rot);
            for px in [
                Vec2::new(704.0, 450.0),
                Vec2::new(400.0, 300.0),
                Vec2::new(950.0, 700.0),
                Vec2::new(704.0, 80.0),
            ] {
                let logical = l.screen_to_logical(px).expect("inside the PPI");
                let back = l.logical_to_screen(logical).expect("inside the PPI");
                assert!(back.distance(px) < 0.01, "k {k} rot {rot}: {px} -> {back}");
                let w = l.screen_to_world(px).expect("world");
                let again = l.world_to_screen(w).expect("inside");
                assert!(again.distance(px) < 0.01);
            }
        }
    }

    #[test]
    fn agrees_with_the_composite_mapping() {
        // The layout picks the same texel the shader mirror samples.
        let t = CrtTuning::default();
        let origin = CellCoord::new(-300, 40);
        let centre = Vec2::new(250.25, 260.5);
        let p = CrtParams::build(
            &t,
            &CrtFrameInputs {
                origin,
                grid_size: 512,
                view_centre: centre,
                rotation: 0.3,
                resolution: Vec2::new(1600.0, 900.0),
                frame: 0,
                seed: 0,
                sub: None,
            },
        );
        let l = CrtLayout::from_params(&p, origin);
        for px in [
            Vec2::new(300.0, 200.0),
            Vec2::new(704.5, 450.5),
            Vec2::new(1000.0, 800.0),
        ] {
            let uv = px / l.viewport;
            let via_layout = l
                .screen_to_logical(px)
                .and_then(|lg| logical_to_storage(lg, p.origin_wrapped, p.grid_size));
            assert_eq!(via_layout, screen_to_storage(uv, &p), "{px}");
        }
    }
}

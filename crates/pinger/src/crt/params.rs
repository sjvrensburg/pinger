//! The composite's uniform, `CrtParams`, shared with `assets/shaders/crt_composite.wgsl`.

use bevy::color::LinearRgba;
use bevy::math::{IVec2, Vec2, Vec4};
use bevy::render::render_resource::ShaderType;
use bytemuck::{Pod, Zeroable};
use pinger_core::{CellCoord, units::CELL_SIZE_M};

use super::tuning::CrtTuning;
use crate::palette;

/// The CRT composite uniform (`@group(2) @binding(0)`).
///
/// WGSL twin: `struct CrtParams` in `assets/shaders/crt_composite.wgsl`
/// (keep in sync; `tests/crt.rs` compares the layouts with naga). Every
/// field sits at its natural WGSL uniform alignment, so `#[repr(C)]`, encase
/// (`ShaderType`) and WGSL agree: 160 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable, ShaderType)]
pub struct CrtParams {
    /// Linear RGB of the green phosphor (`palette::PHOSPHOR`); `w` unused.
    pub green: Vec4,
    /// Linear RGB of amber (`palette::AMBER`).
    pub amber: Vec4,
    /// Linear RGB of danger red (`palette::DANGER`).
    pub danger: Vec4,
    /// Window origin wrapped into `0..n` (`origin.rem_euclid(n)`): the storage
    /// texel of logical cell `(0, 0)`.
    pub origin_wrapped: IVec2,
    /// Window side `n` (texture size).
    pub grid_size: u32,
    /// Frame counter for noise and flicker (the fixed tick: deterministic).
    pub frame: u32,
    /// Logical cell position (relative to the window origin, fractional) at
    /// the PPI centre: the focus, or the window centre.
    pub view_centre: Vec2,
    /// Cells across the PPI diameter.
    pub view_cells: f32,
    /// Bearing shown at the top of the scope, radians counter-clockwise from
    /// north: 0 = north-up. Heading-up (phase 2) sets it from the heading.
    pub rotation: f32,
    /// Size of the render target in physical pixels.
    pub resolution: Vec2,
    /// Share of the width the scope fills (from the left).
    pub scope_fraction: f32,
    /// PPI radius as a fraction of half the scope height.
    pub ppi_radius: f32,
    /// Tone gains (`1 − exp(−gain · x)`).
    pub green_gain: f32,
    /// See `green_gain`.
    pub amber_gain: f32,
    /// See `green_gain`.
    pub danger_gain: f32,
    /// Barrel distortion.
    pub curvature: f32,
    /// Scanline depth.
    pub scanline_intensity: f32,
    /// Scanline period in pixels.
    pub scanline_period_px: f32,
    /// Corner darkening.
    pub vignette_intensity: f32,
    /// Glow strength.
    pub glow_intensity: f32,
    /// Glow bright-pass threshold.
    pub glow_threshold: f32,
    /// Glow tap distance in cells.
    pub glow_radius_cells: f32,
    /// Noise floor.
    pub noise_intensity: f32,
    /// Per-frame flicker.
    pub flicker_intensity: f32,
    /// PPI rim, range rings and cross.
    pub graticule_intensity: f32,
    /// Range-ring spacing in cells.
    pub ring_spacing_cells: f32,
    /// Seed of the noise and flicker hash (from the run seed).
    pub seed: u32,
    /// Blend weight of the [`CrtOverlay`](super::CrtOverlay) texture
    /// (0 = hidden). Not a tunable: the overlay's owner sets it.
    pub overlay_alpha: f32,
}

/// Per-frame, non-tunable inputs of [`CrtParams::build`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrtFrameInputs {
    /// Wave window origin (world cell of logical `(0, 0)`).
    pub origin: CellCoord,
    /// Window side `n`.
    pub grid_size: u32,
    /// PPI centre in logical cells ([`view_centre`]).
    pub view_centre: Vec2,
    /// See [`CrtParams::rotation`].
    pub rotation: f32,
    /// Render target size in physical pixels.
    pub resolution: Vec2,
    /// Frame counter (the fixed tick).
    pub frame: u32,
    /// Noise seed.
    pub seed: u32,
}

/// Logical cell position of the PPI centre: the focus (world metres) if there
/// is one, else the window centre.
pub fn view_centre(focus: Option<Vec2>, origin: CellCoord, grid_size: u32) -> Vec2 {
    match focus {
        Some(pos) => pos / CELL_SIZE_M - origin.0.as_vec2(),
        None => Vec2::splat(grid_size as f32 * 0.5),
    }
}

fn linear(c: bevy::color::Color) -> Vec4 {
    let l = LinearRgba::from(c);
    Vec4::new(l.red, l.green, l.blue, 1.0)
}

impl CrtParams {
    /// The uniform for one frame.
    pub fn build(t: &CrtTuning, f: &CrtFrameInputs) -> Self {
        let n = f.grid_size.max(1) as i32;
        Self {
            green: linear(palette::PHOSPHOR),
            amber: linear(palette::AMBER),
            danger: linear(palette::DANGER),
            origin_wrapped: IVec2::new(f.origin.0.x.rem_euclid(n), f.origin.0.y.rem_euclid(n)),
            grid_size: f.grid_size,
            frame: f.frame,
            view_centre: f.view_centre,
            view_cells: t.view_cells,
            rotation: f.rotation,
            resolution: f.resolution.max(Vec2::ONE),
            scope_fraction: t.scope_fraction,
            ppi_radius: t.ppi_radius,
            green_gain: t.green_gain,
            amber_gain: t.amber_gain,
            danger_gain: t.danger_gain,
            curvature: t.curvature,
            scanline_intensity: t.scanline_intensity,
            scanline_period_px: t.scanline_period_px,
            vignette_intensity: t.vignette_intensity,
            glow_intensity: t.glow_intensity,
            glow_threshold: t.glow_threshold,
            glow_radius_cells: t.glow_radius_cells,
            noise_intensity: t.noise_intensity,
            flicker_intensity: t.flicker_intensity,
            graticule_intensity: t.graticule_intensity,
            ring_spacing_cells: t.ring_spacing_m / CELL_SIZE_M,
            seed: f.seed,
            overlay_alpha: 0.0,
        }
    }

    /// Width / height of the scope area in pixels.
    pub fn scope_aspect(&self) -> f32 {
        self.resolution.x * self.scope_fraction / self.resolution.y
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use bevy::render::render_resource::ShaderType;

    use super::*;

    #[test]
    fn layout_is_160_bytes_and_matches_encase() {
        assert_eq!(size_of::<CrtParams>(), 160);
        assert_eq!(CrtParams::min_size().get(), 160);
        assert_eq!(offset_of!(CrtParams, origin_wrapped), 48);
        assert_eq!(offset_of!(CrtParams, view_centre), 64);
        assert_eq!(offset_of!(CrtParams, resolution), 80);
        assert_eq!(offset_of!(CrtParams, green_gain), 96);
        assert_eq!(offset_of!(CrtParams, scanline_intensity), 112);
        assert_eq!(offset_of!(CrtParams, glow_threshold), 128);
        assert_eq!(offset_of!(CrtParams, graticule_intensity), 144);
        assert_eq!(offset_of!(CrtParams, seed), 152);
    }

    #[test]
    fn build_wraps_the_origin_and_converts_rings_to_cells() {
        let p = CrtParams::build(
            &CrtTuning::default(),
            &CrtFrameInputs {
                origin: CellCoord::new(-3, 1030),
                grid_size: 512,
                view_centre: Vec2::splat(256.0),
                rotation: 0.0,
                resolution: Vec2::new(1600.0, 900.0),
                frame: 7,
                seed: 42,
            },
        );
        assert_eq!(p.origin_wrapped, IVec2::new(509, 6));
        assert_eq!(p.ring_spacing_cells, 50.0 / CELL_SIZE_M);
        assert!((p.scope_aspect() - 1408.0 / 900.0).abs() < 1e-5);
        // Palette: green is the brightest channel of the phosphor colour.
        assert!(p.green.y > p.green.x && p.green.y > p.green.z);
    }

    #[test]
    fn view_centre_follows_the_focus() {
        let origin = CellCoord::new(100, -50);
        assert_eq!(
            view_centre(Some(Vec2::new(356.5, 206.25)), origin, 512),
            Vec2::new(256.5, 256.25)
        );
        assert_eq!(view_centre(None, origin, 512), Vec2::splat(256.0));
    }
}

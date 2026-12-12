//! Byte layouts shared between the CPU reference solver and the WGSL kernels.
//!
//! Every struct here is `#[repr(C)]` + [`Pod`] and mirrors a WGSL struct in
//! `assets/shaders/fdtd_wave_step.wgsl` (and, for [`ClearRect`], also
//! `phosphor_display.wgsl`) field for field.
//! The tests at the bottom pin each size and field offset; if one fails, the
//! WGSL twin must change in the same commit.
//!
//! Uniforms follow WGSL's uniform address-space rules (std140-like: struct size
//! a multiple of 16 B, array stride a multiple of 16 B). Storage arrays follow
//! std430-like rules.
//!
//! The CPU also uses these values itself (the palette's precomputed
//! `wall_loss`, the solid-density threshold), so both sides start from the
//! same bits.

use crate::timing::damping_per_substep;
use bytemuck::{Pod, Zeroable};
use glam::{IVec2, UVec2, Vec2};
use pinger_core::units::SOLID_DENSITY_THRESHOLD;
use pinger_core::{Cell, CellCoord, MaterialPalette};

/// Number of palette slots uploaded to the GPU. The 5 materials are padded to 8,
/// and a cell's material byte selects slot `material & (PALETTE_SLOTS - 1)`
/// (see [`palette_slot`]), so a corrupt byte can never index out of bounds.
pub const PALETTE_SLOTS: usize = 8;

/// Palette slot for a stored material byte. The WGSL twin is
/// `material & 7u`.
#[inline]
pub fn palette_slot(material: u8) -> usize {
    material as usize & (PALETTE_SLOTS - 1)
}

/// Smallest stored density byte that counts as solid.
///
/// Equivalent to `cell.density_f32() >= SOLID_DENSITY_THRESHOLD` for every
/// byte (tested), but an integer compare, so the CPU and the GPU agree exactly.
pub fn solid_density_min() -> u8 {
    (0..=u8::MAX)
        .find(|&d| f32::from(d) / 255.0 >= SOLID_DENSITY_THRESHOLD)
        .unwrap_or(u8::MAX)
}

/// Whether `cell` is a wall for the wave solver, given [`solid_density_min`].
#[inline]
pub fn is_solid(cell: Cell, solid_min: u8) -> bool {
    cell.density >= solid_min
}

/// A cell as the shaders' `material: array<u32>` stores it:
/// `material | density << 8`. The WGSL twins are `palette_slot(c) = c & 7u` and
/// `is_solid(c) = ((c >> 8u) & 0xffu) >= solid_density_min`.
#[inline]
pub fn pack_cell(cell: Cell) -> u32 {
    u32::from(cell.material) | (u32::from(cell.density) << 8)
}

/// A rectangle of world cells whose field / phosphor state the GPU zeroes
/// (the `clear_rect` entry points; a uniform in bind group 1).
///
/// Strips that scroll into the window must start at rest and dark, like
/// [`crate::fdtd::WaveGrid::scroll_to`] and
/// [`crate::phosphor::PhosphorGrid::scroll_to`] do on the CPU;
/// [`ClearRect::scroll_strips`] lists the rectangles.
///
/// WGSL twin (in both shaders):
/// ```wgsl
/// struct ClearRect {
///     origin: vec2<i32>,  // offset  0, world cell of the first corner
///     size: vec2<u32>,    // offset  8, width and height in cells
///     grid_size: u32,     // offset 16
///     _pad0: u32,         // offset 20
///     _pad1: u32,         // offset 24
///     _pad2: u32,         // offset 28
/// }                       // size 32
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Pod, Zeroable)]
pub struct ClearRect {
    /// World cell of the rectangle's minimum corner (any world cell; the
    /// shader wraps it toroidally).
    pub origin: IVec2,
    /// Width and height in cells, each at most `grid_size`.
    pub size: UVec2,
    /// Window side `n` in cells.
    pub grid_size: u32,
    /// Padding to a 16-byte multiple.
    pub _pad: [u32; 3],
}

impl ClearRect {
    /// The rectangles of world cells that enter an `n`-cell window when its
    /// origin moves from `old` to `new` (at most two: the new columns over the
    /// full height, the new rows over the full width; a jump of `n` or more is
    /// the whole window). Empty if the origin did not move.
    ///
    /// Matches the cells [`crate::fdtd::WaveGrid::scroll_to`] refills and
    /// [`crate::phosphor::PhosphorGrid::scroll_to`] darkens.
    pub fn scroll_strips(old: CellCoord, new: CellCoord, n: u32) -> Vec<ClearRect> {
        let rect = |origin: IVec2, w: i32, h: i32| ClearRect {
            origin,
            size: UVec2::new(w as u32, h as u32),
            grid_size: n,
            _pad: [0; 3],
        };
        let ni = n as i32;
        let d = new.0 - old.0;
        if d.x.abs() >= ni || d.y.abs() >= ni {
            return vec![rect(new.0, ni, ni)];
        }
        let mut out = Vec::with_capacity(2);
        if d.x != 0 {
            // Logical columns (n - dx)..n for dx > 0, 0..-dx for dx < 0.
            let lx = if d.x > 0 { ni - d.x } else { 0 };
            out.push(rect(new.0 + IVec2::new(lx, 0), d.x.abs(), ni));
        }
        if d.y != 0 {
            let ly = if d.y > 0 { ni - d.y } else { 0 };
            out.push(rect(new.0 + IVec2::new(0, ly), ni, d.y.abs()));
        }
        out
    }
}

/// Per-dispatch simulation parameters (a uniform).
///
/// WGSL twin, in `assets/shaders/fdtd_wave_step.wgsl`:
/// ```wgsl
/// struct SimParams {
///     window_origin: vec2<i32>,   // offset  0
///     grid_size: u32,             // offset  8
///     courant_sq: f32,            // offset 12
///     sponge_width: u32,          // offset 16
///     sponge_max: f32,            // offset 20
///     solid_density_min: u32,     // offset 24
///     emitter_count: u32,         // offset 28
///     frame: u32,                 // offset 32
///     substep: u32,               // offset 36
///     _pad0: u32,                 // offset 40
///     _pad1: u32,                 // offset 44
/// }                               // size 48
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct SimParams {
    /// World cell of the window's logical (0, 0) corner.
    pub window_origin: IVec2,
    /// Window side `n` in cells; buffers are `n * n`, indexed toroidally.
    pub grid_size: u32,
    /// `courant^2` for this substep (from `WaveTiming`, never cached).
    pub courant_sq: f32,
    /// Sponge width `w` in cells along the logical window edge.
    pub sponge_width: u32,
    /// Sponge damping at the very edge (`sigma` per step).
    pub sponge_max: f32,
    /// Density byte at or above which a cell is solid ([`solid_density_min`]).
    pub solid_density_min: u32,
    /// Emitters per substep row in the emitter array.
    pub emitter_count: u32,
    /// Frame counter (for integer hashes; never a float time).
    pub frame: u32,
    /// Index of this substep within the frame: the emitter row to read.
    pub substep: u32,
    /// Padding to a 16-byte multiple.
    pub _pad: [u32; 2],
}

/// One soft source for one substep (an element of a storage array laid out
/// `[substep][emitter]`). The CPU evaluates waveforms and uploads samples, so
/// the GPU never evaluates a waveform.
///
/// WGSL twin:
/// ```wgsl
/// struct GpuEmitter {
///     pos: vec2<f32>,    // offset 0, world metres
///     amplitude: f32,    // offset 8, this substep's sample
///     radius: f32,       // offset 12, metres
/// }                      // size 16
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct GpuEmitter {
    /// Centre in world metres.
    pub pos: Vec2,
    /// Pressure added at the centre this substep (scaled by the cone falloff).
    pub amplitude: f32,
    /// Falloff radius in metres; emitters with `radius <= 0` do nothing.
    pub radius: f32,
}

impl GpuEmitter {
    /// Whether this emitter changes the field this substep.
    pub fn is_active(&self) -> bool {
        self.amplitude != 0.0 && self.radius > 0.0
    }
}

/// GPU form of one [`pinger_core::MaterialParams`], plus the precomputed wall
/// coefficient the solver needs.
///
/// `MaterialParams` itself is `Pod` and 16 B, but the solver needs
/// `wall_loss`, which depends on the Courant number and a reference
/// wavelength (see [`wall_loss`]). Computing it once on the CPU and uploading it
/// keeps transcendental functions out of the kernel and keeps CPU and GPU on
/// the same bits.
///
/// WGSL twin:
/// ```wgsl
/// struct GpuMaterial {
///     absorption: f32,     // offset  0
///     wall_loss: f32,      // offset  4
///     reflection: f32,     // offset  8
///     ambient_noise: f32,  // offset 12
///     phosphor_hold: f32,  // offset 16
///     _pad0: f32,          // offset 20
///     _pad1: f32,          // offset 24
///     _pad2: f32,          // offset 28
/// }                        // size 32 (array stride 32)
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct GpuMaterial {
    /// Damping `sigma` per step for a water cell of this material.
    pub absorption: f32,
    /// Damping `sigma` a straight wall of this material adds to the water cell
    /// next to it (impedance wall, see [`wall_loss`]). The 9-point solver adds
    /// it per wall link with the stencil's weight, `4/6` per solid face and
    /// `1/6` per solid or cut diagonal, so a straight wall (1 face + 2
    /// diagonals) adds exactly this (`fdtd.rs`, "Walls").
    pub wall_loss: f32,
    /// Target amplitude reflection coefficient (informational on the GPU).
    pub reflection: f32,
    /// Ambient noise level (used by later shaders).
    pub ambient_noise: f32,
    /// Phosphor persistence multiplier (used by the display shader).
    pub phosphor_hold: f32,
    /// Padding to a 16-byte multiple.
    pub _pad: [f32; 3],
}

/// The material palette upload: 8 slots (5 materials, padded with zeroed slots).
///
/// WGSL twin:
/// ```wgsl
/// struct GpuPalette {
///     materials: array<GpuMaterial, 8>,  // offset 0, stride 32
/// }                                      // size 256
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable)]
pub struct GpuPalette {
    /// Slot `i` holds `MaterialId` `i`; slots 5..8 are zero (an absorbing,
    /// lossless-water placeholder that only corrupt data can reach).
    pub materials: [GpuMaterial; PALETTE_SLOTS],
}

impl GpuPalette {
    /// Build the upload from the tunable palette for a given Courant number and
    /// wall reference wavelength (in cells).
    pub fn build(palette: &MaterialPalette, courant: f32, wall_ref_wavelength_cells: f32) -> Self {
        let mut out = Self::default();
        for (slot, m) in out.materials.iter_mut().zip(palette.entries.iter()) {
            *slot = GpuMaterial {
                absorption: damping_per_substep(m.absorption, courant),
                wall_loss: wall_loss(m.reflection, courant, wall_ref_wavelength_cells),
                reflection: m.reflection,
                ambient_noise: m.ambient_noise,
                phosphor_hold: m.phosphor_hold,
                _pad: [0.0; 3],
            };
        }
        out
    }

    /// Material for a stored material byte.
    #[inline]
    pub fn get(&self, material: u8) -> &GpuMaterial {
        &self.materials[palette_slot(material)]
    }
}

/// Per-face damping that makes a solid face reflect a normally incident wave
/// with amplitude ratio `reflection`.
///
/// **Why not the GDD-review form** `p_ghost = R * p_centre`: for any real `R`
/// that boundary only shifts the phase of the reflected wave, and the
/// amplitude ratio stays 1 (see `fdtd.rs`, "Walls"). Instead the face is
/// a rigid (Neumann) mirror plus a locally reacting impedance: the boundary
/// condition `dp/dn = -(beta / c) dp/dt` discretised at the water cell adds
/// `sigma_wall = (C / 2) * beta` to that cell's damping. Along the normal of
/// a straight wall the 9-point stencil (P1-15) reduces to the 1D one, and its
/// weighted wall links sum to one face, so the closed form below is exact for
/// it as well as for the 5-point stencil it was derived on.
///
/// In the continuum `beta = (1 - R) / (1 + R)` gives reflection `R` exactly. On
/// the grid the face sits half a cell from the cell centre, which makes the
/// reflection depend on wavelength, so `beta` is calibrated to give exactly
/// `R` at `wall_ref_wavelength_cells` for the Courant number in use (closed
/// form below). A reference wavelength of `0` (or anything `<= 2`) selects the
/// uncalibrated low-frequency value.
///
/// Only `+ - * /` and `sqrt` (all correctly rounded in IEEE 754) are used, in
/// `f64`, so the result is the same on every platform.
pub fn wall_loss(reflection: f32, courant: f32, wall_ref_wavelength_cells: f32) -> f32 {
    let r = f64::from(reflection).clamp(0.0, 1.0);
    let c = f64::from(courant);
    if r >= 1.0 {
        return 0.0;
    }
    let lambda = f64::from(wall_ref_wavelength_cells);
    // sin(pi / lambda): half the phase step per cell at the reference wavelength.
    let s = if lambda.is_finite() && lambda > 2.0 {
        sin_series(std::f64::consts::PI / lambda)
    } else {
        0.0
    };
    let cos_phi = (1.0 - s * s).sqrt();
    // cos(theta / 2) with sin(theta / 2) = C sin(phi) (discrete dispersion relation).
    let cos_half_theta = (1.0 - c * c * s * s).sqrt();
    // |r|^2 = (x^2 + 1 - 2 x cos(phi)) / (x^2 + 1 + 2 x cos(phi)), x = beta cos(theta/2).
    let g = cos_phi * (1.0 + r * r) / (1.0 - r * r);
    // Small R may be unreachable at a short reference wavelength; x = 1 is then the
    // least reflective choice.
    let x = if g > 1.0 {
        g - (g * g - 1.0).sqrt()
    } else {
        1.0
    };
    let beta = x / cos_half_theta;
    (0.5 * c * beta) as f32
}

/// `sin(x)` for `0 <= x <= pi/2` by its Taylor series (deterministic, no libm).
fn sin_series(x: f64) -> f64 {
    let x2 = x * x;
    let mut term = x;
    let mut sum = x;
    for k in 1..12 {
        let k = f64::from(k);
        term *= -x2 / ((2.0 * k) * (2.0 * k + 1.0));
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::REFERENCE_COURANT;
    use approx::assert_relative_eq;
    use pinger_core::MaterialId;
    use std::mem::{offset_of, size_of};

    #[test]
    fn sim_params_layout() {
        assert_eq!(size_of::<SimParams>(), 48);
        assert_eq!(size_of::<SimParams>() % 16, 0);
        assert_eq!(offset_of!(SimParams, window_origin), 0);
        assert_eq!(offset_of!(SimParams, grid_size), 8);
        assert_eq!(offset_of!(SimParams, courant_sq), 12);
        assert_eq!(offset_of!(SimParams, sponge_width), 16);
        assert_eq!(offset_of!(SimParams, sponge_max), 20);
        assert_eq!(offset_of!(SimParams, solid_density_min), 24);
        assert_eq!(offset_of!(SimParams, emitter_count), 28);
        assert_eq!(offset_of!(SimParams, frame), 32);
        assert_eq!(offset_of!(SimParams, substep), 36);
        assert_eq!(offset_of!(SimParams, _pad), 40);
    }

    #[test]
    fn clear_rect_layout() {
        assert_eq!(size_of::<ClearRect>(), 32);
        assert_eq!(offset_of!(ClearRect, origin), 0);
        assert_eq!(offset_of!(ClearRect, size), 8);
        assert_eq!(offset_of!(ClearRect, grid_size), 16);
        assert_eq!(offset_of!(ClearRect, _pad), 20);
    }

    #[test]
    fn pack_cell_matches_the_wgsl_decoding() {
        let min = u32::from(solid_density_min());
        for material in [0u8, 1, 4, 7, 9, 255] {
            for density in [0u8, 1, 127, 128, 200, 255] {
                let cell = Cell { material, density };
                let packed = pack_cell(cell);
                assert_eq!((packed & 7) as usize, palette_slot(material));
                assert_eq!(
                    ((packed >> 8) & 0xff) >= min,
                    is_solid(cell, solid_density_min())
                );
            }
        }
    }

    /// The scroll rectangles cover exactly the cells `PhosphorGrid::scroll_to`
    /// darkens, for shifts in every direction (and full-window jumps).
    #[test]
    fn scroll_strips_match_cpu_scroll() {
        use crate::phosphor::{
            PhosphorFrame, PhosphorGrid, PhosphorInput, PhosphorParams, PhosphorTuning, PingFront,
        };
        use crate::timing::WaveTiming;
        let n = 12u32;
        let len = (n * n) as usize;
        let old = CellCoord::new(-5, 7);
        for dx in -13..=13 {
            for dy in [-13, -4, -1, 0, 1, 3, 12] {
                let new = CellCoord::new(old.0.x + dx, old.0.y + dy);
                // Light every cell (dt = 0: no decay), then scroll on the CPU.
                let mut grid = PhosphorGrid::new(n, old);
                let params = PhosphorParams::build(
                    &PhosphorTuning::default(),
                    &MaterialPalette::default(),
                    &WaveTiming::default(),
                    &PhosphorFrame {
                        dt: 0.0,
                        substeps: 0,
                        listener_pos: Vec2::ZERO,
                        window_origin: old,
                        grid_size: n,
                        pings: &[PingFront {
                            id: 1,
                            origin: Vec2::ZERO,
                            front_m: 1.0e6,
                        }],
                        ghost: None,
                    },
                );
                grid.update(
                    PhosphorInput {
                        envelope: &vec![1.0; len],
                        material: &vec![Cell::WATER; len],
                        ghost: None,
                    },
                    &params,
                );
                grid.scroll_to(new);
                let dark: Vec<bool> = grid.texels().iter().map(|t| t.green == 0.0).collect();
                // Clear the same buffer layout with the rectangles.
                let mut cleared = vec![false; len];
                for r in ClearRect::scroll_strips(old, new, n) {
                    assert!(r.size.x <= n && r.size.y <= n);
                    for y in 0..r.size.y as i32 {
                        for x in 0..r.size.x as i32 {
                            let at = CellCoord::new(r.origin.x + x, r.origin.y + y);
                            cleared[at.toroidal_index(n)] = true;
                        }
                    }
                }
                assert_eq!(cleared, dark, "shift ({dx}, {dy})");
            }
        }
    }

    #[test]
    fn gpu_emitter_layout() {
        assert_eq!(size_of::<GpuEmitter>(), 16);
        assert_eq!(offset_of!(GpuEmitter, pos), 0);
        assert_eq!(offset_of!(GpuEmitter, amplitude), 8);
        assert_eq!(offset_of!(GpuEmitter, radius), 12);
        // A `[substep][emitter]` array is tightly packed at stride 16.
        assert_eq!(size_of::<[GpuEmitter; 3]>(), 48);
    }

    #[test]
    fn gpu_material_and_palette_layout() {
        assert_eq!(size_of::<GpuMaterial>(), 32);
        assert_eq!(offset_of!(GpuMaterial, absorption), 0);
        assert_eq!(offset_of!(GpuMaterial, wall_loss), 4);
        assert_eq!(offset_of!(GpuMaterial, reflection), 8);
        assert_eq!(offset_of!(GpuMaterial, ambient_noise), 12);
        assert_eq!(offset_of!(GpuMaterial, phosphor_hold), 16);
        assert_eq!(offset_of!(GpuMaterial, _pad), 20);
        assert_eq!(size_of::<GpuPalette>(), 256);
        assert_eq!(offset_of!(GpuPalette, materials), 0);
        // Uniform array stride must be a multiple of 16.
        assert_eq!(size_of::<GpuMaterial>() % 16, 0);
    }

    #[test]
    fn palette_pads_to_eight_slots_and_maps_ids() {
        let pal = MaterialPalette::default();
        let gpu = GpuPalette::build(&pal, REFERENCE_COURANT, 10.0);
        let half = GpuPalette::build(&pal, 0.5, 10.0);
        for id in MaterialId::ALL {
            let m = gpu.get(id as u8);
            let src = pal.get(id);
            // Absorption is specified at the reference Courant number and
            // rescaled to a fixed loss per metre at others (P1-17).
            assert_eq!(m.absorption, src.absorption);
            assert_eq!(
                half.get(id as u8).absorption,
                damping_per_substep(src.absorption, 0.5)
            );
            assert_eq!(m.reflection, src.reflection);
            assert_eq!(m.phosphor_hold, src.phosphor_hold);
        }
        for slot in MaterialId::COUNT..PALETTE_SLOTS {
            assert_eq!(gpu.materials[slot], GpuMaterial::default());
        }
        // Out-of-range bytes wrap into the 8 slots instead of panicking.
        assert_eq!(palette_slot(9), 1);
        let bytes: &[u8] = bytemuck::bytes_of(&gpu);
        assert_eq!(bytes.len(), 256);
    }

    #[test]
    fn solid_density_min_matches_float_threshold() {
        let min = solid_density_min();
        assert_eq!(min, 128);
        for d in 0..=u8::MAX {
            let cell = Cell {
                material: 1,
                density: d,
            };
            assert_eq!(
                is_solid(cell, min),
                cell.density_f32() >= SOLID_DENSITY_THRESHOLD,
                "density {d}"
            );
        }
    }

    #[test]
    fn sin_series_is_accurate() {
        for i in 1..=50 {
            let x = f64::from(i) * std::f64::consts::FRAC_PI_2 / 50.0;
            assert!((sin_series(x) - x.sin()).abs() < 1e-14, "{x}");
        }
    }

    #[test]
    fn wall_loss_limits() {
        // Perfect reflector: no loss.
        assert_eq!(wall_loss(1.0, 0.5, 10.0), 0.0);
        // Uncalibrated value is (C/2) (1-R)/(1+R).
        assert_relative_eq!(wall_loss(0.25, 0.5, 0.0), 0.25 * 0.6, max_relative = 1e-6);
        // Calibration raises beta slightly for well-reflecting walls.
        let cal = wall_loss(0.92, 0.5, 10.0);
        let raw = wall_loss(0.92, 0.5, 0.0);
        assert!(cal > raw && cal < raw * 1.2, "{cal} vs {raw}");
        // Very long reference wavelength converges to the uncalibrated value.
        assert_relative_eq!(
            wall_loss(0.6, 0.5, 1.0e6),
            wall_loss(0.6, 0.5, 0.0),
            max_relative = 1e-6
        );
    }

    /// Discrete normal-incidence reflection of the face-centred impedance wall
    /// (closed form from the dispersion relation) hits R exactly at the reference wavelength.
    #[test]
    fn wall_loss_calibration_hits_target_at_reference_wavelength() {
        let c = 0.5f64;
        let lambda = 10.0f64;
        for r_target in [0.25f32, 0.6, 0.92, 0.98] {
            let sigma = f64::from(wall_loss(r_target, c as f32, lambda as f32));
            let phi = std::f64::consts::PI / lambda;
            let s = phi.sin();
            let half_theta = (c * s).asin();
            let x = 2.0 * sigma * half_theta.cos() / c;
            let num = x * x + 1.0 - 2.0 * x * phi.cos();
            let den = x * x + 1.0 + 2.0 * x * phi.cos();
            let r = (num / den).sqrt();
            assert_relative_eq!(r, f64::from(r_target), max_relative = 1e-5);
        }
    }
}

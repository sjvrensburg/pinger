//! The passive ambient sweep (P2-18) on the CRT scope: the perception
//! module's [`PassiveRaster`] uploaded as a texture, and the beam line as a
//! uniform, for `assets/shaders/crt_composite.wgsl`.
//!
//! Each frame in a dive, `paint_passive` (`PostUpdate`, before the
//! composite's uniforms are rebuilt) paints the [`AmbientSweep`]'s live dots
//! around the [`WaveFocus`] (the PPI centre) into [`PASSIVE_DOTS_IMAGE`], an
//! `R8Unorm` texture of displayed brightness (after the tone curve), and
//! fills [`CrtPassive`]. The composite reads it at the PPI offset of each
//! fragment (`ppi.offset`: world cells from the PPI centre, north up, so the
//! dots share the phosphor's mapping, rotation and curvature) and blends it
//! into the green channel by `max`; the line is drawn one pixel wide from the
//! centre out to the range.
//!
//! Outside a dive, and when both brightnesses are 0, [`PassiveParams`] is all
//! zero (`texel_cells` 0 switches the layer off) and the texture is a dark
//! 1 × 1: the composite draws exactly what it drew before P2-18.

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, ShaderType, TextureDimension, TextureFormat};
use bytemuck::{Pod, Zeroable};
use pinger_acoustics::passive::PassiveTuning;
use pinger_core::units::CELL_SIZE_M;

use super::CrtTuning;
use crate::perception::{AmbientSweep, PassiveRaster, SweepLine};
use crate::sim::SimTick;
use crate::tuning::Tuned;
use crate::wave::WaveFocus;

/// The sweep's dot texture (`@group(2) @binding(4)` of the composite). A
/// fixed handle, so every CRT view ([`super::spawn_crt_view`]) shows it.
pub const PASSIVE_DOTS_IMAGE: Handle<Image> = uuid_handle!("6f1d0c52-3b7e-4f7a-9a43-18d2c5e0b7a1");

/// The sweep's uniform (`@group(2) @binding(3)`).
///
/// WGSL twin: `struct PassiveParams` in `assets/shaders/crt_composite.wgsl`
/// (keep in sync; `tests/crt.rs` compares the layouts with naga). 32 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable, ShaderType)]
pub struct PassiveParams {
    /// Beam bearing, compass radians (0 north, clockwise).
    pub bearing: f32,
    /// Beam line length, cells.
    pub range_cells: f32,
    /// Beam line brightness after the tone curve, `[0, 1]` (0: no line).
    pub line: f32,
    /// Texel side of the dot texture, cells (0: the layer is off).
    pub texel_cells: f32,
    /// Half the dot texture's side, texels: the PPI centre is the lower-left
    /// corner of texel `(half, half)`.
    pub half: u32,
    /// Padding to 16 bytes.
    pub _pad0: u32,
    /// Padding.
    pub _pad1: u32,
    /// Padding.
    pub _pad2: u32,
}

/// This frame's [`PassiveParams`] for every CRT view.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct CrtPassive(pub PassiveParams);

/// An `R8Unorm` `side × side` texture holding `data` (row 0 south).
fn dots_image(side: u32, data: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// `Startup`: the dark 1 × 1 texture, before any CRT view binds it.
pub(super) fn init_passive_image(mut images: ResMut<Assets<Image>>, mut commands: Commands) {
    if let Err(err) = images.insert(&PASSIVE_DOTS_IMAGE, dots_image(1, vec![0])) {
        warn!("crt: passive sweep texture not created: {err}");
    }
    commands.init_resource::<CrtPassive>();
}

/// `PostUpdate`, before `update_crt`: paint the sweep for this frame.
pub(super) fn paint_passive(
    sweep: Option<Res<AmbientSweep>>,
    tuning: Res<Tuned<PassiveTuning>>,
    crt: Res<Tuned<CrtTuning>>,
    tick: Res<SimTick>,
    focus: Query<&WaveFocus>,
    mut images: ResMut<Assets<Image>>,
    mut out: ResMut<CrtPassive>,
) {
    let lit = tuning.dot_brightness > 0.0 || tuning.sweep_line_brightness > 0.0;
    let (Some(sweep), Ok(focus), true) = (sweep, focus.single(), lit) else {
        if *out != CrtPassive::default() {
            *out = CrtPassive::default();
            if let Err(err) = images.insert(&PASSIVE_DOTS_IMAGE, dots_image(1, vec![0])) {
                warn!("crt: passive sweep texture not reset: {err}");
            }
        }
        return;
    };
    let raster = PassiveRaster::paint(&sweep, focus.pos, tick.0, &tuning, crt.green_gain);
    let side = raster.side();
    let resized = images
        .get(&PASSIVE_DOTS_IMAGE)
        .is_none_or(|i| i.width() != side || i.height() != side);
    if resized {
        if let Err(err) = images.insert(&PASSIVE_DOTS_IMAGE, dots_image(side, raster.texels)) {
            warn!("crt: passive sweep texture not resized: {err}");
        }
    } else if let Some(mut image) = images.get_mut(&PASSIVE_DOTS_IMAGE) {
        image.data = Some(raster.texels);
    }
    let line = SweepLine::new(&sweep, &tuning, crt.green_gain);
    let params = PassiveParams {
        bearing: line.bearing,
        range_cells: line.range_m / CELL_SIZE_M,
        line: line.brightness,
        texel_cells: raster.texel_m / CELL_SIZE_M,
        half: raster.half,
        ..Default::default()
    };
    if out.0 != params {
        out.0 = params;
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    #[test]
    fn layout_is_32_bytes_and_matches_encase() {
        assert_eq!(size_of::<PassiveParams>(), 32);
        assert_eq!(PassiveParams::min_size().get(), 32);
        assert_eq!(offset_of!(PassiveParams, texel_cells), 12);
        assert_eq!(offset_of!(PassiveParams, half), 16);
    }
}

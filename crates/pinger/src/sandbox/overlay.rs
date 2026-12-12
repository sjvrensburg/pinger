//! The sandbox's material overlay (windowed only, presentation only): a
//! semi-transparent sprite of the window's rock, silt, metal and vent cells,
//! aligned with the scope ([`super::scope_side_px`]), north up.
//!
//! The texture uses the phosphor texture's storage order (texel `(x, y)` is
//! world cell `(x mod n, y mod n)`, `y` growing north, repeat sampler), so a
//! pan only rewrites the strips that entered.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::PrimaryWindow;
use pinger_acoustics::gpu::ClearRect;
use pinger_core::{Cell, CellCoord, MaterialId};

use super::scope_side_px;
use crate::state::AppState;
use crate::wave::{WaveSimSettings, WaveWindow, WaveWorldSource};

/// Material overlay state (`Tab`). Presentation only: never in the command
/// stream or the checksum.
#[derive(Resource, Debug, Default)]
pub struct MaterialOverlay {
    /// Shown?
    pub visible: bool,
    /// The overlay texture (`n × n`, storage order).
    image: Option<Handle<Image>>,
    /// Window origin and world generation the texture holds.
    drawn: Option<(CellCoord, u64)>,
}

/// Marks the overlay sprite.
#[derive(Component)]
pub(super) struct OverlaySprite;

/// Overlay colour of a cell (sRGB bytes, premultiplied-free RGBA); water is clear.
pub fn overlay_rgba(cell: Cell) -> [u8; 4] {
    if cell.density == 0 {
        return [0; 4];
    }
    let rgb = match cell.material_id() {
        Some(MaterialId::Rock) => [150, 140, 125],
        Some(MaterialId::Silt) => [200, 170, 90],
        Some(MaterialId::Metal) => [80, 160, 230],
        Some(MaterialId::Vent) => [235, 80, 40],
        Some(MaterialId::Water) | None => [255, 0, 255],
    };
    // Up to ~55 % opaque, scaled by density.
    let a = (u16::from(cell.density) * 140 / 255) as u8;
    [rgb[0], rgb[1], rgb[2], a]
}

/// Write the cells of world rectangle `rect` into `data` (RGBA8, `n × n`,
/// storage order).
fn fill_rect(data: &mut [u8], n: u32, rect: &ClearRect, source: &WaveWorldSource) {
    for dy in 0..rect.size.y as i32 {
        for dx in 0..rect.size.x as i32 {
            let c = CellCoord::new(rect.origin.x + dx, rect.origin.y + dy);
            let i = c.toroidal_index(n) * 4;
            data[i..i + 4].copy_from_slice(&overlay_rgba(source.cell(c)));
        }
    }
}

pub(super) fn spawn_overlay(
    mut commands: Commands,
    mut overlay: ResMut<MaterialOverlay>,
    mut images: ResMut<Assets<Image>>,
    settings: Res<WaveSimSettings>,
) {
    let n = settings.grid_size;
    let mut image = Image::new_fill(
        Extent3d {
            width: n,
            height: n,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::nearest()
    });
    let handle = images.add(image);
    overlay.image = Some(handle.clone());
    overlay.drawn = None;
    commands.spawn((
        Sprite {
            image: handle,
            flip_y: true,
            ..default()
        },
        // Above the CRT composite.
        Transform::from_xyz(0.0, 0.0, 50.0),
        Visibility::Hidden,
        OverlaySprite,
        DespawnOnExit(AppState::Sandbox),
    ));
}

/// Keep the overlay texture and sprite on the logical window while visible.
pub(super) fn draw_overlay(
    mut overlay: ResMut<MaterialOverlay>,
    mut images: ResMut<Assets<Image>>,
    settings: Res<WaveSimSettings>,
    window: Res<WaveWindow>,
    source: Res<WaveWorldSource>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut sprites: Query<(&mut Sprite, &mut Visibility), With<OverlaySprite>>,
) {
    let Ok((mut sprite, mut vis)) = sprites.single_mut() else {
        return;
    };
    let want = if overlay.visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    vis.set_if_neq(want);
    if !overlay.visible {
        return;
    }
    let n = settings.grid_size;
    let now = (window.origin, source.generation());
    if overlay.drawn != Some(now)
        && let Some(handle) = overlay.image.clone()
        && let Some(mut image) = images.get_mut(&handle)
        && let Some(data) = image.data.as_mut()
    {
        let rects = match overlay.drawn {
            Some((old, generation)) if generation == now.1 => {
                ClearRect::scroll_strips(old, now.0, n)
            }
            _ => vec![ClearRect {
                origin: now.0.0,
                size: UVec2::splat(n),
                grid_size: n,
                _pad: [0; 3],
            }],
        };
        for rect in &rects {
            fill_rect(data, n, rect, &source);
        }
        overlay.drawn = Some(now);
    }

    let side = windows.single().map_or(900.0, |w| scope_side_px(w.size()));
    let ni = n as i32;
    let min = Vec2::new(
        window.origin.0.x.rem_euclid(ni) as f32,
        window.origin.0.y.rem_euclid(ni) as f32,
    );
    let rect = Rect::from_corners(min, min + Vec2::splat(n as f32));
    if sprite.rect != Some(rect) {
        sprite.rect = Some(rect);
    }
    if sprite.custom_size != Some(Vec2::splat(side)) {
        sprite.custom_size = Some(Vec2::splat(side));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_colours_water_clear_solids_distinct() {
        assert_eq!(overlay_rgba(Cell::WATER), [0; 4]);
        let solids: Vec<[u8; 4]> = [
            MaterialId::Rock,
            MaterialId::Silt,
            MaterialId::Metal,
            MaterialId::Vent,
        ]
        .map(|m| overlay_rgba(Cell::solid(m)))
        .to_vec();
        for (i, a) in solids.iter().enumerate() {
            assert!(a[3] > 100 && a[3] < 255, "semi-transparent: {a:?}");
            for b in &solids[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    /// Strip refills after a pan give the same texture as a full fill.
    #[test]
    fn overlay_strips_match_full_fill() {
        let n = 64u32;
        let source = WaveWorldSource::new(pinger_acoustics::fixtures::scattered_rocks());
        let full = |origin: CellCoord| {
            let mut d = vec![0u8; (n * n * 4) as usize];
            fill_rect(
                &mut d,
                n,
                &ClearRect {
                    origin: origin.0,
                    size: UVec2::splat(n),
                    grid_size: n,
                    _pad: [0; 3],
                },
                &source,
            );
            d
        };
        let mut d = full(CellCoord::new(0, 0));
        let mut at = CellCoord::new(0, 0);
        for step in [IVec2::new(5, 0), IVec2::new(-3, 7), IVec2::new(70, -2)] {
            let next = CellCoord(at.0 + step);
            for r in ClearRect::scroll_strips(at, next, n) {
                fill_rect(&mut d, n, &r, &source);
            }
            at = next;
            assert!(d == full(at), "strip refill differs after {step}");
        }
    }
}

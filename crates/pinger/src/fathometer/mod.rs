//! The fathometer strip (P2-11): draws the
//! [`FathometerState`](crate::perception::FathometerState) on the right of
//! the screen. Rendering only: everything it shows comes from the
//! [`Fathometer`] perception resource (ADR 0008 R3).
//!
//! # How it draws
//!
//! A `bevy_ui` node with a [`UiMaterial`] ([`FathometerMaterial`],
//! `assets/shaders/fathometer.wgsl`), absolutely positioned over the strip the
//! CRT composite leaves black: the right `1 − scope_fraction` of the screen
//! (`crt.ron`; [`CrtLayout::fathometer_rect`](crate::crt::CrtLayout::fathometer_rect)),
//! full height, so the scope is never covered. It exists only in a dive.
//!
//! Per frame (`PostUpdate`), [`update_strip`] rebuilds the uniform
//! ([`FathometerParams`]: scale, caret, `v_z`, crush line, thermoclines,
//! blips, warnings, the fixed tick for shimmer) and writes the trace into a
//! `MAX_TRACE_SAMPLES × 1` `Rgba32Float` texture, one texel per sample,
//! newest first ([`params::trace_texels`]). Two text labels show the depth at
//! the top and bottom of the scale.
//!
//! The strip: depth runs down, time runs right to left (now at the right
//! edge of the trace area, `history_s` ago at the left). Rock above the
//! ceiling trace and below the floor trace is hatched; the sub's own depth
//! history is a faint line; the caret column on the right holds the caret
//! and the `v_z` vector (to where the sub will be in `vz_vector_s`). The
//! crush line is red, thermoclines are shimmering amber bands, echo blips
//! are short ticks that fade. A ceiling or floor warning turns its trace and
//! the caret amber and makes them flicker.

pub mod params;

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use bevy::text::FontSize;

pub use params::FathometerParams;

use crate::crt::CrtTuning;
use crate::palette;
use crate::perception::fathometer::{Fathometer, FathometerTuning, MAX_TRACE_SAMPLES};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::tuning::Tuned;

/// The strip shader.
pub const FATHOMETER_SHADER: &str = "shaders/fathometer.wgsl";

/// Bind group of UI material bindings (`bevy_ui_render` draws them with
/// `SetUiMaterialBindGroup<M, 1>`).
pub const UI_MATERIAL_BIND_GROUP: u32 = 1;

/// Share of the strip's width the trace takes; the caret column the rest.
pub const TRACE_FRACTION: f32 = 0.8;

/// The strip material: the uniform and the trace texture.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct FathometerMaterial {
    /// `@group(1) @binding(0)`.
    #[uniform(0)]
    pub params: FathometerParams,
    /// `@group(1) @binding(1)`: the trace, `MAX_TRACE_SAMPLES × 1`
    /// `Rgba32Float` (read with `textureLoad`).
    #[texture(1, sample_type = "float", filterable = false)]
    pub trace: Handle<Image>,
}

impl UiMaterial for FathometerMaterial {
    fn fragment_shader() -> ShaderRef {
        FATHOMETER_SHADER.into()
    }
}

/// The strip's node.
#[derive(Component, Debug, Clone, Copy)]
pub struct FathometerStrip;

/// Which depth label a text node is.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ScaleLabel {
    Top,
    Bottom,
}

/// Which edge marker's label a text node is: a thermocline off the strip.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum LayerLabel {
    Above,
    Below,
}

/// The label of an edge marker: `LAYER 60 m` for a thermocline at `layer_m`
/// seen from `depth_m`; empty without one.
pub fn layer_label(layer_m: Option<f32>, depth_m: f32) -> String {
    layer_m.map_or_else(String::new, |d| {
        format!("LAYER {:.0} m", (d - depth_m).abs())
    })
}

/// Draws the fathometer strip. Added by the presentation plugin (render
/// modes only).
pub struct FathometerRenderPlugin;

impl Plugin for FathometerRenderPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            warn!("fathometer: no render app; the strip is disabled");
            return;
        }
        app.add_plugins(UiMaterialPlugin::<FathometerMaterial>::default())
            .add_systems(OnEnter(AppState::Dive), spawn_strip)
            .add_systems(PostUpdate, update_strip.run_if(in_state(AppState::Dive)));
    }
}

/// The empty trace texture.
fn trace_image() -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: MAX_TRACE_SAMPLES as u32,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytemuck::cast_slice(&[params::NO_CEILING, params::NO_FLOOR, 0.0f32, 0.0f32]),
        TextureFormat::Rgba32Float,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// The strip's rect in percent of the screen: `(left, width)`.
fn strip_percent(crt: &CrtTuning) -> (f32, f32) {
    let left = crt.scope_fraction.clamp(0.0, 1.0) * 100.0;
    (left, 100.0 - left)
}

/// `OnEnter(Dive)`: the strip node, its material and labels.
fn spawn_strip(
    mut commands: Commands,
    crt: Res<Tuned<CrtTuning>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<FathometerMaterial>>,
) {
    let trace = images.add(trace_image());
    let material = materials.add(FathometerMaterial {
        params: FathometerParams::default(),
        trace,
    });
    let (left, width) = strip_percent(&crt);
    let label = |which: ScaleLabel| {
        let mut node = Node {
            position_type: PositionType::Absolute,
            left: Val::Px(4.0),
            ..default()
        };
        match which {
            ScaleLabel::Top => node.top = Val::Px(2.0),
            ScaleLabel::Bottom => node.bottom = Val::Px(2.0),
        }
        (
            Text::new(""),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(palette::PHOSPHOR_DIM),
            node,
            which,
        )
    };
    let layer_text = |which: LayerLabel| {
        let mut node = Node {
            position_type: PositionType::Absolute,
            left: Val::Px(4.0),
            ..default()
        };
        match which {
            LayerLabel::Above => node.top = Val::Px(16.0),
            LayerLabel::Below => node.bottom = Val::Px(16.0),
        }
        (
            Text::new(""),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(palette::AMBER),
            node,
            which,
        )
    };
    commands.spawn((
        Name::new("fathometer strip"),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(left),
            top: Val::Px(0.0),
            width: Val::Percent(width),
            height: Val::Percent(100.0),
            ..default()
        },
        MaterialNode(material),
        FathometerStrip,
        DespawnOnExit(AppState::Dive),
        children![
            label(ScaleLabel::Top),
            label(ScaleLabel::Bottom),
            layer_text(LayerLabel::Above),
            layer_text(LayerLabel::Below)
        ],
    ));
}

/// `PostUpdate` (in a dive): the strip's uniform, trace texture, position
/// and labels from the [`Fathometer`].
#[allow(clippy::too_many_arguments)]
fn update_strip(
    fathometer: Option<Res<Fathometer>>,
    tuning: Res<Tuned<FathometerTuning>>,
    crt: Res<Tuned<CrtTuning>>,
    tick: Res<SimTick>,
    mut strips: Query<(&mut Node, &MaterialNode<FathometerMaterial>), With<FathometerStrip>>,
    mut labels: Query<(&mut Text, &ScaleLabel), Without<LayerLabel>>,
    mut layer_labels: Query<(&mut Text, &LayerLabel), Without<ScaleLabel>>,
    mut materials: ResMut<Assets<FathometerMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(fathometer) = fathometer else {
        return;
    };
    let state = fathometer.state();
    let (left, width) = strip_percent(&crt);
    for (mut node, material) in &mut strips {
        if node.left != Val::Percent(left) || node.width != Val::Percent(width) {
            node.left = Val::Percent(left);
            node.width = Val::Percent(width);
        }
        let Some(mut m) = materials.get_mut(&material.0) else {
            continue;
        };
        // Wraps after ~2 years at 60 Hz; only feeds the shimmer.
        m.params = FathometerParams::build(state, &tuning, tick.0 as u32, TRACE_FRACTION);
        if let Some(mut image) = images.get_mut(&m.trace) {
            let texels = params::trace_texels(state, MAX_TRACE_SAMPLES);
            image.data = Some(bytemuck::cast_slice(&texels).to_vec());
        }
    }
    for (mut text, which) in &mut labels {
        let depth = match which {
            ScaleLabel::Top => state.range.top_m,
            ScaleLabel::Bottom => state.range.bottom_m,
        };
        let want = format!("{depth:.0} m");
        if text.0 != want {
            text.0 = want;
        }
    }
    for (mut text, which) in &mut layer_labels {
        let layer = match which {
            LayerLabel::Above => state.layer_above_m,
            LayerLabel::Below => state.layer_below_m,
        };
        let want = layer_label(layer, state.depth_m);
        if text.0 != want {
            text.0 = want;
        }
    }
}

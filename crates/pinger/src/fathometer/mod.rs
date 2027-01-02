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
//! full height, so the scope is never covered. On the cockpit console
//! (Q270) it draws into the fathometer's plot instead, and the console
//! letters its axes and marks in the gutters round it
//! (`console::axes::fathometer`), so its own labels go. It exists only in a
//! dive. Its labels follow a live retint of `palette.ron`.
//!
//! Per frame (`PostUpdate`), [`update_strip`] rebuilds the uniform
//! ([`FathometerParams`]: scale, caret, `v_z`, crush line, thermoclines,
//! blips, warnings, the fixed tick for shimmer) and writes the trace into a
//! `MAX_TRACE_SAMPLES × 1` `Rgba32Float` texture, one texel per sample,
//! newest first ([`params::trace_texels`]). Text labels show the depths of
//! the scale (its ends and every `label_step_m` between), the metres of
//! water above and below the hull beside the caret, and the look-ahead's
//! heading.
//!
//! The strip reads left to right as past, now, ahead (Q257). Depth runs
//! down. In the trace, time runs right to left (now at its right edge,
//! `history_s` ago at the left). Rock above the ceiling trace and below the
//! floor trace is hatched; the sub's own depth history is a faint line. The
//! caret column holds the caret, the `v_z` vector (to where the sub will be
//! in `vz_vector_s`) and a bar at the depth of Moss's current leg (from
//! [`Guidance`], while the link is up). Right of it, the look-ahead: the
//! ceiling and floor ahead of the bow as the last own ping saw them. The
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

pub use params::{FathometerParams, StripShares};

use crate::crt::CrtTuning;
use crate::palette::Palette;
use crate::perception::fathometer::{
    AheadProfile, DepthRange, Fathometer, FathometerTuning, MAX_TRACE_SAMPLES,
};
use crate::perception::guidance::Guidance;
use crate::sim::SimTick;
use crate::state::AppState;
use crate::tuning::Tuned;

/// The strip shader.
pub const FATHOMETER_SHADER: &str = "shaders/fathometer.wgsl";

/// Bind group of UI material bindings (`bevy_ui_render` draws them with
/// `SetUiMaterialBindGroup<M, 1>`).
pub const UI_MATERIAL_BIND_GROUP: u32 = 1;

/// Depth labels between the scale's ends, at most.
pub const MAX_DEPTH_LABELS: usize = 12;

/// A depth label this near an end of the scale (share of its height) is
/// left out: the end's own label is there.
const LABEL_END_MARGIN: f32 = 0.04;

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

/// Every text of the strip (sized with the console's panel).
#[derive(Component, Debug, Clone, Copy)]
struct StripText;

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

/// One of the strip's labels that move with what they describe.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum StripLabel {
    /// The n-th depth label between the scale's ends.
    Depth(usize),
    /// The water above the hull, beside the caret.
    ClearanceUp,
    /// The water below the hull, beside the caret.
    ClearanceDown,
    /// The look-ahead's heading.
    Ahead,
    /// The label at the depth of Moss's leg.
    Leg,
}

/// How the tuning shares the strip's width.
pub fn strip_shares(tuning: &FathometerTuning) -> StripShares {
    StripShares {
        trace: tuning.strip_trace_share,
        ahead: tuning.strip_ahead_share,
    }
}

/// Where `depth_m` is on the scale, in percent of its height from the top.
pub fn depth_percent(range: DepthRange, depth_m: f32) -> f32 {
    let span = (range.bottom_m - range.top_m).max(f32::EPSILON);
    (depth_m - range.top_m) / span * 100.0
}

/// The depths labelled between the scale's ends: the multiples of `step_m`
/// inside `range`, top first, without the ones that would sit on an end's
/// label. None for `step_m <= 0`.
pub fn depth_labels(range: DepthRange, step_m: f32) -> Vec<f32> {
    if step_m <= 0.0 || range.bottom_m <= range.top_m {
        return Vec::new();
    }
    let margin = LABEL_END_MARGIN * 100.0;
    let first = (range.top_m / step_m).ceil() as i64;
    let last = (range.bottom_m / step_m).floor() as i64;
    (first..=last)
        .map(|k| k as f32 * step_m)
        .filter(|d| {
            let p = depth_percent(range, *d);
            p > margin && p < 100.0 - margin
        })
        .take(MAX_DEPTH_LABELS)
        .collect()
}

/// A clearance readout: `18 M`, to the whole metre below (so it never reads
/// more water than there is); empty when the sounder has no rock in range.
pub fn clearance_label(clearance_m: Option<f32>) -> String {
    clearance_m.map_or_else(String::new, |m| format!("{:.0} M", m.max(0.0).floor()))
}

/// The look-ahead's heading: `AHEAD 045` with the bearing its ping looked
/// along, `WALL 24 M` under it when rock closes the way (range from the sub
/// now); `AHEAD ---` without a look-ahead.
pub fn ahead_label(ahead: Option<&AheadProfile>) -> String {
    let Some(a) = ahead else {
        return "AHEAD ---".to_owned();
    };
    let bearing = (a.bearing_deg.round() as i32).rem_euclid(360);
    match a.blocked_m {
        Some(wall) => format!(
            "AHEAD {bearing:03}\nWALL {:.0} M",
            (wall - a.advanced_m).max(0.0).floor()
        ),
        None => format!("AHEAD {bearing:03}"),
    }
}

/// The depth of Moss's current leg, for the strip's mark: only while the
/// link is up (a fix held through a dropout is stale, and the comms readout
/// says so).
pub fn leg_depth_m(guidance: &Guidance) -> Option<f32> {
    guidance
        .fix
        .as_ref()
        .filter(|fix| fix.link)
        .map(|fix| fix.target.pos.z)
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
            .add_systems(
                PostUpdate,
                update_strip
                    .in_set(crate::console::ConsoleSystems::Place)
                    .run_if(in_state(AppState::Dive)),
            );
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
            TextColor(Palette::default().screen_dim.color()),
            node,
            which,
            StripText,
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
            TextColor(Palette::default().caution.color()),
            node,
            which,
            StripText,
        )
    };
    let small = |color: Color| {
        (
            Text::new(""),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(color),
            StripText,
        )
    };
    let absolute = || Node {
        position_type: PositionType::Absolute,
        ..default()
    };
    let strip = commands
        .spawn((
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
                layer_text(LayerLabel::Below),
                (
                    small(Palette::default().screen.color()),
                    absolute(),
                    StripLabel::ClearanceUp
                ),
                (
                    small(Palette::default().screen.color()),
                    absolute(),
                    StripLabel::ClearanceDown
                ),
                (
                    small(Palette::default().screen.color()),
                    absolute(),
                    StripLabel::Ahead
                ),
                (
                    small(Palette::default().screen.color()),
                    absolute(),
                    StripLabel::Leg
                ),
            ],
        ))
        .id();
    for n in 0..MAX_DEPTH_LABELS {
        commands.spawn((
            small(Palette::default().screen_dim.color()),
            absolute(),
            StripLabel::Depth(n),
            ChildOf(strip),
        ));
    }
}

/// Sets a label's text, only when it changed.
fn set_text(text: &mut Mut<Text>, want: String) {
    if text.0 != want {
        text.0 = want;
    }
}

/// Sets a label's colour, only when it changed.
fn recolour(colour: &mut Mut<TextColor>, want: Color) {
    if colour.0 != want {
        colour.0 = want;
    }
}

/// The strip's moving labels.
type MovingLabels<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Text,
        &'static mut Node,
        &'static mut TextColor,
        &'static StripLabel,
    ),
    (
        Without<ScaleLabel>,
        Without<LayerLabel>,
        Without<FathometerStrip>,
    ),
>;

/// `PostUpdate` (in a dive): the strip's uniform, trace texture, position
/// and labels from the [`Fathometer`].
#[allow(clippy::too_many_arguments)]
fn update_strip(
    fathometer: Option<Res<Fathometer>>,
    guidance: Option<Res<Guidance>>,
    tuning: Res<Tuned<FathometerTuning>>,
    crt: Res<Tuned<CrtTuning>>,
    tick: Res<SimTick>,
    mut strips: Query<(&mut Node, &MaterialNode<FathometerMaterial>), With<FathometerStrip>>,
    mut labels: Query<
        (&mut Text, &mut TextColor, &ScaleLabel),
        (Without<LayerLabel>, Without<StripLabel>),
    >,
    mut layer_labels: Query<
        (&mut Text, &mut TextColor, &LayerLabel),
        (Without<ScaleLabel>, Without<StripLabel>),
    >,
    mut moving: MovingLabels,
    mut materials: ResMut<Assets<FathometerMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (console, palette, mut fonts): (
        Option<Res<crate::console::ConsoleScreen>>,
        Option<Res<Tuned<Palette>>>,
        Query<&mut TextFont, With<StripText>>,
    ),
) {
    let Some(fathometer) = fathometer else {
        return;
    };
    let palette = crate::palette::in_force(palette.as_deref());
    // On the console (Q270): the strip in the fathometer's plot; the
    // console letters its axes and marks round it (`console::axes`), so
    // its own lettering goes.
    let slot = console
        .as_deref()
        .map(|c| *c.layout.slot(crate::console::Instrument::Fathometer));
    let show = slot.is_none();
    for mut font in &mut fonts {
        if font.font_size != FontSize::Px(12.0) {
            font.font_size = FontSize::Px(12.0);
        }
    }
    // Every label follows a live retint (palette.ron): `recolour`.
    let shown = |s: String| if show { s } else { String::new() };
    let state = fathometer.state();
    let shares = strip_shares(&tuning);
    let leg = guidance.as_deref().and_then(leg_depth_m);
    let (left, width) = strip_percent(&crt);
    for (mut node, material) in &mut strips {
        let want = match slot {
            Some(s) => (
                Val::Px(s.plot.min.x),
                Val::Px(s.plot.min.y),
                Val::Px(s.plot.width()),
                Val::Px(s.plot.height()),
            ),
            None => (
                Val::Percent(left),
                Val::Px(0.0),
                Val::Percent(width),
                Val::Percent(100.0),
            ),
        };
        if (node.left, node.top, node.width, node.height) != want {
            (node.left, node.top, node.width, node.height) = want;
        }
        let Some(mut m) = materials.get_mut(&material.0) else {
            continue;
        };
        // Wraps after ~2 years at 60 Hz; only feeds the shimmer.
        m.params = FathometerParams::build(state, &tuning, tick.0 as u32, shares, leg)
            .with_palette(&palette);
        if let Some(mut image) = images.get_mut(&m.trace) {
            let texels = params::trace_texels(state, MAX_TRACE_SAMPLES);
            image.data = Some(bytemuck::cast_slice(&texels).to_vec());
        }
    }
    for (mut text, mut colour, which) in &mut labels {
        recolour(&mut colour, palette.screen_dim.color());
        let depth = match which {
            ScaleLabel::Top => state.range.top_m,
            ScaleLabel::Bottom => state.range.bottom_m,
        };
        let want = shown(format!("{depth:.0} m"));
        if text.0 != want {
            text.0 = want;
        }
    }
    for (mut text, mut colour, which) in &mut layer_labels {
        recolour(&mut colour, palette.caution.color());
        let layer = match which {
            LayerLabel::Above => state.layer_above_m,
            LayerLabel::Below => state.layer_below_m,
        };
        let want = shown(layer_label(layer, state.depth_m));
        if text.0 != want {
            text.0 = want;
        }
    }

    let depths = depth_labels(state.range, tuning.label_step_m);
    let caret = depth_percent(state.range, state.depth_m).clamp(4.0, 96.0);
    let leg_percent = leg
        .map(|d| depth_percent(state.range, d))
        .filter(|p| (0.0..=100.0).contains(p));
    for (mut text, mut node, mut color, which) in &mut moving {
        let mut tint = None;
        let want = match *which {
            // Between the scale's ends, at the left edge.
            StripLabel::Depth(n) => depths.get(n).map_or_else(String::new, |depth| {
                tint = Some(palette.screen_dim.color());
                node.left = Val::Px(4.0);
                node.top = Val::Percent(depth_percent(state.range, *depth));
                format!("{depth:.0}")
            }),
            // At the right end of the trace, above and below the caret.
            // Amber while that side's warning is on.
            StripLabel::ClearanceUp | StripLabel::ClearanceDown => {
                let up = *which == StripLabel::ClearanceUp;
                let (clearance, warning) = if up {
                    (state.clearance_up_m, state.ceiling_warning)
                } else {
                    (state.clearance_down_m, state.floor_warning)
                };
                node.right = Val::Percent((1.0 - shares.trace) * 100.0);
                node.top = Val::Percent(caret);
                node.margin = UiRect::top(Val::Px(if up { -20.0 } else { 6.0 }));
                tint = Some(if warning {
                    palette.caution.color()
                } else {
                    palette.screen.color()
                });
                clearance_label(clearance)
            }
            // At the look-ahead's top left.
            StripLabel::Ahead => {
                tint = Some(palette.screen.color());
                node.left = Val::Percent(shares.ahead * 100.0);
                node.top = Val::Px(2.0);
                node.margin = UiRect::left(Val::Px(4.0));
                ahead_label(state.ahead.as_ref())
            }
            // At the right edge, just above the leg's dashed line.
            StripLabel::Leg => leg_percent.map_or_else(String::new, |p| {
                tint = Some(palette.screen.color());
                node.right = Val::Px(4.0);
                node.top = Val::Percent(p);
                node.margin = UiRect::top(Val::Px(-16.0));
                "WAYPT".to_owned()
            }),
        };
        set_text(&mut text, shown(want));
        if let Some(tint) = tint
            && color.0 != tint
        {
            color.0 = tint;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::fathometer::AheadSample;

    const RANGE: DepthRange = DepthRange {
        top_m: 3010.0,
        bottom_m: 3110.0,
    };

    #[test]
    fn depth_labels_are_the_round_depths_between_the_ends() {
        let labels = depth_labels(RANGE, 10.0);
        // 3010 and 3110 are the ends' own labels.
        assert_eq!(labels.first(), Some(&3020.0));
        assert_eq!(labels.last(), Some(&3100.0));
        assert_eq!(labels.len(), 9);
        assert_eq!(depth_percent(RANGE, 3060.0), 50.0);
        assert!(depth_labels(RANGE, 0.0).is_empty());
        // A fine step is capped, not an unbounded list.
        assert_eq!(depth_labels(RANGE, 1.0).len(), MAX_DEPTH_LABELS);
    }

    #[test]
    fn a_clearance_never_reads_more_water_than_there_is() {
        assert_eq!(clearance_label(Some(18.9)), "18 M");
        assert_eq!(clearance_label(Some(0.4)), "0 M");
        assert_eq!(clearance_label(Some(-0.2)), "0 M");
        assert_eq!(clearance_label(None), "");
    }

    #[test]
    fn the_ahead_label_gives_the_bearing_and_the_wall_from_the_sub_now() {
        assert_eq!(ahead_label(None), "AHEAD ---");
        let mut a = AheadProfile {
            ping_t_s: 0.0,
            bearing_deg: 44.6,
            reach_m: 90.0,
            advanced_m: 6.0,
            samples: vec![AheadSample {
                range_m: 2.0,
                ceiling_m: None,
                floor_m: None,
                floor_soft: false,
            }],
            blocked_m: None,
        };
        assert_eq!(ahead_label(Some(&a)), "AHEAD 045");
        a.blocked_m = Some(30.5);
        assert_eq!(ahead_label(Some(&a)), "AHEAD 045\nWALL 24 M");
        a.bearing_deg = 359.7;
        a.blocked_m = None;
        assert_eq!(ahead_label(Some(&a)), "AHEAD 000");
    }

    #[test]
    fn default_shares_leave_a_caret_column_between_trace_and_look_ahead() {
        let s = strip_shares(&FathometerTuning::default());
        assert!(0.0 < s.trace && s.trace < s.ahead && s.ahead < 1.0);
    }
}

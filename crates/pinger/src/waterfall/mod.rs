//! The passive sonar's bearing-time display (Q254): draws the
//! [`BearingWaterfall`] in the scope tube's right margin. Rendering only:
//! everything it shows comes from that perception resource (ADR 0008 R3).
//!
//! # How it draws
//!
//! A `bevy_ui` node with a [`UiMaterial`] ([`WaterfallMaterial`],
//! `assets/shaders/waterfall.wgsl`), absolutely positioned at
//! [`waterfall_rect`]: beside the round scope, between the life-support and
//! the systems readouts, right-aligned with them. On the cockpit console
//! (Q270) it draws the record into the BTR's plot instead, with the own
//! heading mark in a band above it; the console letters the axes round it
//! (`console::axes::btr`), so its own heading and letters go. It exists
//! only in a dive.
//!
//! Per frame (`PostUpdate`), [`update_waterfall`] places the node, rebuilds
//! the uniform ([`WaterfallParams`]) and, when a row closed, rewrites the
//! record texture (`WATERFALL_BINS × MAX_WATERFALL_ROWS` `Rgba8Unorm`, the
//! newest row first; [`params::record_texels`]).
//!
//! The record: bearing runs left to right, south – west – north – east –
//! south, so north is the middle (the scope is north-up) and the letters sit
//! below it. Time runs down: now at the top, `history_s` ago at the bottom,
//! a line every 10 s. A trace's colour is its strength (SNR): dim teal,
//! cyan, yellow, red (the palette's). The triangle above the record marks the sub's own heading.

pub mod params;

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use bevy::text::FontSize;
use bevy::window::PrimaryWindow;

pub use params::WaterfallParams;

use crate::crt::{CrtLayout, CrtTuning};
use crate::hud::{HudLayout, HudPanel, HudTuning};
use crate::palette::Palette;
use crate::perception::waterfall::{
    BearingWaterfall, MAX_WATERFALL_ROWS, WATERFALL_BINS, WaterfallTuning,
};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::tuning::Tuned;

/// The instrument's shader.
pub const WATERFALL_SHADER: &str = "shaders/waterfall.wgsl";

/// Bind group of UI material bindings (`bevy_ui_render` draws them with
/// `SetUiMaterialBindGroup<M, 1>`).
pub const UI_MATERIAL_BIND_GROUP: u32 = 1;

/// The bearing letters under the record, left to right, with their position
/// as a share of the width.
pub const BEARING_LETTERS: [(&str, f32); 5] =
    [("S", 0.0), ("W", 0.25), ("N", 0.5), ("E", 0.75), ("S", 1.0)];

/// The instrument's material: the uniform and the record texture.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct WaterfallMaterial {
    /// `@group(1) @binding(0)`.
    #[uniform(0)]
    pub params: WaterfallParams,
    /// `@group(1) @binding(1)`: the record (read with `textureLoad`).
    #[texture(1, sample_type = "float", filterable = false)]
    pub record: Handle<Image>,
}

impl UiMaterial for WaterfallMaterial {
    fn fragment_shader() -> ShaderRef {
        WATERFALL_SHADER.into()
    }
}

/// The instrument's node.
#[derive(Component, Debug, Clone, Copy)]
pub struct WaterfallDisplay;

/// The display's lettering: the bearing letters and its heading (off the
/// console only).
#[derive(Component, Debug, Clone, Copy)]
struct WaterfallText;

/// Where the instrument sits on the screen `crt` describes (pixels, `y`
/// down): in the scope tube's right margin, right-aligned with the HUD's
/// right panels, centred on the scope's height, never over the round scope
/// and never over the life-support or systems readouts. `None` when there is
/// no room for it (a very narrow screen).
pub fn waterfall_rect(tuning: &WaterfallTuning, hud: &HudTuning, crt: &CrtLayout) -> Option<Rect> {
    let h = crt.viewport.y;
    let layout = HudLayout::new(hud, crt);
    let (life, systems) = (layout.rect(HudPanel::Life), layout.rect(HudPanel::Systems));
    let gap = layout.line_px;
    let right = life.max.x;
    let centre = crt.ppi_centre_px();
    // Clear of the scope's rim at the height of its centre, where it is widest.
    let left_limit = centre.x + crt.ppi_radius_px() + gap;
    let width = (tuning.width * h).min(right - left_limit);
    let top_limit = life.max.y + gap;
    let bottom_limit = systems.min.y - gap;
    let height = (tuning.height * h).min(bottom_limit - top_limit);
    if width < 48.0 || height < 48.0 {
        return None;
    }
    let top = (centre.y - 0.5 * height).clamp(top_limit, bottom_limit - height);
    Some(Rect::new(right - width, top, right, top + height))
}

/// Draws the bearing-time display. Added by the presentation plugin (render
/// modes only).
pub struct WaterfallRenderPlugin;

impl Plugin for WaterfallRenderPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            warn!("waterfall: no render app; the display is disabled");
            return;
        }
        app.add_plugins(UiMaterialPlugin::<WaterfallMaterial>::default())
            .add_systems(OnEnter(AppState::Dive), spawn_display)
            .add_systems(
                PostUpdate,
                update_waterfall
                    .in_set(crate::console::ConsoleSystems::Place)
                    .run_if(in_state(AppState::Dive)),
            );
    }
}

/// The blank record texture.
fn record_image() -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: WATERFALL_BINS as u32,
            height: MAX_WATERFALL_ROWS as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// `OnEnter(Dive)`: the display node, its material and letters.
fn spawn_display(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<WaterfallMaterial>>,
) {
    let record = images.add(record_image());
    let material = materials.add(WaterfallMaterial {
        params: WaterfallParams::default(),
        record,
    });
    let text = |s: &str, node: Node| {
        (
            Text::new(s),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(Palette::default().screen_dim.color()),
            node,
        )
    };
    let mut display = commands.spawn((
        Name::new("bearing-time display"),
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            ..default()
        },
        MaterialNode(material),
        WaterfallDisplay,
        DespawnOnExit(AppState::Dive),
    ));
    display.with_children(|parent| {
        for (letter, share) in BEARING_LETTERS {
            // Each letter is centred on its bearing: a 20 px box around it.
            parent.spawn((
                WaterfallText,
                text(
                    letter,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(share * 100.0),
                        bottom: Val::Px(0.0),
                        width: Val::Px(20.0),
                        margin: UiRect::left(Val::Px(-10.0)),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                ),
            ));
        }
        parent.spawn((
            WaterfallText,
            text(
                "PASSIVE  BEARING / TIME",
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(-16.0),
                    ..default()
                },
            ),
        ));
    });
}

/// `PostUpdate` (in a dive): the display's position, uniform and record
/// texture from the [`BearingWaterfall`].
#[allow(clippy::too_many_arguments)]
fn update_waterfall(
    record: Res<BearingWaterfall>,
    tuning: Res<Tuned<WaterfallTuning>>,
    hud: Res<Tuned<HudTuning>>,
    crt: Res<Tuned<CrtTuning>>,
    tick: Res<SimTick>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut displays: Query<(&mut Node, &MaterialNode<WaterfallMaterial>), With<WaterfallDisplay>>,
    mut materials: ResMut<Assets<WaterfallMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut drawn: Local<Option<(u64, usize)>>,
    (console, palette, mut letters): (
        Option<Res<crate::console::ConsoleScreen>>,
        Option<Res<Tuned<Palette>>>,
        Query<
            (&mut Node, &mut TextFont, &mut TextColor),
            (With<WaterfallText>, Without<WaterfallDisplay>),
        >,
    ),
) {
    let palette = crate::palette::in_force(palette.as_deref());
    // On the console (Q270): the BTR's record in its slot's plot, the own
    // heading mark in a band above it; the console draws the axes, so the
    // instrument's own letters go.
    let slot = console
        .as_deref()
        .map(|c| *c.layout.slot(crate::console::Instrument::Btr));
    let head_px = slot.map(|s| crate::console::layout::btr_head_px(s.label_px));
    for (mut node, mut font, mut colour) in &mut letters {
        let display = if slot.is_some() {
            Display::None
        } else {
            Display::Flex
        };
        if node.display != display {
            node.display = display;
        }
        if font.font_size != FontSize::Px(12.0) {
            font.font_size = FontSize::Px(12.0);
        }
        // Follows a live retint (palette.ron).
        let want = palette.screen_dim.color();
        if colour.0 != want {
            colour.0 = want;
        }
    }
    // The size of what the UI camera draws into: the window, or the replay
    // viewer's game-screen image (as the HUD does).
    let Some(size) = ui_cameras
        .iter()
        .find_map(Camera::logical_target_size)
        .or_else(|| windows.single().ok().map(Window::size))
    else {
        return;
    };
    let screen = CrtLayout::new(
        &crt,
        size,
        pinger_core::CellCoord::new(0, 0),
        Vec2::ZERO,
        0.0,
    );
    let rect = match (slot, head_px) {
        (Some(s), Some(head)) => Some(Rect::new(
            s.plot.min.x,
            s.plot.min.y - if s.tile { 0.0 } else { head },
            s.plot.max.x,
            s.plot.max.y,
        )),
        _ => waterfall_rect(&tuning, &hud, &screen),
    };
    let newest = (record.newest().map_or(0, |r| r.tick), record.rows().len());
    for (mut node, material) in &mut displays {
        let want = match rect {
            Some(r) => (
                Display::Flex,
                Val::Px(r.min.x),
                Val::Px(r.min.y),
                Val::Px(r.width()),
                Val::Px(r.height()),
            ),
            None => (Display::None, node.left, node.top, node.width, node.height),
        };
        if (node.display, node.left, node.top, node.width, node.height) != want {
            (node.display, node.left, node.top, node.width, node.height) = want;
        }
        let Some(mut m) = materials.get_mut(&material.0) else {
            continue;
        };
        // Wraps after ~2 years at 60 Hz; only feeds the hiss.
        m.params = WaterfallParams::build(&record, &tuning, tick.0 as u32).with_palette(&palette);
        if let (Some(s), Some(head)) = (slot, head_px) {
            m.params.head_px = if s.tile { 0.0 } else { head };
            m.params.foot_px = 0.0;
        }
        if *drawn != Some(newest)
            && let Some(mut image) = images.get_mut(&m.record)
        {
            image.data = Some(params::record_texels(&record));
            *drawn = Some(newest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(w: f32, h: f32) -> CrtLayout {
        CrtLayout::new(
            &CrtTuning::default(),
            Vec2::new(w, h),
            pinger_core::CellCoord::new(0, 0),
            Vec2::ZERO,
            0.0,
        )
    }

    fn overlaps(a: Rect, b: Rect) -> bool {
        a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
    }

    #[test]
    fn the_display_keeps_off_the_scope_the_readouts_and_the_fathometer() {
        let (t, hud) = (WaterfallTuning::default(), HudTuning::default());
        for (w, h) in [
            (1920.0, 1080.0),
            (1600.0, 900.0),
            (960.0, 540.0),
            (2560.0, 1080.0),
        ] {
            let crt = screen(w, h);
            let r = waterfall_rect(&t, &hud, &crt).expect("room on a 16:9 or wider screen");
            assert!(
                r.width() >= 100.0 && r.height() >= 0.4 * h,
                "{w}x{h}: {r:?}"
            );
            let layout = HudLayout::new(&hud, &crt);
            for panel in HudPanel::ALL {
                assert!(!overlaps(r, layout.rect(panel)), "{w}x{h}: over {panel:?}");
            }
            assert!(r.max.x <= crt.scope_rect().max.x, "inside the scope tube");
            // Its nearest point to the scope's centre is outside the rim.
            let c = crt.ppi_centre_px();
            let nearest = Vec2::new(c.x.clamp(r.min.x, r.max.x), c.y.clamp(r.min.y, r.max.y));
            assert!(
                nearest.distance(c) > crt.ppi_radius_px(),
                "{w}x{h}: over the scope"
            );
        }
    }

    #[test]
    fn a_screen_without_room_has_no_display() {
        let (t, hud) = (WaterfallTuning::default(), HudTuning::default());
        // 4:3: the round scope leaves no margin beside it.
        assert_eq!(waterfall_rect(&t, &hud, &screen(1024.0, 768.0)), None);
    }
}

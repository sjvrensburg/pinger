//! The cockpit HUD (P2-12): minimal phosphor readouts around the scope.
//!
//! Rendering only (ADR 0008 R3): it draws the
//! [`HudState`](crate::perception::HudState) that perception computes in
//! `FixedUpdate`, and computes nothing of its own. Windowed only; agents read
//! the same `HudState` from their observation.
//!
//! * [`layout`]: where the five panels sit (corners and side margins of the
//!   scope tube, never over the scope centre or in the fathometer strip) and
//!   what each row says: pure, tested.
//! * [`tuning`]: [`HudTuning`] (`assets/tuning/hud.ron`).
//!
//! Each panel is an absolutely positioned `bevy_ui` node with one text row
//! per line: a dim label and a value lit green, amber (warning) or red
//! (critical, failure), in the OFL monospace font VT323
//! ([`HUD_FONT`], `assets/fonts/`), with a faint phosphor halo. Positions,
//! sizes and texts are refreshed every frame from the target size (of the
//! default UI camera: the window, or the replay viewer's image), the CRT
//! layout and the `HudState`.

pub mod layout;
pub mod loading;
pub mod screens;
pub mod tuning;

use bevy::prelude::*;
use bevy::text::{FontSize, LineHeight};
use bevy::window::PrimaryWindow;

pub use layout::{HudLayout, HudLine, HudPanel, Tone, panel_lines};
pub use loading::{LOADING_TEXT, LoadingScreen, LoadingScreenPlugin};
pub use screens::{MenuCard, MenuScreenPlugin};
pub use tuning::HudTuning;

use crate::crt::{CrtLayout, CrtTuning};
use crate::palette;
use crate::perception::HudState;
use crate::state::AppState;
use crate::tuning::Tuned;

/// The HUD font (SIL OFL 1.1, see `assets/LICENSES.md`).
pub const HUD_FONT: &str = "fonts/VT323-Regular.ttf";

/// Draws the [`HudState`] in a dive. Part of
/// [`PingerPresentationPlugin`](crate::PingerPresentationPlugin), active only
/// with a real window, or offscreen in a replay export (P2-19).
pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        // A real window (tests build windowed cores on `MinimalPlugins`), or
        // a replay rendered offscreen (`--export-frames`). Agent screenshots
        // in headless-gpu keep their HUD-free screen for now.
        let mode = app.world().get_resource::<crate::RuntimeMode>().copied();
        let replay = app.world().contains_resource::<crate::runtime::ReplayRun>();
        let wanted = match mode {
            Some(crate::RuntimeMode::Windowed) => true,
            Some(crate::RuntimeMode::HeadlessGpu) => replay,
            _ => false,
        };
        if !(wanted
            && app.is_plugin_added::<bevy::window::WindowPlugin>()
            && app.is_plugin_added::<bevy::ui::UiPlugin>())
        {
            return;
        }
        app.add_systems(OnEnter(AppState::Dive), spawn_hud)
            .add_systems(Update, draw_hud.run_if(in_state(AppState::Dive)));
    }
}

/// A panel's node.
#[derive(Component, Debug, Clone, Copy)]
struct PanelNode(HudPanel);

/// One row of a panel: the label text; `value` is its value span.
#[derive(Component, Debug, Clone, Copy)]
struct HudRow {
    panel: HudPanel,
    row: usize,
    value: Entity,
}

fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::Normal => palette::PHOSPHOR,
        Tone::Dim => palette::PHOSPHOR_DIM,
        Tone::Warning => palette::AMBER,
        Tone::Danger => palette::DANGER,
    }
}

/// `OnEnter(Dive)`: one node per panel, one text row per line, all blank
/// until [`draw_hud`] fills them.
fn spawn_hud(mut commands: Commands, assets: Res<AssetServer>) {
    let font: Handle<Font> = assets.load(HUD_FONT);
    let text_font = TextFont {
        font: font.into(),
        font_size: FontSize::Px(16.0),
        ..default()
    };
    let root = commands
        .spawn((
            Name::new("hud"),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            DespawnOnExit(AppState::Dive),
        ))
        .id();
    for panel in HudPanel::ALL {
        let node = commands
            .spawn((
                Name::new(format!("hud {panel:?}")),
                PanelNode(panel),
                Node {
                    position_type: PositionType::Absolute,
                    flex_direction: FlexDirection::Column,
                    overflow: Overflow::clip(),
                    ..default()
                },
                ChildOf(root),
            ))
            .id();
        for row in 0..panel.rows() {
            let value = commands
                .spawn((
                    TextSpan::default(),
                    text_font.clone(),
                    TextColor(palette::PHOSPHOR),
                ))
                .id();
            commands
                .spawn((
                    HudRow { panel, row, value },
                    Text::default(),
                    text_font.clone(),
                    TextColor(palette::PHOSPHOR_DIM),
                    TextLayout::no_wrap(),
                    LineHeight::Px(16.0),
                    TextShadow::default(),
                    ChildOf(node),
                ))
                .add_child(value);
        }
    }
}

/// `Update` (dive): place the panels for the current window and write the
/// rows of the current [`HudState`].
#[allow(clippy::type_complexity)]
fn draw_hud(
    hud: Res<HudState>,
    tuning: Res<Tuned<HudTuning>>,
    crt: Res<Tuned<CrtTuning>>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut panels: Query<(&PanelNode, &mut Node)>,
    mut rows: Query<
        (
            &HudRow,
            &mut Text,
            &mut TextFont,
            &mut LineHeight,
            &mut TextShadow,
        ),
        Without<TextSpan>,
    >,
    mut values: Query<(&mut TextSpan, &mut TextFont, &mut TextColor), Without<HudRow>>,
) {
    // The size of what the HUD's UI camera draws into: the window, or the
    // replay viewer's game-screen image.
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
    let layout = HudLayout::new(&tuning, &screen);
    for (panel, mut node) in &mut panels {
        let r = layout.rect(panel.0);
        let want = (px(r.min.x), px(r.min.y), px(r.width()), px(r.height()));
        if (node.left, node.top, node.width, node.height) != want {
            (node.left, node.top, node.width, node.height) = want;
        }
    }
    let font_size = FontSize::Px(layout.font_px);
    let lines: Vec<(HudPanel, Vec<HudLine>)> = HudPanel::ALL
        .into_iter()
        .map(|p| (p, panel_lines(p, &hud)))
        .collect();
    for (row, mut label, mut font, mut line_height, mut shadow) in &mut rows {
        let Some(line) = lines
            .iter()
            .find(|(p, _)| *p == row.panel)
            .and_then(|(_, l)| l.get(row.row))
        else {
            continue;
        };
        if label.0 != line.label {
            label.0.clone_from(&line.label);
        }
        if font.font_size != font_size {
            font.font_size = font_size;
        }
        let lh = LineHeight::Px(layout.line_px);
        if *line_height != lh {
            *line_height = lh;
        }
        // A faint halo in the value's own colour.
        let row_glow = TextShadow {
            offset: Vec2::splat(tuning.glow_offset_px),
            color: tone_color(line.tone).with_alpha(tuning.glow_alpha),
        };
        if *shadow != row_glow {
            *shadow = row_glow;
        }
        if let Ok((mut span, mut vfont, mut color)) = values.get_mut(row.value) {
            if span.0 != line.value {
                span.0.clone_from(&line.value);
            }
            if vfont.font_size != font_size {
                vfont.font_size = font_size;
            }
            let c = tone_color(line.tone);
            if color.0 != c {
                color.0 = c;
            }
        }
    }
}

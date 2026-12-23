//! The loading screen (P4-10): shown while a generated sector is made off
//! the main thread and the dive waits for it
//! ([`SectorTask::holds_dive`](crate::trench::SectorTask::holds_dive), the
//! fixed clock held). A black CRT card: "CALIBRATING HYDROPHONE…" in
//! scope green, VT323, with the sector and campaign below and a blinking
//! cursor. Rendering only: it reads the task, never changes the game.

use bevy::prelude::*;
use bevy::text::FontSize;

use super::HUD_FONT;
use crate::palette;
use crate::trench::{SectorRequest, SectorTask};

/// The headline of the loading screen.
pub const LOADING_TEXT: &str = "CALIBRATING HYDROPHONE\u{2026}";
/// The cursor blinks with this period, wall seconds.
const BLINK_S: f32 = 0.6;

/// Draws the loading screen. Part of
/// [`PingerPresentationPlugin`](crate::PingerPresentationPlugin); needs
/// `bevy_ui`.
pub struct LoadingScreenPlugin;

impl Plugin for LoadingScreenPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<bevy::ui::UiPlugin>() {
            return;
        }
        app.add_systems(Update, loading_screen);
    }
}

/// The loading screen's root node.
#[derive(Component, Debug)]
pub struct LoadingScreen;

/// Its second line (sector, campaign, cursor).
#[derive(Component, Debug)]
struct LoadingDetail;

/// The second line's text for `request`, `seconds` into the load.
pub fn detail_line(request: &SectorRequest, seconds: f32) -> String {
    let cursor = if (seconds / BLINK_S).fract() < 0.5 {
        "_"
    } else {
        " "
    };
    match request {
        SectorRequest::Generated {
            campaign, index, ..
        } => format!(
            "SECTOR {index:02}  CAMPAIGN {:08X}  {cursor}",
            campaign.0 >> 32
        ),
        SectorRequest::Test => format!("TEST SECTOR  {cursor}"),
    }
}

/// `Update`: spawn the screen when the dive waits for a task, keep its line
/// fresh, remove it when the task is done.
fn loading_screen(
    mut commands: Commands,
    assets: Res<AssetServer>,
    tuned_palette: Option<Res<crate::tuning::Tuned<palette::Palette>>>,
    task: Option<Res<SectorTask>>,
    screens: Query<Entity, With<LoadingScreen>>,
    mut detail: Query<&mut Text, With<LoadingDetail>>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
) {
    let Some(task) = task.filter(|t| t.holds_dive()) else {
        for e in &screens {
            commands.entity(e).despawn();
        }
        return;
    };
    let line = detail_line(task.request(), task.seconds());
    if !screens.is_empty() {
        for mut t in &mut detail {
            if t.0 != line {
                t.0 = line.clone();
            }
        }
        return;
    }
    let pal = palette::in_force(tuned_palette.as_deref());
    let font: Handle<Font> = assets.load(HUD_FONT);
    // The headline is 11 em wide: it shrinks on a narrow screen (a phone).
    let width = ui_cameras.iter().find_map(Camera::logical_target_size);
    let k = width.map_or(1.0, |s| (s.x / 560.0).min(1.0));
    let text = |size: f32| TextFont {
        font: font.clone().into(),
        font_size: FontSize::Px(size * k),
        ..default()
    };
    let root = commands
        .spawn((
            Name::new("loading screen"),
            LoadingScreen,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: px(18),
                ..default()
            },
            BackgroundColor(pal.screen_face.color()),
            GlobalZIndex(100),
        ))
        .id();
    commands.spawn((
        Text::new(LOADING_TEXT),
        text(48.0),
        TextColor(pal.screen.color()),
        TextShadow {
            offset: Vec2::ZERO,
            color: pal.screen_dim.color().with_alpha(0.8),
        },
        ChildOf(root),
    ));
    commands.spawn((
        LoadingDetail,
        Text::new(line),
        text(24.0),
        TextColor(pal.screen_dim.color()),
        ChildOf(root),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::Seed;

    #[test]
    fn the_detail_line_names_the_sector_and_blinks() {
        let r = SectorRequest::Generated {
            campaign: Seed(0x1234_5678_9abc_def0),
            index: 3,
            retries: 8,
            config: Box::default(),
        };
        assert_eq!(detail_line(&r, 0.0), "SECTOR 03  CAMPAIGN 12345678  _");
        assert_eq!(detail_line(&r, 0.4), "SECTOR 03  CAMPAIGN 12345678   ");
        assert_eq!(detail_line(&SectorRequest::Test, 0.0), "TEST SECTOR  _");
    }
}

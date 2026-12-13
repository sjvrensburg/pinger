//! Cameras and on-screen presentation.

use bevy::prelude::*;
use bevy::text::FontSize;

use crate::palette;
use crate::state::AppState;

/// Everything that draws. Requires `DefaultPlugins`.
pub struct PingerPresentationPlugin;

impl Plugin for PingerPresentationPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            crate::crt::CrtPlugin,
            crate::fathometer::FathometerRenderPlugin,
            crate::hud::HudPlugin,
            crate::hud::LoadingScreenPlugin,
        ))
        .add_systems(Startup, spawn_camera)
        .add_systems(OnEnter(AppState::Title), spawn_title);
    }
}

/// The scene camera (text, sprites, UI). It draws over the CRT composite, which
/// renders first and clears the target (`crt::CRT_CAMERA_ORDER`). It is the
/// default UI camera, so UI (the fathometer strip) also draws into the
/// `headless-gpu` offscreen target, where no camera targets a window.
fn spawn_camera(mut commands: Commands) {
    commands.spawn((
        Camera2d,
        IsDefaultUiCamera,
        Camera {
            order: 0,
            clear_color: ClearColorConfig::None,
            ..default()
        },
    ));
}

/// Placeholder title card until the CRT pipeline (phase 1) exists.
fn spawn_title(mut commands: Commands) {
    commands.spawn((
        Text2d::new("PINGER"),
        TextFont {
            font_size: FontSize::Px(72.0),
            ..default()
        },
        TextColor(palette::PHOSPHOR),
        Transform::from_xyz(0.0, 24.0, 0.0),
        DespawnOnExit(AppState::Title),
    ));
    commands.spawn((
        Text2d::new("ENTER  dive        F5  sandbox"),
        TextFont {
            font_size: FontSize::Px(18.0),
            ..default()
        },
        TextColor(palette::PHOSPHOR_DIM),
        Transform::from_xyz(0.0, -36.0, 0.0),
        DespawnOnExit(AppState::Title),
    ));
}

//! Cameras and on-screen presentation.

use bevy::prelude::*;

/// Everything that draws. Requires `DefaultPlugins`.
pub struct PingerPresentationPlugin;

impl Plugin for PingerPresentationPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            crate::crt::CrtPlugin,
            crate::fathometer::FathometerRenderPlugin,
            crate::hud::HudPlugin,
            crate::hud::LoadingScreenPlugin,
            crate::hud::MenuScreenPlugin,
        ))
        .add_systems(Startup, spawn_camera);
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

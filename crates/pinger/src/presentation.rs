//! Cameras and on-screen presentation.

use bevy::prelude::*;

/// Everything that draws. Requires `DefaultPlugins`.
pub struct PingerPresentationPlugin;

impl Plugin for PingerPresentationPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            crate::crt::CrtPlugin,
            crate::fathometer::FathometerRenderPlugin,
            crate::waterfall::WaterfallRenderPlugin,
            crate::guidance::GuidanceRenderPlugin,
            crate::scope_marks::ScopeMarksPlugin,
            crate::console::ConsolePlugin,
            crate::death_scene::DeathScenePlugin,
            crate::hud::LoadingScreenPlugin,
            crate::hud::MenuScreenPlugin,
        ))
        .add_systems(Startup, (spawn_camera, keep_hud_font));
    }
}

/// A strong handle to the HUD font for the whole run (P6-07).
///
/// Every screen loads [`HUD_FONT`](crate::hud::HUD_FONT) itself. Without this
/// handle the font unloads whenever no screen shows it (a dive without the
/// HUD, between two screens), and the next load registers it with
/// bevy_text again under a new id: bevy_text 0.20 never drops the glyph
/// atlases of the old one, so every reload leaked a set of atlas images (the
/// P6-07 soak: +5 images and about 6 MB of RSS per dive).
#[derive(Resource, Debug, Clone)]
pub struct HudFontHandle(pub Handle<Font>);

fn keep_hud_font(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(HudFontHandle(assets.load(crate::hud::HUD_FONT)));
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
        // As the CRT camera (P6-07): no multisampled copy of the composite to
        // write back into before drawing over it. Text and UI are unchanged.
        Msaa::Off,
    ));
}

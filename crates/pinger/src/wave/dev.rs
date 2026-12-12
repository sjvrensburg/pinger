//! **Temporary** wave debug view (`--features dev`, windowed only), so a human
//! can watch rings before the CRT composite (P1-07) and the sandbox (P1-08b)
//! exist. Delete it when they land.
//!
//! * The phosphor display texture is drawn as a plain sprite, north up, with
//!   the logical window unwrapped (the texture wraps; the sprite's `rect`
//!   starts at the window origin). Green persistence shows in the **red**
//!   channel and amber in green: no palette, no CRT.
//! * A [`WaveFocus`] sits at `TestCavern::START` (open water in the west
//!   chamber, facing east), so the window centres there. P1-08b replaces it
//!   with the sandbox camera.
//! * `1` / `2` / `3` fire a Tick / Sweep / Pulse from the focus through
//!   `PendingCommands` (never read by the rules directly, ADR 0008 R1).
//!
//! This file may read the keyboard: it is dev tooling, exempt like `crate::dev`.

use bevy::prelude::*;
use pinger_agent_protocol::{PilotAction, PingKind};

use pinger_acoustics::fixtures::TestCavern;

use super::{WaveFocus, WavePhosphorImage, WaveSimSettings, WaveWindow};
use crate::command::PendingCommands;

/// Adds the debug sprite and ping keys. Added by `DevPlugin`.
pub struct WaveDebugViewPlugin;

impl Plugin for WaveDebugViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_view)
            .add_systems(Update, (follow_window, ping_keys));
    }
}

/// Marks the debug sprite.
#[derive(Component)]
struct WaveDebugView;

/// On-screen side of the debug view, in pixels.
const VIEW_PX: f32 = 880.0;

fn spawn_view(mut commands: Commands, image: Option<Res<WavePhosphorImage>>) {
    let Some(image) = image else { return };
    commands.spawn(WaveFocus::at(TestCavern::START.center()));
    commands.spawn((
        Sprite {
            image: image.0.clone(),
            custom_size: Some(Vec2::splat(VIEW_PX)),
            flip_y: true,
            ..default()
        },
        Transform::from_xyz(0.0, 0.0, -10.0),
        WaveDebugView,
    ));
}

/// Keep the sprite's texture rect on the logical window (texel `(x, y)` is
/// storage cell `(x, y)`; the sampler wraps).
fn follow_window(
    window: Res<WaveWindow>,
    settings: Res<WaveSimSettings>,
    mut view: Query<&mut Sprite, With<WaveDebugView>>,
) {
    let n = settings.grid_size as i32;
    let min = Vec2::new(
        window.origin.0.x.rem_euclid(n) as f32,
        window.origin.0.y.rem_euclid(n) as f32,
    );
    for mut sprite in &mut view {
        let rect = Rect::from_corners(min, min + Vec2::splat(n as f32));
        if sprite.rect != Some(rect) {
            sprite.rect = Some(rect);
        }
    }
}

fn ping_keys(keys: Res<ButtonInput<KeyCode>>, mut pending: ResMut<PendingCommands>) {
    for (key, kind) in [
        (KeyCode::Digit1, PingKind::Tick),
        (KeyCode::Digit2, PingKind::Sweep),
        (KeyCode::Digit3, PingKind::Pulse),
    ] {
        if keys.just_pressed(key) {
            info!("wave debug view: {kind:?} ping");
            pending.push_action(PilotAction::Ping {
                kind,
                aim_deg: None,
            });
        }
    }
}

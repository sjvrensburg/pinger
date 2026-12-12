//! Human controls of the sandbox (windowed only): keys and mouse become
//! commands in [`PendingCommands`] and nothing else (ADR 0008 R1). The
//! material overlay toggle (`Tab`) is presentation-only and changes no
//! command. See the table in [`crate::sandbox`].

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use pinger_agent_protocol::{PilotAction, PingKind, SandboxAction, UiCommand};

use super::overlay::MaterialOverlay;
use super::{PAN_SPEED_MPS, SANDBOX_SELECT_ID, scope_side_px, scope_to_world};
use crate::command::PendingCommands;
use crate::wave::{WaveClock, WaveSimSettings, WaveWindow};

/// `F5` on the title: select the sandbox.
pub(super) fn title_keys(keys: Res<ButtonInput<KeyCode>>, mut pending: ResMut<PendingCommands>) {
    if keys.just_pressed(KeyCode::F5) {
        pending.push_ui(UiCommand::Select {
            id: SANDBOX_SELECT_ID.into(),
        });
    }
}

#[cfg(feature = "dev")]
fn egui_wants_keyboard(egui: &Option<Res<bevy_egui::input::EguiWantsInput>>) -> bool {
    egui.as_ref().is_some_and(|e| e.wants_any_keyboard_input())
}

#[cfg(feature = "dev")]
fn egui_wants_pointer(egui: &Option<Res<bevy_egui::input::EguiWantsInput>>) -> bool {
    egui.as_ref().is_some_and(|e| e.wants_any_pointer_input())
}

/// Keyboard → pings, pan, pause, single step.
pub(super) fn sandbox_keys(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    clock: Res<WaveClock>,
    mut pending: ResMut<PendingCommands>,
    #[cfg(feature = "dev")] egui: Option<Res<bevy_egui::input::EguiWantsInput>>,
) {
    #[cfg(feature = "dev")]
    if egui_wants_keyboard(&egui) {
        return;
    }
    for (key, kind) in [
        (KeyCode::Digit1, PingKind::Tick),
        (KeyCode::Digit2, PingKind::Sweep),
        (KeyCode::Digit3, PingKind::Pulse),
    ] {
        if keys.just_pressed(key) {
            pending.push_action(PilotAction::Ping {
                kind,
                aim_deg: None,
            });
        }
    }

    let mut dir = Vec2::ZERO;
    for (key, d) in [
        (KeyCode::ArrowLeft, Vec2::NEG_X),
        (KeyCode::ArrowRight, Vec2::X),
        (KeyCode::ArrowUp, Vec2::Y),
        (KeyCode::ArrowDown, Vec2::NEG_Y),
    ] {
        if keys.pressed(key) {
            dir += d;
        }
    }
    if dir != Vec2::ZERO {
        let fast = if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
            4.0
        } else {
            1.0
        };
        let d = dir.normalize() * PAN_SPEED_MPS * fast * time.delta_secs();
        pending.push_ui(UiCommand::Sandbox {
            action: SandboxAction::Pan {
                dx_m: d.x,
                dy_m: d.y,
            },
        });
    }

    if keys.just_pressed(KeyCode::Space) {
        pending.push_ui(UiCommand::Sandbox {
            action: SandboxAction::SetPaused {
                paused: !clock.paused,
            },
        });
    }
    if keys.just_pressed(KeyCode::Period) {
        pending.push_ui(UiCommand::Sandbox {
            action: SandboxAction::Step { substeps: 1 },
        });
    }
}

/// Left click inside the scope: a Pulse at the cursor.
pub(super) fn sandbox_mouse(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    settings: Res<WaveSimSettings>,
    window: Res<WaveWindow>,
    mut pending: ResMut<PendingCommands>,
    #[cfg(feature = "dev")] egui: Option<Res<bevy_egui::input::EguiWantsInput>>,
) {
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    #[cfg(feature = "dev")]
    if egui_wants_pointer(&egui) {
        return;
    }
    let Ok(win) = windows.single() else { return };
    let Some(cursor) = win.cursor_position() else {
        return;
    };
    let Some((camera, at)) = cameras.iter().next() else {
        return;
    };
    let Ok(p) = camera.viewport_to_world_2d(at, cursor) else {
        return;
    };
    let side = scope_side_px(win.size());
    if let Some(w) = scope_to_world(p, side, window.origin, settings.grid_size) {
        pending.push_ui(UiCommand::Sandbox {
            action: SandboxAction::PingAt {
                kind: PingKind::Pulse,
                x_m: w.x,
                y_m: w.y,
            },
        });
    }
}

/// `Tab`: material overlay on/off.
pub(super) fn toggle_overlay(
    keys: Res<ButtonInput<KeyCode>>,
    mut overlay: ResMut<MaterialOverlay>,
) {
    if keys.just_pressed(KeyCode::Tab) {
        overlay.visible = !overlay.visible;
        info!(
            "sandbox: material overlay {}",
            if overlay.visible { "on" } else { "off" }
        );
    }
}

//! Developer-only tooling, compiled in with `--features dev` (`cargo dev`).
//!
//! Bevy's FPS overlay lives behind `bevy_dev_tools/render`, which also pulls in
//! a 3D-only debug pipeline we do not build, so frame times are logged to the
//! terminal instead. The egui inspector and on-screen overlay arrive in P0-06.

use bevy::diagnostic::{FrameTimeDiagnosticsPlugin, LogDiagnosticsPlugin};
use bevy::prelude::*;

pub struct DevPlugin;

impl Plugin for DevPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            FrameTimeDiagnosticsPlugin::default(),
            LogDiagnosticsPlugin {
                wait_duration: std::time::Duration::from_secs(5),
                ..default()
            },
        ));
    }
}

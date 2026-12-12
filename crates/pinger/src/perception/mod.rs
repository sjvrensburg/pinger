//! Everything the player can perceive, as data (ADR 0008 R3).
//!
//! Renderers and audio draw these; agents get them serialised in their
//! observations. Perception systems run last in `FixedUpdate`, after the wave
//! backend ([`PerceptionSystems`]), and read only what the player could see or
//! hear: never materials, hidden pending state or other world truth.
//!
//! | Module | Data | Since |
//! |---|---|---|
//! | [`scope`] | [`ScopeObservation`]: the phosphor persistence of the wave window, downsampled and quantised | P1-13 |
//! | [`screenshot`] | [`ScreenshotObservation`]: the whole CRT screen read back from the GPU (`headless-gpu`), as PNG on the wire | P1-14 |
//!
//! The fathometer and HUD (phase 2), `HeardCue`s (P3-10) and the `UiScreen`
//! (P6-01) follow.

pub mod scope;
pub mod screenshot;

use bevy::prelude::*;

pub use scope::{LatestScope, ScopeCapture, ScopeObservation, ScopeQuantisation, ScopeTuning};
pub use screenshot::{
    LatestScreenshot, SCREENSHOT_LAG_TICKS, ScreenshotCapture, ScreenshotObservation,
};

use crate::wave::WaveSystems;

/// Perception systems in `FixedUpdate`, after [`WaveSystems::Backend`].
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum PerceptionSystems {
    /// [`scope::capture_scope`]: builds the [`ScopeObservation`] on request.
    Scope,
}

/// Perception data. Part of [`PingerCorePlugin`](crate::PingerCorePlugin);
/// headless-safe. Its tunables ([`ScopeTuning`]) are registered by
/// [`GameTunablesPlugin`](crate::tuning::GameTunablesPlugin).
///
/// Screenshots need a render target ([`OffscreenTarget`](crate::runtime::OffscreenTarget),
/// `headless-gpu`); elsewhere [`ScreenshotCapture`] does nothing and
/// [`LatestScreenshot`] stays empty.
///
/// Perception data is derived from hashed state and is not gameplay state, so
/// it adds nothing to the determinism checksum.
pub struct PerceptionPlugin;

impl Plugin for PerceptionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ScopeCapture>()
            .init_resource::<LatestScope>()
            .init_resource::<ScreenshotCapture>()
            .init_resource::<LatestScreenshot>()
            .add_systems(
                Last,
                screenshot::request_screenshot.run_if(screenshot::screenshot_requested),
            )
            .add_observer(screenshot::receive_screenshot)
            .configure_sets(
                FixedUpdate,
                PerceptionSystems::Scope.after(WaveSystems::Backend),
            )
            .add_systems(
                FixedUpdate,
                scope::capture_scope
                    .in_set(PerceptionSystems::Scope)
                    .run_if(scope::capture_requested),
            );
    }
}

//! Everything the player can perceive, as data (ADR 0008 R3).
//!
//! Renderers and audio draw these; agents get them serialised in their
//! observations. Perception systems run late in `FixedUpdate`, after the
//! systems whose output they read ([`PerceptionSystems`]: the wave backend,
//! the vessel step), and read only what the player could see, hear or feel:
//! never materials, hidden pending state or other world truth.
//!
//! | Module | Data | Since |
//! |---|---|---|
//! | [`scope`] | [`ScopeObservation`]: the phosphor persistence of the wave window, downsampled and quantised | P1-13 |
//! | [`screenshot`] | [`ScreenshotObservation`]: the whole CRT screen read back from the GPU (`headless-gpu`), as PNG on the wire | P1-14 |
//! | [`impact`] | [`ImpactObservation`]: the last hull impact as felt (when, how hard, which side, whether it hurt) and a count | P2-13 |
//!
//! The fathometer and HUD (phase 2), `HeardCue`s (P3-10) and the `UiScreen`
//! (P6-01) follow.

pub mod impact;
pub mod scope;
pub mod screenshot;

use bevy::prelude::*;

pub use impact::{ImpactFeel, ImpactObservation, ImpactSeverity, ImpactSide};
pub use scope::{LatestScope, ScopeCapture, ScopeObservation, ScopeQuantisation, ScopeTuning};
pub use screenshot::{
    LatestScreenshot, SCREENSHOT_LAG_TICKS, ScreenshotCapture, ScreenshotObservation,
};

use crate::state::AppState;
use crate::vessel::VesselSystems;
use crate::wave::WaveSystems;

/// Perception systems in `FixedUpdate`, after [`WaveSystems::Backend`].
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum PerceptionSystems {
    /// [`scope::capture_scope`]: builds the [`ScopeObservation`] on request.
    Scope,
    /// [`ImpactObservation`] from this tick's hull impacts, right after
    /// [`VesselSystems::Step`].
    Impact,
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
            .init_resource::<ImpactObservation>()
            .add_systems(
                Last,
                screenshot::request_screenshot.run_if(screenshot::screenshot_requested),
            )
            .add_observer(screenshot::receive_screenshot)
            .configure_sets(
                FixedUpdate,
                (
                    PerceptionSystems::Scope.after(WaveSystems::Backend),
                    PerceptionSystems::Impact.after(VesselSystems::Step),
                ),
            )
            .add_systems(OnEnter(AppState::Dive), impact::reset_impacts)
            .add_systems(
                FixedUpdate,
                impact::feel_impacts.in_set(PerceptionSystems::Impact),
            )
            .add_systems(
                FixedUpdate,
                scope::capture_scope
                    .in_set(PerceptionSystems::Scope)
                    .run_if(scope::capture_requested),
            );
    }
}

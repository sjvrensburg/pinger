//! PINGER game crate: Bevy integration of the engine-free `pinger_*` crates.
//!
//! Plugins are split so that game logic can run headless in tests:
//!
//! * [`PingerCorePlugin`]: states and game rules. Needs only `MinimalPlugins`
//!   + `StatesPlugin`; safe for headless integration tests.
//! * [`PingerPresentationPlugin`]: cameras, rendering, UI. Needs `DefaultPlugins`.
//!
//! Planned plugin modules (see `docs/architecture.md`): `wave` (GPU FDTD +
//! phosphor, phase 1), `trench` (slice streaming, phase 2), `vessel` (phase 2),
//! `fathometer`/`hud` (phase 2), `ai` (phase 3), `audio` (phase 5),
//! `dive` (phase 6).

pub mod cli;
pub mod command;
pub mod determinism;
pub mod palette;
pub mod presentation;
pub mod runtime;
pub mod sim;
pub mod state;
pub mod testing;
pub mod tuning;

#[cfg(feature = "dev")]
pub mod dev;

pub use cli::LaunchOptions;
pub use presentation::PingerPresentationPlugin;
pub use runtime::{RuntimeMode, build_app};
pub use sim::SimTick;
pub use state::{AppState, PingerCorePlugin};

/// Build the full windowed game.
pub fn app() -> bevy::app::App {
    build_app(&LaunchOptions::default())
}

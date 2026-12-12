//! PINGER game crate: Bevy integration of the engine-free `pinger_*` crates.
//!
//! Plugins are split so that game logic can run headless in tests:
//!
//! * [`PingerCorePlugin`]: states and game rules. Needs only `MinimalPlugins`
//!   + `StatesPlugin`; safe for headless integration tests.
//! * [`PingerPresentationPlugin`]: cameras, rendering, UI. Needs `DefaultPlugins`.
//!
//! * [`wave::WavePlugin`] (part of the core plugin): the fixed-tick wave clock,
//!   pings and window in every mode, plus the GPU backend when the runtime renders.
//!
//! * [`crt::CrtPlugin`] (part of the presentation plugin): the CRT composite
//!   that draws the phosphor display texture as a PPI scope.
//!
//! * [`perception::PerceptionPlugin`] (part of the core plugin): what the
//!   player perceives, as data (the scope observation, P1-13).
//!
//! * [`trench`]: the [`trench::CurrentSector`] being dived (P2-09 adds slice streaming).
//!
//! Planned plugin modules (see `docs/architecture.md`): `vessel` (phase 2),
//! `fathometer`/`hud` (phase 2), `ai` (phase 3), `audio` (phase 5),
//! `dive` (phase 6).

pub mod cli;
pub mod command;
pub mod crt;
pub mod determinism;
pub mod palette;
pub mod perception;
pub mod presentation;
pub mod runtime;
pub mod sandbox;
pub mod sim;
pub mod state;
pub mod testing;
pub mod trench;
pub mod tuning;
pub mod wave;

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

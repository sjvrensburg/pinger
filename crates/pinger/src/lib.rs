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

use bevy::prelude::*;

pub mod palette;
pub mod presentation;
pub mod sim;
pub mod state;
pub mod testing;

#[cfg(feature = "dev")]
mod dev;

pub use presentation::PingerPresentationPlugin;
pub use sim::SimTick;
pub use state::{AppState, PingerCorePlugin};

/// Build the full windowed game.
pub fn app() -> App {
    let mut app = App::new();
    app.insert_resource(ClearColor(Color::BLACK)).add_plugins((
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "PINGER".into(),
                    resolution: UVec2::new(1600, 900).into(),
                    ..default()
                }),
                ..default()
            })
            // The CRT look is built from crisp texels; never filter them.
            .set(ImagePlugin::default_nearest()),
        PingerCorePlugin,
        PingerPresentationPlugin,
    ));
    #[cfg(feature = "dev")]
    app.add_plugins(dev::DevPlugin);
    app
}

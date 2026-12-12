//! Headless integration test: the core plugin runs without a window or GPU.
//! Use this pattern for scenario tests (P0-07, P3-09).

use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use pinger::{AppState, PingerCorePlugin};

fn headless_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, PingerCorePlugin));
    app
}

#[test]
fn boot_hands_over_to_title() {
    let mut app = headless_app();
    app.update(); // Boot: finish_boot queues the transition
    app.update(); // transition applied
    let state = app.world().resource::<State<AppState>>();
    assert_eq!(*state.get(), AppState::Title);
}

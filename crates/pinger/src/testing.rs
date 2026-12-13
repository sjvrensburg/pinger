//! Helpers for driving the game headlessly, one fixed tick at a time (P0-07).
//!
//! Used by the integration tests in `crates/pinger/tests` and by the headless
//! runtime modes. In a headless app the harness owns time: one
//! [`App::update`] advances virtual time by exactly one fixed timestep, so
//! `FixedUpdate` runs once per update (ADR 0008 R2 and R6).

use bevy::prelude::*;

use crate::cli::LaunchOptions;
use crate::runtime::{RuntimeMode, build_app, prepare_manual, update_once};
use crate::sim::SimTick;

/// The `headless-cpu` runtime mode (P0-08) with seed 0, ready to step.
pub fn headless_app() -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    })
}

/// A headless app for `opts` (whose mode must be headless), ready to step.
pub fn headless_app_with(opts: &LaunchOptions) -> App {
    assert!(
        opts.mode.is_headless(),
        "headless_app_with needs a headless mode"
    );
    let mut app = build_app(opts);
    prepare_manual(&mut app);
    app
}

/// Current fixed tick of `app`.
pub fn sim_tick(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

/// Advance `app` by exactly `n` fixed ticks.
///
/// Returns the number of `update()` calls this took. That is `n`, except on a
/// fresh app, where Bevy's first update only starts the clock.
///
/// While a menu holds the clock ([`crate::flow::menu`], P6-04) it runs one
/// update (which handles the menu's commands) and stops short of `n` if
/// the menu stays open.
///
/// # Panics
/// If the fixed loop does not advance (for example when the app was not built
/// for a headless runtime mode).
pub fn step_fixed(app: &mut App, n: u64) -> u64 {
    let target = sim_tick(app) + n;
    let max_updates = n + 2;
    let mut updates = 0;
    while sim_tick(app) < target {
        if updates > 0 && crate::flow::clock_held(app.world()) {
            return updates;
        }
        assert!(
            updates < max_updates,
            "step_fixed: fixed loop stalled at tick {} (wanted {target})",
            sim_tick(app)
        );
        update_once(app);
        updates += 1;
    }
    assert_eq!(sim_tick(app), target, "step_fixed overshot");
    updates
}

/// Step one fixed tick at a time until `pred` holds, for at most `max_ticks`.
///
/// Returns the number of ticks stepped, or `None` if `pred` never held.
/// `pred` is checked before the first step too.
pub fn run_until(
    app: &mut App,
    mut pred: impl FnMut(&World) -> bool,
    max_ticks: u64,
) -> Option<u64> {
    for stepped in 0..=max_ticks {
        if pred(app.world()) {
            return Some(stepped);
        }
        if stepped < max_ticks {
            step_fixed(app, 1);
        }
    }
    None
}

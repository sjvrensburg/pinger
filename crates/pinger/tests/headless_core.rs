//! Headless integration tests: the core plugin runs without a window or GPU,
//! stepped one fixed tick at a time. Use this pattern for scenario tests.

use bevy::prelude::*;
use pinger::testing::{headless_app, run_until, sim_tick, step_fixed};
use pinger::{AppState, SimTick};

#[test]
fn boot_hands_over_to_title() {
    let mut app = headless_app();
    let ticks = run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Title,
        10,
    );
    assert!(ticks.is_some(), "never reached Title");
}

#[derive(Resource, Default)]
struct FixedRuns(u64);

fn count_fixed(mut runs: ResMut<FixedRuns>) {
    runs.0 += 1;
}

#[test]
fn fixed_update_runs_exactly_once_per_step() {
    let mut app = headless_app();
    app.init_resource::<FixedRuns>()
        .add_systems(FixedUpdate, count_fixed);

    step_fixed(&mut app, 1); // warm-up: the very first update only starts the clock
    let before = app.world().resource::<FixedRuns>().0;
    assert_eq!(before, 1);

    for n in [1, 7, 60, 600] {
        let start = app.world().resource::<FixedRuns>().0;
        let updates = step_fixed(&mut app, n);
        assert_eq!(updates, n, "one update must be one fixed tick");
        assert_eq!(app.world().resource::<FixedRuns>().0 - start, n);
    }
    assert_eq!(sim_tick(&app), app.world().resource::<FixedRuns>().0);
    assert_eq!(app.world().resource::<SimTick>().0, 1 + 1 + 7 + 60 + 600);
}

#[test]
fn fixed_timestep_is_sixty_hertz() {
    let app = headless_app();
    let dt = app.world().resource::<Time<Fixed>>().timestep();
    assert_eq!(dt, Time::<Fixed>::from_hz(60.0).timestep());
}

#[test]
fn run_until_reports_failure() {
    let mut app = headless_app();
    assert_eq!(run_until(&mut app, |_| false, 5), None);
    assert_eq!(run_until(&mut app, |_| true, 5), Some(0));
}

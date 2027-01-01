//! No two systems of a fixed tick may touch the same data with no order
//! between them (Q350): Bevy then runs them in whichever order its
//! threads pick, and the same seed and commands give two checksums, now and
//! then, on a busy machine. The order is in `pinger::order`.
//!
//! The names of the systems are compiled in only with Bevy's `debug` feature:
//! `cargo test -p pinger --features bevy/debug --test schedule_order`.

use std::collections::BTreeMap;

use bevy::prelude::*;
use pinger::testing::{headless_app, step_fixed};

/// Every pair of `schedule`'s systems that conflicts with no order, named.
fn unordered(app: &App, schedule: &str) -> Vec<String> {
    let world = app.world();
    let schedules = world.resource::<Schedules>();
    let (_, s) = schedules
        .iter()
        .find(|(l, _)| format!("{l:?}") == schedule)
        .expect("the schedule has run");
    let names: BTreeMap<_, _> = s
        .systems()
        .expect("it is built")
        .map(|(key, s)| (key, s.name().to_string()))
        .collect();
    assert!(names.len() > 20 || schedule != "FixedUpdate", "{names:?}");
    s.graph()
        .conflicting_systems()
        .iter()
        .map(|(a, b, on)| {
            let on: Vec<String> = on
                .iter()
                .filter_map(|id| world.components().get_name(*id))
                .map(|n| n.to_string())
                .collect();
            format!("{} | {} | {}", names[a], names[b], on.join(", "))
        })
        .collect()
}

#[test]
fn every_conflict_of_a_tick_has_an_order() {
    let mut app = headless_app();
    step_fixed(&mut app, 2);
    // `FixedLast` is left out: its systems add up (`StateHash::add`).
    for schedule in ["FixedFirst", "FixedPreUpdate", "FixedUpdate"] {
        let pairs = unordered(&app, schedule);
        assert!(
            pairs.is_empty(),
            "{} pairs of {schedule} have no order (see pinger::order):\n{}",
            pairs.len(),
            pairs.join("\n")
        );
    }
}

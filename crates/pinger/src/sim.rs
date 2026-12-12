//! The fixed simulation tick: the game's only clock for rules (ADR 0008 R2).
//!
//! Every rule that affects outcomes runs in `FixedUpdate` at
//! [`FIXED_TICK_HZ`](pinger_core::units::FIXED_TICK_HZ). [`SimTick`] counts those
//! ticks; commands, logs, checksums and replays are all keyed by it.

use bevy::prelude::*;
use pinger_core::units::FIXED_TICK_HZ;

/// Number of fixed ticks completed since the app started.
///
/// Incremented in `FixedFirst`, so during a tick's `FixedUpdate` it holds that
/// tick's 1-based index; tick 0 means "no fixed tick has run yet".
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SimTick(pub u64);

/// Fixed clock setup, shared by every runtime mode.
pub struct SimClockPlugin;

impl Plugin for SimClockPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_hz(FIXED_TICK_HZ))
            .init_resource::<SimTick>()
            .add_systems(FixedFirst, advance_tick);
    }
}

pub(crate) fn advance_tick(mut tick: ResMut<SimTick>) {
    tick.0 += 1;
}

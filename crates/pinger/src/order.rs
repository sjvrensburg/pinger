//! One order for the systems that share a tick's data (Q350).
//!
//! Bevy runs two systems that conflict on data and have no order between them
//! in whichever order the threads pick. The order in which a tick's sounds are
//! written is the order the store ([`crate::acoustics::SoundsInFlight`]) keeps
//! them in, and that is in the checksum and in what creatures fuse; so on a
//! busy machine one seed and one command log did not always give one dive.
//! Each module orders itself against what it needs; this one makes the order
//! total:
//!
//! 1. **Who makes sounds, and who hurts the hull**, one after the other: the
//!    vessel, the Listener's touch, the creatures' own sounds, the decoys, the
//!    recorders, the sounder; then the store records them.
//! 2. **The pings reach the wave** once the creatures, the decoys and the
//!    recorders have written their sounds.
//! 3. **The brains come last**: what they decide shows on the next tick, and
//!    the bodies they redraw are in the wave from then on.
//!
//! `tests/schedule_order.rs` fails when two systems of `FixedUpdate` conflict
//! with no order between them. Order a new system against these sets. Only
//! systems that never run in the same state may be marked `ambiguous_with`.
//! (`FixedLast` needs none of it: checksum contributions are added up.)

use bevy::prelude::*;

use crate::acoustics::AcousticsSystems;
use crate::ai::{AiSystems, ListenerBodySystems};
use crate::flow::FlowSystems;
use crate::perception::PerceptionSystems;
use crate::recorders::RecorderSystems;
use crate::settings::SettingsSystems;
use crate::vessel::{ClatterSystems, VesselSystems};
use crate::wave::WaveSystems;

/// The order of a tick. See the [module docs](self).
pub struct SimOrderPlugin;

impl Plugin for SimOrderPlugin {
    fn build(&self, app: &mut App) {
        app.configure_sets(
            FixedUpdate,
            (
                VesselSystems::Step,
                PerceptionSystems::Thermocline,
                ListenerBodySystems::Contact,
                AiSystems::Emit,
                ClatterSystems::Step,
                RecorderSystems::Step,
                PerceptionSystems::Fathometer,
                AcousticsSystems::Record,
            )
                .chain(),
        )
        .configure_sets(
            FixedUpdate,
            WaveSystems::Commands.after(RecorderSystems::Step),
        )
        .configure_sets(
            FixedUpdate,
            FlowSystems::Rules.after(SettingsSystems::Apply),
        )
        .configure_sets(
            FixedUpdate,
            AiSystems::Think
                .after(ListenerBodySystems::Overlay)
                .after(PerceptionSystems::Impact)
                .after(PerceptionSystems::Hud)
                .after(PerceptionSystems::Fathometer)
                .after(PerceptionSystems::Passive)
                .after(PerceptionSystems::Hearing)
                .after(PerceptionSystems::Bearings),
        );
    }
}

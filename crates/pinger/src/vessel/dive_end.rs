//! The end of a dive (B3, P3-06, P6-01): what kills the sub, and what
//! happens on the tick it dies. The flow that follows (the death sequence,
//! the debrief) is [`crate::flow`]'s.
//!
//! # Fail triggers
//! A resource's **failure** alarm (`resources.ron`, P2-06; edge-triggered,
//! never re-armed) ends the dive on the tick it fires ([`ends_dive`]):
//!
//! | Alarm | Level (default) | Cause |
//! |---|---|---|
//! | hull | `hull_alarms.failure` (0 %) | [`DiveEndCause::Listener`] if a Listener's hit took hull within `flow.ron` `listener_blame_s` (3 s) before, else [`DiveEndCause::HullBreached`] (rock, depth, a Latcher) |
//! | O2 | `oxygen_alarms.failure` (0 %) | [`DiveEndCause::O2Exhausted`] |
//! | CO2 | `co2_alarms.failure` (5 %) | [`DiveEndCause::Co2Blackout`] |
//! | battery | `battery_alarms.failure` (0 %) | [`DiveEndCause::BatteryDead`] |
//!
//! A `failure: None` threshold turns that death off. The cabin temperature
//! cannot fail. Several failures on one tick: the first alarm in the
//! resources model's order (battery, O2, CO2, hull) names the cause.
//! Decisions: open questions Q52, Q108, Q109.
//!
//! **A dock that has begun saves a pilot whose air runs out** (Q313): while
//! the buoy's dock is counting ([`RecorderState::docking`]) the O2 failure
//! does not end the dive, so Moss's "bringing you up" is true. If the dock
//! breaks (the sub leaves or speeds up) with the air still out, the dive
//! ends on the next tick ([`dive_ends`]). Only the air waits: the hull, the
//! CO2 and the battery end the dive at the buoy as anywhere else.
//!
//! [`RecorderState::docking`]: crate::recorders::RecorderState::docking
//!
//! # On the tick it dies
//! * [`DiveEnded`] (a resource: the cause and the tick) is inserted by the
//!   vessel step on the tick the alarm fires, and stays until a new dive or
//!   briefing begins (so the debrief and its observation still carry it).
//!   It is gameplay state, so it is hashed.
//! * From the next tick on the sub **takes no more commands**: the vessel
//!   steps with [`dead_command`] instead of the pilot's (every switch off,
//!   no throttle or yaw, no actions, the trim lever where it was, so no
//!   pumps start). It drifts dark wherever the water takes it, through the
//!   death sequence. The commands still go into the log, so a replay stays
//!   exact.
//! * The pilot knows: the HUD's alerts panel leads with `DIVE OVER` and the
//!   cause, and the fair observation carries `dive_end` and a `dive_ended`
//!   event ([`crate::agent`]).
//!
//! [`HullBlame`] remembers the last Listener hit for the attribution.

use bevy::prelude::*;
use pinger_agent_protocol::{DiveEndCause, PilotCommand, TrimSetting};
use pinger_core::StableHasher;
use pinger_vessel::{ResourceEvent, ResourceKind, Severity, TrimState};

use super::Vessel;
use crate::ai::ListenerContact;
use crate::determinism::StateHash;
use crate::flow::cause_code;

/// The dive is over: why and when. See the [module docs](self).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiveEnded {
    /// Why.
    pub cause: DiveEndCause,
    /// The fixed tick it ended on.
    pub tick: u64,
}

impl DiveEnded {
    /// The protocol's (fair) view of it.
    pub fn observation(&self) -> pinger_agent_protocol::DiveEnd {
        pinger_agent_protocol::DiveEnd {
            tick: self.tick,
            cause: self.cause,
        }
    }

    /// Feed into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write(&[cause_code(self.cause)]).write_u64(self.tick);
    }
}

/// The last time a Listener's hit took hull this dive (P6-01): a hull that
/// fails soon after is the Listener's doing. Hashed while it exists.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HullBlame {
    /// The fixed tick of the last Listener hit.
    pub listener_tick: u64,
}

impl HullBlame {
    /// Whether a hull failure at `tick` is the Listener's, with a blame
    /// window of `window_ticks`.
    pub fn listener_at(&self, tick: u64, window_ticks: u64) -> bool {
        tick >= self.listener_tick && tick - self.listener_tick <= window_ticks
    }
}

/// The cause a resource event ends the dive with, if it does (see the
/// [module docs](self#fail-triggers)). `listener` says whether a Listener's
/// hit is to blame for the hull.
pub fn ends_dive(event: &ResourceEvent, listener: bool) -> Option<DiveEndCause> {
    if event.severity != Severity::Failure {
        return None;
    }
    match event.kind {
        ResourceKind::Hull if listener => Some(DiveEndCause::Listener),
        ResourceKind::Hull => Some(DiveEndCause::HullBreached),
        ResourceKind::Oxygen => Some(DiveEndCause::O2Exhausted),
        ResourceKind::Co2 => Some(DiveEndCause::Co2Blackout),
        ResourceKind::Battery => Some(DiveEndCause::BatteryDead),
        ResourceKind::Temperature => None,
    }
}

/// The cause the dive ends with on this tick, if it does: the first of this
/// tick's `alarms` that ends it, or the air that ran out while a dock that has
/// since broken was holding the end off (Q313, see the
/// [module docs](self#fail-triggers)). `air_out` says whether the O2 failure
/// alarm has fired this dive, `docking` whether the dock is counting.
pub fn dive_ends(
    alarms: &[ResourceEvent],
    listener: bool,
    air_out: bool,
    docking: bool,
) -> Option<DiveEndCause> {
    alarms
        .iter()
        .filter_map(|a| ends_dive(a, listener))
        .find(|c| !(docking && *c == DiveEndCause::O2Exhausted))
        .or_else(|| (air_out && !docking).then_some(DiveEndCause::O2Exhausted))
}

/// The command a sub whose dive has ended steps with: everything off and
/// still, no actions, the trim lever left where it is (moving it would start
/// the pumps).
pub fn dead_command(vessel: &Vessel) -> PilotCommand {
    PilotCommand {
        throttle: 0.0,
        yaw: 0.0,
        trim: match vessel.state.trim {
            TrimState::Positive => TrimSetting::Positive,
            TrimState::Neutral => TrimSetting::Neutral,
            TrimState::Negative => TrimSetting::Negative,
        },
        silent_running: false,
        scrubber: false,
        heater: false,
        thrusters: false,
        actions: Vec::new(),
    }
}

/// `OnEnter(Dive)`: a new dive has not ended, and nothing has hit it.
pub(super) fn clear_dive_end(mut commands: Commands) {
    commands.remove_resource::<DiveEnded>();
    commands.remove_resource::<HullBlame>();
}

/// `OnExit(Dive)`: the blame goes with the dive ([`DiveEnded`] stays for the
/// debrief; [`crate::flow`] clears it).
pub(super) fn clear_blame(mut commands: Commands) {
    commands.remove_resource::<HullBlame>();
}

/// `FixedUpdate` (in a dive, after the Listener's contact): remember the
/// tick of this tick's Listener hit, if it took hull.
pub(super) fn record_listener_hits(
    mut contacts: MessageReader<ListenerContact>,
    mut commands: Commands,
) {
    if let Some(hit) = contacts.read().filter(|c| c.damage_pct > 0.0).last() {
        commands.insert_resource(HullBlame {
            listener_tick: hit.tick,
        });
    }
}

/// Checksum contribution, only once the dive has ended (so runs that never
/// end keep their checksums), and of the blame once there is one.
pub(super) fn hash_dive_end(
    end: Option<Res<DiveEnded>>,
    blame: Option<Res<HullBlame>>,
    mut hash: ResMut<StateHash>,
) {
    if let Some(end) = end {
        hash.add("dive_end", |h| end.hash_into(h));
    }
    if let Some(b) = blame {
        hash.add("dive_end.blame", |h| {
            h.write_u64(b.listener_tick);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::TrenchPos;
    use pinger_vessel::{MotionTuning, ResourceTuning};

    #[test]
    fn failures_end_the_dive_with_their_cause() {
        for kind in ResourceKind::ALL {
            for severity in [Severity::Warning, Severity::Critical, Severity::Failure] {
                for listener in [false, true] {
                    let e = ResourceEvent { kind, severity };
                    let want = match (kind, severity) {
                        (_, Severity::Warning | Severity::Critical) => None,
                        (ResourceKind::Hull, _) if listener => Some(DiveEndCause::Listener),
                        (ResourceKind::Hull, _) => Some(DiveEndCause::HullBreached),
                        (ResourceKind::Oxygen, _) => Some(DiveEndCause::O2Exhausted),
                        (ResourceKind::Co2, _) => Some(DiveEndCause::Co2Blackout),
                        (ResourceKind::Battery, _) => Some(DiveEndCause::BatteryDead),
                        (ResourceKind::Temperature, _) => None,
                    };
                    assert_eq!(ends_dive(&e, listener), want, "{e:?} {listener}");
                }
            }
        }
    }

    #[test]
    fn a_dock_that_counts_holds_off_the_air_and_nothing_else() {
        let fail = |kind| ResourceEvent {
            kind,
            severity: Severity::Failure,
        };
        let o2 = [fail(ResourceKind::Oxygen)];
        let o2_end = Some(DiveEndCause::O2Exhausted);
        assert_eq!(dive_ends(&o2, false, true, false), o2_end);
        assert_eq!(dive_ends(&o2, false, true, true), None, "docking");
        assert_eq!(dive_ends(&[], false, true, true), None, "still docking");
        assert_eq!(dive_ends(&[], false, true, false), o2_end, "it broke");
        assert_eq!(dive_ends(&[], false, false, false), None);
        for (kind, cause) in [
            (ResourceKind::Hull, DiveEndCause::HullBreached),
            (ResourceKind::Co2, DiveEndCause::Co2Blackout),
            (ResourceKind::Battery, DiveEndCause::BatteryDead),
        ] {
            let both = [fail(ResourceKind::Oxygen), fail(kind)];
            assert_eq!(dive_ends(&both, false, true, true), Some(cause));
        }
    }

    #[test]
    fn the_listener_is_blamed_only_within_the_window() {
        let b = HullBlame { listener_tick: 100 };
        assert!(b.listener_at(100, 180));
        assert!(b.listener_at(280, 180));
        assert!(!b.listener_at(281, 180), "a rock later is rock");
        assert!(!b.listener_at(99, 180), "not before the hit");
    }

    #[test]
    fn a_dead_sub_is_dark_still_and_keeps_its_trim() {
        let mut v = Vessel::new(
            TrenchPos::new(0.0, 0.0, 3040.0),
            0.0,
            &MotionTuning::default(),
            &ResourceTuning::default(),
        );
        v.state.trim = TrimState::Negative;
        let c = dead_command(&v);
        assert!(!c.scrubber && !c.heater && !c.thrusters);
        assert_eq!((c.throttle, c.yaw), (0.0, 0.0));
        assert!(c.actions.is_empty());
        assert_eq!(c.trim, TrimSetting::Negative);
    }
}

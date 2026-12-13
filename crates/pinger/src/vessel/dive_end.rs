//! The end of a dive (B3, P3-06): the minimal deterministic version until
//! phase 6 brings the failure screens (P6-01).
//!
//! When the hull's integrity reaches its failure level (`resources.ron`
//! `hull_alarms.failure`, 0 %: the `hull_failure` alarm), the dive ends:
//!
//! * [`DiveEnded`] (a resource: the cause and the tick) is inserted by the
//!   vessel step on the tick the alarm fires, and stays until the dive is
//!   left. It is gameplay state, so it is hashed.
//! * From the next tick on the sub **takes no more commands**: the vessel
//!   steps with [`dead_command`] instead of the pilot's (every switch off,
//!   no throttle or yaw, no actions, the trim lever where it was, so no
//!   pumps start). It drifts dark wherever the water takes it. The commands
//!   still go into the log, so a replay stays exact.
//! * The pilot knows: the HUD's alerts panel leads with `DIVE OVER` and the
//!   cause, and the fair observation carries `dive_end` and a `dive_ended`
//!   event ([`crate::agent`]). The `AppState` stays `Dive` (no dive-over
//!   screen yet).
//!
//! Decisions: open question Q52.

use bevy::prelude::*;
use pinger_agent_protocol::{DiveEndCause, PilotCommand, TrimSetting};
use pinger_core::StableHasher;
use pinger_vessel::{ResourceEvent, ResourceKind, Severity, TrimState};

use super::Vessel;
use crate::determinism::StateHash;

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
        let cause: u8 = match self.cause {
            DiveEndCause::HullBreached => 0,
        };
        h.write(&[cause]).write_u64(self.tick);
    }
}

/// The cause a resource event ends the dive with, if it does: only the hull
/// failing, for now (the other failures are phase 6's).
pub fn ends_dive(event: &ResourceEvent) -> Option<DiveEndCause> {
    (event.kind == ResourceKind::Hull && event.severity == Severity::Failure)
        .then_some(DiveEndCause::HullBreached)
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

/// `OnEnter` / `OnExit(Dive)`: a new dive has not ended.
pub(super) fn clear_dive_end(mut commands: Commands) {
    commands.remove_resource::<DiveEnded>();
}

/// Checksum contribution, only once the dive has ended (so runs that never
/// end keep their checksums).
pub(super) fn hash_dive_end(end: Option<Res<DiveEnded>>, mut hash: ResMut<StateHash>) {
    if let Some(end) = end {
        hash.add("dive_end", |h| end.hash_into(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::TrenchPos;
    use pinger_vessel::{MotionTuning, ResourceTuning};

    #[test]
    fn only_the_hull_failing_ends_the_dive() {
        for kind in ResourceKind::ALL {
            for severity in [Severity::Warning, Severity::Critical, Severity::Failure] {
                let e = ResourceEvent { kind, severity };
                let want = (kind == ResourceKind::Hull && severity == Severity::Failure)
                    .then_some(DiveEndCause::HullBreached);
                assert_eq!(ends_dive(&e), want, "{e:?}");
            }
        }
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

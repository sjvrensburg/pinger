//! The [`Policy`] trait: what a bot decides, given what it perceives.

use pinger_agent_protocol::{Channel, Observation, ObservationMsg, Request, UiCommand};

/// Where a policy stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyStatus {
    /// Still playing.
    Running,
    /// Finished what it set out to do.
    Done,
    /// Gave up (stuck, lost, ...). The runner reports it with the replay.
    Failed(String),
}

/// A bot: maps each observation to the requests it sends next.
///
/// The runner calls [`act`](Self::act) with the newest observation and sends
/// the returned requests in order; the observation answering the last
/// time-advancing one (`step`, `macro`) is the next call's input. A batch
/// should advance time (end with a `step` or `macro`); if it does not, the
/// runner sends `observe`.
///
/// A policy is handed the fair [`Observation`] only: oracle data travels
/// beside it ([`ObservationMsg`](pinger_agent_protocol::ObservationMsg)),
/// and the runner keeps it (P3-11, ADR 0008 R4). So a bot that reads the
/// truth does not compile:
///
/// ```
/// use pinger_agent_protocol::{Observation, Request};
/// use pinger_bots::Policy;
///
/// struct Fair;
/// impl Policy for Fair {
///     fn name(&self) -> &str { "fair" }
///     fn act(&mut self, obs: &Observation) -> Vec<Request> {
///         let _depth = obs.hud.as_ref().map(|h| h.depth_m);
///         vec![Request::Step { ticks: 1 }]
///     }
/// }
/// ```
///
/// ```compile_fail,E0609
/// use pinger_agent_protocol::{Observation, Request};
/// use pinger_bots::Policy;
///
/// struct Cheat;
/// impl Policy for Cheat {
///     fn name(&self) -> &str { "cheat" }
///     fn act(&mut self, obs: &Observation) -> Vec<Request> {
///         let _truth = obs.oracle.as_ref().map(|o| o.creatures.len());
///         vec![Request::Step { ticks: 1 }]
///     }
/// }
/// ```
///
/// The runner resets the game on the channel [`channel`](Self::channel)
/// asks for (fair by default) and ends a fair run as a crash if the game
/// ever sends oracle data.
pub trait Policy {
    /// Short name, recorded as the protocol client name.
    fn name(&self) -> &str;

    /// The channel this policy plays on. Default: [`Channel::Fair`].
    fn channel(&self) -> Channel {
        Channel::Fair
    }

    /// The requests to send next, given the newest observation.
    fn act(&mut self, obs: &Observation) -> Vec<Request>;

    /// Running, done or failed. Checked after every [`act`](Self::act).
    fn status(&self) -> PolicyStatus {
        PolicyStatus::Running
    }

    /// A number that grows while the policy gets somewhere (waypoints
    /// passed, metres made good). The runner calls the run stalled when it
    /// stops growing for `RunLimits::stall_s` game seconds.
    fn progress(&self) -> f64 {
        0.0
    }
}

/// A bot that plays on the **oracle** channel (P4-11): it is handed the
/// whole [`ObservationMsg`], the fair observation and the true world state
/// beside it. For playability checks (can the sector be done at all?), never
/// for judging what a player can do: that is a fair [`Policy`]'s job.
///
/// The runner ([`run_oracle`](crate::run_oracle)) resets the game on
/// [`Channel::Oracle`] and otherwise judges the run as it judges a fair one.
pub trait OraclePolicy {
    /// Short name, recorded as the protocol client name.
    fn name(&self) -> &str;

    /// The requests to send next, given the newest observation (with its
    /// oracle data, when the game sent it).
    fn act(&mut self, msg: &ObservationMsg) -> Vec<Request>;

    /// Running, done or failed. Checked after every [`act`](Self::act).
    fn status(&self) -> PolicyStatus {
        PolicyStatus::Running
    }

    /// A number that grows while the policy gets somewhere; see
    /// [`Policy::progress`].
    fn progress(&self) -> f64 {
        0.0
    }
}

/// The requests that start a dive from the boot/title screens: `select
/// dive` (the title's quick dive, no briefing: P6-01), then a few ticks so
/// the screen changes. Policies send this until `obs.screen == "dive"`.
pub fn enter_dive() -> Vec<Request> {
    vec![
        Request::Act {
            pilot: None,
            ui: vec![UiCommand::Select { id: "dive".into() }],
        },
        Request::Step { ticks: 3 },
    ]
}

/// Whether `req` advances game time (and so is answered by a new observation
/// of a later tick).
pub fn advances_time(req: &Request) -> bool {
    matches!(
        req,
        Request::Step { .. } | Request::Macro { .. } | Request::Reset { .. }
    )
}

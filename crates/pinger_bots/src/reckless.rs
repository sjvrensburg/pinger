//! `reckless`: flies the same [`Briefing`] as [`Cautious`](crate::Cautious),
//! loud (P3-12, the gate's control bot).
//!
//! An inner [`WaypointPilot`] with loud settings: it looks ahead with a
//! **Sweep** every few seconds (whenever the lamp is lit and the way ahead
//! is not fresh), runs at **full throttle** (it cavitates), and crosses
//! shafts the pilot's way (a Tick for the rim, thrusters, trim pumps,
//! flood). It ignores what it hears. It stops when the route is done or the
//! dive ends.

use pinger_agent_protocol::{MacroAction, Observation, PingKind, Request};

use crate::briefing::Briefing;
use crate::cautious::{dive_over, threat_limits};
use crate::policy::{Policy, PolicyStatus};
use crate::runner::RunConfig;
use crate::waypoint_pilot::{PilotConfig, WaypointPilot};

/// The reckless pilot's settings: full throttle, a Sweep every few seconds
/// (a Pulse until Q258 dropped it).
pub fn reckless_config() -> PilotConfig {
    PilotConfig {
        cruise_throttle: 1.0,
        cautious_throttle: 1.0,
        max_throttle: 1.0,
        look_ping: PingKind::Sweep,
        sweep_every_s: 4.0,
        sweep_every_m: 8.0,
        sweep_min_gap_s: 3.0,
        ..PilotConfig::default()
    }
}

/// The reckless bot. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Reckless {
    pilot: WaypointPilot,
}

impl Reckless {
    /// A reckless bot for `briefing`.
    pub fn new(briefing: Briefing) -> Self {
        Self {
            pilot: WaypointPilot::with_config(briefing, reckless_config()),
        }
    }

    /// The run settings: the cautious bot's limits (the game judges the
    /// hull), macros stopped by impacts and screen changes only.
    pub fn run_config(seed: u64) -> RunConfig {
        let mut cfg = WaypointPilot::run_config(seed);
        cfg.limits = threat_limits();
        cfg
    }

    /// The inner pilot.
    pub fn pilot(&self) -> &WaypointPilot {
        &self.pilot
    }
}

impl Policy for Reckless {
    fn name(&self) -> &str {
        "reckless"
    }

    fn act(&mut self, obs: &Observation) -> Vec<Request> {
        let Some(g) = self.pilot.sense(obs) else {
            return self.pilot.board(obs);
        };
        if let Some(why) = dive_over(obs) {
            self.pilot.fail(why);
        }
        let plan = self.pilot.plan(obs, &g);
        let hold_s = plan.hold_s;
        let pilot = self.pilot.command(plan, &g);
        let mut out = self.pilot.drain_notes();
        out.push(Request::Macro {
            action: MacroAction::Hold {
                pilot,
                seconds: hold_s,
            },
        });
        out
    }

    fn status(&self) -> PolicyStatus {
        self.pilot.status()
    }

    fn progress(&self) -> f64 {
        self.pilot.progress()
    }
}

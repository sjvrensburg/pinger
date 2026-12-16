//! `quiet`: flies a [`Briefing`] as quietly as the sub goes, and never
//! stops for what it hears (open question Q241).
//!
//! The map scores (`pinger_procgen::mapscore`) price a map for two pilots:
//! a fast one and a quiet one. [`Reckless`](crate::Reckless) and the plain
//! [`WaypointPilot`] are the fast one; this is the quiet one, so the
//! scores can be checked against play. An inner [`WaypointPilot`] that
//!
//! * runs **silent** the whole dive (the thrusters capped at the crawl and
//!   quieter for it), with the **heater off**;
//! * keeps the **scrubber off** and runs it only between two cabin CO2
//!   marks ([`QuietConfig::scrub_above_pct`], [`QuietConfig::scrub_below_pct`]):
//!   air before silence;
//! * looks ahead with a **Tick**, and rarely.
//!
//! Unlike [`Cautious`](crate::Cautious) it does not listen: no hiding, no
//! drop through the layer. What it measures is the route and the noise, not
//! a reaction.

use pinger_agent_protocol::{MacroAction, Observation, PingKind, Request};

use crate::briefing::Briefing;
use crate::cautious::dive_over;
use crate::policy::{Policy, PolicyStatus};
use crate::runner::{RunConfig, RunLimits};
use crate::waypoint_pilot::{PilotConfig, WaypointPilot};

/// The quiet bot's knobs.
#[derive(Debug, Clone, PartialEq)]
pub struct QuietConfig {
    /// The inner pilot's settings (Ticks, rarely).
    pub pilot: PilotConfig,
    /// Start the scrubber at this cabin CO2, percent ...
    pub scrub_above_pct: f32,
    /// ... and stop it again below this.
    pub scrub_below_pct: f32,
}

impl Default for QuietConfig {
    fn default() -> Self {
        Self {
            pilot: PilotConfig {
                look_ping: PingKind::Tick,
                sweep_every_s: 20.0,
                sweep_every_m: 25.0,
                sweep_min_gap_s: 15.0,
                ..PilotConfig::default()
            },
            scrub_above_pct: 2.5,
            scrub_below_pct: 1.0,
        }
    }
}

/// The quiet bot. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Quiet {
    pilot: WaypointPilot,
    cfg: QuietConfig,
    scrubbing: bool,
}

impl Quiet {
    /// A quiet bot for `briefing` with default settings.
    pub fn new(briefing: Briefing) -> Self {
        Self::with_config(briefing, QuietConfig::default())
    }

    /// A quiet bot for `briefing` with `cfg`.
    pub fn with_config(briefing: Briefing, cfg: QuietConfig) -> Self {
        Self {
            pilot: WaypointPilot::with_config(briefing, cfg.pilot.clone()),
            cfg,
            scrubbing: false,
        }
    }

    /// The run settings: the pilot's, with time for a tour at the crawl
    /// (the game judges the hull).
    pub fn run_config(seed: u64) -> RunConfig {
        let mut cfg = WaypointPilot::run_config(seed);
        cfg.limits = RunLimits {
            max_game_s: 5400.0,
            stall_s: 400.0,
            max_hull_loss_pct: 101.0,
            max_idle_batches: 50,
        };
        cfg
    }

    /// The inner pilot.
    pub fn pilot(&self) -> &WaypointPilot {
        &self.pilot
    }

    /// Whether the scrubber runs at cabin CO2 `co2_pct`, given whether it
    /// was running.
    fn scrub(&self, co2_pct: f32, running: bool) -> bool {
        if running {
            co2_pct > self.cfg.scrub_below_pct
        } else {
            co2_pct >= self.cfg.scrub_above_pct
        }
    }
}

impl Policy for Quiet {
    fn name(&self) -> &str {
        "quiet"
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
        let mut pilot = self.pilot.command(plan, &g);
        self.scrubbing = self.scrub(g.co2, self.scrubbing);
        pilot.silent_running = true;
        pilot.heater = false;
        pilot.scrubber = self.scrubbing;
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

#[cfg(test)]
mod tests {
    use pinger_agent_protocol::HudFrame;

    use super::*;
    use crate::briefing::{Leg, LegKind};

    fn bot() -> Quiet {
        Quiet::new(Briefing {
            name: "test".into(),
            start: "here".into(),
            start_depth_m: 100.0,
            thermoclines_m: vec![],
            legs: vec![Leg {
                name: "leg".into(),
                kind: LegKind::Transit,
                bearing_deg: 0.0,
                distance_m: 200.0,
                depth_m: 100.0,
                arrives_in: None,
                radius_m: None,
                task: None,
            }],
        })
    }

    fn obs(t: f64, co2_pct: f32) -> Observation {
        Observation {
            tick: (t * 60.0) as u64,
            time_s: t,
            screen: "dive".into(),
            hud: Some(HudFrame {
                depth_m: 100.0,
                co2_pct,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn command(requests: &[Request]) -> &pinger_agent_protocol::PilotCommand {
        requests
            .iter()
            .find_map(|r| match r {
                Request::Macro {
                    action: MacroAction::Hold { pilot, .. },
                } => Some(pilot),
                _ => None,
            })
            .expect("a hold")
    }

    #[test]
    fn it_runs_silent_with_the_heater_off() {
        let mut b = bot();
        let out = b.act(&obs(0.0, 0.5));
        let cmd = command(&out);
        assert!(cmd.silent_running && !cmd.heater && !cmd.scrubber);
        assert!(cmd.thrusters);
    }

    #[test]
    fn the_scrubber_runs_between_its_two_marks() {
        let mut b = bot();
        let mut scrub = |t, co2| command(&b.act(&obs(t, co2))).scrubber;
        assert!(!scrub(0.0, 2.4));
        assert!(scrub(1.0, 2.5));
        assert!(scrub(2.0, 1.5), "it keeps running down to the lower mark");
        assert!(!scrub(3.0, 1.0));
        assert!(!scrub(4.0, 2.0), "and stays off until the upper mark");
    }
}

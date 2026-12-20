//! Scripted bots for PINGER (ADR 0008, P2-16). Engine-free: bots speak the
//! agent protocol (`pinger_agent_protocol`) and nothing else.
//!
//! * [`policy`]: the [`Policy`] trait (observation in, requests out);
//! * [`runner`]: drives a policy over any [`Transport`] (the game as a child
//!   process over stdio, TCP, or in process), judges crashes, stalls and
//!   hull damage, and saves the replay of every run;
//! * [`view`]: which instrument a bot looks at (the sonar, large), so its
//!   replay shows what a player would watch (Q298);
//! * [`briefing`]: a route on paper (bearings, distances, depths);
//! * [`map`]: a crude occupancy map from the scope and fathometer;
//! * [`nav`]: dead reckoning from compass and speed log;
//! * [`waypoint_pilot`]: the phase-2 gate bot, which flies a briefing from
//!   the fair channel only;
//! * [`cautious`] and [`reckless`]: the phase-3 gate bots (P3-12), the same
//!   route flown quietly (running dark on a heard threat, crossing the
//!   thermocline by the drop) and loudly;
//! * [`quiet`] and [`stealthy`]: two more ways to fly the route (Q241, Q243):
//!   silent at the crawl without listening, and at speed, dark only while
//!   the Listener is heard and leaving on its warning call;
//! * [`navigator`]: flies the contract with no briefing, on Moss's calls,
//!   the scope and the fathometer, as a player must since Q259 (Q260), with
//!   the `stealthy` bot's reactions to the Listener and to a Latcher on
//!   the hull (dark and still until the scraping stops, Q299);
//! * [`completionist`]: the phase-4 playability bot (P4-11), an
//!   [`OraclePolicy`] that plans over the oracle's nav graph and recovers
//!   every recorder, then extracts; [`playability`] runs it against a
//!   game binary in a generated sector.
//!
//! ```no_run
//! use std::process::Command;
//! use pinger_agent_protocol::client::ProcessClient;
//! use pinger_bots::{Briefing, RunConfig, WaypointPilot, run};
//!
//! # fn briefing() -> Briefing { unimplemented!() }
//! let mut cmd = Command::new("pinger");
//! cmd.args(["--agent", "stdio", "--headless", "cpu"]);
//! let mut game = ProcessClient::spawn(cmd)?;
//! let mut pilot = WaypointPilot::new(briefing());
//! let report = run(&mut game, &mut pilot, &RunConfig {
//!     replay_path: Some("out/waypoint.pingrec".into()),
//!     ..WaypointPilot::run_config(1)
//! });
//! println!("{report}");
//! game.close()?;
//! # Ok::<(), pinger_agent_protocol::client::ClientError>(())
//! ```

pub mod briefing;
pub mod cautious;
pub mod completionist;
pub mod geom;
pub mod map;
pub mod nav;
pub mod navigator;
pub mod playability;
pub mod policy;
pub mod quiet;
pub mod reckless;
pub mod runner;
pub mod stealthy;
pub mod transport;
pub mod view;
pub mod waypoint_pilot;

pub use briefing::{Briefing, Leg, LegKind, LegTask, Waypoint};
pub use cautious::{Cautious, CautiousConfig, CautiousStats, ThreatEars};
pub use completionist::{Completionist, CompletionistConfig, CompletionistStats};
pub use geom::Xy;
pub use map::{MapConfig, Occupancy, OccupancyMap};
pub use navigator::{Cadence, Navigator, NavigatorConfig, NavigatorStats};
pub use policy::{OraclePolicy, Policy, PolicyStatus};
pub use quiet::{Quiet, QuietConfig};
pub use reckless::{Reckless, reckless_config};
pub use runner::{
    RunConfig, RunLimits, RunOutcome, RunReport, run, run_oracle, run_oracle_with_hook,
    run_with_hook,
};
pub use stealthy::{Stealthy, StealthyConfig, StealthyStats};
pub use transport::{FnTransport, Transport, TransportError};
pub use view::{ViewConfig, ViewDirector};
pub use waypoint_pilot::{PilotConfig, WaypointPilot};

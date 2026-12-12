//! Agent play (ADR 0008): the in-process session API (P2-14).
//!
//! * [`session`]: [`AgentSession`]: reset / observe / act / step, macros,
//!   notes and replays, on a headless app built by
//!   [`build_app`](crate::runtime::build_app);
//! * [`observe`]: the game's perception data as a protocol
//!   [`Observation`](pinger_agent_protocol::Observation) (fair, plus the
//!   oracle channel);
//! * [`oracle`]: the oracle channel's true world state (sub, sector, sonar,
//!   creatures, nav graph; P3-11);
//! * [`events`]: screen changes, cockpit warnings and felt impacts as
//!   protocol [`GameEvent`](pinger_agent_protocol::GameEvent)s;
//! * [`transport`]: the JSON-lines transport (`pinger --agent
//!   stdio|tcp:PORT`, P2-15) serving sessions to out-of-process agents.

pub mod events;
pub mod observe;
pub mod oracle;
pub mod session;
pub mod transport;

pub use events::{AgentEvents, AgentEventsPlugin};
pub use session::{
    AgentCommand, AgentSession, MacroOutcome, SessionConfig, SessionError, SessionMode,
};

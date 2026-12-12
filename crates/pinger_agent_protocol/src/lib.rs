//! The PINGER agent protocol (ADR 0008), engine-free.
//!
//! Everything an agent, a bot, a replay or the human input layer can tell the
//! game goes through the types in [`command`]. The game rules read nothing else
//! (ADR 0008 R1).
//!
//! The wire format is JSON with explicit, `snake_case` field names. Unknown
//! fields are ignored and missing fields take their defaults, so older agents
//! keep working when fields are added.
//!
//! Planned (P0-11): `PROTOCOL_VERSION`, requests/responses, `Observation`,
//! the JSON-lines codec, `.pingrec` read/write and JSON Schema export.

pub mod command;
pub mod log;

pub use command::{
    PilotAction, PilotCommand, PingKind, SettingValue, TickCommands, TrimSetting, UiCommand,
};
pub use log::{CommandLog, CommandRun};

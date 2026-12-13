//! The MCP server for LLM agents (P6-09): what `pinger-mcp` is made of,
//! engine-free.
//!
//! An LLM (Claude Code, any MCP client) plays PINGER through a handful of
//! tools. Each session is one `pinger --agent stdio` child process (crash
//! isolation, several sessions at once), always on the **fair** channel: no
//! tool can ask for oracle data, and an observation that carries any is
//! refused (ADR 0008 R4). Observations come back as a compact text rendering
//! of what a human sees on the screen (cockpit gauges, fathometer, heard
//! cues, scope, menus), plus, if asked for, the scope as a PNG image.
//!
//! * [`params`]: the tools' arguments, their validation and the protocol
//!   requests they become;
//! * [`render`]: the text rendering of an observation, and its image;
//! * [`session`]: the session table and one session's child process;
//! * [`tools`]: the tools themselves, transport-free.
//!
//! The binary is `src/bin/pinger-mcp.rs`; the LLM's briefing is
//! `docs/agent/llm-player-guide.md`, the setup `docs/agent/mcp.md`.

pub mod params;
pub mod render;
pub mod session;
pub mod tools;

//! Requests, responses and observations of an agent session (ADR 0008).
//!
//! One request gets exactly one response. The simulation is paused between
//! requests (R6): only `step`, `macro` and `reset` advance time.
//!
//! ```text
//! → {"type":"hello","protocol_version":1,"client":"my-bot"}
//! ← {"type":"hello","protocol_version":1,"build":"0.1.0","capabilities":["fair"]}
//! → {"type":"reset","seed":42}
//! ← {"type":"observation","tick":0,...}
//! → {"type":"act","pilot":{"throttle":0.5,"actions":[{"type":"ping","kind":"tick"}]}}
//! ← {"type":"ok","tick":0}
//! → {"type":"step","ticks":60}
//! ← {"type":"observation","tick":60,...}
//! ```
//!
//! Fields added in later phases are optional, so older agents keep working.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{PilotCommand, PingKind, UiCommand};
use crate::scope::ScopeFrame;
use crate::screenshot::ScreenshotFrame;

/// Which wave backend a session runs on (ADR 0008 decision 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    /// CPU reference solver: no GPU, bit-exact, many in parallel.
    #[default]
    Cpu,
    /// Real shaders offscreen; pixel-true scope images.
    Gpu,
}

/// What the agent may see (ADR 0008 R4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Only what a human player could perceive.
    #[default]
    Fair,
    /// Also the true world state. Stamped into every result and replay.
    Oracle,
}

/// Something worth an agent's attention, for `wait_until`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum WaitEvent {
    /// Just wait the time out.
    Timeout,
    /// The hydrophone produced a cue not heard before (phase 3).
    HeardNewCue,
    /// A HUD warning was raised (phase 2).
    WarningRaised,
    /// The sub is within `tolerance_m` of `depth_m` (phase 2).
    ArrivedAtDepth {
        /// Target depth, metres (positive down).
        depth_m: f32,
        /// Allowed error, metres.
        tolerance_m: f32,
    },
    /// The last ping's returns have faded from the scope (phase 1).
    PingFaded,
    /// The UI screen changed.
    ScreenChanged,
}

/// Multi-tick actions so an agent needs fewer calls (ADR 0008 R6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MacroAction {
    /// Hold `pilot` for `seconds` (its actions fire on the first tick only).
    Hold {
        /// Levers (and first-tick actions).
        pilot: PilotCommand,
        /// Game seconds.
        seconds: f32,
    },
    /// Keep the current commands until `until` happens or `max_seconds` pass.
    WaitUntil {
        /// The event.
        until: WaitEvent,
        /// Give up after this many game seconds.
        max_seconds: f32,
    },
    /// Ping, then listen for `seconds`.
    PingAndListen {
        /// Which ping.
        ping: PingKind,
        /// Sweep aim, degrees clockwise from the heading.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        aim_deg: Option<f32>,
        /// Game seconds to listen.
        seconds: f32,
    },
}

/// Agent → game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Version handshake; must come first.
    Hello {
        /// The client's [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION).
        protocol_version: u32,
        /// Free-form client name, recorded in replays.
        #[serde(default)]
        client: String,
    },
    /// Start a new run. Answered with an observation at tick 0.
    Reset {
        /// Run seed.
        seed: u64,
        /// Tunables overrides: file name → RON text (P0-05).
        #[serde(default)]
        tunables: BTreeMap<String, String>,
        /// Wave backend.
        #[serde(default)]
        backend: Backend,
        /// Observation channel.
        #[serde(default)]
        channel: Channel,
    },
    /// Current observation; time does not advance.
    Observe,
    /// Set the commands for the next ticks; time does not advance.
    Act {
        /// New lever positions (and one-shot actions). `None` keeps the levers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pilot: Option<PilotCommand>,
        /// Menu actions.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ui: Vec<UiCommand>,
    },
    /// Advance `ticks` fixed ticks (60 per game second), then observe.
    Step {
        /// Ticks to run.
        ticks: u64,
    },
    /// Run a macro action, then observe.
    Macro {
        /// The macro.
        action: MacroAction,
    },
    /// Think-aloud note, stored in the replay at the current tick.
    Note {
        /// Text.
        text: String,
    },
    /// Write the `.pingrec` of this run.
    SaveReplay {
        /// Destination path on the game's machine.
        path: String,
    },
    /// End the session.
    Close,
}

/// A machine-readable error kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The client speaks another protocol version.
    VersionMismatch,
    /// The line was not a valid request.
    BadRequest,
    /// The request is valid but not now (e.g. `step` before `reset`).
    NotReady,
    /// Not implemented by this build or backend.
    Unsupported,
    /// The game failed; see the message.
    Internal,
}

/// Something that happened since the previous observation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GameEvent {
    /// Fixed tick it happened on.
    pub tick: u64,
    /// What happened.
    #[serde(flatten)]
    pub kind: GameEventKind,
}

/// Event kinds. More arrive with later phases; unknown kinds should be skipped by agents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GameEventKind {
    /// The UI screen / game state changed.
    ScreenChanged {
        /// New screen id.
        screen: String,
    },
    /// A HUD warning appeared.
    Warning {
        /// Warning id.
        id: String,
        /// Human-readable text.
        text: String,
    },
}

/// The true world state, only on the oracle channel (ADR 0008 R4).
/// Filled in from phase 2 (sub pose) and 3 (creatures).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleObservation {}

/// Everything the agent perceives at one tick (ADR 0008 R3). Fields beyond the
/// basics are filled in by later phases and are absent until then.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Observation {
    /// Fixed tick (60 per game second).
    pub tick: u64,
    /// Game time in seconds (`tick / 60`).
    pub time_s: f64,
    /// Channel this observation was made for.
    pub channel: Channel,
    /// Current screen id (`title`, `dive`, …; the full `UiScreen` model arrives in P6-01).
    pub screen: String,
    /// Events since the previous observation, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<GameEvent>,
    /// The sonar scope (P1-13): fair phosphor persistence, downsampled and
    /// quantised. Absent when the backend has none to give (the GPU backend
    /// shows its scope as screenshots, P1-14).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<ScopeFrame>,
    /// The whole CRT screen as a human sees it (P1-14): a PNG of the real
    /// composite with every effect, on the GPU backend (`headless-gpu`) when
    /// asked for. `screenshot.tick` says which tick it shows (readback lags
    /// a fixed number of ticks). Absent on `headless-cpu`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<ScreenshotFrame>,
    /// Oracle data; `None` on the fair channel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oracle: Option<OracleObservation>,
}

/// Game → agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    /// Answer to [`Request::Hello`].
    Hello {
        /// The game's [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION).
        protocol_version: u32,
        /// Game version.
        build: String,
        /// Supported features, e.g. `"fair"`, `"oracle"`, `"gpu"`.
        capabilities: Vec<String>,
    },
    /// An observation (after `reset`, `observe`, `step`, `macro`).
    Observation(Observation),
    /// Accepted; time did not advance.
    Ok {
        /// Current tick.
        tick: u64,
    },
    /// The request failed; the session continues unless the code says otherwise.
    Error {
        /// Kind.
        code: ErrorCode,
        /// Detail for humans and logs.
        message: String,
    },
    /// Answer to [`Request::Close`].
    Closed,
}

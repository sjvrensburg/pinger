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
//! * [`session`]: requests, responses and observations of an agent session;
//! * [`observation`]: cockpit readouts, fathometer, impacts, the passive ambient sweep (P2-18), heard cues (P3-10) and oracle data in observations (P2-14);
//! * [`oracle`]: oracle-only creatures, nav graph and sub systems (P3-11), recorders (P6-02);
//! * [`scope`]: the scope image in observations (P1-13);
//! * [`screenshot`]: the full CRT screen in observations (P1-14, `headless-gpu`);
//! * [`bytes`]: base64 byte arrays on the wire;
//! * [`codec`]: the JSON-lines transport encoding;
//! * [`client`]: a blocking JSON-lines client, over a child process's
//!   stdin/stdout (`pinger --agent stdio`) or TCP (P2-15);
//! * [`replay`]: the `.pingrec` format (ADR 0008 R7);
//! * [`ui`]: the screen model and the debrief (P6-01);
//! * [`telemetry`]: the per-dive JSON summary derived from a `.pingrec` and
//!   the lost-rooms metric (P6-05; offline oracle data, never observed).
//!
//! `cargo run -p pinger_agent_protocol --bin schema > docs/agent/protocol.schema.json`
//! regenerates the JSON Schema for tools in other languages; examples of every
//! message are in `docs/agent/examples/`.

pub mod bytes;
pub mod client;
pub mod codec;
pub mod command;
pub mod log;
pub mod observation;
pub mod oracle;
pub mod replay;
pub mod scope;
pub mod screenshot;
pub mod session;
pub mod telemetry;
pub mod ui;

/// Version of the wire format and the `.pingrec` format. Bump on any
/// incompatible change; additive changes (new optional fields) do not need it.
pub const PROTOCOL_VERSION: u32 = 1;

pub use command::{
    ConsoleView, PilotAction, PilotCommand, PingKind, SandboxAction, SettingValue, TickCommands,
    TrimSetting, UiCommand,
};
pub use log::{CommandLog, CommandRun};
pub use observation::{
    AirLamp, ArmLamp, ArmOutcome, BriefingMapFrame, BuoyBearing, CargoFrame, CrossingDirection,
    CueElevation, DiveEnd, DiveEndCause, EchoSurface, FathometerAhead, FathometerAheadSample,
    FathometerBlip, FathometerFrame, FathometerSample, FaultReadout, GuidanceFrame, GuidanceGoal,
    HeardCue, HearingReadout, HudFrame, HudImpact, HudSystems, HudWarning, HullSide, ImpactFelt,
    ImpactReadout, ImpactSeverity, MapPassage, MapPoint, MapRoom, ObsConfig, OracleSector,
    OracleSonar, OracleVessel, PassiveDot, PassiveReadout, PingRefusal, PumpLamp, Severity,
    SonarGauge, SonarReadout, SonarReady, SoundBand, SwitchLamp, WarningKind,
};
pub use oracle::{
    OracleCreature, OracleDecoy, OracleEstimate, OracleFootprint, OracleNav, OracleNavEdge,
    OracleNavNode, OraclePoint, OraclePrey, OracleRecorder, OracleResources, OracleSwitches,
};
pub use replay::{Checkpoint, Checksum, Note, PingRec, PingRecError, PingRecHeader};
pub use scope::{ScopeFrame, ScopeOrientation};
pub use screenshot::ScreenshotFrame;
pub use session::{
    Backend, Channel, Envelope, ErrorCode, GameEvent, GameEventKind, MacroAction, MacroResult,
    MacroStop, Observation, ObservationMsg, OracleObservation, Request, Response, SalientEvent,
    WaitEvent,
};
pub use ui::{
    CampaignRun, CampaignSave, CampaignStatus, DebriefReport, DiveOutcome, SettingRange, UiItem,
    UiScreen, UiSetting,
};

/// The whole protocol in one type, for JSON Schema generation.
#[derive(schemars::JsonSchema)]
pub struct ProtocolSchema {
    /// Agent → game: one line.
    pub request: Envelope<Request>,
    /// Game → agent: one line.
    pub response: Envelope<Response>,
    /// `.pingrec` file.
    pub pingrec: PingRec,
}

/// The protocol's JSON Schema, pretty-printed (what `--bin schema` prints).
pub fn json_schema() -> String {
    let schema = schemars::schema_for!(ProtocolSchema);
    let mut text = serde_json::to_string_pretty(&schema).unwrap_or_default();
    text.push('\n');
    text
}

//! Requests, responses and observations of an agent session (ADR 0008).
//!
//! One request gets exactly one response. The simulation is paused between
//! requests (R6): only `step`, `macro` and `reset` advance time. On the wire
//! each message is wrapped in an [`Envelope`]: an optional integer `id` next
//! to `type`, echoed in the response (P2-15).
//!
//! ```text
//! → {"id":1,"type":"hello","protocol_version":1,"client":"my-bot"}
//! ← {"id":1,"type":"hello","protocol_version":1,"build":"0.1.0","capabilities":["fair"]}
//! → {"id":2,"type":"reset","seed":42}
//! ← {"id":2,"type":"observation","tick":0,...}
//! → {"id":3,"type":"act","pilot":{"throttle":0.5,"actions":[{"type":"ping","kind":"tick"}]}}
//! ← {"id":3,"type":"ok","tick":0}
//! → {"id":4,"type":"step","ticks":60}
//! ← {"id":4,"type":"observation","tick":60,...}
//! ```
//!
//! Fields added in later phases are optional, so older agents keep working.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{PilotCommand, PingKind, UiCommand};
use crate::observation::{
    ArmOutcome, BriefingMapFrame, CrossingDirection, CueElevation, DiveEnd, DiveEndCause,
    FathometerFrame, GuidanceFrame, HearingReadout, HudFrame, HullSide, ImpactReadout,
    ImpactSeverity, ObsConfig, OracleSector, OracleSonar, OracleVessel, PassiveReadout, Severity,
    SonarReadout,
};
use crate::oracle::{
    OracleCreature, OracleDecoy, OracleNav, OraclePoint, OraclePrey, OracleRecorder,
};
use crate::scope::ScopeFrame;
use crate::screenshot::ScreenshotFrame;
use crate::ui::{CampaignStatus, DebriefReport, UiScreen};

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
    /// The hydrophone started a new cue that is not one of the sub's own
    /// sounds (a [`GameEventKind::Heard`] event, P3-10).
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
    /// The heading is within `tolerance_deg` of `heading_deg` (P2-14).
    ArrivedAtHeading {
        /// Target compass heading, degrees clockwise from north.
        heading_deg: f32,
        /// Allowed error, degrees.
        tolerance_deg: f32,
    },
    /// The last own ping's returns have faded from the scope: its front has
    /// crossed the scope's edge and the longest glow has run out (P2-14; a
    /// timer from the ping, the sound speed and the phosphor lifetimes, so it
    /// works on both backends). True at once if nothing was pinged.
    PingFaded,
    /// The UI screen changed.
    ScreenChanged,
    /// The hull hit something (P2-13).
    Impact,
}

/// Event kinds that stop a macro early (ADR 0008 R6). Configured per session
/// (`Request::Reset.salient`); the default is all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SalientEvent {
    /// [`GameEventKind::ScreenChanged`].
    ScreenChanged,
    /// [`GameEventKind::Warning`] (any severity).
    Warning,
    /// [`GameEventKind::Impact`].
    Impact,
    /// [`GameEventKind::Heard`]: a new hydrophone cue that is not one of
    /// the sub's own sounds (P3-10).
    HeardCue,
    /// A contact report (phase 3; never fires before then).
    Contact,
    /// [`GameEventKind::Arm`]: the manipulator arm finished, stopped short
    /// or found nothing (Q311).
    Arm,
}

impl SalientEvent {
    /// Every salient kind: the default set.
    pub const ALL: [SalientEvent; 6] = [
        SalientEvent::ScreenChanged,
        SalientEvent::Warning,
        SalientEvent::Impact,
        SalientEvent::HeardCue,
        SalientEvent::Contact,
        SalientEvent::Arm,
    ];

    /// The default set, [`SalientEvent::ALL`].
    pub fn default_set() -> Vec<SalientEvent> {
        Self::ALL.to_vec()
    }

    /// Whether `event` is of this kind.
    pub fn matches(self, event: &GameEventKind) -> bool {
        matches!(
            (self, event),
            (Self::ScreenChanged, GameEventKind::ScreenChanged { .. })
                | (Self::Warning, GameEventKind::Warning { .. })
                | (Self::Impact, GameEventKind::Impact { .. })
                | (Self::HeardCue, GameEventKind::Heard { .. })
                | (Self::Arm, GameEventKind::Arm { .. })
        )
    }
}

/// Why a macro returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MacroStop {
    /// It ran its full time (`hold`, `ping_and_listen`) or timed out
    /// (`wait_until` with `max_seconds`).
    Elapsed,
    /// `wait_until`'s event happened.
    UntilMet,
    /// A salient event fired first (see `trigger`).
    Salient,
    /// The game asked to exit.
    Exited,
}

/// How a macro went. Sent on the observation that answers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MacroResult {
    /// Fixed ticks it ran.
    pub ticks: u64,
    /// Why it stopped.
    pub stop: MacroStop,
    /// The event that stopped it (`until_met` on an event, `salient`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<GameEvent>,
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
        /// Run seed. Absent: the server's default (`pinger --seed`, else 0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u64>,
        /// Tunables overrides: file name → RON text (P0-05).
        #[serde(default)]
        tunables: BTreeMap<String, String>,
        /// Wave backend. Absent: the server's (`pinger --headless cpu|gpu`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backend: Option<Backend>,
        /// Observation channel.
        #[serde(default)]
        channel: Channel,
        /// What observations include (P2-14).
        #[serde(default)]
        obs: ObsConfig,
        /// Events that stop macros early (P2-14). Default: all kinds; `[]`
        /// lets macros run to the end.
        #[serde(default = "SalientEvent::default_set")]
        salient: Vec<SalientEvent>,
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
    /// A cockpit warning appeared (rising edge). Ids so far: a resource
    /// alarm `<kind>_<severity>` (`co2_warning`, `hull_critical`,
    /// `battery_failure`, ...; kinds as in `WarningKind`), `over_depth`
    /// (critical), and the fathometer's `ceiling_proximity` /
    /// `floor_proximity`.
    Warning {
        /// Warning id.
        id: String,
        /// Human-readable text, as the cockpit shows it.
        text: String,
        /// How bad.
        #[serde(default)]
        severity: Severity,
    },
    /// The hull hit rock, as felt (P2-13).
    Impact {
        /// Closing speed, m/s.
        speed_mps: f32,
        /// Whether it hurt.
        severity: ImpactSeverity,
        /// Which side of the hull hit.
        side: HullSide,
    },
    /// The hydrophone started hearing something that is not one of the
    /// sub's own sounds (P3-10): the new cue's id, signature and direction
    /// as heard. Its level and duration follow in `Observation.heard`.
    Heard {
        /// The [`HeardCue`](crate::HeardCue) id.
        cue_id: u64,
        /// Its signature.
        signature_id: String,
        /// Bearing as heard, degrees (0 north, clockwise).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bearing_deg: Option<u16>,
        /// Above, level or below.
        #[serde(default)]
        elevation: CueElevation,
    },
    /// The sub crossed a thermocline (P5-04), as the pilot feels it: for a
    /// moment the hydrophone goes dull, the scope takes static and the comms
    /// link drops out. Fires on the tick the sub is a little past the layer
    /// (`thermocline_fx.ron` `hysteresis_m`), once per layer crossed.
    ThermoclineCrossed {
        /// Down or up through it.
        direction: CrossingDirection,
        /// The layer's depth, metres (as `FathometerFrame.thermoclines_m`).
        depth_m: f32,
    },
    /// Moss began a voiced line on the comms link (2026-12-18): the words a
    /// player hears and reads as the subtitle. He speaks only while the link
    /// is up; a line can be cut short when it drops. Lines come from things
    /// the pilot perceives (the dive starting, a recorder aboard, the link
    /// back, the Listener's warning heard, a strike after it, a Latcher's
    /// scrape); ids are those of `assets/text/moss_lines.ron`.
    MossSaid {
        /// The line's id (`dive_start`, `listener_warning`, `strike`, ...).
        line: String,
        /// What he says.
        text: String,
    },
    /// The manipulator arm's attempt ended (Q311), as its lamp says for a
    /// moment (`CargoFrame.arm`): a recorder secured, stopped short, or
    /// nothing in reach. Fires on the tick the lamp changes, so a pilot who
    /// looks later than the lamp still learns of it.
    Arm {
        /// How it ended.
        outcome: ArmOutcome,
    },
    /// The dive ended (P3-06): the sub takes no more commands; a few seconds
    /// of death sequence follow, then the debrief (P6-01). Details in
    /// `Observation.dive_end`.
    DiveEnded {
        /// Why.
        cause: DiveEndCause,
    },
}

/// The true world state, only on the oracle channel (ADR 0008 R4): the sub,
/// the sector, the sonar capacitor, the creatures and the navigation graph
/// (P3-11). Never part of the fair [`Observation`]; see [`ObservationMsg`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OracleObservation {
    /// The sub's true pose and ballast, during a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vessel: Option<OracleVessel>,
    /// The sector being dived.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sector: Option<OracleSector>,
    /// The sonar capacitor's exact charge and cycle factor (P2-17), during a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sonar: Option<OracleSonar>,
    /// Every creature in the dive, by id (P3-11).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub creatures: Vec<OracleCreature>,
    /// Every prey swarm in the dive, by id (P6-12): apart from the
    /// creatures, which hunt.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub prey: Vec<OraclePrey>,
    /// The dive's navigation graph (P3-11), during a dive, unless
    /// `ObsConfig.oracle_nav` is off. The same in every observation of a
    /// dive; sent each time so any observation stands on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nav: Option<OracleNav>,
    /// The sub's navigation graph (P4-11), with `nav`: the same nodes, and
    /// **every** link of the sector. In a generated sector `nav` is the
    /// Listener's graph, which leaves out the tunnels that cross a
    /// thermocline (the Listener changes layer only through chimneys, open
    /// question Q86); the sub may take them, so an oracle bot that plans a
    /// route for the sub reads this one. In the test sector both are the
    /// same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_nav: Option<OracleNav>,
    /// Every clatter charge thrown this dive, in launch order (P3-07).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decoys: Vec<OracleDecoy>,
    /// The dive's acoustic recorders, in placement order (P6-02), recovered
    /// or not.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recorders: Vec<OracleRecorder>,
    /// The extraction buoy (P6-02): where to dock with the recorders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buoy: Option<OraclePoint>,
}

/// One observation as a session sends it ([`Response::Observation`],
/// `AgentSession::observe_msg`): the fair [`Observation`] and, only on the oracle
/// channel, the [`OracleObservation`]. On the wire it is one JSON object: the
/// fair fields with an `oracle` key beside them.
///
/// The split is the fairness guard (ADR 0008 R4, P3-11). A fair-channel bot
/// is handed `&Observation`, which has no oracle data, so code that reads
/// the truth does not compile; only a harness holding the whole message can.
/// The message derefs to its fair part (`msg.tick`, `msg.hud`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ObservationMsg {
    /// What the agent perceives.
    #[serde(flatten)]
    pub fair: Observation,
    /// Oracle data; `None` on the fair channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oracle: Option<OracleObservation>,
}

impl ObservationMsg {
    /// A fair message (no oracle data).
    pub fn fair(obs: Observation) -> Self {
        Self {
            fair: obs,
            oracle: None,
        }
    }
}

impl From<Observation> for ObservationMsg {
    fn from(obs: Observation) -> Self {
        Self::fair(obs)
    }
}

impl std::ops::Deref for ObservationMsg {
    type Target = Observation;

    fn deref(&self) -> &Observation {
        &self.fair
    }
}

impl std::ops::DerefMut for ObservationMsg {
    fn deref_mut(&mut self) -> &mut Observation {
        &mut self.fair
    }
}

/// Everything the agent perceives at one tick (ADR 0008 R3). Fields beyond the
/// basics are filled in by later phases and are absent until then.
///
/// Each later addition arrives as an optional field.
///
/// **Fair only.** Oracle data is not part of this type: it travels beside
/// it in an [`ObservationMsg`]. Code given an `&Observation` (every fair bot)
/// cannot reach it:
///
/// ```
/// use pinger_agent_protocol::Observation;
/// fn depth(obs: &Observation) -> Option<f32> {
///     obs.hud.as_ref().map(|h| h.depth_m)
/// }
/// # assert_eq!(depth(&Observation::default()), None);
/// ```
///
/// ```compile_fail,E0609
/// use pinger_agent_protocol::Observation;
/// fn cheat(obs: &Observation) -> bool {
///     obs.oracle.is_some()
/// }
/// ```
///
/// ```compile_fail,E0609
/// use pinger_agent_protocol::Observation;
/// fn cheat(obs: &Observation) -> usize {
///     obs.creatures.len()
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Observation {
    /// Fixed tick (60 per game second).
    pub tick: u64,
    /// Game time in seconds (`tick / 60`).
    pub time_s: f64,
    /// Channel this observation was made for.
    pub channel: Channel,
    /// Current screen id (`boot`, `title`, `briefing`, `dive`, `extraction`,
    /// `debrief`, `sandbox`, or a menu over them: `paused`, `settings`,
    /// `controls`, `credits`, `recorder`); the same as `ui.id`. While a menu is open
    /// the clock is held: `step` runs no tick (P6-04).
    pub screen: String,
    /// The screen as the player sees it (P6-01): title, body text, the
    /// selectable items with their ids, the settings with their ranges.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui: Option<UiScreen>,
    /// The debrief's numbers (P6-01): outcome, cause, time, hull, recorders.
    /// On the `extraction` and `debrief` screens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debrief: Option<DebriefReport>,
    /// Where the campaign stands (Q248): sector, dives, subs lost. Present
    /// while a campaign exists, on every screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub campaign: Option<CampaignStatus>,
    /// The map of the sector (Q324), on the `briefing` screen and, in a
    /// dive, on the `paused` screen (Q357): not while the clock runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub briefing_map: Option<BriefingMapFrame>,
    /// Moss's guidance (Q255): the next leg toward the contract's next
    /// stop. In a dive whose sector has a recorder left or a buoy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guidance: Option<GuidanceFrame>,
    /// Recent events, oldest first: those of the last
    /// `ObsConfig.recent_events_s` game seconds (at most `max_events`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<GameEvent>,
    /// How the macro this observation answers went (absent otherwise).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub macro_result: Option<MacroResult>,
    /// The cockpit gauges and lit alarms at gauge precision (P2-12), during
    /// a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hud: Option<HudFrame>,
    /// The fathometer strip (P2-11), during a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fathometer: Option<FathometerFrame>,
    /// Hull impacts felt this dive (P2-13), during a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact: Option<ImpactReadout>,
    /// Pings refused for lack of capacitor charge this dive (P2-17), during a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sonar: Option<SonarReadout>,
    /// The passive ambient sweep (P2-18): beam bearing, range and the faint
    /// dots it painted, during a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passive: Option<PassiveReadout>,
    /// What the hydrophone hears (P3-10): the cues sounding now and those
    /// that ended recently, during a dive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heard: Option<HearingReadout>,
    /// The dive is over, and why (P3-06), once it has happened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dive_end: Option<DiveEnd>,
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
}

/// One message on the wire: a [`Request`] or [`Response`] with an optional
/// request id beside its `type` (P2-15).
///
/// The id is the client's: any non-negative integer, echoed unchanged in the
/// response to that request (absent if the request had none, or if the line
/// was not JSON at all). Responses come in request order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "{T}Line")]
pub struct Envelope<T> {
    /// Request id, echoed in the response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// The message.
    #[serde(flatten)]
    pub msg: T,
}

impl<T> Envelope<T> {
    /// `msg` with `id`.
    pub fn new(id: Option<u64>, msg: T) -> Self {
        Self { id, msg }
    }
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
    /// An observation (after `reset`, `observe`, `step`, `macro`): the fair
    /// fields, plus `oracle` on the oracle channel.
    Observation(Box<ObservationMsg>),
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

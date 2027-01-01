//! The MCP tools' arguments (P6-09): their JSON shapes (the doc comments are
//! the descriptions the LLM reads), their validation, and the agent-protocol
//! requests they turn into.
//!
//! Every argument type rejects unknown fields, so a misspelt lever is an
//! error rather than silently ignored. None of them can name a channel: the
//! oracle is unreachable from here (ADR 0008 R4).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use pinger_agent_protocol::{
    Backend, MacroAction, PilotAction, PilotCommand, PingKind, Request, SettingValue, TrimSetting,
    UiCommand, WaitEvent,
};

/// Ticks per game second (the protocol's fixed rate).
pub const TICKS_PER_S: u64 = 60;
/// Longest `step`, ticks (5 game minutes).
pub const MAX_STEP_TICKS: u64 = 300 * TICKS_PER_S;
/// Longest `hold`, `wait_until` or `ping_and_listen`, game seconds.
pub const MAX_MACRO_S: f32 = 300.0;
/// Game seconds a `turn_to` without `max_seconds` may take.
pub const TURN_TO_S: f32 = 20.0;
/// Longest note, characters.
pub const MAX_NOTE_CHARS: usize = 2000;

/// `start_session`: start a new game in its own process.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartSessionArgs {
    /// Run seed. Absent: the server's default seed.
    #[serde(default)]
    pub seed: Option<u64>,
    /// `cpu` (default; no GPU needed) or `gpu` (real shaders; the image is
    /// the whole CRT screen).
    #[serde(default)]
    pub backend: Option<Backend>,
    /// Attach the scope image to every result of this session (default
    /// false). `observe` can also ask for it once. On `gpu` the screen can
    /// only be captured if this is true.
    #[serde(default)]
    pub image: Option<bool>,
}

/// `observe`: look at the screen again (time does not pass).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ObserveArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// Attach the scope image.
    #[serde(default)]
    pub image: Option<bool>,
    /// Add the scope drawn as a character grid.
    #[serde(default)]
    pub grid: Option<bool>,
}

/// Lever positions and one-shot actions. Only the levers named change;
/// the others stay where they are, as on a real panel.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Levers {
    /// Throttle, -1 (full astern) to 1 (full ahead); 0 stops the propeller.
    #[serde(default)]
    pub throttle: Option<f32>,
    /// Turn, -1 (left, anticlockwise) to 1 (right, clockwise); 0 holds the
    /// heading.
    #[serde(default)]
    pub yaw: Option<f32>,
    /// Trim: `positive` (rise slowly), `neutral` (hold depth), `negative`
    /// (sink slowly).
    #[serde(default)]
    pub trim: Option<TrimSetting>,
    /// CO2 scrubber on or off.
    #[serde(default)]
    pub scrubber: Option<bool>,
    /// Thrusters on or off.
    #[serde(default)]
    pub thrusters: Option<bool>,
    /// Silent running (crawl speed only) on or off.
    #[serde(default)]
    pub silent_running: Option<bool>,
    /// One-shot actions, fired on the next tick: `{"type":"ping","kind":
    /// "tick"|"sweep","aim_deg":A}` (aim: sweep only, degrees
    /// clockwise from the heading), `{"type":"blow"}`, `{"type":"flood"}`,
    /// `{"type":"retrim"}`, `{"type":"manipulator"}`, `{"type":"decoy"}`,
    /// `{"type":"call_air"}` (the one bottle of air).
    #[serde(default)]
    pub actions: Vec<PilotAction>,
}

impl Levers {
    /// Reject values outside the levers' ranges.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [("throttle", self.throttle), ("yaw", self.yaw)] {
            if let Some(v) = v
                && !(v.is_finite() && (-1.0..=1.0).contains(&v))
            {
                return Err(format!("{name} {v} is outside -1..1"));
            }
        }
        for a in &self.actions {
            if let PilotAction::Ping {
                aim_deg: Some(aim), ..
            } = a
                && !aim.is_finite()
            {
                return Err("aim_deg must be a number".into());
            }
        }
        Ok(())
    }

    /// Whether it changes nothing and fires nothing.
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// `held` with these levers changed and these actions added.
    pub fn apply(&self, held: &PilotCommand) -> PilotCommand {
        let mut cmd = held.held();
        if let Some(v) = self.throttle {
            cmd.throttle = v;
        }
        if let Some(v) = self.yaw {
            cmd.yaw = v;
        }
        if let Some(v) = self.trim {
            cmd.trim = v;
        }
        if let Some(v) = self.scrubber {
            cmd.scrubber = v;
        }
        if let Some(v) = self.thrusters {
            cmd.thrusters = v;
        }
        if let Some(v) = self.silent_running {
            cmd.silent_running = v;
        }
        cmd.actions = self.actions.clone();
        cmd.sanitized()
    }
}

/// A menu command: the protocol's [`UiCommand`]s a player has (the
/// developer sandbox's controls are left out).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MenuCommand {
    /// Select the item with this id on the current screen.
    Select {
        /// Item id, as listed after `items:`.
        id: String,
    },
    /// Select the screen's first item.
    Advance,
    /// Go back, where the screen allows it.
    Back,
    /// Change a setting.
    SetSetting {
        /// Setting key, as listed after `setting`.
        key: String,
        /// New value: true/false, a number or a text.
        value: SettingValue,
    },
}

impl From<&MenuCommand> for UiCommand {
    fn from(m: &MenuCommand) -> Self {
        match m {
            MenuCommand::Select { id } => UiCommand::Select { id: id.clone() },
            MenuCommand::Advance => UiCommand::Advance,
            MenuCommand::Back => UiCommand::Back,
            MenuCommand::SetSetting { key, value } => UiCommand::SetSetting {
                key: key.clone(),
                value: value.clone(),
            },
        }
    }
}

/// `act`: move levers, fire actions, or use the menus. Time does not pass
/// until `step` (or a macro tool).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ActArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// Levers and actions.
    #[serde(default)]
    pub pilot: Option<Levers>,
    /// Menu commands: `{"type":"select","id":ITEM}`, `{"type":"advance"}`,
    /// `{"type":"back"}`, `{"type":"set_setting","key":K,"value":V}`.
    #[serde(default)]
    pub ui: Vec<MenuCommand>,
}

impl ActArgs {
    /// Something to do, with valid levers.
    pub fn validate(&self) -> Result<(), String> {
        if self.pilot.as_ref().is_none_or(Levers::is_empty) && self.ui.is_empty() {
            return Err("act needs `pilot` or `ui`".into());
        }
        self.pilot.as_ref().map_or(Ok(()), Levers::validate)
    }

    /// The protocol request, given the levers held now.
    pub fn request(&self, held: &PilotCommand) -> Request {
        Request::Act {
            pilot: self.pilot.as_ref().map(|l| l.apply(held)),
            ui: self.ui.iter().map(UiCommand::from).collect(),
        }
    }
}

/// `step`: let time pass with the levers as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// Fixed ticks to run, 60 per game second (1..=18000).
    pub ticks: u64,
    /// Attach the scope image.
    #[serde(default)]
    pub image: Option<bool>,
}

impl StepArgs {
    /// Ticks in range.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_STEP_TICKS).contains(&self.ticks) {
            return Err(format!(
                "ticks {} is outside 1..={MAX_STEP_TICKS}",
                self.ticks
            ));
        }
        Ok(())
    }
}

/// `hold`: set levers (and fire actions) and let `seconds` pass. Stops
/// early when something happens (a new sound, a warning, a hit, the arm's
/// result, a screen change); the levers stay set afterwards.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HoldArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// Levers and actions, as in `act` (only those named change).
    pub cmd: Levers,
    /// Game seconds (up to 300).
    pub seconds: f32,
    /// Attach the scope image.
    #[serde(default)]
    pub image: Option<bool>,
}

impl HoldArgs {
    /// Valid levers and time.
    pub fn validate(&self) -> Result<(), String> {
        self.cmd.validate()?;
        check_seconds("seconds", self.seconds)
    }

    /// The protocol request, given the levers held now.
    pub fn request(&self, held: &PilotCommand) -> Request {
        Request::Macro {
            action: MacroAction::Hold {
                pilot: self.cmd.apply(held),
                seconds: self.seconds,
            },
        }
    }
}

/// `wait_until`: keep the levers and let time pass until one of `events`
/// happens or `max_seconds` pass.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitUntilArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// What to wait for, any of: `{"event":"heard_new_cue"}`,
    /// `{"event":"warning_raised"}`, `{"event":"impact"}`,
    /// `{"event":"screen_changed"}` (these four always stop a wait), and at
    /// most one of `{"event":"arrived_at_depth","depth_m":D,"tolerance_m":T}`,
    /// `{"event":"arrived_at_heading","heading_deg":H,"tolerance_deg":T}`,
    /// `{"event":"ping_faded"}`. Empty: just wait.
    #[serde(default)]
    pub events: Vec<WaitEvent>,
    /// Give up after this many game seconds (up to 300).
    pub max_seconds: f32,
    /// Attach the scope image.
    #[serde(default)]
    pub image: Option<bool>,
}

impl WaitUntilArgs {
    /// Valid time, at most one condition event, sane targets.
    pub fn validate(&self) -> Result<(), String> {
        check_seconds("max_seconds", self.max_seconds)?;
        let conditions: Vec<&WaitEvent> = self.events.iter().filter(|e| is_condition(e)).collect();
        if conditions.len() > 1 {
            return Err(
                "at most one of arrived_at_depth, arrived_at_heading, ping_faded per wait".into(),
            );
        }
        for e in &self.events {
            match e {
                WaitEvent::ArrivedAtDepth {
                    depth_m,
                    tolerance_m,
                } if !(depth_m.is_finite() && tolerance_m.is_finite() && *tolerance_m > 0.0) => {
                    return Err("arrived_at_depth needs finite depth_m and tolerance_m > 0".into());
                }
                WaitEvent::ArrivedAtHeading {
                    heading_deg,
                    tolerance_deg,
                } if !(heading_deg.is_finite()
                    && tolerance_deg.is_finite()
                    && *tolerance_deg > 0.0) =>
                {
                    return Err(
                        "arrived_at_heading needs finite heading_deg and tolerance_deg > 0".into(),
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The protocol request. The session's salient events (every kind) stop
    /// any macro, so the other events need no request of their own: the
    /// condition, if any, is the one the game waits for.
    pub fn request(&self) -> Request {
        let until = self
            .events
            .iter()
            .find(|e| is_condition(e))
            .or_else(|| self.events.first())
            .cloned()
            .unwrap_or(WaitEvent::Timeout);
        Request::Macro {
            action: MacroAction::WaitUntil {
                until,
                max_seconds: self.max_seconds,
            },
        }
    }
}

/// An event the game checks itself (not one of the salient kinds that stop
/// every macro).
fn is_condition(e: &WaitEvent) -> bool {
    matches!(
        e,
        WaitEvent::ArrivedAtDepth { .. }
            | WaitEvent::ArrivedAtHeading { .. }
            | WaitEvent::PingFaded
    )
}

/// `ping_and_listen`: ping, then listen for `seconds` with the levers as
/// they are. Stops early when something happens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PingAndListenArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// `tick` or `sweep`.
    pub kind: PingKind,
    /// Sweep aim, degrees clockwise from the heading (default straight
    /// ahead). Not together with `bearing_deg`.
    #[serde(default)]
    pub aim_deg: Option<f32>,
    /// Sweep aim as a compass bearing, degrees (0 north, clockwise), as the
    /// text gives bearings.
    #[serde(default)]
    pub bearing_deg: Option<f32>,
    /// Game seconds to listen (up to 300).
    pub seconds: f32,
    /// Attach the scope image.
    #[serde(default)]
    pub image: Option<bool>,
}

impl PingAndListenArgs {
    /// Valid time and aim.
    pub fn validate(&self) -> Result<(), String> {
        if self.aim_deg.is_some_and(|a| !a.is_finite()) {
            return Err("aim_deg must be a number".into());
        }
        if self.bearing_deg.is_some_and(|b| !b.is_finite()) {
            return Err("bearing_deg must be a number".into());
        }
        if self.aim_deg.is_some() && self.bearing_deg.is_some() {
            return Err("give aim_deg or bearing_deg, not both".into());
        }
        check_seconds("seconds", self.seconds)
    }

    /// The protocol request; `heading_deg` is what the compass shows now,
    /// to aim at a `bearing_deg`.
    pub fn request(&self, heading_deg: f32) -> Request {
        self.request_for(heading_deg, self.seconds)
    }

    /// [`request`](Self::request), listening for `seconds` instead.
    pub fn request_for(&self, heading_deg: f32, seconds: f32) -> Request {
        Request::Macro {
            action: MacroAction::PingAndListen {
                ping: self.kind,
                aim_deg: self
                    .aim_deg
                    .or(self.bearing_deg.map(|b| turn_deg(heading_deg, b))),
                seconds,
            },
        }
    }
}

/// Degrees to turn from `from` to `to`, the short way: `-180..180`,
/// positive to starboard.
pub fn turn_deg(from: f32, to: f32) -> f32 {
    (to - from + 180.0).rem_euclid(360.0) - 180.0
}

/// `turn_to`: turn to a compass heading, the short way, watching the
/// compass, then let go of the yaw lever. The other levers stay as they
/// are. New sounds do not stop it; a hit, a warning, the arm's result or a
/// screen change does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TurnToArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// Compass heading to turn to, degrees (0 north, clockwise).
    pub heading_deg: f32,
    /// How far the yaw lever may go, above 0 to 1 (default 1, the fastest
    /// turn).
    #[serde(default)]
    pub max_yaw: Option<f32>,
    /// Give up after this many game seconds (default 20, up to 300).
    #[serde(default)]
    pub max_seconds: Option<f32>,
    /// Attach the scope image.
    #[serde(default)]
    pub image: Option<bool>,
}

impl TurnToArgs {
    /// Valid heading, lever and time.
    pub fn validate(&self) -> Result<(), String> {
        if !self.heading_deg.is_finite() {
            return Err("heading_deg must be a number".into());
        }
        if self.max_yaw.is_some_and(|y| !(y > 0.0 && y <= 1.0)) {
            return Err("max_yaw is outside (0, 1]".into());
        }
        check_seconds("max_seconds", self.max_seconds.unwrap_or(TURN_TO_S))
    }
}

/// `note`: think aloud. The note is stored in the session's replay at the
/// current tick (the replay viewer shows it as a subtitle).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// What you think, notice or intend (up to 2000 characters).
    pub text: String,
}

impl NoteArgs {
    /// The note's text, trimmed, or why it is refused.
    pub fn text(&self) -> Result<String, String> {
        let text = self.text.trim();
        if text.is_empty() {
            return Err("the note is empty".into());
        }
        if text.chars().count() > MAX_NOTE_CHARS {
            return Err(format!(
                "the note is longer than {MAX_NOTE_CHARS} characters"
            ));
        }
        Ok(text.to_owned())
    }
}

/// `end_session`: end the game and its process.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EndSessionArgs {
    /// Session id (absent: the only open session).
    #[serde(default)]
    pub session: Option<String>,
    /// Keep the replay (`.pingrec`) and return its path (default true).
    #[serde(default)]
    pub save_replay: Option<bool>,
}

fn check_seconds(name: &str, s: f32) -> Result<(), String> {
    if !(s.is_finite() && s > 0.0 && s <= MAX_MACRO_S) {
        return Err(format!("{name} {s} is outside (0, {MAX_MACRO_S}]"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::codec::encode_line;

    fn parse<T: for<'de> Deserialize<'de>>(json: &str) -> Result<T, String> {
        serde_json::from_str(json).map_err(|e| e.to_string())
    }

    #[test]
    fn levers_change_only_what_they_name() {
        let held = PilotCommand {
            throttle: 0.5,
            scrubber: false,
            trim: TrimSetting::Negative,
            ..Default::default()
        };
        let l: Levers = parse(r#"{"yaw":-0.3,"actions":[{"type":"blow"}]}"#).expect("parse");
        let cmd = l.apply(&held);
        assert_eq!(cmd.throttle, 0.5);
        assert_eq!(cmd.yaw, -0.3);
        assert!(!cmd.scrubber, "the scrubber stays off");
        assert_eq!(cmd.trim, TrimSetting::Negative);
        assert_eq!(cmd.actions, vec![PilotAction::Blow]);
        // Actions are one-shot: applying levers to a command with actions
        // does not repeat them.
        let held2 = cmd;
        let again = Levers {
            throttle: Some(0.0),
            ..Default::default()
        }
        .apply(&held2);
        assert!(again.actions.is_empty());
        assert_eq!(again.yaw, -0.3);
    }

    #[test]
    fn levers_reject_out_of_range_and_unknown_fields() {
        let bad = Levers {
            throttle: Some(1.5),
            ..Default::default()
        };
        assert!(bad.validate().unwrap_err().contains("throttle"));
        let nan = Levers {
            yaw: Some(f32::NAN),
            ..Default::default()
        };
        assert!(nan.validate().is_err());
        assert!(parse::<Levers>(r#"{"throtle":1}"#).is_err(), "typo");
        let aim = Levers {
            actions: vec![PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: Some(f32::INFINITY),
            }],
            ..Default::default()
        };
        assert!(aim.validate().is_err());
        let ok: Levers = parse(
            r#"{"throttle":-1,"yaw":1,"trim":"positive","silent_running":true,
                "actions":[{"type":"ping","kind":"sweep","aim_deg":-30}]}"#,
        )
        .expect("parse");
        assert!(ok.validate().is_ok());
        // Sanitised like every pilot command: the aim wraps to 0..360.
        let cmd = ok.apply(&PilotCommand::default());
        assert_eq!(
            cmd.actions,
            vec![PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: Some(330.0)
            }]
        );
    }

    #[test]
    fn act_needs_something_to_do() {
        assert!(ActArgs::default().validate().is_err());
        let empty_pilot = ActArgs {
            pilot: Some(Levers::default()),
            ..Default::default()
        };
        assert!(empty_pilot.validate().is_err());
        let ui: ActArgs = parse(r#"{"ui":[{"type":"select","id":"new_dive"}]}"#).expect("parse");
        assert!(ui.validate().is_ok());
        let req = ui.request(&PilotCommand::default());
        assert_eq!(
            encode_line(&req).expect("encode").trim_end(),
            r#"{"type":"act","ui":[{"type":"select","id":"new_dive"}]}"#,
            "no pilot: the levers stay as they are"
        );
        let set: ActArgs = parse(
            r#"{"session":"s2","ui":[{"type":"set_setting","key":"access.bearing_ring","value":true}]}"#,
        )
        .expect("parse");
        assert_eq!(set.session.as_deref(), Some("s2"));
        assert_eq!(
            set.request(&PilotCommand::default()),
            Request::Act {
                pilot: None,
                ui: vec![UiCommand::SetSetting {
                    key: "access.bearing_ring".into(),
                    value: SettingValue::Bool(true)
                }]
            }
        );
        // The developer sandbox is not a player's menu.
        assert!(
            parse::<ActArgs>(r#"{"ui":[{"type":"sandbox","action":{"type":"step"}}]}"#).is_err()
        );
        assert!(parse::<ActArgs>(r#"{"ui":[{"type":"select","id":"x","extra":1}]}"#).is_err());
    }

    #[test]
    fn step_and_macro_ranges() {
        let step = |ticks| StepArgs {
            ticks,
            ..Default::default()
        };
        assert!(step(0).validate().is_err());
        assert!(step(1).validate().is_ok());
        assert!(step(MAX_STEP_TICKS).validate().is_ok());
        assert!(step(MAX_STEP_TICKS + 1).validate().is_err());
        let hold = |seconds| HoldArgs {
            seconds,
            ..Default::default()
        };
        assert!(hold(0.0).validate().is_err());
        assert!(hold(-1.0).validate().is_err());
        assert!(hold(f32::NAN).validate().is_err());
        assert!(hold(2.5).validate().is_ok());
        assert!(hold(MAX_MACRO_S + 1.0).validate().is_err());
        assert!(parse::<StepArgs>("{}").is_err(), "ticks is required");
    }

    #[test]
    fn hold_merges_levers_into_the_macro() {
        let args: HoldArgs = parse(r#"{"cmd":{"throttle":0.4},"seconds":3}"#).expect("parse");
        let held = PilotCommand {
            scrubber: false,
            ..Default::default()
        };
        let Request::Macro {
            action: MacroAction::Hold { pilot, seconds },
        } = args.request(&held)
        else {
            panic!("a hold macro");
        };
        assert_eq!(seconds, 3.0);
        assert_eq!(pilot.throttle, 0.4);
        assert!(!pilot.scrubber);
    }

    #[test]
    fn wait_until_picks_the_condition() {
        let args: WaitUntilArgs = parse(
            r#"{"events":[{"event":"heard_new_cue"},
                {"event":"arrived_at_depth","depth_m":3060,"tolerance_m":1}],"max_seconds":20}"#,
        )
        .expect("parse");
        assert!(args.validate().is_ok());
        assert_eq!(
            args.request(),
            Request::Macro {
                action: MacroAction::WaitUntil {
                    until: WaitEvent::ArrivedAtDepth {
                        depth_m: 3060.0,
                        tolerance_m: 1.0
                    },
                    max_seconds: 20.0
                }
            }
        );
        let salient_only: WaitUntilArgs =
            parse(r#"{"events":[{"event":"impact"}],"max_seconds":5}"#).expect("parse");
        assert!(matches!(
            salient_only.request(),
            Request::Macro {
                action: MacroAction::WaitUntil {
                    until: WaitEvent::Impact,
                    ..
                }
            }
        ));
        let none: WaitUntilArgs = parse(r#"{"max_seconds":5}"#).expect("parse");
        assert!(matches!(
            none.request(),
            Request::Macro {
                action: MacroAction::WaitUntil {
                    until: WaitEvent::Timeout,
                    ..
                }
            }
        ));
        let two: WaitUntilArgs = parse(
            r#"{"events":[{"event":"ping_faded"},
                {"event":"arrived_at_heading","heading_deg":90,"tolerance_deg":2}],"max_seconds":5}"#,
        )
        .expect("parse");
        assert!(two.validate().is_err());
        let bad_tol: WaitUntilArgs = parse(
            r#"{"events":[{"event":"arrived_at_depth","depth_m":3060,"tolerance_m":0}],"max_seconds":5}"#,
        )
        .expect("parse");
        assert!(bad_tol.validate().is_err());
    }

    #[test]
    fn ping_and_listen_request() {
        let args: PingAndListenArgs =
            parse(r#"{"kind":"sweep","aim_deg":30,"seconds":2}"#).expect("parse");
        assert!(args.validate().is_ok());
        assert_eq!(
            encode_line(&args.request(0.0)).expect("encode").trim_end(),
            r#"{"type":"macro","action":{"kind":"ping_and_listen","ping":"sweep","aim_deg":30.0,"seconds":2.0}}"#
        );
        assert!(parse::<PingAndListenArgs>(r#"{"kind":"sonar","seconds":2}"#).is_err());
        // A compass bearing becomes the aim from the heading, the short way.
        let args: PingAndListenArgs =
            parse(r#"{"kind":"sweep","bearing_deg":10,"seconds":2}"#).expect("parse");
        assert!(args.validate().is_ok());
        let aim = |heading| match args.request(heading) {
            Request::Macro {
                action: MacroAction::PingAndListen { aim_deg, .. },
            } => aim_deg,
            other => panic!("not a ping: {other:?}"),
        };
        assert_eq!(aim(350.0), Some(20.0));
        assert_eq!(aim(100.0), Some(-90.0));
        let both: PingAndListenArgs =
            parse(r#"{"kind":"sweep","aim_deg":5,"bearing_deg":10,"seconds":2}"#).expect("parse");
        assert!(both.validate().is_err());
    }

    #[test]
    fn turns_go_the_short_way() {
        assert_eq!(turn_deg(350.0, 10.0), 20.0);
        assert_eq!(turn_deg(10.0, 350.0), -20.0);
        assert_eq!(turn_deg(90.0, 90.0), 0.0);
        let args = |json: &str| parse::<TurnToArgs>(json).expect("parse").validate();
        assert!(args(r#"{"heading_deg":90}"#).is_ok());
        assert!(args(r#"{"heading_deg":90,"max_yaw":0}"#).is_err());
        assert!(args(r#"{"heading_deg":90,"max_yaw":1.5}"#).is_err());
        assert!(args(r#"{"heading_deg":90,"max_seconds":0}"#).is_err());
        assert!(
            parse::<TurnToArgs>("{}").is_err(),
            "heading_deg is required"
        );
    }

    #[test]
    fn notes_are_trimmed_and_bounded() {
        let note = |t: &str| NoteArgs {
            session: None,
            text: t.into(),
        };
        assert_eq!(
            note("  wall ahead? \n").text().as_deref(),
            Ok("wall ahead?")
        );
        assert!(note("   ").text().is_err());
        assert!(note(&"x".repeat(MAX_NOTE_CHARS + 1)).text().is_err());
        assert!(note(&"é".repeat(MAX_NOTE_CHARS)).text().is_ok());
    }

    #[test]
    fn no_argument_can_name_a_channel_or_the_oracle() {
        // ADR 0008 R4: the schemas the LLM sees have no way to ask for oracle
        // data, and such a field is refused rather than ignored.
        let schemas = [
            serde_json::to_string(&schemars::schema_for!(StartSessionArgs)),
            serde_json::to_string(&schemars::schema_for!(ObserveArgs)),
            serde_json::to_string(&schemars::schema_for!(ActArgs)),
            serde_json::to_string(&schemars::schema_for!(StepArgs)),
            serde_json::to_string(&schemars::schema_for!(HoldArgs)),
            serde_json::to_string(&schemars::schema_for!(WaitUntilArgs)),
            serde_json::to_string(&schemars::schema_for!(PingAndListenArgs)),
            serde_json::to_string(&schemars::schema_for!(TurnToArgs)),
            serde_json::to_string(&schemars::schema_for!(NoteArgs)),
            serde_json::to_string(&schemars::schema_for!(EndSessionArgs)),
        ];
        for s in schemas {
            let s = s.expect("schema").to_lowercase();
            assert!(!s.contains("oracle"), "{s}");
            assert!(!s.contains("\"channel\""), "{s}");
            assert!(!s.contains("tunables"), "{s}");
        }
        assert!(parse::<StartSessionArgs>(r#"{"channel":"oracle"}"#).is_err());
        assert!(parse::<ObserveArgs>(r#"{"oracle":true}"#).is_err());
        let ok: StartSessionArgs =
            parse(r#"{"seed":7,"backend":"gpu","image":true}"#).expect("parse");
        assert_eq!(ok.backend, Some(Backend::Gpu));
    }
}

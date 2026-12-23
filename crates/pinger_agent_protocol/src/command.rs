//! Commands: the only input to the game rules (ADR 0008 R1).
//!
//! A [`PilotCommand`] has two parts:
//!
//! * **lever positions** (throttle, yaw, trim, system switches): absolute
//!   values that stay in force until changed, so holding a command for many
//!   ticks is natural;
//! * **actions** ([`PilotAction`]): one-shot impulses such as a ping or a
//!   ballast blow. They fire on exactly one tick, even if the levers are held.
//!
//! [`UiCommand`]s are semantic menu actions (never screen coordinates).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Ballast trim target (GDD section 5). Mirrors `pinger_vessel::TrimState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrimSetting {
    /// Lighter than water: rise.
    Positive,
    /// Hold depth.
    #[default]
    Neutral,
    /// Heavier than water: sink.
    Negative,
}

/// The two ping types (GDD section 4 had a third, the long-range omni
/// `pulse`; Q258 dropped it, and a command log that names it no longer parses).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PingKind {
    /// Short range, quiet.
    Tick,
    /// Forward cone.
    Sweep,
}

/// A one-shot pilot action. Fires on the tick it is issued, once.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PilotAction {
    /// Emit a ping.
    Ping {
        /// Which ping.
        kind: PingKind,
        /// Sweep aim relative to the heading, degrees clockwise. `None` = straight ahead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        aim_deg: Option<f32>,
    },
    /// Blow ballast (rise fast, loud).
    Blow,
    /// Flood ballast (sink fast, loud).
    Flood,
    /// Re-calibrate the trim computer at the current depth without moving
    /// the trim lever (open question Q15): "neutral" becomes the true neutral
    /// fill here, so the pumps settle the sub where it is. Moving the lever
    /// re-calibrates too.
    Retrim,
    /// Use the manipulator arm (P6-02): starts recovering the nearest
    /// recorder within reach (6 m); the sub must then hold still, no
    /// throttle, no yaw, no other action, for 3 s. Anything else cancels it.
    Manipulator,
    /// Ask the surface for the campaign's one spare bottle of air (Q326). A
    /// slow, loud drone brings it from where the dive started to near where
    /// the sub is now; the arm takes it there. Works while
    /// `HudFrame.cargo.air_callable`; else nothing happens. It is only talk:
    /// it makes no sound and does not disturb the manipulator arm.
    CallAir,
    /// Throw a clatter charge (a decoy, P3-07) along the heading: it sinks,
    /// lands and then clicks like a ping for about 10 s, so creatures that
    /// hunt by ear go to it. Does nothing with the rack empty
    /// (`HudFrame.decoys`).
    Decoy,
    /// Flip the scope's range switch (Q256): between the long range and the
    /// close view (220 m and 80 m of radius as shipped;
    /// `HudFrame.scope_range_m` says which). The `scope` observation and
    /// the screen show the range in force. An instrument switch: it makes
    /// no sound and does not disturb the manipulator arm.
    ScopeRange,
    /// Bring an instrument of the console up large, or go back to the whole
    /// console (Q270): which view the player looks at. Presentation only: it
    /// changes nothing in the water or the sub, makes no sound and does not
    /// disturb the manipulator arm. It is recorded so a replay shows what the
    /// player watched; `HudFrame.view` says which view is up. Agents never
    /// need it: the observation carries every instrument in every view.
    Focus {
        /// The view to bring up.
        view: ConsoleView,
    },
}

/// What the cockpit console shows (Q270): the whole console, or one
/// instrument large with the others as small tiles beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConsoleView {
    /// Every instrument at its place on the console (a dive starts here).
    #[default]
    Console,
    /// The sonar scope.
    Sonar,
    /// The passive bearing-time record.
    Btr,
    /// The fathometer strip.
    Fathometer,
    /// The comms screen: Moss's picture and calls.
    Comms,
    /// Trim, CO2 and life support.
    Systems,
}

impl ConsoleView {
    /// Every view, in cycling order.
    pub const ALL: [ConsoleView; 6] = [
        ConsoleView::Console,
        ConsoleView::Sonar,
        ConsoleView::Btr,
        ConsoleView::Fathometer,
        ConsoleView::Comms,
        ConsoleView::Systems,
    ];

    /// The view after this one (the gamepad's cycle), back to the console
    /// after the last.
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|v| *v == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// As on the wire (`"btr"`).
    pub fn label(self) -> &'static str {
        match self {
            ConsoleView::Console => "console",
            ConsoleView::Sonar => "sonar",
            ConsoleView::Btr => "btr",
            ConsoleView::Fathometer => "fathometer",
            ConsoleView::Comms => "comms",
            ConsoleView::Systems => "systems",
        }
    }
}

/// The pilot's input for one fixed tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PilotCommand {
    /// Propulsion demand in `[-1, 1]`; positive is ahead.
    pub throttle: f32,
    /// Turn demand in `[-1, 1]`; positive turns clockwise (to starboard) seen from above.
    pub yaw: f32,
    /// Ballast trim target.
    pub trim: TrimSetting,
    /// CO2 scrubber running.
    pub scrubber: bool,
    /// Heater running.
    pub heater: bool,
    /// Thrusters enabled (off = drift silently).
    pub thrusters: bool,
    /// Silent running: the throttle is capped at a crawl, so the propeller
    /// never cavitates (P2-05 `crawl_fraction`). Default off.
    pub silent_running: bool,
    /// One-shot actions for this tick, in issue order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<PilotAction>,
}

impl Default for PilotCommand {
    fn default() -> Self {
        Self {
            throttle: 0.0,
            yaw: 0.0,
            trim: TrimSetting::Neutral,
            scrubber: true,
            heater: true,
            thrusters: true,
            silent_running: false,
            actions: Vec::new(),
        }
    }
}

impl PilotCommand {
    /// Clamp levers to their ranges, replace non-finite values with 0 and
    /// `-0.0` with `0.0`, so every consumer and the command log see the
    /// same, valid numbers, bit for bit.
    pub fn sanitized(mut self) -> Self {
        self.throttle = clamp_unit(self.throttle);
        self.yaw = clamp_unit(self.yaw);
        for action in &mut self.actions {
            if let PilotAction::Ping {
                aim_deg: Some(aim), ..
            } = action
            {
                *aim = if aim.is_finite() {
                    aim.rem_euclid(360.0) + 0.0
                } else {
                    0.0
                };
            }
        }
        self
    }

    /// The same levers with no actions: what holding this command means on later ticks.
    pub fn held(&self) -> Self {
        Self {
            actions: Vec::new(),
            ..self.clone()
        }
    }
}

fn clamp_unit(v: f32) -> f32 {
    if v.is_finite() {
        // `+ 0.0` turns `-0.0` into `0.0`: the two compare equal (so the
        // command log's runs merge them) but differ in bits, and state kept
        // from a lever is hashed by bit pattern.
        v.clamp(-1.0, 1.0) + 0.0
    } else {
        0.0
    }
}

/// A value for [`UiCommand::SetSetting`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SettingValue {
    /// On/off.
    Bool(bool),
    /// A number (sliders, the sound-speed dial).
    Number(f64),
    /// Anything else (choices, key names).
    Text(String),
}

/// A semantic menu action (ADR 0008 R1). Ids come from the `UiScreen` model (P6-01).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiCommand {
    /// Activate the item with this id on the current screen.
    Select {
        /// Item id, e.g. `"start_dive"`.
        id: String,
    },
    /// Go back / cancel.
    Back,
    /// Change a setting.
    SetSetting {
        /// Setting key, e.g. `"audio.master"`.
        key: String,
        /// New value.
        value: SettingValue,
    },
    /// Continue (dismiss a text screen, skip a briefing page).
    Advance,
    /// Restore a campaign (Q248): what the windowed game queues at start-up
    /// from its save file, so a recording of the session holds the save. An
    /// agent may send it to start from any point of a campaign. Honoured on
    /// the `boot` and `title` screens only; `continue_campaign` on the title
    /// then goes on with it.
    LoadCampaign {
        /// What to restore.
        save: crate::ui::CampaignSave,
    },
    /// A wave/phosphor sandbox control (phase 1, `AppState::Sandbox`).
    /// Ignored outside the sandbox.
    Sandbox {
        /// What to do.
        action: SandboxAction,
    },
}

/// A control of the phase-1 wave/phosphor sandbox (developer scene). Pings
/// from the focus are ordinary [`PilotAction::Ping`]s; these are the rest.
///
/// Positions are world metres, `x` east and `y` north.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SandboxAction {
    /// Move the sandbox focus (and with it the wave window) by this offset.
    Pan {
        /// Metres east.
        #[serde(default)]
        dx_m: f32,
        /// Metres north.
        #[serde(default)]
        dy_m: f32,
    },
    /// Freeze (`true`) or resume (`false`) the wave clock.
    SetPaused {
        /// Frozen?
        paused: bool,
    },
    /// Pause the wave clock (if running) and run this many FDTD substeps.
    Step {
        /// Substeps to run (default 1).
        #[serde(default = "one")]
        substeps: u32,
    },
    /// Fire a ping at a world position instead of the focus, facing the
    /// focus heading.
    PingAt {
        /// Which ping.
        kind: PingKind,
        /// Metres east.
        x_m: f32,
        /// Metres north.
        y_m: f32,
    },
}

fn one() -> u32 {
    1
}

/// Everything commanded on one fixed tick. The unit of the command log.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TickCommands {
    /// Pilot input.
    pub pilot: PilotCommand,
    /// Menu actions, in issue order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ui: Vec<UiCommand>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_json_takes_defaults_and_ignores_unknown_fields() {
        let cmd: PilotCommand =
            serde_json::from_str(r#"{"throttle":0.5,"future_field":1}"#).expect("parse");
        assert_eq!(cmd.throttle, 0.5);
        assert!(cmd.scrubber && cmd.heater && cmd.thrusters);
        assert!(!cmd.silent_running);
        assert_eq!(cmd.trim, TrimSetting::Neutral);
    }

    #[test]
    fn silent_running_and_retrim_on_the_wire() {
        let cmd = PilotCommand {
            silent_running: true,
            actions: vec![PilotAction::Retrim],
            ..Default::default()
        };
        let json = serde_json::to_string(&cmd).expect("serialize");
        assert!(json.contains(r#""silent_running":true"#), "{json}");
        assert!(json.contains(r#"{"type":"retrim"}"#), "{json}");
        let back: PilotCommand =
            serde_json::from_str(r#"{"silent_running":true,"actions":[{"type":"retrim"}]}"#)
                .expect("parse");
        assert_eq!(back, cmd);
        assert!(back.held().silent_running, "a lever, held");
    }

    #[test]
    fn wire_names_are_explicit() {
        let cmd = PilotCommand {
            trim: TrimSetting::Negative,
            actions: vec![PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: Some(30.0),
            }],
            ..Default::default()
        };
        let json = serde_json::to_string(&cmd).expect("serialize");
        assert!(json.contains(r#""trim":"negative""#), "{json}");
        assert!(
            json.contains(r#"{"type":"ping","kind":"sweep","aim_deg":30.0}"#),
            "{json}"
        );
        let ui = serde_json::to_string(&UiCommand::Select {
            id: "start_dive".into(),
        })
        .expect("serialize");
        assert_eq!(ui, r#"{"type":"select","id":"start_dive"}"#);
        let set: UiCommand = serde_json::from_str(
            r#"{"type":"set_setting","key":"wave.sound_speed_mps","value":90}"#,
        )
        .expect("parse");
        assert_eq!(
            set,
            UiCommand::SetSetting {
                key: "wave.sound_speed_mps".into(),
                value: SettingValue::Number(90.0)
            }
        );
        let pan = serde_json::to_string(&UiCommand::Sandbox {
            action: SandboxAction::Pan {
                dx_m: 4.0,
                dy_m: -1.5,
            },
        })
        .expect("serialize");
        assert_eq!(
            pan,
            r#"{"type":"sandbox","action":{"type":"pan","dx_m":4.0,"dy_m":-1.5}}"#
        );
        let step: UiCommand =
            serde_json::from_str(r#"{"type":"sandbox","action":{"type":"step"}}"#).expect("parse");
        assert_eq!(
            step,
            UiCommand::Sandbox {
                action: SandboxAction::Step { substeps: 1 }
            }
        );
    }

    #[test]
    fn focus_on_the_wire_and_the_views_cycle() {
        let a: PilotAction =
            serde_json::from_str(r#"{"type":"focus","view":"btr"}"#).expect("parse");
        assert_eq!(
            a,
            PilotAction::Focus {
                view: ConsoleView::Btr
            }
        );
        assert_eq!(
            serde_json::to_string(&a).expect("json"),
            r#"{"type":"focus","view":"btr"}"#
        );
        let mut v = ConsoleView::default();
        assert_eq!(v, ConsoleView::Console);
        let mut seen = Vec::new();
        for _ in 0..ConsoleView::ALL.len() {
            seen.push(v.label());
            v = v.next();
        }
        assert_eq!(v, ConsoleView::Console, "the cycle comes back");
        assert_eq!(
            seen,
            ["console", "sonar", "btr", "fathometer", "comms", "systems"]
        );
    }

    #[test]
    fn sanitize_has_one_zero() {
        let cmd = PilotCommand {
            throttle: -0.0,
            yaw: -0.0,
            actions: vec![PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: Some(-0.0),
            }],
            ..Default::default()
        }
        .sanitized();
        assert_eq!(cmd.throttle.to_bits(), 0.0f32.to_bits());
        assert_eq!(cmd.yaw.to_bits(), 0.0f32.to_bits());
        let PilotAction::Ping { aim_deg, .. } = cmd.actions[0] else {
            panic!("a ping");
        };
        assert_eq!(aim_deg.map(f32::to_bits), Some(0.0f32.to_bits()));
    }

    #[test]
    fn sanitize_clamps_and_kills_nan() {
        let cmd = PilotCommand {
            throttle: 3.0,
            yaw: f32::NAN,
            actions: vec![PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: Some(-90.0),
            }],
            ..Default::default()
        }
        .sanitized();
        assert_eq!(cmd.throttle, 1.0);
        assert_eq!(cmd.yaw, 0.0);
        assert_eq!(
            cmd.actions[0],
            PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: Some(270.0)
            }
        );
        assert!(cmd.held().actions.is_empty());
    }
}

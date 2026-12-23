//! Keyboard bindings of the dive (P6-04): which keys fly the sub.
//!
//! The bindings are a player setting like the others: changed by
//! `UiCommand::SetSetting { key: "bind.<action>", value: "<keys>" }` (so an
//! agent can rebind for parity, although agents never press keys: they act
//! through `PilotCommand`s), listed on the `controls` screen with the
//! [`SettingRange::Key`] range, and saved with the settings
//! ([`super::store`]). The human input layer (`input.rs`) builds the dive's
//! `bevy_enhanced_input` context from [`KeyBindings`]; nothing else reads
//! them, so they never touch the simulation or its checksum.
//!
//! A value is one or more key names separated by spaces (`"KeyW ArrowUp"`),
//! and replaces the action's keys. Names are Bevy's `KeyCode` names
//! ([`KEY_NAMES`]). A value is refused ([`BindError`]) when a name is
//! unknown, when it names [`RESERVED_KEYS`] (`Escape` pauses), or when a
//! key is already bound to another action (a **conflict**: nothing
//! changes; rebind the other action first). Gamepad buttons are fixed
//! (`docs/controls.md`).

use std::collections::BTreeMap;

use bevy::prelude::*;
use pinger_agent_protocol::{SettingRange, SettingValue, UiSetting};

/// Setting keys of the bindings start with this (`bind.ping_tick`).
pub const BIND_PREFIX: &str = "bind.";

/// Keys no dive action may take: `Escape` opens the pause menu.
pub const RESERVED_KEYS: [KeyCode; 1] = [KeyCode::Escape];

/// One rebindable dive action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BindAction {
    /// Stable id: the setting key is `bind.<id>`.
    pub id: &'static str,
    /// As shown on the controls screen.
    pub label: &'static str,
    /// The default keys.
    pub default: &'static [KeyCode],
}

macro_rules! actions {
    ($($id:literal, $label:literal, [$($k:ident),*];)*) => {
        /// Every rebindable dive action, in display order (`docs/controls.md`).
        pub const BIND_ACTIONS: &[BindAction] = &[
            $(BindAction { id: $id, label: $label, default: &[$(KeyCode::$k),*] },)*
        ];
    };
}

actions! {
    "throttle_ahead", "THROTTLE AHEAD", [KeyW, ArrowUp];
    "throttle_astern", "THROTTLE ASTERN", [KeyS, ArrowDown];
    "yaw_port", "TURN PORT", [KeyA, ArrowLeft];
    "yaw_starboard", "TURN STARBOARD", [KeyD, ArrowRight];
    "ping_tick", "PING TICK", [Digit1];
    "ping_sweep", "PING SWEEP", [Digit2];
    "trim_up", "TRIM UP", [KeyR];
    "trim_down", "TRIM DOWN", [KeyF];
    "retrim", "RETRIM", [KeyT];
    "blow", "BLOW BALLAST", [KeyB];
    "flood", "FLOOD BALLAST", [KeyV];
    "silent_running", "SILENT RUNNING", [KeyQ];
    "scrubber", "CO2 SCRUBBER", [KeyZ];
    "heater", "HEATER", [KeyX];
    "thrusters", "THRUSTERS", [KeyC];
    "manipulator", "MANIPULATOR ARM", [KeyE];
    "call_air", "CALL FOR AIR", [KeyO];
    "decoy", "CLATTER CHARGE", [KeyG];
    "scope_range", "SCOPE RANGE", [Tab];
    "bearing_ring", "BEARING RING", [KeyH];
    "focus_cycle", "NEXT VIEW", [Digit3];
    "focus_sonar", "SONAR VIEW", [Digit4];
    "focus_btr", "BTR VIEW", [Digit5];
    "focus_fathometer", "FATHOMETER VIEW", [Digit6];
    "focus_comms", "COMMS VIEW", [Digit7];
    "focus_systems", "LIFE SUPPORT VIEW", [Digit8];
    "focus_console", "CONSOLE VIEW", [Digit0];
}

macro_rules! key_names {
    ($($k:ident),* $(,)?) => {
        /// Every key a binding may name, with its name (Bevy's `KeyCode`
        /// variant).
        pub const KEY_NAMES: &[(&str, KeyCode)] = &[$((stringify!($k), KeyCode::$k)),*];
    };
}

key_names! {
    KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM,
    KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ArrowUp, ArrowDown, ArrowLeft, ArrowRight,
    Space, Enter, Tab, Backspace, CapsLock,
    ShiftLeft, ShiftRight, ControlLeft, ControlRight, AltLeft, AltRight,
    Minus, Equal, BracketLeft, BracketRight, Backslash, Semicolon, Quote,
    Comma, Period, Slash, Backquote,
    Insert, Delete, Home, End, PageUp, PageDown,
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7,
    Numpad8, Numpad9, NumpadAdd, NumpadSubtract, NumpadMultiply, NumpadDivide,
    NumpadDecimal, NumpadEnter,
    Escape,
}

/// The name of `key`, if a binding may name it.
pub fn key_name(key: KeyCode) -> Option<&'static str> {
    KEY_NAMES.iter().find(|(_, k)| *k == key).map(|(n, _)| *n)
}

/// The key called `name` (exact, case-insensitive).
pub fn key_code(name: &str) -> Option<KeyCode> {
    KEY_NAMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, k)| *k)
}

/// A key name as the screens show it: `KeyW` → `W`, `Digit1` → `1`,
/// `ArrowUp` → `UP`, `ShiftLeft` → `LEFT SHIFT`.
pub fn key_label(name: &str) -> String {
    let n = name.trim();
    let short = if let Some(rest) = n.strip_prefix("Key") {
        rest.to_string()
    } else if let Some(rest) = n.strip_prefix("Digit") {
        rest.to_string()
    } else if let Some(rest) = n.strip_prefix("Arrow") {
        rest.to_string()
    } else if let Some(rest) = n.strip_suffix("Left") {
        format!("LEFT {rest}")
    } else if let Some(rest) = n.strip_suffix("Right") {
        format!("RIGHT {rest}")
    } else {
        n.to_string()
    };
    short.to_ascii_uppercase()
}

/// Why a binding was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BindError {
    /// No such action.
    #[error("NO ACTION {0}")]
    UnknownAction(String),
    /// Not a key name, or not text.
    #[error("NO KEY CALLED {0}")]
    UnknownKey(String),
    /// No keys given.
    #[error("{0} NEEDS A KEY")]
    Empty(&'static str),
    /// A reserved key (Escape).
    #[error("{} IS RESERVED FOR THE PAUSE MENU", key_label(.0))]
    Reserved(String),
    /// The key is bound to another action already.
    #[error("{} IS ALREADY BOUND TO {other}", key_label(.key))]
    Conflict {
        /// The key's name.
        key: String,
        /// The other action's label.
        other: &'static str,
    },
}

/// The dive's keyboard bindings in force. See the [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct KeyBindings {
    /// Keys per action, index-aligned with [`BIND_ACTIONS`].
    keys: Vec<Vec<KeyCode>>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            keys: BIND_ACTIONS.iter().map(|a| a.default.to_vec()).collect(),
        }
    }
}

fn action_index(id: &str) -> Option<usize> {
    BIND_ACTIONS.iter().position(|a| a.id == id)
}

impl KeyBindings {
    /// The keys of action `id` (empty for an unknown id).
    pub fn keys(&self, id: &str) -> &[KeyCode] {
        action_index(id).map_or(&[], |i| &self.keys[i])
    }

    /// The first key of action `id` as the screens show it ([`key_label`]):
    /// `E` for the shipped `manipulator`. `None` for an unknown action.
    pub fn label(&self, id: &str) -> Option<String> {
        self.keys(id)
            .first()
            .and_then(|k| key_name(*k))
            .map(key_label)
    }

    /// Bind action `id` to `keys` (replacing its keys), unless that would
    /// conflict with another action or use a reserved key.
    pub fn set(&mut self, id: &str, keys: &[KeyCode]) -> Result<(), BindError> {
        let i = action_index(id).ok_or_else(|| BindError::UnknownAction(id.to_string()))?;
        if keys.is_empty() {
            return Err(BindError::Empty(BIND_ACTIONS[i].label));
        }
        for key in keys {
            let name = key_name(*key).unwrap_or("?").to_string();
            if RESERVED_KEYS.contains(key) {
                return Err(BindError::Reserved(name));
            }
            if let Some(j) = self.action_of(*key)
                && j != i
            {
                return Err(BindError::Conflict {
                    key: name,
                    other: BIND_ACTIONS[j].label,
                });
            }
        }
        let mut unique = Vec::with_capacity(keys.len());
        for key in keys {
            if !unique.contains(key) {
                unique.push(*key);
            }
        }
        self.keys[i] = unique;
        Ok(())
    }

    /// The index of the action `key` is bound to.
    fn action_of(&self, key: KeyCode) -> Option<usize> {
        self.keys.iter().position(|ks| ks.contains(&key))
    }

    /// The action `key` is bound to.
    pub fn bound_to(&self, key: KeyCode) -> Option<&'static BindAction> {
        self.action_of(key).map(|i| &BIND_ACTIONS[i])
    }

    /// Apply one `SetSetting`: `Ok(false)` if `key` is not a binding;
    /// `Ok(true)` once applied; an error leaves the bindings unchanged.
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> Result<bool, BindError> {
        let Some(id) = key.strip_prefix(BIND_PREFIX) else {
            return Ok(false);
        };
        let SettingValue::Text(text) = value else {
            return Err(BindError::UnknownKey(format!("{value:?}")));
        };
        let keys = parse_keys(text)?;
        self.set(id, &keys)?;
        Ok(true)
    }

    /// The value of action `id` as a setting: its key names, spaces between.
    pub fn value(&self, id: &str) -> String {
        names(self.keys(id)).join(" ")
    }

    /// Every action as a setting of the controls screen.
    pub fn describe(&self) -> Vec<UiSetting> {
        BIND_ACTIONS
            .iter()
            .map(|a| UiSetting {
                key: format!("{BIND_PREFIX}{}", a.id),
                label: a.label.into(),
                value: SettingValue::Text(self.value(a.id)),
                range: SettingRange::Key,
            })
            .collect()
    }

    /// The bindings as names, for the settings file.
    pub fn to_names(&self) -> BTreeMap<String, Vec<String>> {
        BIND_ACTIONS
            .iter()
            .zip(&self.keys)
            .map(|(a, keys)| {
                (
                    a.id.to_string(),
                    names(keys).into_iter().map(String::from).collect(),
                )
            })
            .collect()
    }

    /// Bindings from the settings file: the defaults with every entry of
    /// `saved` applied in display order; entries that fail are skipped and
    /// returned as warnings.
    pub fn from_names(saved: &BTreeMap<String, Vec<String>>) -> (Self, Vec<String>) {
        let mut out = Self::default();
        let mut warnings = Vec::new();
        // Clear every saved action first, so a saved swap of two keys does
        // not conflict with the defaults it replaces.
        let mut wanted = Vec::new();
        for (id, keys) in saved {
            match action_index(id) {
                Some(i) => {
                    out.keys[i].clear();
                    wanted.push((i, keys.join(" ")));
                }
                None => warnings.push(format!("unknown action {id:?}")),
            }
        }
        wanted.sort_by_key(|(i, _)| *i);
        for (i, text) in wanted {
            let applied = parse_keys(&text).and_then(|keys| out.set(BIND_ACTIONS[i].id, &keys));
            if let Err(err) = applied {
                warnings.push(format!("{}: {err}", BIND_ACTIONS[i].id));
            }
        }
        // An action left without keys (its entry failed) gets its defaults
        // back where they are free.
        for (i, action) in BIND_ACTIONS.iter().enumerate() {
            if out.keys[i].is_empty() {
                let free: Vec<KeyCode> = action
                    .default
                    .iter()
                    .copied()
                    .filter(|k| out.action_of(*k).is_none())
                    .collect();
                out.keys[i] = free;
            }
        }
        (out, warnings)
    }
}

fn names(keys: &[KeyCode]) -> Vec<&'static str> {
    keys.iter().filter_map(|k| key_name(*k)).collect()
}

/// Key names separated by spaces (or commas).
pub fn parse_keys(text: &str) -> Result<Vec<KeyCode>, BindError> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(|n| key_code(n).ok_or_else(|| BindError::UnknownKey(n.to_ascii_uppercase())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_is_labelled_by_its_first_key() {
        let mut b = KeyBindings::default();
        assert_eq!(b.label("manipulator").as_deref(), Some("E"));
        b.set("manipulator", &[KeyCode::KeyJ]).expect("free key");
        assert_eq!(b.label("manipulator").as_deref(), Some("J"));
        assert_eq!(b.label("no_such_action"), None);
    }

    #[test]
    fn defaults_are_conflict_free_and_named() {
        let b = KeyBindings::default();
        let mut seen = Vec::new();
        for a in BIND_ACTIONS {
            assert!(!a.default.is_empty(), "{}", a.id);
            for k in a.default {
                assert!(key_name(*k).is_some(), "{k:?} has no name");
                assert!(!seen.contains(k), "{k:?} bound twice");
                assert!(!RESERVED_KEYS.contains(k));
                seen.push(*k);
            }
        }
        assert_eq!(b.value("throttle_ahead"), "KeyW ArrowUp");
        assert_eq!(b.describe().len(), BIND_ACTIONS.len());
        assert_eq!(b.describe()[0].key, "bind.throttle_ahead");
        assert_eq!(key_code("keyw"), Some(KeyCode::KeyW));
        assert_eq!(key_label("KeyW"), "W");
        assert_eq!(key_label("Digit1"), "1");
        assert_eq!(key_label("ArrowUp"), "UP");
        assert_eq!(key_label("ShiftLeft"), "LEFT SHIFT");
    }

    #[test]
    fn rebinding_refuses_conflicts_and_reserved_keys() {
        let mut b = KeyBindings::default();
        let text = |s: &str| SettingValue::Text(s.into());
        assert_eq!(b.apply("bind.ping_tick", &text("KeyI")), Ok(true));
        assert_eq!(b.keys("ping_tick"), [KeyCode::KeyI]);
        // Q is silent running: refused, nothing changes.
        let before = b.clone();
        assert_eq!(
            b.apply("bind.ping_tick", &text("KeyQ")),
            Err(BindError::Conflict {
                key: "KeyQ".into(),
                other: "SILENT RUNNING"
            })
        );
        assert_eq!(b, before);
        assert!(matches!(
            b.apply("bind.ping_tick", &text("Escape")),
            Err(BindError::Reserved(_))
        ));
        assert!(matches!(
            b.apply("bind.ping_tick", &text("NoSuchKey")),
            Err(BindError::UnknownKey(_))
        ));
        assert!(matches!(
            b.apply("bind.ping_tick", &text("  ")),
            Err(BindError::Empty(_))
        ));
        assert!(matches!(
            b.apply("bind.nothing", &text("KeyI")),
            Err(BindError::UnknownAction(_))
        ));
        assert!(matches!(
            b.apply("bind.ping_tick", &SettingValue::Bool(true)),
            Err(BindError::UnknownKey(_))
        ));
        assert_eq!(b, before);
        // Its own keys are no conflict; duplicates collapse.
        assert_eq!(
            b.apply("bind.throttle_ahead", &text("ArrowUp KeyW KeyW")),
            Ok(true)
        );
        assert_eq!(b.keys("throttle_ahead"), [KeyCode::ArrowUp, KeyCode::KeyW]);
        // Not a binding key.
        assert_eq!(b.apply("video.static", &text("KeyI")), Ok(false));
        assert_eq!(
            BindError::Conflict {
                key: "KeyQ".into(),
                other: "SILENT RUNNING"
            }
            .to_string(),
            "Q IS ALREADY BOUND TO SILENT RUNNING"
        );
    }

    #[test]
    fn saved_bindings_round_trip_and_bad_entries_fall_back() {
        let mut b = KeyBindings::default();
        // A swap: Q pings, 1 runs silent.
        b.set("silent_running", &[KeyCode::KeyP]).expect("free");
        b.set("ping_tick", &[KeyCode::KeyQ]).expect("free now");
        b.set("silent_running", &[KeyCode::Digit1])
            .expect("free now");
        let (back, warnings) = KeyBindings::from_names(&b.to_names());
        assert_eq!(back, b);
        assert!(warnings.is_empty(), "{warnings:?}");

        let mut saved = BTreeMap::new();
        saved.insert("ping_tick".to_string(), vec!["Nope".to_string()]);
        saved.insert("unknown".to_string(), vec!["KeyI".to_string()]);
        saved.insert("blow".to_string(), vec!["KeyQ".to_string()]);
        let (b, warnings) = KeyBindings::from_names(&saved);
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert_eq!(b.keys("ping_tick"), [KeyCode::Digit1], "back to default");
        assert_eq!(b.keys("blow"), [KeyCode::KeyB], "conflict: default kept");
    }
}

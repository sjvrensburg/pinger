//! Player settings (P5-06): presentation and accessibility switches the
//! player changes in play, through the command stream like everything else
//! (ADR 0008 R1).
//!
//! A setting changes only through `UiCommand::SetSetting { key, value }` in
//! [`CurrentCommands`], applied in `FixedUpdate`
//! ([`SettingsSystems::Apply`]) on the tick that latches it. So a human
//! (a key in `input.rs`), an agent (`act` with `ui`) and a replay change it
//! on the same tick, and a recording shows what the pilot had switched on.
//!
//! | Key | Value | Default | What |
//! |---|---|---|---|
//! | [`BEARING_RING_KEY`] (`access.bearing_ring`) | bool | off | the accessibility bearing ring ([`crate::perception::bearing`], P5-06) |
//!
//! Values: a bool, or a number (0 = off, anything else on), or the text
//! `on` / `off` / `true` / `false`. Unknown keys and unusable values are
//! ignored (logged at debug level): later settings (`audio.*`, P5-01) and
//! the P6-01 settings screen add their own keys.
//!
//! Settings are presentation, not gameplay: no rule reads them, so they add
//! nothing to the determinism checksum. They are not saved between runs yet
//! (the P6-04 settings screen will persist them). Every screen lists them
//! with their values and ranges ([`Settings::describe`], P6-01).

use bevy::prelude::*;
use pinger_agent_protocol::{SettingRange, SettingValue, UiCommand, UiSetting};

use crate::command::CurrentCommands;

/// The key of the accessibility bearing ring (P5-06).
pub const BEARING_RING_KEY: &str = "access.bearing_ring";

/// The settings in force. See the [module docs](self).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Settings {
    /// The accessibility bearing ring ([`BEARING_RING_KEY`]); off by default.
    pub bearing_ring: bool,
}

impl Settings {
    /// Apply one `SetSetting`. Returns whether `key` is a known setting and
    /// `value` usable for it (else nothing changes).
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            BEARING_RING_KEY => match setting_bool(value) {
                Some(on) => {
                    self.bearing_ring = on;
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    /// Every setting with its value and range, as screens list them
    /// ([`UiScreen::settings`](pinger_agent_protocol::UiScreen::settings)).
    pub fn describe(&self) -> Vec<UiSetting> {
        vec![UiSetting {
            key: BEARING_RING_KEY.into(),
            label: "BEARING RING".into(),
            value: SettingValue::Bool(self.bearing_ring),
            range: SettingRange::Toggle,
        }]
    }

    /// The value of on/off setting `key`, if it is one.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match key {
            BEARING_RING_KEY => Some(self.bearing_ring),
            _ => None,
        }
    }
}

/// An on/off value: a bool, a number (0 off), or `on` / `off` / `true` / `false`.
pub fn setting_bool(value: &SettingValue) -> Option<bool> {
    match value {
        SettingValue::Bool(b) => Some(*b),
        SettingValue::Number(n) if n.is_finite() => Some(*n != 0.0),
        SettingValue::Number(_) => None,
        SettingValue::Text(t) => match t.trim().to_ascii_lowercase().as_str() {
            "on" | "true" => Some(true),
            "off" | "false" => Some(false),
            _ => None,
        },
    }
}

/// Settings systems in `FixedUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SettingsSystems {
    /// [`apply_settings`]: this tick's `SetSetting`s.
    Apply,
}

/// Registers [`Settings`]. Part of [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Settings>()
            .add_systems(FixedUpdate, apply_settings.in_set(SettingsSystems::Apply));
    }
}

/// `FixedUpdate`: apply this tick's `UiCommand::SetSetting`s, in order
/// (`CurrentCommands` is latched in `FixedPreUpdate`, so it is this tick's).
pub fn apply_settings(cmds: Res<CurrentCommands>, mut settings: ResMut<Settings>) {
    for cmd in &cmds.ui {
        let UiCommand::SetSetting { key, value } = cmd else {
            continue;
        };
        let mut next = *settings;
        if next.apply(key, value) {
            if next != *settings {
                *settings = next;
            }
        } else {
            debug!("settings: ignored {key} = {value:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bearing_ring_is_off_by_default_and_takes_on_off_values() {
        let mut s = Settings::default();
        assert!(!s.bearing_ring);
        assert!(s.apply(BEARING_RING_KEY, &SettingValue::Bool(true)));
        assert!(s.bearing_ring);
        assert!(s.apply(BEARING_RING_KEY, &SettingValue::Number(0.0)));
        assert!(!s.bearing_ring);
        assert!(s.apply(BEARING_RING_KEY, &SettingValue::Text(" On ".into())));
        assert_eq!(s.get_bool(BEARING_RING_KEY), Some(true));
        // Unusable values and unknown keys change nothing.
        assert!(!s.apply(BEARING_RING_KEY, &SettingValue::Text("maybe".into())));
        assert!(!s.apply(BEARING_RING_KEY, &SettingValue::Number(f64::NAN)));
        assert!(!s.apply("audio.master", &SettingValue::Number(0.5)));
        assert!(s.bearing_ring);
        assert_eq!(s.get_bool("audio.master"), None);
        let listed = s.describe();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].key, BEARING_RING_KEY);
        assert_eq!(listed[0].value, SettingValue::Bool(true));
        assert_eq!(listed[0].range, SettingRange::Toggle);
    }
}

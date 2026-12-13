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
//! | [`STATIC_KEY`] (`video.static`) | number 0–1 | 1 | how strong the CRT static bursts are ([`crate::crt::static_burst`], P5-04; photosensitivity, review B6) |
//! | [`HAPTICS_KEY`] (`haptics.enabled`) | bool | on | gamepad rumble ([`crate::haptics`], P5-07) |
//! | [`HAPTICS_INTENSITY_KEY`] (`haptics.intensity`) | number 0–1 | 1 | gamepad rumble strength |
//!
//! On/off values: a bool, or a number (0 = off, anything else on), or the text
//! `on` / `off` / `true` / `false`. Numbers: a number, clamped to the range;
//! `on` / `true` mean 1 and `off` / `false` 0. Unknown keys and unusable values are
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
/// The key of the CRT static strength (P5-04).
pub const STATIC_KEY: &str = "video.static";
/// The key of the gamepad rumble switch (P5-07).
pub const HAPTICS_KEY: &str = "haptics.enabled";
/// The key of the gamepad rumble strength (P5-07).
pub const HAPTICS_INTENSITY_KEY: &str = "haptics.intensity";

/// The settings in force. See the [module docs](self).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// The accessibility bearing ring ([`BEARING_RING_KEY`]); off by default.
    pub bearing_ring: bool,
    /// Strength of CRT static bursts, `[0, 1]` ([`STATIC_KEY`]); 1 by default.
    pub crt_static: f32,
    /// Gamepad rumble on ([`HAPTICS_KEY`]); on by default.
    pub haptics: bool,
    /// Gamepad rumble strength, `[0, 1]` ([`HAPTICS_INTENSITY_KEY`]); 1 by default.
    pub haptics_intensity: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bearing_ring: false,
            crt_static: 1.0,
            haptics: true,
            haptics_intensity: 1.0,
        }
    }
}

impl Settings {
    /// Apply one `SetSetting`. Returns whether `key` is a known setting and
    /// `value` usable for it (else nothing changes).
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> bool {
        let slot = match key {
            BEARING_RING_KEY => return set_bool(&mut self.bearing_ring, value),
            HAPTICS_KEY => return set_bool(&mut self.haptics, value),
            STATIC_KEY => &mut self.crt_static,
            HAPTICS_INTENSITY_KEY => &mut self.haptics_intensity,
            _ => return false,
        };
        match setting_unit(value) {
            Some(v) => {
                *slot = v;
                true
            }
            None => false,
        }
    }

    /// Every setting with its value and range, as screens list them
    /// ([`UiScreen::settings`](pinger_agent_protocol::UiScreen::settings)).
    pub fn describe(&self) -> Vec<UiSetting> {
        let toggle = |key: &str, label: &str, on: bool| UiSetting {
            key: key.into(),
            label: label.into(),
            value: SettingValue::Bool(on),
            range: SettingRange::Toggle,
        };
        let unit = |key: &str, label: &str, v: f32| UiSetting {
            key: key.into(),
            label: label.into(),
            // Three decimals: an f32 setting reads as the number that was set.
            value: SettingValue::Number((f64::from(v) * 1000.0).round() / 1000.0),
            range: SettingRange::Number {
                min: 0.0,
                max: 1.0,
                step: UNIT_STEP,
            },
        };
        vec![
            toggle(BEARING_RING_KEY, "BEARING RING", self.bearing_ring),
            unit(STATIC_KEY, "CRT STATIC", self.crt_static),
            toggle(HAPTICS_KEY, "RUMBLE", self.haptics),
            unit(
                HAPTICS_INTENSITY_KEY,
                "RUMBLE STRENGTH",
                self.haptics_intensity,
            ),
        ]
    }

    /// The value of on/off setting `key`, if it is one.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match key {
            BEARING_RING_KEY => Some(self.bearing_ring),
            HAPTICS_KEY => Some(self.haptics),
            _ => None,
        }
    }

    /// The rumble strength in force: 0 when rumble is off.
    pub fn rumble_scale(&self) -> f32 {
        if self.haptics {
            self.haptics_intensity.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// The step the settings screen offers for `[0, 1]` settings.
pub const UNIT_STEP: f64 = 0.1;

fn set_bool(slot: &mut bool, value: &SettingValue) -> bool {
    match setting_bool(value) {
        Some(on) => {
            *slot = on;
            true
        }
        None => false,
    }
}

/// A `[0, 1]` value: a finite number (clamped), or `on` / `true` (1) and
/// `off` / `false` (0), as a bool or text.
pub fn setting_unit(value: &SettingValue) -> Option<f32> {
    match value {
        SettingValue::Number(n) if n.is_finite() => Some(n.clamp(0.0, 1.0) as f32),
        SettingValue::Number(_) => None,
        other => setting_bool(other).map(|on| if on { 1.0 } else { 0.0 }),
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
        assert_eq!(listed.len(), 4);
        assert_eq!(listed[0].key, BEARING_RING_KEY);
        assert_eq!(listed[0].value, SettingValue::Bool(true));
        assert_eq!(listed[0].range, SettingRange::Toggle);
    }

    #[test]
    fn static_and_haptics_settings_default_on_and_clamp() {
        let mut s = Settings::default();
        assert_eq!(
            (s.crt_static, s.haptics, s.haptics_intensity),
            (1.0, true, 1.0)
        );
        assert_eq!(s.rumble_scale(), 1.0);
        assert!(s.apply(STATIC_KEY, &SettingValue::Number(0.4)));
        assert_eq!(s.crt_static, 0.4);
        assert!(s.apply(STATIC_KEY, &SettingValue::Number(7.0)));
        assert_eq!(s.crt_static, 1.0, "clamped");
        assert!(s.apply(STATIC_KEY, &SettingValue::Text("off".into())));
        assert_eq!(s.crt_static, 0.0);
        assert!(!s.apply(STATIC_KEY, &SettingValue::Number(f64::NAN)));
        assert_eq!(s.crt_static, 0.0);
        assert!(s.apply(HAPTICS_INTENSITY_KEY, &SettingValue::Number(0.5)));
        assert_eq!(s.rumble_scale(), 0.5);
        assert!(s.apply(HAPTICS_KEY, &SettingValue::Bool(false)));
        assert_eq!(s.get_bool(HAPTICS_KEY), Some(false));
        assert_eq!(s.rumble_scale(), 0.0, "off is off whatever the strength");
        let listed = s.describe();
        let keys: Vec<&str> = listed.iter().map(|l| l.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                BEARING_RING_KEY,
                STATIC_KEY,
                HAPTICS_KEY,
                HAPTICS_INTENSITY_KEY
            ]
        );
        assert_eq!(listed[1].value, SettingValue::Number(0.0));
        assert_eq!(listed[3].value, SettingValue::Number(0.5));
        assert!(matches!(listed[3].range, SettingRange::Number { max, .. } if max == 1.0));
    }
}

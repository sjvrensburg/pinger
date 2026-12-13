//! Player settings (P5-06, P6-04): presentation and accessibility switches
//! the player changes in play, through the command stream like everything
//! else (ADR 0008 R1).
//!
//! A setting changes through `UiCommand::SetSetting { key, value }`:
//! * on a game screen, in [`CurrentCommands`], applied in `FixedUpdate`
//!   ([`SettingsSystems::Apply`]) on the tick that latches it, so a human
//!   (a key in `input.rs`), an agent (`act` with `ui`) and a replay change
//!   it on the same tick, and a recording shows what the pilot switched on;
//! * on a menu over the game (`settings`, `controls`: [`crate::flow::menu`]),
//!   at once, while the clock is held; the change is then latched with the
//!   first tick after the menu closes, so it is recorded too.
//!
//! | Key | Value | Default | What |
//! |---|---|---|---|
//! | [`BEARING_RING_KEY`] (`access.bearing_ring`) | bool | off | the accessibility bearing ring ([`crate::perception::bearing`], P5-06) |
//! | [`MASTER_VOLUME_KEY`] (`audio.master`) | dB −60…+6 | 0 | the master bus (−60 mutes; [`crate::audio::settings`], Q89) |
//! | [`HULL_VOLUME_KEY`] (`audio.hull`) | dB −60…+6 | 0 | the hull bus |
//! | [`HYDROPHONE_VOLUME_KEY`] (`audio.hydrophone`) | dB −60…+6 | 0 | the hydrophone bus |
//! | [`CRT_EFFECTS_KEY`] (`video.crt_effects`) | number 0–1 | 1 | the CRT's curvature, scanlines, vignette, glow and noise floor, scaled down from the shipped look |
//! | [`FLICKER_KEY`] (`video.flicker`) | number 0–1 | 1 | the CRT's brightness flicker, scaled down from the shipped 3 % (photosensitivity, review B6) |
//! | [`STATIC_KEY`] (`video.static`) | number 0–1 | 1 | the CRT static bursts of a thermocline crossing ([`crate::crt::static_burst`], P5-04) and of the death sequence |
//! | [`HAPTICS_KEY`] (`haptics.enabled`) | bool | on | gamepad rumble ([`crate::haptics`], P5-07) |
//! | [`HAPTICS_INTENSITY_KEY`] (`haptics.intensity`) | number 0–1 | 1 | gamepad rumble strength |
//! | [`INVERT_THROTTLE_KEY`] (`input.invert_throttle`) | bool | off | the gamepad's throttle stick inverted |
//! | [`INVERT_YAW_KEY`] (`input.invert_yaw`) | bool | off | the gamepad's yaw stick inverted |
//! | `bind.<action>` | key names | `docs/controls.md` | the dive's keys ([`bindings`]) |
//!
//! **Photosensitivity (review B6):** the video settings only ever *reduce*
//! effects. Their range is `[0, 1]` and 1 is the shipped look, so no
//! setting can raise flicker, static or any CRT effect above it
//! ([`crate::crt::tuning::CrtTuning::for_player`]).
//!
//! On/off values: a bool, or a number (0 = off, anything else on), or the text
//! `on` / `off` / `true` / `false`. Numbers: a number, clamped to the range;
//! `on` / `true` mean 1 and `off` / `false` 0 (for `[0, 1]` settings).
//! Unknown keys and unusable values are ignored (logged at debug level).
//!
//! Settings are presentation, not gameplay: no rule reads them, so they add
//! nothing to the determinism checksum. The windowed game keeps them per
//! user ([`store`]); headless runs and agents start from the defaults (or
//! `--settings FILE`). Every screen lists them with their values and ranges
//! ([`Settings::describe`], P6-01).

pub mod bindings;
pub mod store;

use bevy::prelude::*;
use pinger_agent_protocol::{SettingRange, SettingValue, UiCommand, UiSetting};
use serde::{Deserialize, Serialize};

pub use bindings::{BIND_ACTIONS, BIND_PREFIX, BindError, KeyBindings};

use crate::audio::settings::{AudioSettings, MAX_DB, MUTE_DB};
use crate::command::CurrentCommands;

/// The key of the accessibility bearing ring (P5-06).
pub const BEARING_RING_KEY: &str = "access.bearing_ring";
/// The key of the master volume, dB (P5-01, Q89).
pub const MASTER_VOLUME_KEY: &str = "audio.master";
/// The key of the hull bus volume, dB.
pub const HULL_VOLUME_KEY: &str = "audio.hull";
/// The key of the hydrophone bus volume, dB.
pub const HYDROPHONE_VOLUME_KEY: &str = "audio.hydrophone";
/// The key of the CRT effects strength (P6-04).
pub const CRT_EFFECTS_KEY: &str = "video.crt_effects";
/// The key of the CRT flicker strength (P6-04, review B6).
pub const FLICKER_KEY: &str = "video.flicker";
/// The key of the CRT static strength (P5-04).
pub const STATIC_KEY: &str = "video.static";
/// The key of the gamepad rumble switch (P5-07).
pub const HAPTICS_KEY: &str = "haptics.enabled";
/// The key of the gamepad rumble strength (P5-07).
pub const HAPTICS_INTENSITY_KEY: &str = "haptics.intensity";
/// The key of the inverted throttle stick (P6-04).
pub const INVERT_THROTTLE_KEY: &str = "input.invert_throttle";
/// The key of the inverted yaw stick (P6-04).
pub const INVERT_YAW_KEY: &str = "input.invert_yaw";

/// The step the settings screen offers for volumes, dB.
pub const VOLUME_STEP_DB: f64 = 3.0;

/// The settings in force. See the [module docs](self).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Bus volumes in dB ([`MASTER_VOLUME_KEY`] and the other `audio.*`).
    pub audio: AudioSettings,
    /// The accessibility bearing ring ([`BEARING_RING_KEY`]); off by default.
    pub bearing_ring: bool,
    /// Strength of the CRT effects, `[0, 1]` ([`CRT_EFFECTS_KEY`]); 1 (the
    /// shipped look) by default.
    pub crt_effects: f32,
    /// Strength of the CRT flicker, `[0, 1]` ([`FLICKER_KEY`]); 1 (the
    /// shipped 3 %) by default.
    pub flicker: f32,
    /// Strength of CRT static bursts, `[0, 1]` ([`STATIC_KEY`]); 1 by default.
    pub crt_static: f32,
    /// Gamepad rumble on ([`HAPTICS_KEY`]); on by default.
    pub haptics: bool,
    /// Gamepad rumble strength, `[0, 1]` ([`HAPTICS_INTENSITY_KEY`]); 1 by default.
    pub haptics_intensity: f32,
    /// The throttle stick inverted ([`INVERT_THROTTLE_KEY`]); off by default.
    pub invert_throttle: bool,
    /// The yaw stick inverted ([`INVERT_YAW_KEY`]); off by default.
    pub invert_yaw: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            audio: AudioSettings::default(),
            bearing_ring: false,
            crt_effects: 1.0,
            flicker: 1.0,
            crt_static: 1.0,
            haptics: true,
            haptics_intensity: 1.0,
            invert_throttle: false,
            invert_yaw: false,
        }
    }
}

impl Settings {
    /// Apply one `SetSetting`. Returns whether `key` is a known setting and
    /// `value` usable for it (else nothing changes). Bindings (`bind.*`)
    /// are [`KeyBindings::apply`]'s.
    pub fn apply(&mut self, key: &str, value: &SettingValue) -> bool {
        if key.starts_with("audio.") {
            return matches!(self.audio.set(key, value), Ok(true));
        }
        let slot = match key {
            BEARING_RING_KEY => return set_bool(&mut self.bearing_ring, value),
            HAPTICS_KEY => return set_bool(&mut self.haptics, value),
            INVERT_THROTTLE_KEY => return set_bool(&mut self.invert_throttle, value),
            INVERT_YAW_KEY => return set_bool(&mut self.invert_yaw, value),
            CRT_EFFECTS_KEY => &mut self.crt_effects,
            FLICKER_KEY => &mut self.flicker,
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
            value: SettingValue::Number(three_decimals(v)),
            range: SettingRange::Number {
                min: 0.0,
                max: 1.0,
                step: UNIT_STEP,
            },
        };
        let volume = |key: &str, label: &str, db: f32| UiSetting {
            key: key.into(),
            label: label.into(),
            value: SettingValue::Number(three_decimals(db)),
            range: SettingRange::Number {
                min: f64::from(MUTE_DB),
                max: f64::from(MAX_DB),
                step: VOLUME_STEP_DB,
            },
        };
        vec![
            toggle(BEARING_RING_KEY, "BEARING RING", self.bearing_ring),
            volume(MASTER_VOLUME_KEY, "MASTER VOLUME", self.audio.master_db),
            volume(HULL_VOLUME_KEY, "HULL VOLUME", self.audio.hull_db),
            volume(
                HYDROPHONE_VOLUME_KEY,
                "HYDROPHONE VOLUME",
                self.audio.hydrophone_db,
            ),
            unit(CRT_EFFECTS_KEY, "CRT EFFECTS", self.crt_effects),
            unit(FLICKER_KEY, "CRT FLICKER", self.flicker),
            unit(STATIC_KEY, "CRT STATIC", self.crt_static),
            toggle(HAPTICS_KEY, "RUMBLE", self.haptics),
            unit(
                HAPTICS_INTENSITY_KEY,
                "RUMBLE STRENGTH",
                self.haptics_intensity,
            ),
            toggle(
                INVERT_THROTTLE_KEY,
                "INVERT THROTTLE STICK",
                self.invert_throttle,
            ),
            toggle(INVERT_YAW_KEY, "INVERT TURN STICK", self.invert_yaw),
        ]
    }

    /// The value of on/off setting `key`, if it is one.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match key {
            BEARING_RING_KEY => Some(self.bearing_ring),
            HAPTICS_KEY => Some(self.haptics),
            INVERT_THROTTLE_KEY => Some(self.invert_throttle),
            INVERT_YAW_KEY => Some(self.invert_yaw),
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

    /// These settings with every value in its range (a hand-edited
    /// settings file): numbers clamped, non-numbers back to the defaults.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let unit = |v: f32, d: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { d };
        let db = |v: f32, d: f32| {
            if v.is_finite() {
                v.clamp(MUTE_DB, MAX_DB)
            } else {
                d
            }
        };
        Self {
            audio: AudioSettings {
                master_db: db(self.audio.master_db, d.audio.master_db),
                hull_db: db(self.audio.hull_db, d.audio.hull_db),
                hydrophone_db: db(self.audio.hydrophone_db, d.audio.hydrophone_db),
            },
            crt_effects: unit(self.crt_effects, d.crt_effects),
            flicker: unit(self.flicker, d.flicker),
            crt_static: unit(self.crt_static, d.crt_static),
            haptics_intensity: unit(self.haptics_intensity, d.haptics_intensity),
            ..self
        }
    }

    /// `SetSetting`s that turn the defaults into these settings (the
    /// changed ones only), in [`describe`](Self::describe) order.
    pub fn commands_from_defaults(&self) -> Vec<UiCommand> {
        let now = self.describe();
        Self::default()
            .describe()
            .into_iter()
            .zip(now)
            .filter(|(d, n)| d.value != n.value)
            .map(|(_, n)| UiCommand::SetSetting {
                key: n.key,
                value: n.value,
            })
            .collect()
    }
}

fn three_decimals(v: f32) -> f64 {
    // Three decimals: an f32 setting reads as the number that was set.
    (f64::from(v) * 1000.0).round() / 1000.0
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

/// Why a `SetSetting` was not applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SetSettingError {
    /// A binding refused ([`BindError`]).
    #[error("{0}")]
    Binding(#[from] BindError),
    /// No such setting, or a value it cannot take.
    #[error("{key} CANNOT BE SET TO {value}")]
    Refused {
        /// The key.
        key: String,
        /// The value, as given.
        value: String,
    },
}

/// Apply one `SetSetting` to the settings or the bindings (only touching
/// the one that changes, so change detection sees real changes only).
pub fn apply_one(
    settings: &mut impl std::ops::DerefMut<Target = Settings>,
    bindings: &mut impl std::ops::DerefMut<Target = KeyBindings>,
    key: &str,
    value: &SettingValue,
) -> Result<(), SetSettingError> {
    if key.starts_with(BIND_PREFIX) {
        let mut next = (**bindings).clone();
        next.apply(key, value)?;
        if next != **bindings {
            **bindings = next;
        }
        return Ok(());
    }
    let mut next = **settings;
    if !next.apply(key, value) {
        return Err(SetSettingError::Refused {
            key: key.to_ascii_uppercase(),
            value: match value {
                SettingValue::Bool(b) => b.to_string(),
                SettingValue::Number(n) => n.to_string(),
                SettingValue::Text(t) => t.clone(),
            },
        });
    }
    if next != **settings {
        **settings = next;
    }
    Ok(())
}

/// Settings systems in `FixedUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SettingsSystems {
    /// [`apply_settings`]: this tick's `SetSetting`s.
    Apply,
}

/// Registers [`Settings`] and [`KeyBindings`] (the defaults, unless the
/// app already has them: [`store::install`]). Part of
/// [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Settings>()
            .init_resource::<KeyBindings>()
            .add_systems(FixedUpdate, apply_settings.in_set(SettingsSystems::Apply))
            .add_systems(Last, store::save_on_change);
    }
}

/// `FixedUpdate`: apply this tick's `UiCommand::SetSetting`s, in order
/// (`CurrentCommands` is latched in `FixedPreUpdate`, so it is this tick's).
pub fn apply_settings(
    cmds: Res<CurrentCommands>,
    mut settings: ResMut<Settings>,
    mut bindings: ResMut<KeyBindings>,
) {
    for cmd in &cmds.ui {
        let UiCommand::SetSetting { key, value } = cmd else {
            continue;
        };
        if let Err(err) = apply_one(&mut settings, &mut bindings, key, value) {
            debug!("settings: ignored {key} = {value:?}: {err}");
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
        assert!(!s.apply("video.brightness", &SettingValue::Number(0.5)));
        assert!(!s.apply("audio.music", &SettingValue::Number(0.5)));
        assert!(s.bearing_ring);
        assert_eq!(s.get_bool("audio.master"), None);
        let listed = s.describe();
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
    }

    #[test]
    fn every_setting_is_listed_with_its_range_and_takes_its_values() {
        let mut s = Settings::default();
        let keys: Vec<String> = s.describe().into_iter().map(|l| l.key).collect();
        assert_eq!(
            keys,
            [
                BEARING_RING_KEY,
                MASTER_VOLUME_KEY,
                HULL_VOLUME_KEY,
                HYDROPHONE_VOLUME_KEY,
                CRT_EFFECTS_KEY,
                FLICKER_KEY,
                STATIC_KEY,
                HAPTICS_KEY,
                HAPTICS_INTENSITY_KEY,
                INVERT_THROTTLE_KEY,
                INVERT_YAW_KEY,
            ]
        );
        // Each takes a value in its range, and the listing shows it.
        for l in Settings::default().describe() {
            let v = match l.range {
                SettingRange::Toggle => SettingValue::Bool(true),
                SettingRange::Number { min, .. } => SettingValue::Number(min),
                other => panic!("{}: unexpected range {other:?}", l.key),
            };
            assert!(s.apply(&l.key, &v), "{}", l.key);
            let shown = s.describe().into_iter().find(|x| x.key == l.key);
            assert_eq!(shown.map(|x| x.value), Some(v), "{}", l.key);
        }
        assert_eq!(s.audio.master_db, MUTE_DB);
        assert_eq!((s.invert_throttle, s.invert_yaw), (true, true));
        assert_eq!((s.crt_effects, s.flicker), (0.0, 0.0));
        // Volumes clamp to −60…+6 dB.
        assert!(s.apply(HULL_VOLUME_KEY, &SettingValue::Number(40.0)));
        assert_eq!(s.audio.hull_db, MAX_DB);
        assert!(!s.apply(HULL_VOLUME_KEY, &SettingValue::Text("loud".into())));
        // Flicker and effects cannot go above the shipped look.
        assert!(s.apply(FLICKER_KEY, &SettingValue::Number(5.0)));
        assert!(s.apply(CRT_EFFECTS_KEY, &SettingValue::Text("on".into())));
        assert_eq!((s.flicker, s.crt_effects), (1.0, 1.0));
    }

    #[test]
    fn sanitizing_clamps_and_commands_rebuild_the_settings() {
        let wild = Settings {
            flicker: 9.0,
            crt_effects: f32::NAN,
            audio: AudioSettings {
                master_db: -500.0,
                ..AudioSettings::default()
            },
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(wild.flicker, 1.0);
        assert_eq!(wild.crt_effects, 1.0);
        assert_eq!(wild.audio.master_db, MUTE_DB);

        let mine = Settings {
            bearing_ring: true,
            flicker: 0.3,
            audio: AudioSettings {
                hull_db: -12.0,
                ..AudioSettings::default()
            },
            ..Settings::default()
        };
        let cmds = mine.commands_from_defaults();
        assert_eq!(cmds.len(), 3, "{cmds:?}");
        let mut s = Settings::default();
        for c in &cmds {
            let UiCommand::SetSetting { key, value } = c else {
                panic!("{c:?}")
            };
            assert!(s.apply(key, value));
        }
        assert_eq!(s.describe(), mine.describe());
        assert!(Settings::default().commands_from_defaults().is_empty());
    }
}

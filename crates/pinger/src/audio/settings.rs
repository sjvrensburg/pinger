//! Audio volume settings (P5-01, open question Q89).
//!
//! Volumes are **player settings, not tunables**: they never enter
//! [`TunablesInForce`](crate::tuning::TunablesInForce), replays or the
//! determinism checksum, so a replay recorded headless verifies the same in
//! a windowed viewer at any volume. They are read once at startup from
//! `assets/settings/audio.ron` (missing: defaults; malformed: a warning and
//! defaults) and changed at run time by `UiCommand::SetSetting` with these
//! keys and a number in dB (loudness in dB, AGENTS.md):
//!
//! | Key | Field | Default |
//! |---|---|---|
//! | `audio.master` | [`AudioSettings::master_db`] | 0 dB |
//! | `audio.hull` | [`AudioSettings::hull_db`] | 0 dB |
//! | `audio.hydrophone` | [`AudioSettings::hydrophone_db`] | 0 dB |
//! | `audio.music` | [`AudioSettings::music_db`] | 0 dB |
//!
//! Values are clamped to [`MUTE_DB`]`..=`[`MAX_DB`]; at [`MUTE_DB`] the bus is
//! silent. They are part of the player [`Settings`](crate::settings::Settings)
//! (P6-04: listed on the settings screen, saved per user,
//! [`crate::settings::store`]), which [`follow_player_settings`] copies
//! here; `audio.ron` gives the volumes when the player has no settings file.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy_seedling::prelude::Volume;
use pinger_agent_protocol::{SettingValue, UiCommand};
use serde::{Deserialize, Serialize};

use crate::command::CurrentCommands;

/// At or below this a bus is muted.
pub const MUTE_DB: f32 = -60.0;
/// The loudest a bus may be set (a little headroom over unity).
pub const MAX_DB: f32 = 6.0;

/// Bus volumes in dB (0 = unity).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// The master bus (everything).
    pub master_db: f32,
    /// The hull bus (the sub's own machinery, dry).
    pub hull_db: f32,
    /// The hydrophone bus (the world outside).
    pub hydrophone_db: f32,
    /// The music bus (title and briefing, Q345).
    pub music_db: f32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            master_db: 0.0,
            hull_db: 0.0,
            hydrophone_db: 0.0,
            music_db: 0.0,
        }
    }
}

/// Why a setting was not applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingError {
    /// Not an `audio.*` key this module knows.
    #[error("unknown audio setting {0:?}")]
    UnknownKey(String),
    /// Not a finite number.
    #[error("audio setting {0:?} needs a number in dB")]
    NotANumber(String),
}

impl AudioSettings {
    /// File the settings are read from: `<asset root>/assets/settings/audio.ron`.
    pub fn default_path() -> PathBuf {
        crate::files::base_path()
            .join("assets")
            .join("settings")
            .join("audio.ron")
    }

    /// Read `path`; missing or malformed files give the defaults (logged).
    pub fn load(path: &Path) -> Self {
        match crate::files::read_to_string(path) {
            Ok(text) => match Self::parse(&text) {
                Ok(s) => s,
                Err(err) => {
                    warn!("audio settings: {}: {err}; using defaults", path.display());
                    Self::default()
                }
            },
            Err(err) => {
                info!(
                    "audio settings: {} not read ({err}); using defaults",
                    path.display()
                );
                Self::default()
            }
        }
    }

    /// Parse RON text; values are clamped like [`Self::set`].
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        let mut s = Self::default();
        for (key, db) in [
            ("audio.master", raw.master_db),
            ("audio.hull", raw.hull_db),
            ("audio.hydrophone", raw.hydrophone_db),
            ("audio.music", raw.music_db),
        ] {
            s.set(key, &SettingValue::Number(db as f64))
                .map_err(|e| e.to_string())?;
        }
        Ok(s)
    }

    /// Apply one `SetSetting`. Keys outside `audio.` are not this module's
    /// and return `Ok(false)`; a changed or re-set audio key returns `Ok(true)`.
    pub fn set(&mut self, key: &str, value: &SettingValue) -> Result<bool, SettingError> {
        if !key.starts_with("audio.") {
            return Ok(false);
        }
        let slot = match key {
            "audio.master" => &mut self.master_db,
            "audio.hull" => &mut self.hull_db,
            "audio.hydrophone" => &mut self.hydrophone_db,
            "audio.music" => &mut self.music_db,
            _ => return Err(SettingError::UnknownKey(key.to_string())),
        };
        let db = match value {
            SettingValue::Number(n) if n.is_finite() => *n as f32,
            _ => return Err(SettingError::NotANumber(key.to_string())),
        };
        *slot = db.clamp(MUTE_DB, MAX_DB);
        Ok(true)
    }
}

/// A bus gain for `db`: silent at or below [`MUTE_DB`].
pub fn bus_volume(db: f32) -> Volume {
    if db <= MUTE_DB {
        Volume::SILENT
    } else {
        Volume::Decibels(db.min(MAX_DB))
    }
}

/// `FixedUpdate`: apply this tick's `SetSetting { key: "audio.*" }`
/// commands. Presentation only: the rules never read [`AudioSettings`].
pub(crate) fn apply_setting_commands(
    current: Option<Res<CurrentCommands>>,
    settings: Option<ResMut<AudioSettings>>,
) {
    let (Some(current), Some(mut settings)) = (current, settings) else {
        return;
    };
    for cmd in &current.ui {
        let UiCommand::SetSetting { key, value } = cmd else {
            continue;
        };
        let mut next = *settings;
        match next.set(key, value) {
            Ok(true) => {
                // Only touch the resource on a real change (change detection
                // drives the bus volumes).
                if next != *settings {
                    *settings = next;
                }
            }
            Ok(false) => {}
            Err(err) => warn!("{err}"),
        }
    }
}

/// `Update`: the volumes follow the player [`Settings`](crate::settings::Settings)
/// (`audio.*`, which a menu changes at once while the clock is held,
/// P6-04). The first value seen is the one the plugin started with
/// (the settings file's, [`crate::settings::store::install`]); after that
/// every change is copied.
pub(crate) fn follow_player_settings(
    player: Option<Res<crate::settings::Settings>>,
    mut volumes: ResMut<AudioSettings>,
    mut seen: Local<Option<AudioSettings>>,
) {
    let Some(player) = player else {
        return;
    };
    let now = player.audio;
    match *seen {
        Some(prev) if prev == now => {}
        Some(_) => {
            *seen = Some(now);
            if *volumes != now {
                *volumes = now;
            }
        }
        None => *seen = Some(now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_set_their_bus_and_clamp() {
        let mut s = AudioSettings::default();
        assert_eq!(s.set("audio.hull", &SettingValue::Number(-12.0)), Ok(true));
        assert_eq!(s.hull_db, -12.0);
        assert_eq!(
            s.set("audio.hydrophone", &SettingValue::Number(40.0)),
            Ok(true)
        );
        assert_eq!(s.hydrophone_db, MAX_DB);
        assert_eq!(
            s.set("audio.master", &SettingValue::Number(-500.0)),
            Ok(true)
        );
        assert_eq!(s.master_db, MUTE_DB);
    }

    #[test]
    fn other_keys_and_bad_values_are_rejected_without_change() {
        let mut s = AudioSettings::default();
        assert_eq!(
            s.set("video.flicker", &SettingValue::Bool(false)),
            Ok(false)
        );
        assert!(matches!(
            s.set("audio.radio", &SettingValue::Number(0.0)),
            Err(SettingError::UnknownKey(_))
        ));
        assert!(matches!(
            s.set("audio.hull", &SettingValue::Text("loud".into())),
            Err(SettingError::NotANumber(_))
        ));
        assert!(matches!(
            s.set("audio.hull", &SettingValue::Number(f64::NAN)),
            Err(SettingError::NotANumber(_))
        ));
        assert_eq!(s, AudioSettings::default());
    }

    #[test]
    fn muted_buses_are_silent() {
        assert_eq!(bus_volume(MUTE_DB), Volume::SILENT);
        assert_eq!(bus_volume(-6.0), Volume::Decibels(-6.0));
        assert_eq!(bus_volume(99.0), Volume::Decibels(MAX_DB));
    }

    #[test]
    fn shipped_settings_file_parses_to_the_defaults() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/settings/audio.ron");
        let text = std::fs::read_to_string(&path).expect("assets/settings/audio.ron");
        assert_eq!(AudioSettings::parse(&text), Ok(AudioSettings::default()));
    }

    #[test]
    fn parse_clamps_and_fills_missing_fields() {
        let s = AudioSettings::parse("(hull_db: -90.0)").expect("parses");
        assert_eq!(s.hull_db, MUTE_DB);
        assert_eq!(s.master_db, 0.0);
        assert!(AudioSettings::parse("(hull_db: \"x\")").is_err());
    }
}

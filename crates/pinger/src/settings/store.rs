//! The settings file (P6-04): [`Settings`] and [`KeyBindings`] as RON in
//! the platform's config directory.
//!
//! | Platform | File |
//! |---|---|
//! | Linux, BSD | `$XDG_CONFIG_HOME/pinger/settings.ron` (else `~/.config/pinger/settings.ron`) |
//! | macOS | `~/Library/Application Support/pinger/settings.ron` |
//! | Windows | `%APPDATA%\pinger\settings.ron` |
//! | A browser (Q329) | the page's `localStorage`, key `pinger/settings.ron` |
//!
//! (Resolved from the environment here, without a crate: the `directories`
//! family pulls in an MPL-2.0 dependency, open question Q153.)
//!
//! **Who reads and writes it** ([`install`]):
//! * the windowed game (not the replay viewer): reads it at startup and
//!   rewrites it whenever a setting or binding changes;
//! * `--settings FILE` uses `FILE` instead (in the windowed game read and
//!   written; in headless runs read only);
//! * headless runs, agents, tests and replays never touch the user's file
//!   by default: they start from the defaults, so a run is the same on every
//!   machine (settings are presentation anyway and never reach the checksum).
//!
//! A missing file means the defaults (the volumes from
//! `assets/settings/audio.ron`, Q89); a file that does not parse is logged
//! and ignored (it is overwritten on the next change). Values out of range
//! are clamped, unknown or conflicting bindings fall back to their defaults.
//! Settings read from the file are also queued as `SetSetting`s for the
//! first tick, so a recording of the run shows them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::{KeyBindings, Settings};
use crate::cli::LaunchOptions;
use crate::command::PendingCommands;
use crate::runtime::RuntimeMode;

/// The file's format version.
pub const VERSION: u32 = 1;

/// The file name inside the config directory.
pub const FILE_NAME: &str = "settings.ron";

/// What the settings file holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSettings {
    /// [`VERSION`].
    pub version: u32,
    /// The settings.
    pub settings: Settings,
    /// Key names per dive action (`bindings::BIND_ACTIONS` ids).
    pub bindings: BTreeMap<String, Vec<String>>,
}

impl Default for SavedSettings {
    fn default() -> Self {
        Self::new(&Settings::default(), &KeyBindings::default())
    }
}

impl SavedSettings {
    /// The file for these settings.
    pub fn new(settings: &Settings, bindings: &KeyBindings) -> Self {
        Self {
            version: VERSION,
            settings: *settings,
            bindings: bindings.to_names(),
        }
    }

    /// Parse the file's text: the settings (clamped) and bindings (bad
    /// entries back to their defaults, listed in the warnings).
    pub fn parse(text: &str) -> Result<(Settings, KeyBindings, Vec<String>), String> {
        let saved: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        let (bindings, warnings) = KeyBindings::from_names(&saved.bindings);
        Ok((saved.settings.sanitized(), bindings, warnings))
    }

    /// The file's text.
    pub fn to_ron(&self) -> Result<String, String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())
    }
}

/// The user's config directory (see the [module docs](self)), if the
/// environment names one.
pub fn user_config_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "windows") {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        var("XDG_CONFIG_HOME")
            .filter(|p| p.is_absolute())
            .or_else(|| var("HOME").map(|h| h.join(".config")))
    }
}

/// `<config dir>/pinger/settings.ron`.
pub fn default_path() -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        // The page's `localStorage` (`crate::files`).
        return Some(Path::new(crate::files::USER_DIR).join(FILE_NAME));
    }
    user_config_dir().map(|d| d.join("pinger").join(FILE_NAME))
}

/// Read `path`: `Ok(None)` when it does not exist.
pub fn load(path: &Path) -> Result<Option<(Settings, KeyBindings, Vec<String>)>, String> {
    match crate::files::read_user(path) {
        Ok(text) => SavedSettings::parse(&text).map(Some),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

/// Write `settings` and `bindings` to `path` (through a temporary file in
/// the same directory, so a crash never leaves half a file).
pub fn save(path: &Path, settings: &Settings, bindings: &KeyBindings) -> Result<(), String> {
    let text = SavedSettings::new(settings, bindings).to_ron()?;
    crate::files::write_user(path, &text).map_err(|e| e.to_string())
}

/// Where this run keeps its settings: present only when it writes them.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct SettingsStore {
    /// The file.
    pub path: PathBuf,
}

/// The settings file of a run of `opts`, and whether the run writes it:
/// see the [module docs](self).
pub fn settings_file(opts: &LaunchOptions) -> Option<(PathBuf, bool)> {
    let writes = opts.mode == RuntimeMode::Windowed && opts.replay.is_none();
    match &opts.settings {
        Some(path) => Some((path.clone(), writes)),
        None if writes && opts.user_settings => default_path().map(|p| (p, true)),
        None => None,
    }
}

/// Load this run's settings into `app` (after its plugins are added): see
/// the [module docs](self).
pub fn install(app: &mut App, opts: &LaunchOptions) {
    let file = settings_file(opts);
    let loaded = file.as_ref().and_then(|(path, _)| read(path));
    let world = app.world_mut();
    if let Some((mut settings, bindings)) = loaded {
        // The bus volumes the audio plugin started with are replaced.
        if let Some(mut audio) = world.get_resource_mut::<crate::audio::AudioSettings>() {
            *audio = settings.audio;
        }
        settings = settings.sanitized();
        if let Some(mut pending) = world.get_resource_mut::<PendingCommands>() {
            for cmd in settings.commands_from_defaults() {
                pending.push_ui(cmd);
            }
        }
        world.insert_resource(settings);
        world.insert_resource(bindings);
    } else if let Some(audio) = world.get_resource::<crate::audio::AudioSettings>().copied() {
        // No file: the volumes the audio plugin read (`audio.ron`, Q89).
        if let Some(mut s) = world.get_resource_mut::<Settings>() {
            s.audio = audio;
        }
    }
    if let Some((path, true)) = file {
        world.insert_resource(SettingsStore { path });
    }
}

/// Read `path` for [`install`], logging what happened.
fn read(path: &Path) -> Option<(Settings, KeyBindings)> {
    match load(path) {
        Ok(Some((settings, bindings, warnings))) => {
            for w in warnings {
                warn!(
                    "settings: {}: binding {w}; using its default",
                    path.display()
                );
            }
            info!("settings: read {}", path.display());
            Some((settings, bindings))
        }
        Ok(None) => {
            info!("settings: no {} yet; using the defaults", path.display());
            None
        }
        Err(err) => {
            warn!("settings: {}: {err}; using the defaults", path.display());
            None
        }
    }
}

/// `Last`: rewrite the settings file when a setting or binding changed.
pub fn save_on_change(
    store: Option<Res<SettingsStore>>,
    settings: Res<Settings>,
    bindings: Res<KeyBindings>,
    mut last: Local<Option<(Settings, KeyBindings)>>,
) {
    let Some(store) = store else {
        return;
    };
    let now = (*settings, bindings.clone());
    match last.as_ref() {
        // The first frame: what was loaded; nothing to write.
        None => *last = Some(now),
        Some(prev) if *prev == now => {}
        Some(_) => {
            match save(&store.path, &settings, &bindings) {
                Ok(()) => debug!("settings: wrote {}", store.path.display()),
                Err(err) => warn!("settings: cannot write {}: {err}", store.path.display()),
            }
            *last = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioSettings;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pinger-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_file_round_trips_through_a_temp_dir() {
        let dir = tmp_dir("round-trip");
        let path = dir.join("nested").join(FILE_NAME);
        assert_eq!(load(&path), Ok(None), "missing: defaults");
        let settings = Settings {
            bearing_ring: true,
            flicker: 0.25,
            crt_static: 0.5,
            audio: AudioSettings {
                hydrophone_db: -9.0,
                ..AudioSettings::default()
            },
            ..Settings::default()
        };
        let mut bindings = KeyBindings::default();
        bindings
            .set(
                "ping_tick",
                &[super::super::bindings::key_code("KeyI").expect("a key")],
            )
            .expect("free key");
        save(&path, &settings, &bindings).expect("write");
        let (s, b, warnings) = load(&path).expect("read").expect("present");
        assert_eq!((s, b), (settings, bindings));
        assert!(warnings.is_empty());
        assert!(!path.with_extension("ron.tmp").exists());

        std::fs::write(&path, "not ron").expect("write");
        assert!(load(&path).is_err());
        // Partial and out-of-range files fill in and clamp.
        std::fs::write(&path, "(settings: (flicker: 4.0))").expect("write");
        let (s, b, _) = load(&path).expect("read").expect("present");
        assert_eq!(s.flicker, 1.0, "never above the shipped flicker");
        assert_eq!(b, KeyBindings::default());
        // A file from before Q330 still has the gamepad's settings.
        std::fs::write(
            &path,
            "(settings: (haptics: false, invert_yaw: true, flicker: 0.5))",
        )
        .expect("write");
        let (s, _, _) = load(&path).expect("read").expect("present");
        assert_eq!(s.flicker, 0.5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_windowed_game_uses_the_user_file_by_default() {
        let windowed = LaunchOptions {
            mode: RuntimeMode::Windowed,
            user_settings: true,
            ..Default::default()
        };
        assert_eq!(settings_file(&windowed), default_path().map(|p| (p, true)));
        // Not without `user_settings` (tests building windowed apps).
        let test_app = LaunchOptions {
            mode: RuntimeMode::Windowed,
            ..Default::default()
        };
        assert_eq!(settings_file(&test_app), None);
        let headless = LaunchOptions {
            mode: RuntimeMode::HeadlessCpu,
            user_settings: true,
            ..Default::default()
        };
        assert_eq!(settings_file(&headless), None);
        let viewer = LaunchOptions {
            replay: Some("x.pingrec".into()),
            ..windowed.clone()
        };
        assert_eq!(settings_file(&viewer), None);
        let explicit = LaunchOptions {
            settings: Some("my.ron".into()),
            ..headless
        };
        assert_eq!(
            settings_file(&explicit),
            Some((PathBuf::from("my.ron"), false)),
            "headless reads --settings, never writes"
        );
    }

    #[test]
    fn the_config_dir_is_absolute_when_known() {
        if let Some(p) = default_path() {
            assert!(p.ends_with(Path::new("pinger").join(FILE_NAME)), "{p:?}");
        }
    }
}

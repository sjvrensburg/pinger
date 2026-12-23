//! The campaign save (Q248): the [`CampaignSave`] as RON in the platform's
//! data directory.
//!
//! | Platform | File |
//! |---|---|
//! | Linux, BSD | `$XDG_DATA_HOME/pinger/campaign.ron` (else `~/.local/share/pinger/campaign.ron`) |
//! | macOS | `~/Library/Application Support/pinger/campaign.ron` |
//! | Windows | `%APPDATA%\pinger\campaign.ron` |
//! | A browser (Q329) | the page's `localStorage`, key `pinger/campaign.ron` |
//!
//! **Who reads and writes it** ([`install`]), as with the settings file
//! ([`crate::settings::store`]):
//! * the windowed game (not the replay viewer) reads it at startup and
//!   rewrites it whenever the campaign changes (a dive starts, a dive is
//!   counted, a new campaign begins);
//! * `--campaign-save FILE` uses `FILE` instead (windowed: read and
//!   written; headless: read only);
//! * headless runs, agents, tests and replays never touch the user's file
//!   by default.
//!
//! The save reaches the game as a command: [`install`] queues a
//! [`UiCommand::LoadCampaign`] for the first tick, so the campaign state is
//! still a function of the command log, and a recorded session that
//! continued a saved campaign replays.
//!
//! The file holds the campaign seed and the progress, not the sectors: they
//! are generated again from the seed and `procgen.ron`. After a change to
//! the generator the sectors still to come are other ones; the sectors
//! cleared stay cleared. A file that does not parse, or of a newer
//! [`VERSION`], is logged and ignored (and overwritten on the next change).

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use pinger_agent_protocol::{CampaignRun, CampaignSave, UiCommand};
use serde::{Deserialize, Serialize};

use super::Campaign;
use crate::cli::LaunchOptions;
use crate::command::PendingCommands;
use crate::runtime::RuntimeMode;

/// The file's format version.
pub const VERSION: u32 = 1;

/// The file name inside the data directory.
pub const FILE_NAME: &str = "campaign.ron";

/// What the save file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CampaignFile {
    /// [`VERSION`].
    pub version: u32,
    /// Campaigns begun so far.
    pub begun: u32,
    /// The campaign in progress (or the finished one).
    pub run: Option<CampaignRun>,
}

impl CampaignFile {
    /// The file for `save`.
    pub fn new(save: CampaignSave) -> Self {
        Self {
            version: VERSION,
            begun: save.begun,
            run: save.run,
        }
    }

    /// Parse the file's text.
    pub fn parse(text: &str) -> Result<CampaignSave, String> {
        let file: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if file.version > VERSION {
            return Err(format!(
                "version {} is newer than this game's ({VERSION})",
                file.version
            ));
        }
        Ok(CampaignSave {
            begun: file.begun,
            run: file.run,
        })
    }

    /// The file's text.
    pub fn to_ron(&self) -> Result<String, String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())
    }
}

/// The user's data directory (see the [module docs](self)), if the
/// environment names one.
pub fn user_data_dir() -> Option<PathBuf> {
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
        var("XDG_DATA_HOME")
            .filter(|p| p.is_absolute())
            .or_else(|| var("HOME").map(|h| h.join(".local").join("share")))
    }
}

/// `<data dir>/pinger/campaign.ron`.
pub fn default_path() -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        // The page's `localStorage` (`crate::files`).
        return Some(Path::new(crate::files::USER_DIR).join(FILE_NAME));
    }
    user_data_dir().map(|d| d.join("pinger").join(FILE_NAME))
}

/// Read `path`: `Ok(None)` when it does not exist.
pub fn load(path: &Path) -> Result<Option<CampaignSave>, String> {
    match crate::files::read_user(path) {
        Ok(text) => CampaignFile::parse(&text).map(Some),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

/// Write `save` to `path` (through a temporary file in the same directory,
/// so a crash never leaves half a file).
pub fn save(path: &Path, save: CampaignSave) -> Result<(), String> {
    let text = CampaignFile::new(save).to_ron()?;
    crate::files::write_user(path, &text).map_err(|e| e.to_string())
}

/// Where this run keeps its campaign: present only when it writes it.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct CampaignStore {
    /// The file.
    pub path: PathBuf,
}

/// The campaign file of a run of `opts`, and whether the run writes it:
/// see the [module docs](self).
pub fn campaign_file(opts: &LaunchOptions) -> Option<(PathBuf, bool)> {
    let writes = opts.mode == RuntimeMode::Windowed && opts.replay.is_none();
    match &opts.campaign_save {
        Some(path) => Some((path.clone(), writes)),
        None if writes && opts.user_settings => default_path().map(|p| (p, true)),
        None => None,
    }
}

/// Queue this run's saved campaign for the first tick and, where the run
/// writes the file, keep it up to date (after the app's plugins are added):
/// see the [module docs](self).
pub fn install(app: &mut App, opts: &LaunchOptions) {
    // A replay holds its own `LoadCampaign`.
    if opts.replay.is_some() {
        return;
    }
    let Some((path, writes)) = campaign_file(opts) else {
        return;
    };
    match load(&path) {
        Ok(Some(save)) => {
            info!("campaign: read {}", path.display());
            if let Some(mut pending) = app.world_mut().get_resource_mut::<PendingCommands>() {
                pending.push_ui(UiCommand::LoadCampaign { save });
            }
        }
        Ok(None) => info!("campaign: no {} yet", path.display()),
        Err(err) => warn!("campaign: {}: {err}; ignored", path.display()),
    }
    if writes {
        app.insert_resource(CampaignStore { path })
            .add_systems(Last, save_on_change);
    }
}

/// `Last`: rewrite the save when the campaign changed.
pub fn save_on_change(
    store: Res<CampaignStore>,
    campaign: Res<Campaign>,
    mut last: Local<Option<CampaignSave>>,
) {
    let now = campaign.save();
    match *last {
        // The first frame: nothing has happened yet; nothing to write.
        None => *last = Some(now),
        Some(prev) if prev == now => {}
        Some(_) => {
            match save(&store.path, now) {
                Ok(()) => debug!("campaign: wrote {}", store.path.display()),
                Err(err) => warn!("campaign: cannot write {}: {err}", store.path.display()),
            }
            *last = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pinger-campaign-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_file_round_trips_through_a_temp_dir() {
        let dir = tmp_dir("round-trip");
        let path = dir.join("nested").join(FILE_NAME);
        assert_eq!(load(&path), Ok(None), "missing: no campaign");
        let kept = CampaignSave {
            begun: 2,
            run: Some(CampaignRun {
                seed: 0xfeed_face_dead_beef,
                sector: 1,
                dives: 5,
                lost: 3,
                recorders: 4,
                bottle_used: true,
                over: true,
            }),
        };
        save(&path, kept).expect("write");
        assert_eq!(load(&path), Ok(Some(kept)));
        assert!(!path.with_extension("ron.tmp").exists());

        std::fs::write(&path, "not ron").expect("write");
        assert!(load(&path).is_err());
        // A partial file fills in; a newer one is refused.
        std::fs::write(&path, "(begun: 1)").expect("write");
        assert_eq!(
            load(&path),
            Ok(Some(CampaignSave {
                begun: 1,
                run: None
            }))
        );
        std::fs::write(&path, format!("(version: {})", VERSION + 1)).expect("write");
        assert!(load(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_windowed_game_uses_the_user_file_by_default() {
        let windowed = LaunchOptions {
            mode: RuntimeMode::Windowed,
            user_settings: true,
            ..Default::default()
        };
        assert_eq!(campaign_file(&windowed), default_path().map(|p| (p, true)));
        let test_app = LaunchOptions {
            mode: RuntimeMode::Windowed,
            ..Default::default()
        };
        assert_eq!(campaign_file(&test_app), None);
        let headless = LaunchOptions {
            mode: RuntimeMode::HeadlessCpu,
            user_settings: true,
            ..Default::default()
        };
        assert_eq!(campaign_file(&headless), None);
        // A named file: read everywhere, written by the windowed game only.
        let named = |mode| LaunchOptions {
            mode,
            campaign_save: Some("c.ron".into()),
            ..Default::default()
        };
        assert_eq!(
            campaign_file(&named(RuntimeMode::HeadlessCpu)),
            Some(("c.ron".into(), false))
        );
        assert_eq!(
            campaign_file(&named(RuntimeMode::Windowed)),
            Some(("c.ron".into(), true))
        );
    }
}

//! Opt-in recording of the windowed game (P6-05, open question Q170):
//! `pinger --record-dir DIR` writes the session's `.pingrec` into `DIR`.
//!
//! Off unless `--record-dir` is given: the windowed game records nothing by
//! default. With it, the whole session (every tick since start-up, so
//! every dive in it) is written to one file, `DIR/<UTC
//! time>-seed<N>-pid<P>-human.pingrec` (the wall-clock time is only in the
//! name), rewritten after every dive (when its report is taken) and once
//! more when the game closes; a session that never entered a dive writes
//! nothing. It is the same `.pingrec` agents write, so the same tools read
//! it (`--replay`, `--summary`). Local files only: nothing is uploaded.
//!
//! A tunable hot-reloaded during the session (a developer editing
//! `assets/tuning`) makes the recording diverge from that point: the
//! header keeps the values in force when it was written.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;

use crate::agent::transport::utc_stamp;
use crate::cli::LaunchOptions;
use crate::determinism::recording;
use crate::flow::DiveReport;
use crate::runtime::{RunSeed, RuntimeMode};
use crate::state::AppState;

/// Records the windowed game into a directory. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct HumanRecordingPlugin {
    /// Where the `.pingrec` goes.
    pub dir: PathBuf,
}

/// Where this session's recording is written, and whether there is
/// anything to write.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct HumanRecording {
    /// The file.
    pub path: PathBuf,
    /// A dive was entered this session.
    pub dived: bool,
    /// Times written so far.
    pub saves: u32,
}

/// Where the windowed game records the player's session: `--record-dir`
/// in the windowed game (not the replay viewer), else nowhere. Agent
/// sessions record through their own path ([`crate::agent::transport`]).
pub fn human_recording_dir(opts: &LaunchOptions) -> Option<&Path> {
    (opts.mode == RuntimeMode::Windowed && opts.replay.is_none() && opts.agent.is_none())
        .then_some(opts.record_dir.as_deref())
        .flatten()
}

/// The file name of a human session: `<UTC stamp>-seed<N>-pid<P>-human.pingrec`.
pub fn human_file_name(stamp: &str, seed: u64, pid: u32) -> String {
    format!("{stamp}-seed{seed}-pid{pid}-human.pingrec")
}

impl Plugin for HumanRecordingPlugin {
    fn build(&self, app: &mut App) {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let seed = app.world().get_resource::<RunSeed>().map_or(0, |s| s.0.0);
        let path = self
            .dir
            .join(human_file_name(&utc_stamp(secs), seed, std::process::id()));
        info!(
            "recording this session (opt-in, local only) to {}",
            path.display()
        );
        app.insert_resource(HumanRecording {
            path,
            dived: false,
            saves: 0,
        })
        .add_systems(OnEnter(AppState::Dive), mark_dived)
        .add_systems(
            Last,
            (
                save_after_dive.run_if(resource_added::<DiveReport>),
                save_on_exit,
            ),
        );
    }
}

fn mark_dived(mut rec: ResMut<HumanRecording>) {
    rec.dived = true;
}

/// `Last`, when a dive's report was taken: write the session so far.
fn save_after_dive(world: &mut World) {
    save(world);
}

/// `Last`, when the game is closing: write the session.
fn save_on_exit(world: &mut World) {
    let exiting = world
        .get_resource::<Messages<AppExit>>()
        .is_some_and(|m| !m.is_empty());
    if exiting {
        save(world);
    }
}

/// Write the session's recording, if a dive was entered.
pub fn save(world: &mut World) {
    let Some(rec) = world.get_resource::<HumanRecording>().cloned() else {
        return;
    };
    if !rec.dived {
        return;
    }
    match write(world, &rec.path) {
        Ok(()) => {
            info!("recorded the session to {}", rec.path.display());
            world.resource_mut::<HumanRecording>().saves += 1;
        }
        Err(err) => warn!("cannot record the session: {err}"),
    }
}

fn write(world: &World, path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    recording(world)
        .save(path)
        .map_err(|e| format!("{}: {e}", path.display()))
}

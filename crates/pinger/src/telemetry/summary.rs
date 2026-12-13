//! `pinger --headless cpu|gpu --replay FILE --summary OUT.json` (P6-05):
//! re-run a recording with the [`TelemetryPlugin`] and write its
//! [`TelemetrySummary`].
//!
//! The recording is played like `--replay` does (the header's seed,
//! tunables and commands), on the wave backend it was recorded on when this
//! mode can run it. Its checksums are compared where they are comparable
//! (the same wave backend: open question Q130's rule, CPU fields are hashed,
//! GPU ones are not); a windowed or `headless-gpu` recording summarised on
//! `--headless cpu` is not compared (`replay.comparable: false`): the rules
//! never read the wave field (Q30), so the true track is the same. A
//! comparable recording that diverges still gets its summary, but the exit
//! code is 1.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use pinger_agent_protocol::PingRec;
use pinger_agent_protocol::telemetry::{
    RecordingInfo, ReplayCheck, TELEMETRY_FORMAT, TELEMETRY_VERSION, TelemetryConfig,
    TelemetrySummary,
};

use super::{TelemetryLog, TelemetryPlugin};
use crate::cli::LaunchOptions;
use crate::determinism::{WorldChecksum, install_replay};
use crate::runtime::{HeadlessRunner, RuntimeMode, build_app};
use crate::viewer::recorded_wave_backend;
use crate::wave::WaveBackend;
use crate::wave::backend::run_label;

/// The telemetry settings file in a tuning directory.
pub const TELEMETRY_FILE: &str = "telemetry.ron";

/// `telemetry.ron` in `dir` (`--tunables`, else `assets/tuning`), or the
/// defaults if there is none.
pub fn load_config(dir: Option<&Path>) -> Result<TelemetryConfig, String> {
    let dir = dir.map_or_else(crate::tuning::TuningDir::default_dir, |d| {
        std::env::current_dir()
            .map(|cwd| cwd.join(d))
            .unwrap_or_else(|_| d.to_path_buf())
    });
    let path = dir.join(TELEMETRY_FILE);
    let config = match std::fs::read_to_string(&path) {
        Ok(text) => ron::from_str::<TelemetryConfig>(&text)
            .map_err(|e| format!("{}: {e}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => TelemetryConfig::default(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    config
        .validate()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(config)
}

/// Re-run `rec` headlessly (`opts.mode`, `opts.wave_backend` if given)
/// with telemetry and return its summary. Deterministic: the same
/// recording, mode and config give an equal summary.
pub fn summarize(
    opts: &LaunchOptions,
    rec: &PingRec,
    config: TelemetryConfig,
) -> Result<TelemetrySummary, String> {
    summarize_with(opts, rec, config, false)
}

/// [`summarize`], with a logger on stderr when `log` (the `--summary`
/// process; tests have none).
fn summarize_with(
    opts: &LaunchOptions,
    rec: &PingRec,
    config: TelemetryConfig,
    log: bool,
) -> Result<TelemetrySummary, String> {
    if !opts.mode.is_headless() {
        return Err("a summary runs headless (--headless cpu|gpu)".into());
    }
    config.validate()?;
    let mut opts = opts.clone();
    opts.seed = rec.header.seed;
    if opts.replay.is_none() {
        // Marks the app as a replay run (no human input, no hot reload).
        opts.replay = Some(PathBuf::from("replay"));
    }
    if opts.wave_backend.is_none() {
        let recorded = recorded_wave_backend(&rec.header.backend);
        if WaveBackend::resolve(opts.mode, Some(recorded)).is_ok() {
            opts.wave_backend = Some(recorded);
        }
    }
    let backend = opts.wave_backend().map_err(|e| e.to_string())?;
    let comparable = recorded_wave_backend(&rec.header.backend) == backend;
    let mut app = build_app(&opts);
    if log && opts.mode == RuntimeMode::HeadlessCpu {
        // DefaultPlugins bring their own logger; MinimalPlugins do not.
        app.add_plugins(bevy::log::LogPlugin::default());
    }
    let ticks = install_replay(&mut app, rec)?;
    app.add_plugins(TelemetryPlugin { config });
    let mut runner = HeadlessRunner::new(app);
    runner.step(ticks);
    let world = runner.app_mut().world_mut();
    let history = world.resource::<WorldChecksum>().history().to_vec();
    let log = world
        .remove_resource::<TelemetryLog>()
        .expect("TelemetryPlugin inserts the log");
    let dives = log.finish(&config.lost);

    let mut compared = 0;
    let mut matched = 0;
    let mut first_divergence = None;
    if comparable {
        for want in &rec.checkpoints {
            let got = history.iter().find(|c| c.tick == want.tick);
            compared += 1;
            if got.is_some_and(|g| g.checksum == want.checksum) {
                matched += 1;
            } else if first_divergence.is_none() {
                first_divergence = Some(want.tick);
            }
        }
    }
    Ok(TelemetrySummary {
        format: TELEMETRY_FORMAT.into(),
        version: TELEMETRY_VERSION,
        recording: RecordingInfo {
            seed: rec.header.seed,
            build: rec.header.build.clone(),
            git_sha: rec.header.git_sha.clone(),
            backend: rec.header.backend.clone(),
            channel: rec.header.channel.clone(),
            ticks,
            notes: rec.notes.len() as u32,
            note_log: rec.notes.clone(),
        },
        replay: ReplayCheck {
            played_on: run_label(opts.mode, backend),
            comparable,
            compared,
            matched,
            first_divergence,
        },
        config,
        dives,
    })
}

/// The `--summary` entry point: load the recording, summarise it, write
/// the JSON. stdout gets one result line. Exit codes: 0 written, 1 written
/// but the replay diverged (or the file could not be written), 2 bad input.
pub fn run_summary(opts: &LaunchOptions) -> AppExit {
    let (Some(rec_path), Some(out)) = (&opts.replay, &opts.summary) else {
        eprintln!("pinger: --summary needs --replay FILE");
        return AppExit::from_code(2);
    };
    let rec = match PingRec::load(rec_path) {
        Ok(rec) => rec,
        Err(err) => {
            eprintln!("pinger: cannot read replay {}: {err}", rec_path.display());
            return AppExit::from_code(2);
        }
    };
    let config = match load_config(opts.tunables.as_deref()) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("pinger: {err}");
            return AppExit::from_code(2);
        }
    };
    let summary = match summarize_with(opts, &rec, config, true) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("pinger: cannot summarise {}: {err}", rec_path.display());
            return AppExit::from_code(2);
        }
    };
    if !summary.replay.comparable {
        eprintln!(
            "pinger: warning: recorded on {}, summarised on {}: checksums not compared",
            summary.recording.backend, summary.replay.played_on
        );
    }
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        eprintln!("pinger: cannot create {}: {err}", parent.display());
        return AppExit::from_code(1);
    }
    if let Err(err) = summary.save(out) {
        eprintln!("pinger: cannot write summary {}: {err}", out.display());
        return AppExit::from_code(1);
    }
    let lost: u32 = summary.dives.iter().map(|d| d.lost_rooms.lost).sum();
    let visited: u32 = summary
        .dives
        .iter()
        .map(|d| d.lost_rooms.chambers_visited)
        .sum();
    println!(
        "summary={} dives={} ticks={} lost_rooms={lost}/{visited} replay={}",
        out.display(),
        summary.dives.len(),
        summary.recording.ticks,
        match (summary.replay.comparable, summary.replay.first_divergence) {
            (false, _) => "not-compared".to_string(),
            (true, None) => "ok".to_string(),
            (true, Some(t)) => format!("diverged@{t}"),
        }
    );
    if summary.replay.ok() {
        AppExit::Success
    } else {
        AppExit::from_code(1)
    }
}

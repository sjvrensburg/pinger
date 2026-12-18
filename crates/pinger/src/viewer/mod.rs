//! The replay viewer (P2-19, ADR 0008 R7): watch a `.pingrec` in a window,
//! or export it as video frames.
//!
//! ```text
//! pinger --replay out/run.pingrec                         # windowed viewer
//! pinger --headless gpu --replay out/run.pingrec \
//!        --export-frames out/frames --export-speed 8      # PNG frames for a video
//! ```
//!
//! # What it shows
//! * **The scope**: the CRT, HUD and fathometer exactly as the agent's sub
//!   saw them. The game is built by [`build_app`] as usual and fed the
//!   recorded command log through [`ReplayFeed`](crate::command::ReplayFeed)
//!   (`CommandSource::Replay`): the rules see only the replayed commands, and
//!   a replay app never reads keyboard or gamepad into the command stream
//!   ([`ReplayRun`] keeps the human input plugin out) nor hot-reloads tunables
//!   (the header's tunables are in force). The seed, tunables and channel come
//!   from the header; the dive or sandbox is entered by the recorded
//!   `UiCommand::Select`, so the run mode is in the command log itself.
//! * **The spectator map** (`M`): a chart of the sector at the sub's depth,
//!   the sub's true track coloured by depth, where it pinged (by kind), hit
//!   walls and dry-clicked, the sub's position and heading, and a depth gauge
//!   with the thermocline. The scope shows what the agent knew; the map shows
//!   where it really went.
//! * **Overlay text**: `REPLAY`, file, seed, channel, backend, game time and
//!   tick of the total, speed, pause, checksum state (a `DIVERGED at tick N`
//!   marker if a checkpoint disagrees: playback goes on), and the agent's
//!   notes as subtitles ([`notes`]).
//!
//! # Oracle presentation, never perception
//! The spectator map ([`spectator`], [`map`]) reads world truth: the sub's
//! true position and the game-internal hull contact points. That is allowed
//! only because it is a **human viewer of a finished run**: it lives in this
//! module, which only replay runs build ([`ReplaySimPlugin`] is added by
//! [`build_viewer_app`] and nowhere else). It never reaches an agent: nothing
//! in `perception`, `agent` or `pinger_agent_protocol` reads it (a test greps
//! for `viewer` there), it is not in any observation, and the channel stamped
//! in the header (`fair`/`oracle`) is unchanged. It only reads the world, so
//! it is not hashed and a replay checksums the same with or without it.
//!
//! # Time
//! The simulation stays tick-driven: the viewer decides how many whole fixed
//! ticks each frame runs (`TimeUpdateStrategy::FixedTimesteps(n)`, from the
//! wall-clock [`pacing::Pacer`] in a window, from the video frame rate in an
//! export). Wall-clock time paces presentation only.
//!
//! # Wave backend and checksums
//! The viewer runs the backend the header names (`headless-cpu` → the CPU
//! solver, which feeds the windowed CRT through its display-texture upload;
//! `headless-gpu` → the GPU kernels). On the same backend the checksums
//! match bit for bit, in a window as headless: the GPU field is not hashed,
//! and the CPU field hashes the same whatever the runtime mode. `--wave-backend`
//! overrides it; a CPU recording played on the GPU backend (or the reverse)
//! is expected to diverge at the first checkpoint, which the overlay says.
//!
//! # Seeking
//! Forward jumps run at max speed to the target with a progress readout.
//! Backward jumps and restart start the viewer again (a new process with
//! `--start-s`, the same speed, map and pause state) and fast-forward from
//! tick 0: re-running is the only deterministic way back, and a fresh
//! process cannot carry stale state over.

pub mod export;
pub mod map;
pub mod notes;
pub mod pacing;
pub mod spectator;
pub mod ui;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::app::{AppExit, RunFixedMainLoop, RunFixedMainLoopSystems};
use bevy::prelude::*;
use bevy::time::{TimeSystems, TimeUpdateStrategy};
use pinger_agent_protocol::{Checksum, Note, PingRec, PingRecHeader};
use pinger_core::units::FIXED_TICK_HZ;

pub use pacing::{Pacer, Speed};
pub use spectator::SpectatorLog;

use crate::cli::LaunchOptions;
use crate::determinism::{DeterminismSystems, WorldChecksum, install_replay};
use crate::runtime::{RuntimeMode, build_app};
use crate::sim::SimTick;
use crate::wave::WaveBackend;
use crate::wave::backend::wave_backend_of_label;

/// The spectator map's mode (`M` cycles overview → follow → off).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MapMode {
    /// No map: the scope alone.
    Off,
    /// The whole sector.
    #[default]
    Overview,
    /// A close-up that follows the sub.
    Follow,
}

impl MapMode {
    /// As on the command line.
    pub fn label(self) -> &'static str {
        match self {
            MapMode::Off => "off",
            MapMode::Overview => "overview",
            MapMode::Follow => "follow",
        }
    }

    /// Parse a [`MapMode::label`].
    pub fn from_label(s: &str) -> Option<Self> {
        [MapMode::Off, MapMode::Overview, MapMode::Follow]
            .into_iter()
            .find(|m| m.label() == s)
    }

    /// The next mode for `M`.
    pub fn next(self) -> Self {
        match self {
            MapMode::Overview => MapMode::Follow,
            MapMode::Follow => MapMode::Off,
            MapMode::Off => MapMode::Overview,
        }
    }
}

/// The wave backend a replay header's `backend` label was recorded on.
pub fn recorded_wave_backend(label: &str) -> WaveBackend {
    wave_backend_of_label(label).unwrap_or(if label.starts_with("headless-cpu") {
        WaveBackend::Cpu
    } else {
        WaveBackend::Gpu
    })
}

/// The replay being watched.
#[derive(Resource, Debug, Clone)]
pub struct ViewedReplay {
    /// The file, if it came from one.
    pub path: Option<PathBuf>,
    /// Its header.
    pub header: PingRecHeader,
    /// The agent's notes.
    pub notes: Vec<Note>,
    /// Recorded checksums by tick.
    pub expected: BTreeMap<u64, Checksum>,
    /// The last tick with recorded commands (playback stops there).
    pub end_tick: u64,
    /// The wave backend playing it.
    pub backend: WaveBackend,
    /// Whether that is the backend it was recorded on (checksums comparable).
    pub same_backend: bool,
}

impl ViewedReplay {
    /// From a loaded replay played on `backend`.
    pub fn new(rec: &PingRec, path: Option<&Path>, backend: WaveBackend) -> Self {
        Self {
            path: path.map(Path::to_path_buf),
            header: rec.header.clone(),
            notes: rec.notes.clone(),
            expected: rec
                .checkpoints
                .iter()
                .map(|c| (c.tick, c.checksum))
                .collect(),
            end_tick: rec.commands.next_tick().saturating_sub(1),
            backend,
            same_backend: recorded_wave_backend(&rec.header.backend) == backend,
        }
    }

    /// Length in game seconds.
    pub fn duration_s(&self) -> f64 {
        self.end_tick as f64 / FIXED_TICK_HZ
    }
}

/// Checksums verified while playing.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct ChecksumCheck {
    /// Checkpoints that matched the recording.
    pub matched: usize,
    /// Checkpoints compared.
    pub compared: usize,
    /// The first checkpoint that did not match.
    pub first_divergence: Option<u64>,
    /// History entries already looked at.
    seen: usize,
}

/// The viewer's playback state (presentation only; never recorded).
#[derive(Resource, Debug, Clone)]
pub struct Playback {
    /// Speed.
    pub speed: Speed,
    /// Paused (ticks run only on [`Playback::step`]).
    pub paused: bool,
    /// Ticks to single-step while paused.
    pub step: u32,
    /// Fast-forwarding to this tick.
    pub seek_to: Option<u64>,
    /// Where the current seek started (for the progress readout).
    pub seek_from: u64,
    /// The spectator map.
    pub map: MapMode,
    /// Show the key help line.
    pub help: bool,
    /// The wall-clock accumulator.
    pub pacer: Pacer,
}

impl Playback {
    /// Seek progress `0..=1`, while seeking.
    pub fn seek_progress(&self, tick: u64) -> Option<f64> {
        let to = self.seek_to?;
        let span = to.saturating_sub(self.seek_from).max(1);
        Some((tick.saturating_sub(self.seek_from) as f64 / span as f64).clamp(0.0, 1.0))
    }

    /// Ask to seek to `tick` (forward only in this process).
    pub fn seek(&mut self, from: u64, tick: u64) {
        if tick > from {
            self.seek_to = Some(tick);
            self.seek_from = from;
            self.pacer.reset_accumulator();
        }
    }
}

/// Ticks to run this frame: the seek, then single steps while paused, then
/// the pacer at the playback speed; never past `end_tick`. Also ends a seek
/// that has arrived.
pub fn frame_ticks(playback: &mut Playback, tick: u64, end_tick: u64, frame_dt_s: f64) -> u32 {
    if playback.seek_to.is_some_and(|t| tick >= t) {
        playback.seek_to = None;
    }
    let to_end = end_tick.saturating_sub(tick);
    if let Some(target) = playback.seek_to {
        let left = target.min(end_tick).saturating_sub(tick);
        if left == 0 {
            playback.seek_to = None;
            return 0;
        }
        return u64::from(playback.pacer.max_ticks()).min(left) as u32;
    }
    if playback.paused {
        let n = u64::from(playback.step).min(to_end) as u32;
        playback.step = 0;
        return n;
    }
    playback
        .pacer
        .ticks_for_frame(playback.speed, frame_dt_s, to_end)
}

/// The sim side of the viewer: the spectator log and checksum checks.
/// Headless-safe (tests run it without a window).
pub struct ReplaySimPlugin;

impl Plugin for ReplaySimPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SpectatorLog>()
            .init_resource::<ChecksumCheck>()
            .add_systems(FixedPostUpdate, spectator::record_spectator_log)
            .add_systems(
                FixedLast,
                verify_checksums.after(DeterminismSystems::Finish),
            );
    }
}

/// `FixedLast`: compare new checkpoints with the recording.
fn verify_checksums(
    sum: Res<WorldChecksum>,
    replay: Res<ViewedReplay>,
    mut check: ResMut<ChecksumCheck>,
) {
    let history = sum.history();
    for cp in &history[check.seen.min(history.len())..] {
        if let Some(want) = replay.expected.get(&cp.tick) {
            check.compared += 1;
            if *want == cp.checksum {
                check.matched += 1;
            } else if check.first_divergence.is_none() {
                warn!(
                    "replay diverged at tick {}: expected {want}, got {}",
                    cp.tick, cp.checksum
                );
                check.first_divergence = Some(cp.tick);
            }
        }
    }
    check.seen = history.len();
}

/// Build the viewer app for `rec` (no window is opened until `run`): the
/// game from [`build_app`] with the header's seed and backend (unless
/// `--wave-backend` says otherwise) and the replay installed, plus the
/// viewer's sim side, and its presentation where the mode renders.
pub fn build_viewer_app(
    opts: &LaunchOptions,
    rec: &PingRec,
    path: Option<&Path>,
) -> Result<App, String> {
    let mut opts = opts.clone();
    opts.seed = rec.header.seed;
    if opts.replay.is_none() {
        // Marks the app as a replay run (no human input, no hot reload).
        opts.replay = Some(path.map_or_else(|| PathBuf::from("replay"), Path::to_path_buf));
    }
    if opts.wave_backend.is_none() {
        let recorded = recorded_wave_backend(&rec.header.backend);
        if WaveBackend::resolve(opts.mode, Some(recorded)).is_ok() {
            opts.wave_backend = Some(recorded);
        }
    }
    let backend = opts.wave_backend().map_err(|e| e.to_string())?;
    if opts.export.is_some() && opts.screen_size.is_none() {
        opts.screen_size = Some(export::DEFAULT_EXPORT_SIZE);
    }
    let mut app = build_app(&opts);
    // `--export-audio` (Q252): the game's own audio graph with no device;
    // the exporter renders it tick by tick ([`export`]).
    if opts.export.as_ref().is_some_and(|e| e.audio.is_some()) {
        app.add_plugins(crate::audio::PingerAudioPlugin {
            backend: crate::audio::AudioBackend::Offline,
            ..Default::default()
        })
        .insert_resource(bevy_seedling::node::DiffRate(Duration::ZERO));
    }
    install_replay(&mut app, rec)?;
    // Many ticks per update (speed, seeking, export): no virtual-time clamp.
    app.world_mut()
        .resource_mut::<Time<Virtual>>()
        .set_max_delta(Duration::from_secs(3600));
    let replay = ViewedReplay::new(rec, path, backend);
    app.insert_resource(Playback {
        speed: opts
            .export
            .as_ref()
            .map(|e| e.speed)
            .or(opts.viewer.speed)
            .unwrap_or_default(),
        paused: opts.viewer.paused,
        step: 0,
        seek_to: None,
        seek_from: 0,
        map: opts.viewer.map.unwrap_or_default(),
        help: true,
        pacer: Pacer::default(),
    })
    .insert_resource(replay)
    .add_plugins(ReplaySimPlugin);
    if let Some(start) = opts.viewer.start_tick {
        app.world_mut().resource_mut::<Playback>().seek(0, start);
    }
    // `--export-player-view` (Q278): the game's cameras render straight
    // into the offscreen target, as the player saw it.
    let player_view = opts.export.as_ref().is_some_and(|e| e.player_view);
    if opts.mode.renders() && !player_view {
        app.add_plugins(ui::ReplayViewerUiPlugin {
            export: opts.export.is_some(),
            screen_size: opts.screen_size,
        });
    }
    if opts.mode == RuntimeMode::Windowed {
        app.add_plugins(WallClockPacingPlugin);
    }
    Ok(app)
}

/// `pinger --replay FILE` (windowed): load, build and run the viewer.
pub fn run_viewer(opts: &LaunchOptions) -> AppExit {
    let Some(path) = &opts.replay else {
        eprintln!("pinger: the replay viewer needs --replay FILE");
        return AppExit::from_code(2);
    };
    let rec = match PingRec::load(path) {
        Ok(rec) => rec,
        Err(err) => {
            eprintln!("pinger: cannot read replay {}: {err}", path.display());
            return AppExit::from_code(2);
        }
    };
    match build_viewer_app(opts, &rec, Some(path)) {
        Ok(mut app) => app.run(),
        Err(err) => {
            eprintln!("pinger: cannot play replay {}: {err}", path.display());
            AppExit::from_code(2)
        }
    }
}

/// Windowed pacing: one frame runs [`frame_ticks`] fixed ticks.
struct WallClockPacingPlugin;

/// Wall-clock bookkeeping of the windowed viewer (presentation only).
#[derive(Resource, Debug, Default)]
struct WallClock {
    /// When the previous frame was paced.
    last_frame: Option<Instant>,
    /// When this frame's fixed loop started.
    loop_start: Option<Instant>,
    /// Ticks this frame was given.
    ticks: u32,
    /// When the current seek started, and from which tick.
    seek_started: Option<(Instant, u64)>,
}

impl Plugin for WallClockPacingPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(0))
            .init_resource::<WallClock>()
            .add_systems(First, pace_frame.before(TimeSystems))
            .add_systems(Last, unlock_frames_when_fast)
            .add_systems(
                RunFixedMainLoop,
                (
                    loop_started.in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop),
                    loop_finished.in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
                ),
            );
    }
}

fn pace_frame(
    mut clock: ResMut<WallClock>,
    mut playback: ResMut<Playback>,
    replay: Res<ViewedReplay>,
    tick: Res<SimTick>,
    mut strategy: ResMut<TimeUpdateStrategy>,
) {
    let now = Instant::now();
    let dt = clock
        .last_frame
        .map_or(0.0, |t| now.duration_since(t).as_secs_f64());
    clock.last_frame = Some(now);
    match (playback.seek_to, clock.seek_started) {
        (Some(_), None) => clock.seek_started = Some((now, tick.0)),
        (None, Some((t0, from))) => {
            clock.seek_started = None;
            info!(
                "viewer: seek {from} -> {} ticks took {:.2} s",
                tick.0,
                now.duration_since(t0).as_secs_f64()
            );
        }
        _ => {}
    }
    let n = frame_ticks(&mut playback, tick.0, replay.end_tick, dt);
    if tick.0 >= replay.end_tick && !playback.paused && playback.seek_to.is_none() {
        playback.paused = true;
    }
    clock.ticks = n;
    *strategy = TimeUpdateStrategy::FixedTimesteps(n);
}

/// Seeking and "max" should not wait for the display: frames go out
/// without vsync then (also keeps a hidden or occluded window from
/// throttling a seek to the compositor's rate), and with vsync otherwise.
fn unlock_frames_when_fast(
    playback: Res<Playback>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
) {
    use bevy::window::PresentMode;
    let fast = playback.seek_to.is_some() || (playback.speed == Speed::Max && !playback.paused);
    let mode = if fast {
        PresentMode::AutoNoVsync
    } else {
        PresentMode::AutoVsync
    };
    for mut window in &mut windows {
        if window.present_mode != mode {
            window.present_mode = mode;
        }
    }
}

fn loop_started(mut clock: ResMut<WallClock>) {
    clock.loop_start = Some(Instant::now());
}

fn loop_finished(mut clock: ResMut<WallClock>, mut playback: ResMut<Playback>) {
    if let Some(start) = clock.loop_start.take() {
        playback
            .pacer
            .observe_cost(clock.ticks, start.elapsed().as_secs_f64());
    }
}

/// The arguments that restart this viewer at `tick` with `playback`'s
/// speed, map and pause state: the process's own arguments without the
/// viewer flags, plus new ones.
pub fn restart_args(args: &[String], tick: u64, playback: &Playback) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--start-s" | "--speed" | "--map" => {
                it.next();
            }
            "--paused" => {}
            _ => out.push(a.clone()),
        }
    }
    if tick > 0 {
        out.push("--start-s".into());
        out.push(format!("{:.6}", tick as f64 / FIXED_TICK_HZ));
    }
    out.push("--speed".into());
    out.push(playback.speed.label().into());
    out.push("--map".into());
    out.push(playback.map.label().into());
    if playback.paused {
        out.push("--paused".into());
    }
    out
}

/// Start the viewer again at `tick` (a new process) and ask this one to
/// exit. See the [module docs](self#seeking).
fn restart_at(tick: u64, playback: &Playback, exit: &mut MessageWriter<AppExit>) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = restart_args(&args, tick, playback);
    match std::env::current_exe() {
        Ok(exe) => match std::process::Command::new(exe).args(&args).spawn() {
            Ok(_) => {
                info!("replay viewer: restarting at tick {tick}");
                exit.write(AppExit::Success);
            }
            Err(e) => error!("replay viewer: cannot restart: {e}"),
        },
        Err(e) => error!("replay viewer: cannot find this executable: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_modes_cycle_and_parse() {
        assert_eq!(MapMode::default(), MapMode::Overview);
        let mut m = MapMode::Overview;
        for want in [MapMode::Follow, MapMode::Off, MapMode::Overview] {
            m = m.next();
            assert_eq!(m, want);
            assert_eq!(MapMode::from_label(m.label()), Some(m));
        }
        assert_eq!(MapMode::from_label("big"), None);
    }

    #[test]
    fn recorded_backends() {
        assert_eq!(recorded_wave_backend("headless-cpu"), WaveBackend::Cpu);
        assert_eq!(recorded_wave_backend("headless-gpu"), WaveBackend::Gpu);
        assert_eq!(recorded_wave_backend("windowed"), WaveBackend::Gpu);
        assert_eq!(
            recorded_wave_backend("headless-gpu+cpu-wave"),
            WaveBackend::Cpu
        );
        assert_eq!(recorded_wave_backend("windowed+cpu-wave"), WaveBackend::Cpu);
    }

    fn playback() -> Playback {
        Playback {
            speed: Speed::X1,
            paused: false,
            step: 0,
            seek_to: None,
            seek_from: 0,
            map: MapMode::Overview,
            help: true,
            pacer: Pacer::default(),
        }
    }

    #[test]
    fn frame_ticks_seek_step_and_end() {
        let mut p = playback();
        assert_eq!(
            frame_ticks(&mut p, 0, 1000, 0.05),
            3,
            "1x: 50 ms is 3 ticks"
        );
        p.seek(0, 500);
        assert_eq!(frame_ticks(&mut p, 0, 1000, 0.05), 10, "seeks at max speed");
        assert_eq!(p.seek_progress(250), Some(0.5));
        assert_eq!(
            frame_ticks(&mut p, 495, 1000, 0.05),
            5,
            "not past the target"
        );
        assert_eq!(
            frame_ticks(&mut p, 500, 1000, 0.05),
            3,
            "arrived: back to 1x"
        );
        assert_eq!(p.seek_to, None);
        p.paused = true;
        assert_eq!(frame_ticks(&mut p, 500, 1000, 0.05), 0);
        p.step = 1;
        assert_eq!(frame_ticks(&mut p, 500, 1000, 0.05), 1);
        assert_eq!(frame_ticks(&mut p, 501, 1000, 0.05), 0, "one step only");
        p.paused = false;
        assert_eq!(frame_ticks(&mut p, 999, 1000, 0.05), 1, "not past the end");
        assert_eq!(frame_ticks(&mut p, 1000, 1000, 0.05), 0);
        // Backward seeks are not done in-process.
        p.seek(600, 100);
        assert_eq!(p.seek_to, None);
    }

    #[test]
    fn restart_args_replace_the_viewer_flags() {
        let args: Vec<String> =
            "--replay r.pingrec --speed 2 --start-s 5 --paused --map off --screen-size 960x540"
                .split_whitespace()
                .map(String::from)
                .collect();
        let mut p = playback();
        p.speed = Speed::X8;
        p.map = MapMode::Follow;
        let out = restart_args(&args, 600, &p).join(" ");
        assert_eq!(
            out,
            "--replay r.pingrec --screen-size 960x540 --start-s 10.000000 --speed 8 --map follow"
        );
        p.paused = true;
        let out = restart_args(&args, 0, &p).join(" ");
        assert_eq!(
            out,
            "--replay r.pingrec --screen-size 960x540 --speed 8 --map follow --paused"
        );
        // The restarted viewer starts where it was asked to.
        let o = LaunchOptions::parse(restart_args(&args, 601, &p)).expect("parses");
        assert_eq!(o.viewer.start_tick, Some(601));
    }
}

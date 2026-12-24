//! Command-line launch options (P0-08). Hand-rolled: the surface is small and
//! agents and scripts depend on it, so every flag is listed in [`USAGE`].

use std::net::IpAddr;
use std::path::PathBuf;

use bevy::math::UVec2;

use crate::runtime::{MAX_SCREEN_SIDE, RuntimeMode};
use crate::trench::SectorChoice;
use crate::viewer::{MapMode, Speed};
use crate::wave::WaveBackend;

/// Help text for `pinger --help`.
pub const USAGE: &str = "\
usage: pinger [options]

  (no options)            windowed game
  --headless cpu|gpu      run without a window (cpu: no GPU at all; gpu: offscreen rendering)
  --seed N                run seed (default 0)
  --ticks N               run N fixed ticks (60 per second), then exit (headless)
  --tunables DIR          load tunables from DIR instead of assets/tuning
  --wave-backend cpu|gpu  wave simulation backend (default: cpu in headless-cpu, else gpu;
                          headless-cpu has no gpu)
  --wave-threads N        CPU wave solver threads (default 0: all cores; 1: serial)
  --agent stdio|tcp:PORT  serve the agent protocol (ADR 0008, docs/agent/README.md): JSON lines
                          on stdin/stdout (logs on stderr), or one session per TCP connection
                          (tcp:0 picks a free port, printed as listening=ADDR). Needs --headless;
                          --headless, --seed, --tunables, --wave-threads and --screen-size are
                          the defaults of every reset
  --agent-bind ADDR       IP address for --agent tcp (default 127.0.0.1)
  --record-dir DIR        where --agent sessions write their .pingrec when they end
                          (default out/agent-sessions; one file per session). Windowed: opt in
                          to recording your own dives into DIR (playtest telemetry; off by
                          default, local files only, nothing is uploaded)
  --no-record             --agent sessions write no .pingrec unless asked (save_replay)
  --record FILE           write a .pingrec of this run when it ends (headless)
  --replay FILE           play back a .pingrec: headless, verify its checksums (exit 1 on
                          divergence); windowed, watch it (scope + spectator map, keys in
                          docs/controls.md, checksums verified as it plays)
  --summary OUT.json      with --headless and --replay: re-run the recording and write its
                          playtest telemetry summary (per dive: pings, depth over time, chamber
                          visits, creatures, death cause, lost rooms; docs/playtests/telemetry.md)
  --start-s S             replay viewer: start S game seconds in (fast-forwards there)
  --speed X               replay viewer: 0.25, 0.5, 1 (default), 2, 4, 8, 16 or max
  --map off|overview|follow  replay viewer: the spectator map (default overview)
  --paused                replay viewer: start paused
  --export-frames DIR     with --headless gpu --replay: write the viewer's frames (scope +
                          map + notes) as DIR/frame_000000.png, ... (default 1280x720)
  --export-player-view    with --export-frames: the player's screen alone (the cockpit
                          console) at the whole --screen-size, no viewer status, map or notes
  --export-audio OUT.wav  with --export-frames: also write the game's sound over the exported
                          ticks (48 kHz stereo WAV, the shipped mix, rendered offline with no
                          audio device). Real time only: --export-speed is then 1
  --export-fps N          frames per second of video (default 30)
  --export-speed X        game seconds per video second (default 4; not max)
  --export-from-s S       first exported game second (default 0)
  --export-to-s S         last exported game second (default: the end of the replay)
  --sandbox               start in the wave/phosphor sandbox (phase 1; also F5 on the title)
  --dive                  start a dive (also Enter on the title)
  --demo                  the browser edition: only the campaign's first dive, which can be
                          tried again, and an end that points to the full game
  --sector test|generated[:N]  the dive's sector (dive.ron `sector`, pinned for the run):
                          the hand-built test sector (default), or sector N (default 0) of
                          the campaign derived from --seed, generated from procgen.ron
  --no-audio              windowed: no sound (headless runs never have any)
  --audio-test            windowed: play a test tone on the hull and hydrophone buses, then
                          each placeholder sound once (logged), at a moderate level
  --audio-bearing-test    windowed: the blindfold bearing test on the title screen (a contact
                          loops from a hidden bearing; turn with Left/Right, answer with
                          Space; docs/playtests/p5-bearing-test.md)
  --touch                 start with the touch controls on show (Q332; otherwise the first
                          touch shows them, and a key press hides them); also over a replay
  --settings FILE         player settings (volumes, video, accessibility, keys) from FILE
                          instead of the user's config dir (windowed: also saved there;
                          headless: read only; headless runs never read the user's file)
  --campaign-save FILE    the campaign save from FILE instead of the user's data dir
                          (windowed: also saved there; headless: read only, as a
                          load_campaign command on the first tick; headless runs never read
                          the user's file)
  --screen-size WxH       screen size in pixels: the headless-gpu render target and its
                          screenshots (default 960x540), or the window at scale factor 1
  --perf-log FILE         append a performance/soak row to FILE every 60 frames: frame, fixed-tick
                          and GPU pass times, entity and asset counts, RSS and GPU memory
                          (docs/perf.md; any mode, also --agent sessions; windowed: keeps
                          updating while unfocused)
  --pace-hz HZ            headless: at most HZ updates per wall-clock second (perf measurements:
                          the GPU idles between frames as behind vsync; the simulation is
                          unchanged). Also the default of every --agent session
  -h, --help              this text
";

/// How an agent connects (ADR 0008, P2-15: [`crate::agent::transport`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentTransport {
    /// JSON lines on stdin/stdout.
    Stdio,
    /// JSON lines over TCP on `127.0.0.1:<port>` (or `--agent-bind`); port
    /// 0 lets the OS pick one.
    Tcp(u16),
}

/// Replay viewer start-up settings (`--start-s`, `--speed`, `--map`,
/// `--paused`; P2-19). Presentation only: never recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ViewerLaunch {
    /// Fast-forward to this fixed tick before presenting.
    pub start_tick: Option<u64>,
    /// Playback speed (default 1x).
    pub speed: Option<Speed>,
    /// Spectator map mode (default overview).
    pub map: Option<MapMode>,
    /// Start paused.
    pub paused: bool,
}

impl ViewerLaunch {
    /// Whether any viewer flag was given.
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

/// Offscreen video-frame export of a replay (`--export-frames`, P2-19).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    /// Directory the numbered PNG frames go to.
    pub dir: PathBuf,
    /// Video frames per second.
    pub fps: u32,
    /// Game seconds per video second.
    pub speed: Speed,
    /// First exported tick.
    pub from_tick: u64,
    /// Last exported tick (`None`: the end of the replay).
    pub to_tick: Option<u64>,
    /// `--export-audio FILE`: also write the game's sound over the same
    /// ticks as a WAV (Q252). Real time only (`speed` is then 1).
    pub audio: Option<PathBuf>,
    /// `--export-player-view`: the player's screen alone, at the whole
    /// `--screen-size` (the cockpit console, Q278), without the viewer's
    /// status bar, map and notes.
    pub player_view: bool,
}

/// Default `--export-fps`.
pub const DEFAULT_EXPORT_FPS: u32 = 30;
/// Default `--export-speed`.
pub const DEFAULT_EXPORT_SPEED: Speed = Speed::X4;

/// Everything that decides how one run of the game starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchOptions {
    /// Windowed, headless-cpu or headless-gpu.
    pub mode: RuntimeMode,
    /// Run seed; all randomness derives from it.
    pub seed: u64,
    /// Run this many fixed ticks, then exit.
    pub ticks: Option<u64>,
    /// Alternative tunables directory.
    pub tunables: Option<PathBuf>,
    /// Serve the agent protocol.
    pub agent: Option<AgentTransport>,
    /// Address `--agent tcp` binds (`None`: `127.0.0.1`).
    pub agent_bind: Option<IpAddr>,
    /// Replay file to play back and verify.
    pub replay: Option<PathBuf>,
    /// Write a replay of this run here.
    pub record: Option<PathBuf>,
    /// `--summary`: write the replay's telemetry summary here
    /// ([`crate::telemetry::summary`], P6-05).
    pub summary: Option<PathBuf>,
    /// `--record-dir`: where agent sessions auto-record (`None`: the default,
    /// [`crate::agent::transport::DEFAULT_RECORD_DIR`]); in the windowed
    /// game, the opt-in recording of the player's session
    /// ([`crate::telemetry::record`], P6-05; `None`: no recording).
    pub record_dir: Option<PathBuf>,
    /// `--no-record`: agent sessions do not auto-record.
    pub no_record: bool,
    /// Replay viewer settings (windowed `--replay`).
    pub viewer: ViewerLaunch,
    /// Export a replay's frames (`--headless gpu --replay … --export-frames`).
    pub export: Option<ExportOptions>,
    /// Start in the phase-1 sandbox.
    pub sandbox: bool,
    /// Start a dive (P2-08).
    pub dive: bool,
    /// `--demo`: the browser edition, the campaign's first dive only (Q338).
    pub demo: bool,
    /// `--sector`: the dive's sector, pinned into `dive.ron` for the run
    /// (`None`: `dive.ron` decides).
    pub sector: Option<SectorChoice>,
    /// Wave backend override (`None`: the mode's default, [`WaveBackend::default_for`]).
    pub wave_backend: Option<WaveBackend>,
    /// CPU wave solver threads ([`CpuWaveSettings::threads`](crate::wave::CpuWaveSettings::threads);
    /// `None`: all cores).
    pub wave_threads: Option<usize>,
    /// Screen size in physical pixels: the `headless-gpu` render target (and
    /// screenshot) size, default [`DEFAULT_SCREEN_SIZE`](crate::runtime::DEFAULT_SCREEN_SIZE),
    /// or the window size at scale factor 1. Fixed for the process (the
    /// target is created at startup); presentation only, so not in replays.
    pub screen_size: Option<UVec2>,
    /// `--no-audio`: the windowed game opens no audio device.
    pub no_audio: bool,
    /// `--audio-test`: play the audio test sequence (P5-01).
    pub audio_test: bool,
    /// `--audio-bearing-test`: the blindfold bearing test (P5-03).
    pub audio_bearing_test: bool,
    /// `--touch`: the touch controls are on show from the start (Q332,
    /// [`crate::touch`]).
    pub touch: bool,
    /// `--settings FILE`: the player settings file (P6-04,
    /// [`crate::settings::store`]): read at startup, and rewritten on every
    /// change in the windowed game.
    pub settings: Option<PathBuf>,
    /// Use the user's settings file in the platform config directory when
    /// no `--settings` is given (windowed game only). Set by the `pinger`
    /// binary, never by tests, so a test never reads or writes it.
    pub user_settings: bool,
    /// `--campaign-save FILE`: the campaign save (Q248,
    /// [`crate::campaign::store`]): read at startup, and rewritten on every
    /// change in the windowed game. The user's own file is used under the
    /// same condition as the user's settings
    /// ([`user_settings`](Self::user_settings)).
    pub campaign_save: Option<PathBuf>,
    /// `--perf-log FILE`: the performance and soak log ([`crate::perf`], P6-07).
    pub perf_log: Option<PathBuf>,
    /// `--pace-hz HZ`: headless updates per wall-clock second at most
    /// ([`crate::perf::PacePlugin`], P6-07).
    pub pace_hz: Option<u32>,
    /// `--help` was given.
    pub help: bool,
}

/// A command-line error, printed together with [`USAGE`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CliError {
    /// A flag that needs a value came last.
    #[error("{0} needs a value")]
    MissingValue(&'static str),
    /// A value did not parse.
    #[error("bad value for {flag}: {value:?} ({reason})")]
    BadValue {
        /// The flag.
        flag: &'static str,
        /// What was given.
        value: String,
        /// What was expected.
        reason: &'static str,
    },
    /// Not a known flag.
    #[error("unknown argument {0:?}")]
    Unknown(String),
    /// Flags that make no sense together.
    #[error("{0}")]
    Conflict(&'static str),
    /// `--wave-backend gpu` without a GPU.
    #[error(transparent)]
    NoGpu(#[from] crate::wave::backend::NoGpuInHeadlessCpu),
}

impl LaunchOptions {
    /// Parse arguments (without the program name). A stray `--` is ignored so
    /// `cargo run -- -- --headless cpu` also works.
    pub fn parse<I, S>(args: I) -> Result<Self, CliError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut opts = Self::default();
        let mut export_dir = None;
        let mut export_fps = None;
        let mut export_speed = None;
        let mut export_from = None;
        let mut export_to = None;
        let mut export_audio: Option<PathBuf> = None;
        let mut export_player = false;
        let mut args = args.into_iter().map(Into::into);
        while let Some(arg) = args.next() {
            let mut value = |flag: &'static str| args.next().ok_or(CliError::MissingValue(flag));
            match arg.as_str() {
                "--" => {}
                "-h" | "--help" => opts.help = true,
                "--headless" => {
                    let v = value("--headless")?;
                    opts.mode = match v.as_str() {
                        "cpu" => RuntimeMode::HeadlessCpu,
                        "gpu" => RuntimeMode::HeadlessGpu,
                        _ => return Err(bad("--headless", v, "expected cpu or gpu")),
                    };
                }
                "--seed" => {
                    let v = value("--seed")?;
                    opts.seed = v.parse().map_err(|_| bad("--seed", v, "expected u64"))?;
                }
                "--ticks" => {
                    let v = value("--ticks")?;
                    opts.ticks = Some(v.parse().map_err(|_| bad("--ticks", v, "expected u64"))?);
                }
                "--tunables" => opts.tunables = Some(value("--tunables")?.into()),
                "--replay" => opts.replay = Some(value("--replay")?.into()),
                "--record" => opts.record = Some(value("--record")?.into()),
                "--summary" => opts.summary = Some(value("--summary")?.into()),
                "--record-dir" => opts.record_dir = Some(value("--record-dir")?.into()),
                "--no-record" => opts.no_record = true,
                "--perf-log" => opts.perf_log = Some(value("--perf-log")?.into()),
                "--pace-hz" => {
                    let v = value("--pace-hz")?;
                    opts.pace_hz =
                        Some(v.parse::<u32>().ok().filter(|hz| *hz > 0).ok_or_else(|| {
                            bad("--pace-hz", v, "expected a positive whole number")
                        })?);
                }
                "--start-s" => {
                    opts.viewer.start_tick = Some(seconds("--start-s", value("--start-s")?)?);
                }
                "--speed" => {
                    let v = value("--speed")?;
                    opts.viewer.speed = Some(Speed::from_label(&v).ok_or_else(|| {
                        bad("--speed", v, "expected 0.25, 0.5, 1, 2, 4, 8, 16 or max")
                    })?);
                }
                "--map" => {
                    let v = value("--map")?;
                    opts.viewer.map = Some(
                        MapMode::from_label(&v)
                            .ok_or_else(|| bad("--map", v, "expected off, overview or follow"))?,
                    );
                }
                "--paused" => opts.viewer.paused = true,
                "--export-frames" => export_dir = Some(value("--export-frames")?.into()),
                "--export-audio" => export_audio = Some(value("--export-audio")?.into()),
                "--export-player-view" => export_player = true,
                "--export-fps" => {
                    let v = value("--export-fps")?;
                    export_fps = Some(
                        v.parse::<u32>()
                            .ok()
                            .filter(|f| (1..=240).contains(f))
                            .ok_or_else(|| bad("--export-fps", v, "expected 1..=240"))?,
                    );
                }
                "--export-speed" => {
                    let v = value("--export-speed")?;
                    export_speed = Some(
                        Speed::from_label(&v)
                            .filter(|s| *s != Speed::Max)
                            .ok_or_else(|| {
                                bad("--export-speed", v, "expected 0.25, 0.5, 1, 2, 4, 8 or 16")
                            })?,
                    );
                }
                "--export-from-s" => {
                    export_from = Some(seconds("--export-from-s", value("--export-from-s")?)?);
                }
                "--export-to-s" => {
                    export_to = Some(seconds("--export-to-s", value("--export-to-s")?)?);
                }
                "--agent" => {
                    let v = value("--agent")?;
                    opts.agent = Some(match v.as_str() {
                        "stdio" => AgentTransport::Stdio,
                        _ => match v.strip_prefix("tcp:").map(str::parse) {
                            Some(Ok(port)) => AgentTransport::Tcp(port),
                            _ => return Err(bad("--agent", v, "expected stdio or tcp:PORT")),
                        },
                    });
                }
                "--agent-bind" => {
                    let v = value("--agent-bind")?;
                    opts.agent_bind = Some(
                        v.parse()
                            .map_err(|_| bad("--agent-bind", v, "expected an IP address"))?,
                    );
                }
                "--sandbox" => opts.sandbox = true,
                "--dive" => opts.dive = true,
                "--demo" => opts.demo = true,
                "--sector" => {
                    let v = value("--sector")?;
                    opts.sector = Some(parse_sector(&v).ok_or_else(|| {
                        bad("--sector", v, "expected test, generated or generated:N")
                    })?);
                }
                "--no-audio" => opts.no_audio = true,
                "--touch" => opts.touch = true,
                "--settings" => opts.settings = Some(value("--settings")?.into()),
                "--campaign-save" => {
                    opts.campaign_save = Some(value("--campaign-save")?.into());
                }
                "--audio-test" => opts.audio_test = true,
                "--audio-bearing-test" => opts.audio_bearing_test = true,
                "--wave-backend" => {
                    let v = value("--wave-backend")?;
                    opts.wave_backend = Some(
                        WaveBackend::from_label(&v)
                            .ok_or_else(|| bad("--wave-backend", v, "expected cpu or gpu"))?,
                    );
                }
                "--wave-threads" => {
                    let v = value("--wave-threads")?;
                    opts.wave_threads = Some(
                        v.parse()
                            .map_err(|_| bad("--wave-threads", v, "expected a count"))?,
                    );
                }
                "--screen-size" => {
                    let v = value("--screen-size")?;
                    opts.screen_size =
                        Some(parse_size(&v).ok_or_else(|| {
                            bad("--screen-size", v, "expected WxH, e.g. 960x540")
                        })?);
                }
                _ => return Err(CliError::Unknown(arg)),
            }
        }
        if export_audio.is_some() && export_speed.is_some_and(|s| s != Speed::X1) {
            return Err(CliError::Conflict(
                "--export-audio is real time: leave --export-speed out, or give 1",
            ));
        }
        let export_flags = export_fps.is_some()
            || export_player
            || export_audio.is_some()
            || export_speed.is_some()
            || export_from.is_some()
            || export_to.is_some();
        match export_dir {
            Some(dir) => {
                opts.export = Some(ExportOptions {
                    dir,
                    fps: export_fps.unwrap_or(DEFAULT_EXPORT_FPS),
                    speed: export_speed.unwrap_or(if export_audio.is_some() {
                        Speed::X1
                    } else {
                        DEFAULT_EXPORT_SPEED
                    }),
                    from_tick: export_from.unwrap_or(0),
                    to_tick: export_to,
                    audio: export_audio,
                    player_view: export_player,
                });
            }
            None if export_flags => {
                return Err(CliError::Conflict(
                    "--export-fps, --export-speed, --export-audio, --export-player-view, --export-from-s \
                     and --export-to-s need --export-frames",
                ));
            }
            None => {}
        }
        opts.validate()?;
        Ok(opts)
    }

    /// The wave backend this run uses: `--wave-backend`, else the mode's default.
    pub fn wave_backend(&self) -> Result<WaveBackend, crate::wave::backend::NoGpuInHeadlessCpu> {
        WaveBackend::resolve(self.mode, self.wave_backend)
    }

    fn validate(&self) -> Result<(), CliError> {
        if self.help {
            return Ok(());
        }
        if let Err(err) = self.wave_backend() {
            return Err(CliError::NoGpu(err));
        }
        if self.screen_size.is_some() && !self.mode.renders() {
            return Err(CliError::Conflict(
                "--screen-size needs a renderer (windowed or --headless gpu)",
            ));
        }
        if self.touch && !self.mode.renders() {
            return Err(CliError::Conflict(
                "--touch needs a screen (windowed or --headless gpu)",
            ));
        }
        if (self.no_audio || self.audio_test || self.audio_bearing_test) && self.mode.is_headless()
        {
            return Err(CliError::Conflict(
                "--no-audio, --audio-test and --audio-bearing-test are for the windowed game (headless runs have no audio)",
            ));
        }
        if self.no_audio && (self.audio_test || self.audio_bearing_test) {
            return Err(CliError::Conflict(
                "--no-audio excludes --audio-test and --audio-bearing-test",
            ));
        }
        if self.audio_bearing_test && (self.dive || self.sandbox || self.replay.is_some()) {
            return Err(CliError::Conflict(
                "--audio-bearing-test runs on the title screen (no --dive, --sandbox or --replay)",
            ));
        }
        if self.pace_hz.is_some() && !self.mode.is_headless() {
            return Err(CliError::Conflict(
                "--pace-hz is for headless runs (the windowed game is paced by vsync)",
            ));
        }
        if self.sandbox && self.dive {
            return Err(CliError::Conflict("--sandbox and --dive are exclusive"));
        }
        if self.agent.is_some() && self.replay.is_some() {
            return Err(CliError::Conflict("--agent and --replay are exclusive"));
        }
        if self.no_record && self.agent.is_none() {
            return Err(CliError::Conflict("--no-record is for --agent sessions"));
        }
        if self.record_dir.is_some()
            && self.agent.is_none()
            && (self.mode.is_headless() || self.replay.is_some())
        {
            return Err(CliError::Conflict(
                "--record-dir is for --agent sessions and the windowed game (not replays)",
            ));
        }
        if let Some(summary) = &self.summary {
            if !self.mode.is_headless() || self.replay.is_none() {
                return Err(CliError::Conflict(
                    "--summary needs --headless cpu|gpu and --replay FILE",
                ));
            }
            if self.record.is_some() || self.export.is_some() {
                return Err(CliError::Conflict(
                    "--summary excludes --record and --export-frames",
                ));
            }
            if self.replay.as_ref() == Some(summary) {
                return Err(CliError::Conflict(
                    "--summary must not overwrite the --replay file",
                ));
            }
        }
        if self.campaign_save.is_some() && (self.agent.is_some() || self.replay.is_some()) {
            return Err(CliError::Conflict(
                "--campaign-save is not for --agent (send load_campaign) or --replay (the \
                 recording holds its own)",
            ));
        }
        if self.record_dir.is_some() && self.no_record {
            return Err(CliError::Conflict(
                "--record-dir and --no-record are exclusive",
            ));
        }
        if self.viewer.any() && (self.replay.is_none() || self.mode.is_headless()) {
            return Err(CliError::Conflict(
                "--start-s, --speed, --map and --paused are for the windowed replay viewer \
                 (--replay FILE without --headless)",
            ));
        }
        if let Some(export) = &self.export {
            if self.mode != RuntimeMode::HeadlessGpu || self.replay.is_none() {
                return Err(CliError::Conflict(
                    "--export-frames needs --headless gpu and --replay FILE",
                ));
            }
            if self.record.is_some() {
                return Err(CliError::Conflict(
                    "--export-frames and --record are exclusive",
                ));
            }
            if export.to_tick.is_some_and(|to| to <= export.from_tick) {
                return Err(CliError::Conflict(
                    "--export-to-s must be later than --export-from-s",
                ));
            }
        }
        if self.agent_bind.is_some() && !matches!(self.agent, Some(AgentTransport::Tcp(_))) {
            return Err(CliError::Conflict("--agent-bind needs --agent tcp:PORT"));
        }
        if self.agent.is_some() {
            if !self.mode.is_headless() {
                return Err(CliError::Conflict(
                    "--agent needs --headless cpu|gpu (watch a session afterwards: pinger --replay FILE)",
                ));
            }
            if self.ticks.is_some() || self.record.is_some() || self.sandbox || self.dive {
                return Err(CliError::Conflict(
                    "--agent sessions are driven by requests: use step, save_replay and ui \
                     select instead of --ticks, --record, --sandbox and --dive",
                ));
            }
            if self.wave_backend.is_some() {
                return Err(CliError::Conflict(
                    "--agent picks the wave backend per reset (backend: cpu|gpu), not --wave-backend",
                ));
            }
        }
        if self.sector.is_some() && (self.agent.is_some() || self.replay.is_some()) {
            return Err(CliError::Conflict(
                "--sector is for new runs: a replay dives where it recorded, and agents pick \
                 the sector per reset (tunables: {\"dive\": \"(sector: Generated())\"})",
            ));
        }
        if !self.mode.is_headless() && self.record.is_some() {
            return Err(CliError::Conflict(
                "--record needs --headless (a windowed game is not recorded yet)",
            ));
        }
        if !self.mode.is_headless() && self.replay.is_some() && (self.sandbox || self.dive) {
            return Err(CliError::Conflict(
                "a replay enters the dive or sandbox it recorded: drop --sandbox / --dive",
            ));
        }
        if self.mode.is_headless()
            && self.ticks.is_none()
            && self.agent.is_none()
            && self.replay.is_none()
        {
            return Err(CliError::Conflict(
                "headless runs need --ticks, --agent or --replay (nothing would ever stop them)",
            ));
        }
        Ok(())
    }
}

/// Game seconds (finite, `>= 0`) as whole fixed ticks, rounded.
fn seconds(flag: &'static str, v: String) -> Result<u64, CliError> {
    match v.parse::<f64>() {
        Ok(s) if s.is_finite() && (0.0..1.0e9).contains(&s) => {
            Ok((s * pinger_core::units::FIXED_TICK_HZ).round() as u64)
        }
        _ => Err(bad(flag, v, "expected seconds >= 0")),
    }
}

/// `WxH` with both sides in `1..=MAX_SCREEN_SIDE`.
fn parse_size(text: &str) -> Option<UVec2> {
    let (w, h) = text.split_once(['x', 'X'])?;
    let size = UVec2::new(w.parse().ok()?, h.parse().ok()?);
    let ok = |side: u32| (1..=MAX_SCREEN_SIDE).contains(&side);
    (ok(size.x) && ok(size.y)).then_some(size)
}

/// `test`, `generated` or `generated:N`.
fn parse_sector(text: &str) -> Option<SectorChoice> {
    match text {
        "test" => Some(SectorChoice::Test),
        "generated" => Some(SectorChoice::generated(0)),
        _ => text
            .strip_prefix("generated:")
            .and_then(|n| n.parse().ok())
            .map(SectorChoice::generated),
    }
}

fn bad(flag: &'static str, value: String, reason: &'static str) -> CliError {
    CliError::BadValue {
        flag,
        value,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<LaunchOptions, CliError> {
        LaunchOptions::parse(s.split_whitespace())
    }

    #[test]
    fn touch_controls_need_a_screen() {
        assert!(parse("--touch").expect("valid").touch);
        assert!(!parse("--dive").expect("valid").touch);
        assert!(matches!(
            parse("--headless cpu --ticks 1 --touch"),
            Err(CliError::Conflict(_))
        ));
    }

    #[test]
    fn no_args_is_windowed() {
        assert_eq!(parse(""), Ok(LaunchOptions::default()));
        assert_eq!(LaunchOptions::default().mode, RuntimeMode::Windowed);
    }

    #[test]
    fn full_headless_line() {
        let o =
            parse("-- --headless cpu --seed 42 --ticks 600 --tunables t --sandbox").expect("valid");
        assert_eq!(o.mode, RuntimeMode::HeadlessCpu);
        assert_eq!(o.seed, 42);
        assert_eq!(o.ticks, Some(600));
        assert_eq!(o.tunables, Some(PathBuf::from("t")));
        assert!(o.sandbox);
        assert!(!o.dive);
    }

    #[test]
    fn dive_flag() {
        let o = parse("--headless cpu --ticks 60 --dive").expect("valid");
        assert!(o.dive && !o.sandbox);
        assert!(parse("--dive").expect("valid").dive);
        assert!(matches!(
            parse("--dive --sandbox"),
            Err(CliError::Conflict(_))
        ));
    }

    #[test]
    fn perf_flags() {
        let o =
            parse("--headless gpu --ticks 60 --perf-log out/p.csv --pace-hz 60").expect("valid");
        assert_eq!(o.perf_log, Some(PathBuf::from("out/p.csv")));
        assert_eq!(o.pace_hz, Some(60));
        assert_eq!(
            parse("--perf-log p.csv").expect("valid").perf_log,
            Some(PathBuf::from("p.csv")),
            "the windowed game logs too"
        );
        assert!(matches!(parse("--pace-hz 60"), Err(CliError::Conflict(_))));
        for bad in [
            "--headless cpu --ticks 1 --pace-hz 0",
            "--headless cpu --ticks 1 --pace-hz x",
            "--perf-log",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn sector_flag() {
        assert_eq!(parse("--dive").expect("valid").sector, None);
        let o = parse("--headless cpu --ticks 60 --dive --sector generated").expect("valid");
        assert_eq!(o.sector, Some(SectorChoice::generated(0)));
        let o = parse("--sector generated:3").expect("valid");
        assert_eq!(o.sector, Some(SectorChoice::generated(3)));
        assert_eq!(
            parse("--sector test").expect("valid").sector,
            Some(SectorChoice::Test)
        );
        for bad in ["--sector procgen", "--sector generated:x", "--sector"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(matches!(
            parse("--headless cpu --agent stdio --sector generated"),
            Err(CliError::Conflict(_))
        ));
        assert!(matches!(
            parse("--headless cpu --replay r.pingrec --sector generated"),
            Err(CliError::Conflict(_))
        ));
    }

    #[test]
    fn the_campaign_save_is_a_file_of_the_game_itself() {
        let o = parse("--campaign-save saves/c.ron").expect("valid");
        assert_eq!(o.campaign_save, Some(PathBuf::from("saves/c.ron")));
        assert_eq!(parse("").expect("valid").campaign_save, None);
        assert_eq!(
            parse("--campaign-save"),
            Err(CliError::MissingValue("--campaign-save"))
        );
        for bad in [
            "--headless cpu --agent stdio --campaign-save c.ron",
            "--headless cpu --replay r.pingrec --campaign-save c.ron",
        ] {
            assert!(matches!(parse(bad), Err(CliError::Conflict(_))), "{bad}");
        }
    }

    #[test]
    fn agent_transports() {
        let o = parse("--headless gpu --agent tcp:7777").expect("valid");
        assert_eq!(o.mode, RuntimeMode::HeadlessGpu);
        assert_eq!(o.agent, Some(AgentTransport::Tcp(7777)));
        let o = parse("--headless cpu --agent stdio").expect("valid");
        assert_eq!(o.agent, Some(AgentTransport::Stdio));
        assert_eq!(o.agent_bind, None);
        assert!(matches!(
            parse("--agent tcp:x"),
            Err(CliError::BadValue { .. })
        ));
        let o = parse("--headless cpu --agent tcp:0 --agent-bind 0.0.0.0").expect("valid");
        assert_eq!(o.agent, Some(AgentTransport::Tcp(0)));
        assert_eq!(o.agent_bind, Some(IpAddr::from([0, 0, 0, 0])));
        let o = parse("--headless cpu --agent tcp:9 --agent-bind ::1").expect("valid");
        assert_eq!(o.agent_bind, Some("::1".parse().expect("ip")));
        assert!(matches!(
            parse("--headless cpu --agent tcp:9 --agent-bind localhost"),
            Err(CliError::BadValue { .. })
        ));
        for conflict in [
            "--headless cpu --agent stdio --agent-bind 127.0.0.1",
            "--headless cpu --ticks 5 --agent-bind 127.0.0.1",
            "--agent stdio",
            "--headless cpu --agent stdio --ticks 5",
            "--headless cpu --agent stdio --record r.pingrec",
            "--headless cpu --agent stdio --dive",
            "--headless cpu --agent stdio --sandbox",
            "--headless gpu --agent stdio --wave-backend cpu",
            "--headless cpu --ticks 5 --record-dir d",
            "--headless cpu --ticks 5 --no-record",
            "--no-record",
            "--replay r --record-dir d",
            "--headless cpu --agent stdio --no-record --record-dir d",
        ] {
            assert!(
                matches!(parse(conflict), Err(CliError::Conflict(_))),
                "{conflict}"
            );
        }
        let o = parse("--headless gpu --agent stdio --seed 3 --tunables t --wave-threads 1")
            .expect("defaults for resets");
        assert_eq!((o.seed, o.wave_threads), (3, Some(1)));
        assert_eq!((o.record_dir.as_deref(), o.no_record), (None, false));
        let o = parse("--headless cpu --agent stdio --record-dir runs").expect("valid");
        assert_eq!(o.record_dir, Some(PathBuf::from("runs")));
        let o = parse("--headless cpu --agent tcp:0 --no-record").expect("valid");
        assert!(o.no_record);
    }

    #[test]
    fn windowed_replay_viewer() {
        let o = parse("--replay r.pingrec").expect("windowed replay is the viewer");
        assert_eq!(o.mode, RuntimeMode::Windowed);
        assert_eq!(o.replay, Some(PathBuf::from("r.pingrec")));
        assert_eq!(o.viewer, ViewerLaunch::default());
        let o = parse("--replay r.pingrec --start-s 12.5 --speed 0.25 --map follow --paused")
            .expect("viewer flags");
        assert_eq!(
            o.viewer,
            ViewerLaunch {
                start_tick: Some(750),
                speed: Some(Speed::Quarter),
                map: Some(MapMode::Follow),
                paused: true,
            }
        );
        let o = parse("--replay r.pingrec --speed max --wave-backend cpu --screen-size 1280x720")
            .expect("valid");
        assert_eq!(o.viewer.speed, Some(Speed::Max));
        for bad_value in [
            "--replay r --speed 3",
            "--replay r --map big",
            "--replay r --start-s -1",
            "--replay r --start-s nan",
        ] {
            assert!(
                matches!(parse(bad_value), Err(CliError::BadValue { .. })),
                "{bad_value}"
            );
        }
        for conflict in [
            "--speed 2",
            "--headless cpu --replay r --speed 2",
            "--headless cpu --ticks 5 --map off",
            "--replay r --dive",
            "--replay r --record s",
        ] {
            assert!(
                matches!(parse(conflict), Err(CliError::Conflict(_))),
                "{conflict}"
            );
        }
    }

    #[test]
    fn export_frames() {
        let o = parse("--headless gpu --replay r --export-frames f").expect("valid");
        assert_eq!(
            o.export,
            Some(ExportOptions {
                dir: PathBuf::from("f"),
                fps: DEFAULT_EXPORT_FPS,
                speed: DEFAULT_EXPORT_SPEED,
                from_tick: 0,
                to_tick: None,
                audio: None,
                player_view: false,
            })
        );
        let o = parse("--headless gpu --replay r --export-frames f --export-player-view")
            .expect("valid");
        assert!(o.export.expect("export").player_view);
        let o = parse(
            "--headless gpu --replay r --export-frames f --export-fps 24 --export-speed 8 \
             --export-from-s 10 --export-to-s 20.5 --screen-size 640x360",
        )
        .expect("valid");
        let e = o.export.expect("export");
        assert_eq!(
            (e.fps, e.speed, e.from_tick, e.to_tick),
            (24, Speed::X8, 600, Some(1230))
        );
        let o = parse("--headless gpu --replay r --export-frames f --export-audio a.wav")
            .expect("valid");
        let e = o.export.expect("export");
        assert_eq!(
            (e.audio, e.speed),
            (Some(PathBuf::from("a.wav")), Speed::X1)
        );
        for conflict in [
            "--headless gpu --replay r --export-frames f --export-audio a.wav --export-speed 4",
            "--headless gpu --replay r --export-audio a.wav",
            "--headless cpu --replay r --export-frames f",
            "--headless gpu --ticks 5 --export-frames f",
            "--replay r --export-frames f",
            "--headless gpu --replay r --export-fps 30",
            "--headless gpu --replay r --export-player-view",
            "--headless gpu --replay r --export-frames f --export-from-s 9 --export-to-s 9",
            "--headless gpu --replay r --export-frames f --record x",
        ] {
            assert!(
                matches!(parse(conflict), Err(CliError::Conflict(_))),
                "{conflict}"
            );
        }
        for bad_value in [
            "--headless gpu --replay r --export-frames f --export-speed max",
            "--headless gpu --replay r --export-frames f --export-fps 0",
        ] {
            assert!(
                matches!(parse(bad_value), Err(CliError::BadValue { .. })),
                "{bad_value}"
            );
        }
    }

    #[test]
    fn wave_backend_override() {
        let o = parse("--headless cpu --ticks 1").expect("valid");
        assert_eq!(o.wave_backend, None);
        assert_eq!(o.wave_backend(), Ok(WaveBackend::Cpu));
        let o = parse("--headless gpu --ticks 1").expect("valid");
        assert_eq!(o.wave_backend(), Ok(WaveBackend::Gpu));
        assert_eq!(
            parse("").expect("valid").wave_backend(),
            Ok(WaveBackend::Gpu)
        );
        let o =
            parse("--headless gpu --ticks 1 --wave-backend cpu --wave-threads 4").expect("valid");
        assert_eq!(o.wave_backend, Some(WaveBackend::Cpu));
        assert_eq!(o.wave_backend(), Ok(WaveBackend::Cpu));
        assert_eq!(o.wave_threads, Some(4));
        let o = parse("--wave-backend cpu").expect("valid");
        assert_eq!(o.wave_backend(), Ok(WaveBackend::Cpu));
        let o = parse("--headless cpu --ticks 1 --wave-backend cpu").expect("valid");
        assert_eq!(o.wave_backend(), Ok(WaveBackend::Cpu));
        let err = parse("--headless cpu --ticks 1 --wave-backend gpu").expect_err("no gpu");
        assert!(matches!(err, CliError::NoGpu(_)));
        assert!(err.to_string().contains("headless-cpu"), "{err}");
        assert!(matches!(
            parse("--wave-backend tpu"),
            Err(CliError::BadValue { .. })
        ));
        assert!(matches!(
            parse("--wave-threads -2"),
            Err(CliError::BadValue { .. })
        ));
    }

    #[test]
    fn screen_size() {
        let o = parse("--headless gpu --ticks 1 --screen-size 960x540").expect("valid");
        assert_eq!(o.screen_size, Some(UVec2::new(960, 540)));
        let o = parse("--screen-size 1280X720").expect("valid windowed");
        assert_eq!(o.screen_size, Some(UVec2::new(1280, 720)));
        assert_eq!(
            parse("--headless gpu --ticks 1").expect("ok").screen_size,
            None
        );
        for bad_size in [
            "960",
            "0x540",
            "960x",
            "x540",
            "-1x2",
            "9000x10",
            "960x540x1",
        ] {
            assert!(
                matches!(
                    parse(&format!(
                        "--headless gpu --ticks 1 --screen-size {bad_size}"
                    )),
                    Err(CliError::BadValue { .. })
                ),
                "{bad_size}"
            );
        }
        assert!(matches!(
            parse("--headless cpu --ticks 1 --screen-size 960x540"),
            Err(CliError::Conflict(_))
        ));
    }

    #[test]
    fn errors() {
        assert_eq!(parse("--seed"), Err(CliError::MissingValue("--seed")));
        assert!(matches!(parse("--seed -1"), Err(CliError::BadValue { .. })));
        assert!(matches!(
            parse("--headless vr"),
            Err(CliError::BadValue { .. })
        ));
        assert!(matches!(parse("--bogus"), Err(CliError::Unknown(_))));
        assert!(matches!(
            parse("--headless cpu"),
            Err(CliError::Conflict(_))
        ));
        assert!(matches!(
            parse("--agent stdio --replay r.pingrec"),
            Err(CliError::Conflict(_))
        ));
        assert!(parse("--headless cpu --help").expect("help").help);
        assert!(matches!(
            parse("--record r.pingrec"),
            Err(CliError::Conflict(_))
        ));
        let o = parse("--headless cpu --replay r.pingrec --record s.pingrec").expect("valid");
        assert_eq!(o.record, Some(PathBuf::from("s.pingrec")));
    }

    /// P6-05: the telemetry summary of a replay, and the windowed game's
    /// opt-in recording (off unless `--record-dir` is given).
    #[test]
    fn telemetry_flags() {
        let o = parse("--headless cpu --replay r.pingrec --summary s.json").expect("valid");
        assert_eq!(o.summary, Some(PathBuf::from("s.json")));
        let o = parse("--headless gpu --replay r.pingrec --summary s.json").expect("valid");
        assert_eq!(o.mode, RuntimeMode::HeadlessGpu);
        for conflict in [
            "--replay r.pingrec --summary s.json",
            "--headless cpu --ticks 5 --summary s.json",
            "--headless cpu --replay r.pingrec --summary s.json --record t.pingrec",
            "--headless cpu --replay r.pingrec --summary r.pingrec",
        ] {
            assert!(
                matches!(parse(conflict), Err(CliError::Conflict(_))),
                "{conflict}"
            );
        }
        assert_eq!(parse("").expect("windowed").record_dir, None);
        let o = parse("--record-dir playtests").expect("windowed opt-in");
        assert_eq!(o.mode, RuntimeMode::Windowed);
        assert_eq!(o.record_dir, Some(PathBuf::from("playtests")));
        assert!(parse("--dive --sector generated:1 --record-dir p").is_ok());
    }
}

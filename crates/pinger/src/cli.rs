//! Command-line launch options (P0-08). Hand-rolled: the surface is small and
//! agents and scripts depend on it, so every flag is listed in [`USAGE`].

use std::net::IpAddr;
use std::path::PathBuf;

use bevy::math::UVec2;

use crate::runtime::{MAX_SCREEN_SIDE, RuntimeMode};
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
  --record FILE           write a .pingrec of this run when it ends (headless)
  --replay FILE           play back a .pingrec and verify its checksums (headless)
  --sandbox               start in the wave/phosphor sandbox (phase 1; also F5 on the title)
  --dive                  start a dive in the test sector (also Enter on the title)
  --screen-size WxH       screen size in pixels: the headless-gpu render target and its
                          screenshots (default 960x540), or the window at scale factor 1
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
    /// Start in the phase-1 sandbox.
    pub sandbox: bool,
    /// Start a dive (P2-08).
    pub dive: bool,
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
        if self.sandbox && self.dive {
            return Err(CliError::Conflict("--sandbox and --dive are exclusive"));
        }
        if self.agent.is_some() && self.replay.is_some() {
            return Err(CliError::Conflict("--agent and --replay are exclusive"));
        }
        if self.agent_bind.is_some() && !matches!(self.agent, Some(AgentTransport::Tcp(_))) {
            return Err(CliError::Conflict("--agent-bind needs --agent tcp:PORT"));
        }
        if self.agent.is_some() {
            if !self.mode.is_headless() {
                return Err(CliError::Conflict(
                    "--agent needs --headless cpu|gpu (watching an agent in a window comes later)",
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
        if !self.mode.is_headless() && (self.replay.is_some() || self.record.is_some()) {
            return Err(CliError::Conflict(
                "--record and --replay need --headless for now (windowed replay viewing comes later)",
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

/// `WxH` with both sides in `1..=MAX_SCREEN_SIDE`.
fn parse_size(text: &str) -> Option<UVec2> {
    let (w, h) = text.split_once(['x', 'X'])?;
    let size = UVec2::new(w.parse().ok()?, h.parse().ok()?);
    let ok = |side: u32| (1..=MAX_SCREEN_SIDE).contains(&side);
    (ok(size.x) && ok(size.y)).then_some(size)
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
        ] {
            assert!(
                matches!(parse(conflict), Err(CliError::Conflict(_))),
                "{conflict}"
            );
        }
        let o = parse("--headless gpu --agent stdio --seed 3 --tunables t --wave-threads 1")
            .expect("defaults for resets");
        assert_eq!((o.seed, o.wave_threads), (3, Some(1)));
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
            parse("--replay r.pingrec"),
            Err(CliError::Conflict(_))
        ));
        let o = parse("--headless cpu --replay r.pingrec --record s.pingrec").expect("valid");
        assert_eq!(o.record, Some(PathBuf::from("s.pingrec")));
    }
}

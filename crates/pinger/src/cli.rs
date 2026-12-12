//! Command-line launch options (P0-08). Hand-rolled: the surface is small and
//! agents and scripts depend on it, so every flag is listed in [`USAGE`].

use std::path::PathBuf;

use crate::runtime::RuntimeMode;

/// Help text for `pinger --help`.
pub const USAGE: &str = "\
usage: pinger [options]

  (no options)            windowed game
  --headless cpu|gpu      run without a window (cpu: no GPU at all; gpu: offscreen rendering)
  --seed N                run seed (default 0)
  --ticks N               run N fixed ticks (60 per second), then exit (headless)
  --tunables DIR          load tunables from DIR instead of assets/tuning
  --agent stdio|tcp:PORT  serve the agent protocol (ADR 0008; P2-15)
  --record FILE           write a .pingrec of this run when it ends (headless)
  --replay FILE           play back a .pingrec and verify its checksums (headless)
  --sandbox               start in the wave/phosphor sandbox (phase 1; also F5 on the title)
  -h, --help              this text
";

/// How an agent connects (ADR 0008; implemented in P2-15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentTransport {
    /// JSON lines on stdin/stdout.
    Stdio,
    /// JSON lines over TCP on `127.0.0.1:<port>`.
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
    /// Replay file to play back and verify.
    pub replay: Option<PathBuf>,
    /// Write a replay of this run here.
    pub record: Option<PathBuf>,
    /// Start in the phase-1 sandbox.
    pub sandbox: bool,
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
                "--sandbox" => opts.sandbox = true,
                _ => return Err(CliError::Unknown(arg)),
            }
        }
        opts.validate()?;
        Ok(opts)
    }

    fn validate(&self) -> Result<(), CliError> {
        if self.help {
            return Ok(());
        }
        if self.agent.is_some() && self.replay.is_some() {
            return Err(CliError::Conflict("--agent and --replay are exclusive"));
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
    }

    #[test]
    fn agent_transports() {
        let o = parse("--headless gpu --agent tcp:7777").expect("valid");
        assert_eq!(o.mode, RuntimeMode::HeadlessGpu);
        assert_eq!(o.agent, Some(AgentTransport::Tcp(7777)));
        let o = parse("--headless cpu --agent stdio").expect("valid");
        assert_eq!(o.agent, Some(AgentTransport::Stdio));
        assert!(matches!(
            parse("--agent tcp:x"),
            Err(CliError::BadValue { .. })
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

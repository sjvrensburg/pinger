//! One playability dive (P4-11): the [`Completionist`] against a game
//! binary over stdio, in a generated sector.
//!
//! The game runs as a child process, `pinger --agent stdio --headless cpu
//! --no-record --wave-threads 1` (one solver thread: a batch runs several
//! dives at once, one process each). The run picks the sector with a `dive`
//! tunables override, `(sector: Generated(campaign: Some(seed), index:
//! sector, retries: 0))`: attempt 0 of a campaign is the campaign seed
//! itself, so the game dives exactly the sector `trenchgen --seed seed
//! --sector sector` makes (with no retries a rejected seed falls back to the
//! test sector; the caller compares [`CompletionistStats::recorder_sites`]
//! with the generator's placements to catch that). The run seed is the same
//! seed.
//!
//! `trenchgen --batch K --playability` (`pinger_procgen`) runs this over the
//! accepted seeds of a batch (open question Q133).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use pinger_agent_protocol::PingRec;
use pinger_agent_protocol::client::ProcessClient;

use crate::completionist::{Completionist, CompletionistConfig, CompletionistStats};
use crate::runner::{RunOutcome, RunReport, run_oracle};

/// One dive to play.
#[derive(Debug, Clone)]
pub struct DiveSpec {
    /// The game binary.
    pub game: PathBuf,
    /// Campaign seed (and run seed).
    pub seed: u64,
    /// Sector index.
    pub sector: u32,
    /// Further tunables overrides (file stem → RON), e.g. `procgen`.
    pub tunables: BTreeMap<String, String>,
    /// Where the game writes the run's `.pingrec`; `None`: nowhere.
    pub replay: Option<PathBuf>,
    /// The bot's knobs.
    pub bot: CompletionistConfig,
}

impl DiveSpec {
    /// Seed `seed`, sector `sector` with `game`, defaults otherwise.
    pub fn new(game: impl Into<PathBuf>, seed: u64, sector: u32) -> Self {
        Self {
            game: game.into(),
            seed,
            sector,
            tunables: BTreeMap::new(),
            replay: None,
            bot: CompletionistConfig::default(),
        }
    }

    /// No creatures in the dive (the `creatures` override
    /// [`NO_CREATURES`]): the generator's half of the check, the route and
    /// the resources without the stealth.
    pub fn without_creatures(mut self) -> Self {
        self.tunables
            .insert("creatures".to_string(), NO_CREATURES.to_string());
        self
    }
}

/// The `creatures` tunables text that spawns none.
pub const NO_CREATURES: &str = "(spawn: false)";

/// The `dive` tunables text that dives sector `sector` of campaign `seed`,
/// attempt 0 only.
pub fn dive_tunable(seed: u64, sector: u32) -> String {
    format!("(sector: Generated(campaign: Some({seed}), index: {sector}, retries: 0))")
}

/// What one dive came to.
#[derive(Debug, Clone)]
pub struct DiveResult {
    /// Campaign seed.
    pub seed: u64,
    /// Sector index.
    pub sector: u32,
    /// The runner's report.
    pub report: RunReport,
    /// The bot's findings.
    pub stats: CompletionistStats,
    /// The replay's last checkpoint checksum (with a replay).
    pub checksum: Option<String>,
    /// Starting the game failed.
    pub spawn_error: Option<String>,
}

impl DiveResult {
    /// Every recorder recovered and extracted.
    pub fn completed(&self) -> bool {
        self.stats.completed()
    }

    /// Why not, in a few words.
    pub fn failure_cause(&self) -> Option<String> {
        if let Some(e) = &self.spawn_error {
            return Some(format!("game did not start: {e}"));
        }
        if self.completed() {
            return None;
        }
        match &self.report.outcome {
            RunOutcome::Completed | RunOutcome::PolicyFailed(_) => self.stats.failure_cause(),
            other => Some(format!("{other:?}")),
        }
    }
}

/// The command that starts `game` as an agent server for one batch dive:
/// `--agent stdio --headless cpu --no-record --wave-threads 1`, no display,
/// stderr discarded (also `pinger-playtest`'s, P6-10).
pub fn agent_command(game: &Path) -> Command {
    let mut cmd = Command::new(game);
    cmd.args([
        "--agent",
        "stdio",
        "--headless",
        "cpu",
        "--no-record",
        "--wave-threads",
        "1",
    ])
    .env_remove("DISPLAY")
    .env_remove("WAYLAND_DISPLAY")
    .stderr(Stdio::null());
    cmd
}

/// Play one dive. See the [module docs](self).
pub fn play(spec: &DiveSpec) -> DiveResult {
    let cmd = agent_command(&spec.game);
    let mut bot = Completionist::new(spec.bot.clone());
    let mut config = Completionist::run_config(spec.seed);
    config
        .tunables
        .insert("dive".into(), dive_tunable(spec.seed, spec.sector));
    config.tunables.extend(spec.tunables.clone());
    config.replay_path = spec.replay.as_ref().map(|p| p.display().to_string());
    let mut client = match ProcessClient::spawn(cmd) {
        Ok(c) => c,
        Err(e) => {
            return DiveResult {
                seed: spec.seed,
                sector: spec.sector,
                report: RunReport::empty("completionist"),
                stats: bot.stats().clone(),
                checksum: None,
                spawn_error: Some(format!("{}: {e}", spec.game.display())),
            };
        }
    };
    let report = run_oracle(&mut client, &mut bot, &config);
    let _ = client.close();
    let checksum = report
        .replay_path
        .as_deref()
        .and_then(|p| last_checksum(Path::new(p)));
    DiveResult {
        seed: spec.seed,
        sector: spec.sector,
        report,
        stats: bot.stats().clone(),
        checksum,
        spawn_error: None,
    }
}

/// The last checkpoint checksum of the replay at `path`.
pub fn last_checksum(path: &Path) -> Option<String> {
    let rec = PingRec::load(path).ok()?;
    rec.checkpoints
        .last()
        .map(|c| format!("{}@{}", c.checksum, c.tick))
}

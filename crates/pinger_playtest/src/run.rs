//! One playtest run: the bot against the game binary over stdio, then the
//! telemetry summary of its replay, then its metrics, written as
//! `runs/<id>.json`.
//!
//! The files of a run, under the output directory:
//! * `replays/<id>.pingrec`: the replay (the game writes it when the run
//!   ends; `scripts/replay-video.sh` renders it);
//! * `summaries/<id>.json`: `pinger --headless cpu --replay ... --summary`
//!   of it (P6-05);
//! * `runs/<id>.json`: the [`RunRecord`]: what the bot did, the summary's
//!   metrics. Deterministic: the same run gives the same bytes (no
//!   wall-clock time in it; that goes to `timing.tsv`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use pinger_agent_protocol::PingRec;
use pinger_agent_protocol::client::ProcessClient;
use pinger_agent_protocol::telemetry::TelemetrySummary;
use pinger_bots::playability::agent_command;
use pinger_bots::{
    Briefing, Cadence, Cautious, Completionist, CompletionistConfig, Navigator, NavigatorConfig,
    Quiet, Reckless, RunConfig, RunLimits, RunOutcome, RunReport, Stealthy, WaypointPilot, run,
    run_oracle,
};
use serde::{Deserialize, Serialize};

use pinger_core::Seed;
use pinger_procgen::{GenConfig, chart};

use crate::matrix::{Agent, GENERATED_RETRIES, RunSpec};
use crate::metrics::{DiveMetrics, MetricRules, dive_metrics};
use crate::tunables::{FieldKey, get_field};

/// Value of [`RunRecord::format`].
pub const RUN_FORMAT: &str = "pinger-playtest-run";

/// Version of the run format.
pub const RUN_VERSION: u32 = 1;

/// The fair bots' limits in a playtest: the game decides death (no hull
/// limit of the harness), 30 game minutes for the ring route, a stall
/// after 3 minutes without progress.
pub fn fair_limits() -> RunLimits {
    RunLimits {
        max_game_s: 1800.0,
        stall_s: 180.0,
        max_hull_loss_pct: 101.0,
        max_idle_batches: 50,
    }
}

/// What the bot made of its run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotOutcome {
    /// `completed`, `policy_failed`, `crash`, `stall`, `hull_damage`,
    /// `timeout`, `aborted`, `game_exited`, `not_started`.
    pub kind: String,
    /// The runner's verdict in words.
    pub detail: String,
    /// The agent's goal was met: the route flown alive (fair bots), or
    /// every recorder recovered and extracted (completionist).
    pub goal_met: bool,
    /// Game seconds played.
    pub game_s: f64,
    /// Requests sent.
    pub requests: u64,
    /// Pings requested: tick, sweep.
    pub pings_requested: [u32; 2],
    /// Pings refused (no charge).
    pub pings_refused: u32,
    /// Hull impacts felt.
    pub impacts: u32,
    /// Hull at the end, percent.
    pub hull_pct: f32,
    /// The policy's progress value at the end.
    pub progress: f64,
    /// Agent-specific counters (cautious: alerts, drops; completionist:
    /// recorders, hides, ...).
    pub stats: serde_json::Value,
}

/// One run's result: `runs/<id>.json`. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    /// [`RUN_FORMAT`].
    pub format: String,
    /// [`RUN_VERSION`].
    pub version: u32,
    /// The run id (file stem).
    pub id: String,
    /// The agent.
    pub agent: String,
    /// The run seed.
    pub seed: u64,
    /// The variant's label (`speed=60`).
    pub variant: String,
    /// The variant's settings, `(key, value)`.
    pub settings: Vec<(String, String)>,
    /// `test` or `generated`.
    pub sector: String,
    /// `fair` or `oracle`.
    pub channel: String,
    /// What the bot did.
    pub bot: BotOutcome,
    /// The replay, relative to the output directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay: Option<String>,
    /// The telemetry summary, relative to the output directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The summary re-run reproduced the replay's checksums.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay_ok: Option<bool>,
    /// The replay's last checkpoint, `checksum@tick`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checksum: Option<String>,
    /// The dive's metrics (the first dive of the summary).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<DiveMetrics>,
    /// What went wrong around the run (spawn, replay, summary), if anything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

impl RunRecord {
    /// The agent met its goal.
    pub fn goal_met(&self) -> bool {
        self.bot.goal_met
    }

    /// The sub was lost (the dive ended in death).
    pub fn died(&self) -> bool {
        self.death_cause().is_some()
    }

    /// Why the sub was lost.
    pub fn death_cause(&self) -> Option<&str> {
        self.metrics.as_ref().and_then(|m| m.death_cause.as_deref())
    }

    /// Pretty JSON with a newline.
    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("a run record serialises");
        s.push('\n');
        s
    }

    /// Read `path`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let r: Self =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if r.format != RUN_FORMAT || r.version != RUN_VERSION {
            return Err(format!(
                "{}: not a {RUN_FORMAT} v{RUN_VERSION} file",
                path.display()
            ));
        }
        Ok(r)
    }
}

/// Where and with what runs play.
#[derive(Debug, Clone)]
pub struct RunContext {
    /// The game binary.
    pub game: PathBuf,
    /// The output directory (absolute paths are passed to the game).
    pub out: PathBuf,
    /// The metric windows.
    pub rules: MetricRules,
    /// The shipped tunables (`assets/tuning`): `procgen.ron` there, unless
    /// the variant overrides it, is what a generated sector's chart is
    /// made from.
    pub tuning: PathBuf,
    /// The fair bots fly the contract in the test sector too (its ring
    /// route with a stop at each recorder, ending at the buoy) instead of
    /// the plain ring route: like for like with a generated sector.
    pub contract: bool,
}

impl RunContext {
    /// `out/runs/<id>.json`.
    pub fn record_path(&self, id: &str) -> PathBuf {
        self.out.join("runs").join(format!("{id}.json"))
    }

    fn replay_rel(id: &str) -> String {
        format!("replays/{id}.pingrec")
    }

    fn summary_rel(id: &str) -> String {
        format!("summaries/{id}.json")
    }
}

fn outcome_kind(o: &RunOutcome) -> &'static str {
    match o {
        RunOutcome::Completed => "completed",
        RunOutcome::PolicyFailed(_) => "policy_failed",
        RunOutcome::Crash(_) => "crash",
        RunOutcome::Stall { .. } => "stall",
        RunOutcome::HullDamage { .. } => "hull_damage",
        RunOutcome::Timeout => "timeout",
        RunOutcome::Aborted(_) => "aborted",
        RunOutcome::GameExited => "game_exited",
    }
}

fn outcome_detail(o: &RunOutcome) -> String {
    match o {
        RunOutcome::PolicyFailed(s) | RunOutcome::Crash(s) | RunOutcome::Aborted(s) => s.clone(),
        other => format!("{other:?}"),
    }
}

fn bot_outcome(report: &RunReport, goal_met: bool, stats: serde_json::Value) -> BotOutcome {
    BotOutcome {
        kind: outcome_kind(&report.outcome).into(),
        detail: outcome_detail(&report.outcome),
        goal_met,
        game_s: report.game_s,
        requests: report.requests,
        pings_requested: [report.pings_requested.tick, report.pings_requested.sweep],
        pings_refused: report.pings_refused,
        impacts: report.impacts,
        hull_pct: report.hull_pct,
        progress: report.progress,
        stats,
    }
}

/// The briefing the fair bots fly for `spec` (open question Q180): the
/// test sector's ring route (with `contract`: the contract there, the ring
/// with a stop at each recorder and the buoy), or the contract's chart of the generated
/// sector the game will dive (`pinger_procgen::chart`: the same seed,
/// retries and `procgen.ron`, the variant's if it overrides the file). A
/// campaign the generator rejects every time is dived in the test sector,
/// so it gets that briefing.
pub fn briefing_for(spec: &RunSpec, tuning: &Path, contract: bool) -> Result<Briefing, String> {
    let test = || {
        if contract {
            chart::test_sector_contract(&pinger_trench::fixtures::test_sector())
        } else {
            Briefing::test_sector()
        }
    };
    let Some(index) = spec.sector.index() else {
        return Ok(test());
    };
    let text = match spec.variant.overrides.get("procgen") {
        Some(t) => t.clone(),
        None => {
            let path = tuning.join("procgen.ron");
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?
        }
    };
    let cfg = GenConfig::from_ron(&text).map_err(|e| format!("procgen.ron: {e}"))?;
    match chart::accepted(Seed(spec.seed), index, &cfg, GENERATED_RETRIES)
        .map_err(|e| format!("procgen.ron: {e}"))?
    {
        Some((sector, _)) => chart::contract_chart(&sector)
            .ok_or_else(|| format!("seed {}: no way to a recorder or the buoy", spec.seed)),
        None => Ok(test()),
    }
}

/// A fair bot reached its route's end with the dive still on (a contract
/// chart ends in extraction).
fn route_done(report: &RunReport) -> bool {
    report.outcome == RunOutcome::Completed
        && report
            .last_observation
            .as_ref()
            .is_none_or(|o| o.dive_end.is_none())
}

/// Play `spec`'s bot against the game; `None` and the error if the game
/// did not start.
fn play_bot(
    spec: &RunSpec,
    ctx: &RunContext,
    replay: &Path,
) -> Result<(RunReport, bool, serde_json::Value), String> {
    let mut game = ProcessClient::spawn(agent_command(&ctx.game))
        .map_err(|e| format!("starting {}: {e}", ctx.game.display()))?;
    let config = |mut cfg: RunConfig| {
        cfg.tunables = spec.tunables();
        cfg.replay_path = Some(replay.display().to_string());
        cfg
    };
    let fair = |mut cfg: RunConfig| {
        cfg.limits = fair_limits();
        config(cfg)
    };
    let briefing = if spec.agent.flies_route() {
        Some(briefing_for(spec, &ctx.tuning, ctx.contract)?)
    } else {
        None
    };
    let briefing = || briefing.clone().unwrap_or_else(Briefing::test_sector);
    let out = match spec.agent {
        Agent::Cautious => {
            let mut bot = Cautious::new(briefing());
            let r = run(&mut game, &mut bot, &fair(Cautious::run_config(spec.seed)));
            let st = bot.stats();
            let pilot = bot.pilot().stats();
            let stats = serde_json::json!({
                "recorders_aboard": pilot.recorders_aboard,
                "extracted": pilot.extracted,
                "dock_escapes": pilot.dock_escapes,
                "alerts": st.alerts,
                "drops": st.drops,
                "drops_under_threat": st.drops_under_threat,
                "closings": st.closings,
                "first_threat_s": st.first_threat_s,
            });
            let done = route_done(&r) && bot.pilot().goal_met();
            (r, done, stats)
        }
        Agent::Reckless => {
            let mut bot = Reckless::new(briefing());
            let r = run(&mut game, &mut bot, &fair(Reckless::run_config(spec.seed)));
            let done = route_done(&r) && bot.pilot().goal_met();
            let pilot = bot.pilot().stats();
            let stats = serde_json::json!({
                "recorders_aboard": pilot.recorders_aboard,
                "extracted": pilot.extracted,
                "dock_escapes": pilot.dock_escapes,
            });
            (r, done, stats)
        }
        Agent::WaypointPilot => {
            let mut bot = WaypointPilot::new(briefing());
            let r = run(
                &mut game,
                &mut bot,
                &fair(WaypointPilot::run_config(spec.seed)),
            );
            let st = bot.stats();
            let stats = serde_json::json!({
                "recorders_aboard": st.recorders_aboard,
                "extracted": st.extracted,
                "dock_escapes": st.dock_escapes,
                "fixes": st.fixes,
                "fix_correction_m": st.fix_correction_m,
                "unsticks": st.unsticks,
                "flood_blows": st.flood_blows,
                "retrims": st.retrims,
            });
            let done = route_done(&r) && bot.goal_met();
            (r, done, stats)
        }
        Agent::Quiet => {
            let mut bot = Quiet::new(briefing());
            let r = run(&mut game, &mut bot, &config(Quiet::run_config(spec.seed)));
            let done = route_done(&r) && bot.pilot().goal_met();
            let pilot = bot.pilot().stats();
            let stats = serde_json::json!({
                "recorders_aboard": pilot.recorders_aboard,
                "extracted": pilot.extracted,
                "dock_escapes": pilot.dock_escapes,
            });
            (r, done, stats)
        }
        Agent::Stealthy => {
            let mut bot = Stealthy::new(briefing());
            let r = run(
                &mut game,
                &mut bot,
                &config(Stealthy::run_config(spec.seed)),
            );
            let done = route_done(&r) && bot.pilot().goal_met();
            let pilot = bot.pilot().stats();
            let st = bot.stats();
            let stats = serde_json::json!({
                "recorders_aboard": pilot.recorders_aboard,
                "extracted": pilot.extracted,
                "dock_escapes": pilot.dock_escapes,
                "darks": st.darks,
                "dark_s": st.dark_s,
                "flees": st.flees,
                "gave_up": st.gave_up,
            });
            (r, done, stats)
        }
        Agent::Navigator | Agent::NavigatorSparing => {
            let mut bot = if spec.agent == Agent::NavigatorSparing {
                Navigator::with_config(NavigatorConfig {
                    cadence: Cadence::sparing(),
                    ..NavigatorConfig::default()
                })
            } else {
                Navigator::new()
            };
            let r = run(
                &mut game,
                &mut bot,
                &config(Navigator::run_config(spec.seed)),
            );
            let done = r.outcome == RunOutcome::Completed && bot.goal_met();
            let st = bot.stats();
            let react = bot.stealth_stats();
            let stats = serde_json::json!({
                "recorders_aboard": st.recorders_aboard,
                "recorders_total": st.recorders_total,
                "extracted": st.extracted,
                "lost": st.lost,
                "ticks": st.ticks,
                "sweeps": st.sweeps,
                "pings_run": st.by_reason[0],
                "pings_age": st.by_reason[1],
                "pings_at_end": st.by_reason[2],
                "pings_stuck": st.by_reason[3],
                "pings_look": st.by_reason[4],
                "fixes": st.fixes,
                "air_calls": st.air_calls,
                "legs": st.legs,
                "beacon_sightings": st.beacon_sightings,
                "arrivals": st.arrivals,
                "stuck": st.stuck,
                "dock_escapes": bot.helm().stats().dock_escapes,
                "darks": react.darks,
                "dark_s": react.dark_s,
                "flees": react.flees,
                "gave_up": react.gave_up,
            });
            (r, done, stats)
        }
        Agent::Completionist => {
            let mut bot = Completionist::new(CompletionistConfig::default());
            let r = run_oracle(
                &mut game,
                &mut bot,
                &config(Completionist::run_config(spec.seed)),
            );
            let st = bot.stats();
            let stats = serde_json::json!({
                "recovered": st.recovered,
                "recorders_total": st.recorders_total,
                "failure": st.failure_cause(),
                "hides": st.hides,
                "dark_s": st.dark_s,
                "replans": st.replans,
                "latched": st.latched,
            });
            (r, st.completed(), stats)
        }
    };
    let _ = game.close();
    Ok(out)
}

/// `game --headless cpu --replay replay --summary summary`: whether it
/// reproduced the checksums (exit 0).
fn summarize(game: &Path, replay: &Path, summary: &Path) -> Result<bool, String> {
    let status = Command::new(game)
        .args(["--headless", "cpu", "--wave-threads", "1", "--replay"])
        .arg(replay)
        .arg("--summary")
        .arg(summary)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("summary of {}: {e}", replay.display()))?;
    if !summary.exists() {
        return Err(format!(
            "summary of {} not written ({status})",
            replay.display()
        ));
    }
    Ok(status.success())
}

/// Play `spec` and write its record, replay and summary under `ctx.out`.
/// Returns the record and the wall-clock seconds it took.
pub fn execute(spec: &RunSpec, ctx: &RunContext) -> (RunRecord, f64) {
    let started = Instant::now();
    let id = spec.id();
    for dir in ["runs", "replays", "summaries"] {
        let _ = std::fs::create_dir_all(ctx.out.join(dir));
    }
    let replay_rel = RunContext::replay_rel(&id);
    let summary_rel = RunContext::summary_rel(&id);
    let replay = ctx.out.join(&replay_rel);
    let summary = ctx.out.join(&summary_rel);
    let mut record = RunRecord {
        format: RUN_FORMAT.into(),
        version: RUN_VERSION,
        id: id.clone(),
        agent: spec.agent.name().into(),
        seed: spec.seed,
        variant: spec.variant.label.clone(),
        settings: spec.variant.settings.clone(),
        sector: spec.sector.name().into(),
        channel: if spec.agent.is_fair() {
            "fair"
        } else {
            "oracle"
        }
        .into(),
        bot: BotOutcome {
            kind: "not_started".into(),
            detail: String::new(),
            goal_met: false,
            game_s: 0.0,
            requests: 0,
            pings_requested: [0; 2],
            pings_refused: 0,
            impacts: 0,
            hull_pct: 100.0,
            progress: 0.0,
            stats: serde_json::Value::Null,
        },
        replay: None,
        summary: None,
        replay_ok: None,
        checksum: None,
        metrics: None,
        errors: Vec::new(),
    };
    let _ = std::fs::remove_file(&summary);
    match play_bot(spec, ctx, &replay) {
        Err(e) => record.errors.push(e),
        Ok((report, goal, stats)) => {
            record.bot = bot_outcome(&report, goal, stats);
            if let Some(e) = report.replay_error {
                record.errors.push(format!("replay not written: {e}"));
            }
        }
    }
    if replay.exists() {
        record.replay = Some(replay_rel);
        match PingRec::load(&replay) {
            Err(e) => record.errors.push(format!("reading the replay: {e}")),
            Ok(rec) => {
                record.checksum = rec
                    .checkpoints
                    .last()
                    .map(|c| format!("{}@{}", c.checksum, c.tick));
                match summarize(&ctx.game, &replay, &summary).and_then(|ok| {
                    TelemetrySummary::load(&summary)
                        .map(|s| (ok, s))
                        .map_err(|e| format!("{}: {e}", summary.display()))
                }) {
                    Err(e) => record.errors.push(e),
                    Ok((ok, s)) => {
                        record.summary = Some(summary_rel);
                        record.replay_ok = Some(ok);
                        if !ok {
                            record
                                .errors
                                .push("the replay diverged when summarised".into());
                        }
                        match s.dives.first() {
                            Some(d) => {
                                record.metrics = Some(dive_metrics(d, &rec.commands, &ctx.rules))
                            }
                            None => record.errors.push("no dive in the recording".into()),
                        }
                    }
                }
            }
        }
    }
    let path = ctx.record_path(&id);
    if let Err(e) = std::fs::write(&path, record.to_json()) {
        record.errors.push(format!("{}: {e}", path.display()));
    }
    (record, started.elapsed().as_secs_f64())
}

/// The variant label of a recording: its sound speed, `speed=90` (the
/// `wave` tunables in its header), as a matrix with `--tunables speed=...`
/// labels it; `default` if the header has none.
pub fn recording_variant(rec: &PingRec) -> String {
    let key = FieldKey::parse("speed").expect("the speed alias parses");
    rec.header
        .tunables
        .get(&key.stem)
        .and_then(|t| get_field(t, &key.path))
        .map_or_else(
            || "default".to_string(),
            |v| format!("speed={}", v.trim().trim_end_matches(".0")),
        )
}

/// Summarise a recording made by anyone (P6-06: a human's
/// `--record-dir` session) and turn each of its dives into a record of
/// agent `human` (id `human_<file stem>_d<dive>`), written as
/// `runs/<id>.json` like a bot run's. The goal is the contract: the
/// debrief's success (every recorder recovered and extracted).
pub fn summarize_recording(path: &Path, ctx: &RunContext) -> Vec<RunRecord> {
    for dir in ["runs", "summaries"] {
        let _ = std::fs::create_dir_all(ctx.out.join(dir));
    }
    let stem = path.file_stem().map_or_else(
        || "recording".to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    let base_id = format!("human_{stem}");
    let summary_rel = RunContext::summary_rel(&base_id);
    let summary = ctx.out.join(&summary_rel);
    let mut base = RunRecord {
        format: RUN_FORMAT.into(),
        version: RUN_VERSION,
        id: base_id.clone(),
        agent: "human".into(),
        seed: 0,
        variant: "default".into(),
        settings: Vec::new(),
        sector: String::new(),
        channel: String::new(),
        bot: BotOutcome {
            kind: "not_summarised".into(),
            detail: String::new(),
            goal_met: false,
            game_s: 0.0,
            requests: 0,
            pings_requested: [0; 2],
            pings_refused: 0,
            impacts: 0,
            hull_pct: 100.0,
            progress: 0.0,
            stats: serde_json::Value::Null,
        },
        replay: Some(
            std::fs::canonicalize(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .display()
                .to_string(),
        ),
        summary: None,
        replay_ok: None,
        checksum: None,
        metrics: None,
        errors: Vec::new(),
    };
    let rec = match PingRec::load(path) {
        Ok(r) => r,
        Err(e) => {
            base.errors.push(format!("{}: {e}", path.display()));
            return vec![base];
        }
    };
    base.seed = rec.header.seed;
    base.channel = rec.header.channel.clone();
    base.variant = recording_variant(&rec);
    base.checksum = rec
        .checkpoints
        .last()
        .map(|c| format!("{}@{}", c.checksum, c.tick));
    let s = match summarize(&ctx.game, path, &summary).and_then(|ok| {
        TelemetrySummary::load(&summary)
            .map(|s| (ok, s))
            .map_err(|e| format!("{}: {e}", summary.display()))
    }) {
        Ok((ok, s)) => {
            base.summary = Some(summary_rel);
            base.replay_ok = Some(ok);
            s
        }
        Err(e) => {
            base.errors.push(e);
            return vec![base];
        }
    };
    let mut out = Vec::new();
    for d in &s.dives {
        let mut r = base.clone();
        r.id = format!("{base_id}_d{}", d.index);
        r.sector = match d.sector {
            pinger_agent_protocol::telemetry::SectorRef::Test => "test".into(),
            _ => "generated".into(),
        };
        let m = dive_metrics(d, &rec.commands, &ctx.rules);
        r.bot.kind = serde_json::to_value(d.outcome)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        r.bot.goal_met = d.debrief.as_ref().is_some_and(|b| b.success);
        r.bot.game_s = m.dive_s;
        r.bot.impacts = m.impacts;
        r.bot.hull_pct = m.resources.map_or(100.0, |x| x.hull_end_pct);
        r.metrics = Some(m);
        let p = ctx.record_path(&r.id);
        if let Err(e) = std::fs::write(&p, r.to_json()) {
            r.errors.push(format!("{}: {e}", p.display()));
        }
        out.push(r);
    }
    if out.is_empty() {
        base.errors.push("no dive in the recording".into());
        out.push(base);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix::SectorKind;
    use crate::tunables::Variant;

    fn spec(sector: SectorKind, procgen: Option<&str>) -> RunSpec {
        RunSpec {
            agent: Agent::WaypointPilot,
            seed: 1,
            variant: Variant {
                label: "default".into(),
                settings: Vec::new(),
                overrides: procgen
                    .map(|t| ("procgen".to_string(), t.to_string()))
                    .into_iter()
                    .collect(),
            },
            sector,
        }
    }

    fn tuning() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning")
    }

    #[test]
    fn the_test_sector_briefing_is_the_ring_or_the_contract() {
        let ring = briefing_for(&spec(SectorKind::Test, None), &tuning(), false).expect("ring");
        assert_eq!(ring, Briefing::test_sector());
        assert!(!ring.is_contract());
        let contract =
            briefing_for(&spec(SectorKind::Test, None), &tuning(), true).expect("contract");
        assert!(contract.is_contract());
    }

    #[test]
    fn a_generated_sector_gets_the_chart_of_the_sector_the_game_dives() {
        let got =
            briefing_for(&spec(SectorKind::Generated, None), &tuning(), false).expect("chart");
        let cfg = GenConfig::load(&tuning().join("procgen.ron")).expect("procgen.ron");
        let (sector, _) = chart::accepted(Seed(1), 0, &cfg, GENERATED_RETRIES)
            .expect("valid")
            .expect("accepted");
        assert_eq!(Some(got), chart::contract_chart(&sector));
    }

    #[test]
    fn a_bad_procgen_override_is_an_error_not_a_wrong_chart() {
        let err = briefing_for(
            &spec(SectorKind::Generated, Some("(nonsense")),
            &tuning(),
            false,
        )
        .expect_err("bad RON");
        assert!(err.contains("procgen.ron"), "{err}");
    }
}

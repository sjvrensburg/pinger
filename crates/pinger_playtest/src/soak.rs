//! Soak test (P6-07): one game process plays dive after dive through the
//! whole dive flow, and its perf log (`pinger --perf-log`, the game's
//! `perf` module) is checked for leaks.
//!
//! * [`run_soak`] drives a game over any [`Transport`]: it resets once (the
//!   oracle channel, so the [`Completionist`] can fly), then loops
//!   `title` → `new_dive` → `briefing` → `start_dive` → the dive (a fresh
//!   Completionist each time; abandoned from the pause menu after
//!   [`SoakConfig::max_dive_s`]) → `extraction` → `debrief` → `title`. On each
//!   title it first idles [`SoakConfig::title_settle_ticks`], so the perf
//!   log has rows taken on the title screen: the points that are compared.
//! * [`PerfLog`] reads the CSV; [`LeakCheck`] compares the title rows of
//!   the first lap with those of the last (entities, assets, RSS, GPU
//!   memory) and fits the RSS trend over all title rows.
//!
//! `pinger-soak` (`src/bin/pinger-soak.rs`, `scripts/soak.sh`) is the
//! command line; the game test `agent_soak_short` runs a short version.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Instant;

use pinger_agent_protocol::{
    Channel, DebriefReport, ObservationMsg, PROTOCOL_VERSION, Request, Response, UiCommand,
};
use pinger_bots::{Completionist, CompletionistConfig, OraclePolicy, PolicyStatus, Transport};

/// What a soak does.
#[derive(Debug, Clone, PartialEq)]
pub struct SoakConfig {
    /// The run seed (`reset.seed`).
    pub seed: u64,
    /// Tunables overrides (`reset.tunables`), e.g. the `dive` sector.
    pub tunables: BTreeMap<String, String>,
    /// Stop on the title after this many dives (`None`: no limit).
    pub max_dives: Option<u32>,
    /// Stop on the title once this much wall-clock time has passed.
    pub max_wall_s: f64,
    /// Abandon a dive (pause menu) after this many game seconds.
    pub max_dive_s: f64,
    /// Ticks idled on each title screen before the next dive (≥ the perf
    /// log's 60-frame row interval, so each lap has a title row).
    pub title_settle_ticks: u64,
}

impl Default for SoakConfig {
    fn default() -> Self {
        Self {
            seed: 1,
            tunables: BTreeMap::new(),
            max_dives: None,
            max_wall_s: 30.0 * 60.0,
            max_dive_s: 15.0 * 60.0,
            title_settle_ticks: 150,
        }
    }
}

/// One dive of a soak.
#[derive(Debug, Clone, PartialEq)]
pub struct Lap {
    /// 1-based.
    pub index: u32,
    /// Game seconds when the dive screen showed.
    pub start_s: f64,
    /// Game seconds when the debrief showed.
    pub end_s: f64,
    /// The soak abandoned it ([`SoakConfig::max_dive_s`]).
    pub abandoned: bool,
    /// The debrief's numbers.
    pub debrief: Option<DebriefReport>,
}

/// What a soak came to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SoakRun {
    /// Finished dives, in order.
    pub laps: Vec<Lap>,
    /// The game tick at the end.
    pub tick: u64,
    /// Wall-clock seconds.
    pub wall_s: f64,
    /// Why it stopped early (a transport or protocol failure).
    pub error: Option<String>,
}

impl fmt::Display for SoakRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} dives, {:.0} game s ({} ticks) in {:.0} wall s",
            self.laps.len(),
            self.tick as f64 / 60.0,
            self.tick,
            self.wall_s
        )?;
        if let Some(e) = &self.error {
            write!(f, "; stopped: {e}")?;
        }
        Ok(())
    }
}

/// Where the driver is in a lap.
#[derive(Debug, Default)]
struct LapState {
    bot: Option<Completionist>,
    start_s: Option<f64>,
    settled: bool,
    abandoning: bool,
}

/// Run a soak over `transport` (see the [module docs](self)). `log` gets
/// one line per finished dive.
pub fn run_soak(
    transport: &mut dyn Transport,
    cfg: &SoakConfig,
    log: &mut dyn FnMut(&str),
) -> SoakRun {
    let started = Instant::now();
    let mut run = SoakRun::default();
    if let Err(e) = soak_loop(transport, cfg, log, &mut run, started) {
        run.error = Some(e);
    }
    run.wall_s = started.elapsed().as_secs_f64();
    run
}

fn send(transport: &mut dyn Transport, req: &Request) -> Result<Response, String> {
    match transport.send(req) {
        Ok(Response::Error { code, message }) => Err(format!("{req:?}: {code:?}: {message}")),
        Ok(r) => Ok(r),
        Err(e) => Err(format!("transport: {e}")),
    }
}

/// Send `reqs`; the newest observation among the answers, else a fresh one.
fn send_all(transport: &mut dyn Transport, reqs: &[Request]) -> Result<ObservationMsg, String> {
    let mut newest = None;
    for req in reqs {
        if let Response::Observation(o) = send(transport, req)? {
            newest = Some(*o);
        }
    }
    match newest {
        Some(o) => Ok(o),
        None => match send(transport, &Request::Observe)? {
            Response::Observation(o) => Ok(*o),
            other => Err(format!("observe was answered {other:?}")),
        },
    }
}

fn ui(id: &str, ticks: u64) -> Vec<Request> {
    vec![
        Request::Act {
            pilot: None,
            ui: vec![UiCommand::Select { id: id.into() }],
        },
        Request::Step { ticks },
    ]
}

fn soak_loop(
    transport: &mut dyn Transport,
    cfg: &SoakConfig,
    log: &mut dyn FnMut(&str),
    run: &mut SoakRun,
    started: Instant,
) -> Result<(), String> {
    match send(
        transport,
        &Request::Hello {
            protocol_version: PROTOCOL_VERSION,
            client: "soak".into(),
        },
    )? {
        Response::Hello { .. } => {}
        other => return Err(format!("hello was answered {other:?}")),
    }
    let mut obs = match send(
        transport,
        &Request::Reset {
            seed: Some(cfg.seed),
            tunables: cfg.tunables.clone(),
            backend: None,
            channel: Channel::Oracle,
            obs: Completionist::run_config(cfg.seed).obs,
            salient: Vec::new(),
        },
    )? {
        Response::Observation(o) => *o,
        other => return Err(format!("reset was answered {other:?}")),
    };
    let mut lap = LapState::default();
    loop {
        run.tick = obs.tick;
        let reqs = match obs.screen.as_str() {
            "title" => {
                let done = cfg.max_dives.is_some_and(|n| run.laps.len() >= n as usize)
                    || started.elapsed().as_secs_f64() >= cfg.max_wall_s;
                if lap.settled && done {
                    return Ok(());
                }
                if lap.settled {
                    lap = LapState::default();
                    ui("new_dive", 3)
                } else {
                    lap.settled = true;
                    vec![Request::Step {
                        ticks: cfg.title_settle_ticks,
                    }]
                }
            }
            "briefing" => ui("start_dive", 3),
            "paused" if lap.abandoning => ui("abandon_dive", 3),
            "paused" => ui("resume", 1),
            "settings" | "controls" | "credits" | "recorder" => ui("back", 1),
            "extraction" => ui("continue", 2),
            "debrief" => {
                let start_s = lap.start_s.unwrap_or(obs.time_s);
                let l = Lap {
                    index: run.laps.len() as u32 + 1,
                    start_s,
                    end_s: obs.time_s,
                    abandoned: lap.abandoning,
                    debrief: obs.debrief,
                };
                log(&format!(
                    "soak: dive {} ended after {:.0} game s{}: {:?}",
                    l.index,
                    l.end_s - l.start_s,
                    if l.abandoned { " (abandoned)" } else { "" },
                    l.debrief
                        .map(|d| (d.outcome, d.cause, d.recorders_recovered)),
                ));
                run.laps.push(l);
                lap = LapState::default();
                ui("title", 3)
            }
            "dive" => {
                let start_s = *lap.start_s.get_or_insert(obs.time_s);
                let bot = lap
                    .bot
                    .get_or_insert_with(|| Completionist::new(CompletionistConfig::default()));
                if lap.abandoning {
                    ui("pause", 1)
                } else if obs.dive_end.is_none() && obs.time_s - start_s > cfg.max_dive_s {
                    lap.abandoning = true;
                    ui("pause", 1)
                } else if bot.status() == PolicyStatus::Running {
                    let reqs = bot.act(&obs);
                    if reqs.is_empty() {
                        vec![Request::Step { ticks: 1 }]
                    } else {
                        reqs
                    }
                } else {
                    vec![Request::Step { ticks: 30 }]
                }
            }
            // boot, and anything new: let time pass.
            _ => vec![Request::Step { ticks: 1 }],
        };
        obs = send_all(transport, &reqs)?;
    }
}

/// A perf log (`pinger --perf-log`), parsed.
#[derive(Debug, Clone, Default)]
pub struct PerfLog {
    /// Column names.
    pub columns: Vec<String>,
    /// Rows, cells as written (empty: not measured).
    pub rows: Vec<Vec<String>>,
}

impl PerfLog {
    /// Parse CSV text. A repeated header line (a log appended to by a second
    /// process) is skipped.
    pub fn parse(text: &str) -> Self {
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let columns: Vec<String> = lines
            .next()
            .map(|h| h.split(',').map(str::to_owned).collect())
            .unwrap_or_default();
        let header = columns.join(",");
        let rows = lines
            .filter(|l| *l != header)
            .map(|l| l.split(',').map(str::to_owned).collect())
            .collect();
        Self { columns, rows }
    }

    /// Index of column `name`.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }

    /// Column `name` of `row` as a number.
    pub fn value(&self, row: &[String], name: &str) -> Option<f64> {
        row.get(self.column(name)?)?.parse().ok()
    }

    /// Column `name` of `row` as text.
    pub fn text<'a>(&self, row: &'a [String], name: &str) -> Option<&'a str> {
        row.get(self.column(name)?).map(String::as_str)
    }

    /// Start, end, min and max of column `name` over `rows`.
    pub fn range(&self, rows: &[&Vec<String>], name: &str) -> Option<Range> {
        let v: Vec<f64> = rows.iter().filter_map(|r| self.value(r, name)).collect();
        Some(Range {
            start: *v.first()?,
            end: *v.last()?,
            min: v.iter().copied().fold(f64::INFINITY, f64::min),
            max: v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        })
    }
}

/// A column over time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    /// First value.
    pub start: f64,
    /// Last value.
    pub end: f64,
    /// Smallest.
    pub min: f64,
    /// Largest.
    pub max: f64,
}

/// Columns that must come back to the same value on every title screen.
pub const COUNT_COLUMNS: &[&str] = &[
    "entities",
    "images",
    "meshes",
    "materials",
    "fonts",
    "audio_samples",
];

/// Memory columns (MiB) checked against [`LeakCheck`]'s tolerance.
pub const MEMORY_COLUMNS: &[&str] = &["rss_mb", "proc_vram_mb", "proc_gtt_mb"];

/// The leak verdict of a soak's perf log.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LeakCheck {
    /// Title-screen rows found.
    pub title_rows: usize,
    /// Per column: (the first lap's title value, the last title value, max over the run).
    pub columns: BTreeMap<String, (f64, f64, f64)>,
    /// RSS growth per hour fitted over the title rows (least squares, MiB/h).
    pub rss_slope_mb_per_h: Option<f64>,
    /// What failed.
    pub failures: Vec<String>,
}

impl LeakCheck {
    /// Compare the log's title rows (state `Title`): counts must not grow
    /// from the second title on (the first comes before any dive), memory
    /// may grow by at most `tolerance_mb` + `tolerance_frac` × the baseline.
    pub fn check(log: &PerfLog, tolerance_mb: f64, tolerance_frac: f64) -> Self {
        let titles: Vec<&Vec<String>> = log
            .rows
            .iter()
            .filter(|r| log.text(r, "state") == Some("Title"))
            .collect();
        let mut check = Self {
            title_rows: titles.len(),
            ..Self::default()
        };
        // The baseline is the last title row before the second dive: the
        // second title visit (after one whole lap, so lazily built
        // resources exist).
        let visits = title_visits(log, &titles);
        if visits.len() < 3 {
            check.failures.push(format!(
                "{} title visits: need at least 3 (before, between and after dives)",
                visits.len()
            ));
            return check;
        }
        let base = visits[1];
        let last = visits[visits.len() - 1];
        let all: Vec<&Vec<String>> = log.rows.iter().collect();
        for &col in COUNT_COLUMNS.iter().chain(MEMORY_COLUMNS) {
            let (Some(b), Some(l)) = (log.value(base, col), log.value(last, col)) else {
                continue;
            };
            let max = log.range(&all, col).map_or(l, |r| r.max);
            check.columns.insert(col.to_owned(), (b, l, max));
            let allowed = if COUNT_COLUMNS.contains(&col) {
                0.0
            } else {
                tolerance_mb + tolerance_frac * b
            };
            if l - b > allowed {
                check.failures.push(format!(
                    "{col}: {b} on the second title, {l} on the last (allowed +{allowed:.1})"
                ));
            }
        }
        check.rss_slope_mb_per_h = slope(
            &visits[1..]
                .iter()
                .filter_map(|r| Some((log.value(r, "wall_s")?, log.value(r, "rss_mb")?)))
                .collect::<Vec<_>>(),
        )
        .map(|per_s| per_s * 3600.0);
        check
    }

    /// No failures.
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

/// The last row of each run of consecutive title rows (one per visit).
fn title_visits<'a>(log: &PerfLog, titles: &[&'a Vec<String>]) -> Vec<&'a Vec<String>> {
    let mut visits: Vec<&Vec<String>> = Vec::new();
    let mut last_frames = None;
    for &row in titles {
        let frames = log.value(row, "frames");
        let consecutive = match (last_frames, frames) {
            (Some(a), Some(b)) => b - a <= 60.0 && b > a,
            _ => false,
        };
        if consecutive {
            if let Some(v) = visits.last_mut() {
                *v = row;
            }
        } else {
            visits.push(row);
        }
        last_frames = frames;
    }
    visits
}

/// Least-squares slope of `y` over `x`.
fn slope(points: &[(f64, f64)]) -> Option<f64> {
    if points.len() < 2 {
        return None;
    }
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    Some(sxy / sxx)
}

impl fmt::Display for LeakCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "| Column | 2nd title | Last title | Max |")?;
        writeln!(f, "|---|---|---|---|")?;
        for (col, (b, l, m)) in &self.columns {
            writeln!(f, "| {col} | {b} | {l} | {m} |")?;
        }
        if let Some(s) = self.rss_slope_mb_per_h {
            writeln!(f, "\nRSS trend over the title rows: {s:+.1} MiB/h")?;
        }
        if self.passed() {
            write!(f, "\nno leak found ({} title rows)", self.title_rows)
        } else {
            write!(f, "\nLEAK: {}", self.failures.join("; "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::{DiveOutcome, Observation};
    use pinger_bots::{FnTransport, TransportError};

    fn csv(rows: &[(&str, u32, u32, f64)]) -> String {
        let mut s = String::from("wall_s,frames,state,entities,images,rss_mb\n");
        for (i, (state, frames, ent, rss)) in rows.iter().enumerate() {
            s += &format!("{i},{frames},{state},{ent},7,{rss}\n");
        }
        s
    }

    #[test]
    fn steady_counts_and_memory_pass() {
        let log = PerfLog::parse(&csv(&[
            ("Title", 60, 100, 150.0),
            ("Dive", 120, 400, 180.0),
            ("Title", 180, 100, 170.0),
            ("Title", 240, 100, 170.0),
            ("Dive", 300, 410, 190.0),
            ("Title", 360, 100, 172.0),
        ]));
        let check = LeakCheck::check(&log, 16.0, 0.05);
        assert!(check.passed(), "{check}");
        assert_eq!(check.title_rows, 4);
        assert_eq!(check.columns["entities"], (100.0, 100.0, 410.0));
        assert_eq!(check.columns["rss_mb"], (170.0, 172.0, 190.0));
    }

    #[test]
    fn growing_entities_or_memory_fail() {
        let log = PerfLog::parse(&csv(&[
            ("Title", 60, 100, 150.0),
            ("Dive", 120, 400, 180.0),
            ("Title", 180, 100, 170.0),
            ("Dive", 240, 400, 200.0),
            ("Title", 300, 101, 260.0),
        ]));
        let check = LeakCheck::check(&log, 16.0, 0.05);
        assert_eq!(check.failures.len(), 2, "{check}");
        assert!(check.failures[0].starts_with("entities"));
        assert!(check.failures[1].starts_with("rss_mb"));
    }

    #[test]
    fn too_few_title_visits_fail_and_repeated_headers_are_skipped() {
        let text = csv(&[("Title", 60, 1, 1.0), ("Dive", 120, 2, 2.0)])
            + "wall_s,frames,state,entities,images,rss_mb\n";
        let log = PerfLog::parse(&text);
        assert_eq!(log.rows.len(), 2);
        assert!(!LeakCheck::check(&log, 0.0, 0.0).passed());
    }

    /// A fake game with the flow's screens: the dive ends (a loss) a few
    /// game seconds after it starts.
    fn fake_flow() -> impl FnMut(&Request) -> Result<Response, TransportError> {
        let mut tick = 0u64;
        let mut screen = "boot".to_string();
        let mut dive_start = 0u64;
        let mut pending: Vec<String> = Vec::new();
        move |req| {
            let mut advance = |n: u64, screen: &mut String, pending: &mut Vec<String>| {
                for id in pending.drain(..) {
                    *screen = match (screen.as_str(), id.as_str()) {
                        ("title", "new_dive") => "briefing",
                        ("briefing", "start_dive") => {
                            dive_start = tick;
                            "dive"
                        }
                        ("debrief", "title") => "title",
                        (s, _) => s,
                    }
                    .to_string();
                }
                tick += n;
                if screen == "boot" {
                    *screen = "title".into();
                }
                if screen == "dive" && tick - dive_start > 600 {
                    *screen = "debrief".into();
                }
            };
            let obs = |tick: u64, screen: &str| {
                Response::Observation(Box::new(ObservationMsg {
                    fair: Observation {
                        tick,
                        time_s: tick as f64 / 60.0,
                        screen: screen.to_string(),
                        debrief: (screen == "debrief").then_some(DebriefReport {
                            outcome: DiveOutcome::Lost,
                            cause: None,
                            duration_s: 10,
                            hull_pct: 50.0,
                            recorders_recovered: 0,
                            recorders_total: 3,
                            success: false,
                        }),
                        ..Default::default()
                    },
                    oracle: None,
                }))
            };
            Ok(match req {
                Request::Hello { .. } => Response::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    build: "fake".into(),
                    capabilities: vec![],
                },
                Request::Reset { channel, .. } => {
                    assert_eq!(*channel, Channel::Oracle);
                    obs(tick, &screen)
                }
                Request::Act { ui, .. } => {
                    for u in ui {
                        if let UiCommand::Select { id } = u {
                            pending.push(id.clone());
                        }
                    }
                    Response::Ok { tick }
                }
                Request::Step { ticks } => {
                    advance(*ticks, &mut screen, &mut pending);
                    obs(tick, &screen)
                }
                Request::Macro { .. } => {
                    advance(60, &mut screen, &mut pending);
                    obs(tick, &screen)
                }
                Request::Observe => obs(tick, &screen),
                _ => Response::Ok { tick },
            })
        }
    }

    #[test]
    fn the_driver_loops_dives_through_the_flow() {
        let mut game = FnTransport(fake_flow());
        let cfg = SoakConfig {
            max_dives: Some(3),
            ..SoakConfig::default()
        };
        let mut lines = Vec::new();
        let run = run_soak(&mut game, &cfg, &mut |l| lines.push(l.to_owned()));
        assert_eq!(run.error, None);
        assert_eq!(run.laps.len(), 3, "{run}");
        assert_eq!(lines.len(), 3);
        for lap in &run.laps {
            assert!(lap.end_s - lap.start_s > 9.9, "{lap:?}");
            assert!(!lap.abandoned);
            assert_eq!(lap.debrief.map(|d| d.outcome), Some(DiveOutcome::Lost));
        }
    }
}

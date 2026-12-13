//! Automated playtests for PINGER (P6-10, ADR 0008). Engine-free: the game
//! runs as child processes (`pinger --agent stdio --headless cpu`, one per
//! run), the bots (`pinger_bots`) play it over the agent protocol, and each
//! run's replay is summarised by the game (`--replay ... --summary`, P6-05).
//!
//! ```text
//! pinger-playtest --agents cautious,reckless,waypoint_pilot --seeds 1..=50 \
//!     --tunables speed=60,90,120 --jobs 8 --out playtest_logs/2026-12-13
//! ```
//!
//! * [`matrix`]: agents × tunable variants × seeds, the run ids;
//! * [`tunables`]: `--tunables KEY=V1,V2` axes turned into session
//!   tunables overrides (the shipped RON with one field replaced);
//! * [`run`]: one run: the bot, the replay, the summary, the
//!   [`RunRecord`](run::RunRecord) (`runs/<id>.json`);
//! * [`metrics`]: the GDD section 12 proxies of one dive, from its summary
//!   and command log (human recordings give the same numbers);
//! * [`stats`]: Wilson and bootstrap intervals;
//! * [`report`]: the Markdown report;
//! * [`mcp`]: the MCP server through which an LLM plays (P6-09,
//!   `pinger-mcp`, `docs/agent/mcp.md`);
//! * [`soak`]: the P6-07 soak driver (many dives in one game) and its leak
//!   check over the game's perf log (`pinger-soak`).
//!
//! See `docs/playtests/telemetry.md` ("Automated playtests") and open
//! questions Q180–Q183.

pub mod matrix;
pub mod mcp;
pub mod metrics;
pub mod report;
pub mod run;
pub mod soak;
pub mod stats;
pub mod tunables;

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub use matrix::{Agent, RunSpec, SectorKind};
pub use run::{RunContext, RunRecord, execute};

/// Play every run of `specs` with `jobs` games at once, skipping those
/// whose record already exists when `resume` (and loading it instead).
/// `progress` is called after each run, from the worker that played it.
/// Returns the records (in `specs` order) and the wall-clock seconds of
/// each run played now (`id`, seconds).
pub fn run_all(
    specs: &[RunSpec],
    ctx: &RunContext,
    jobs: usize,
    resume: bool,
    progress: &(dyn Fn(&RunRecord, Option<f64>) + Sync),
) -> (Vec<RunRecord>, Vec<(String, f64)>) {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, RunRecord, Option<f64>)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1).min(specs.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(spec) = specs.get(i) else { break };
                    let existing = resume
                        .then(|| RunRecord::load(&ctx.record_path(&spec.id())).ok())
                        .flatten();
                    let (record, wall) = match existing {
                        Some(r) => (r, None),
                        None => {
                            let (r, w) = execute(spec, ctx);
                            (r, Some(w))
                        }
                    };
                    progress(&record, wall);
                    done.lock()
                        .expect("no worker panics holding the lock")
                        .push((i, record, wall));
                }
            });
        }
    });
    let mut done = done
        .into_inner()
        .expect("no worker panicked holding the lock");
    done.sort_by_key(|(i, _, _)| *i);
    let walls = done
        .iter()
        .filter_map(|(_, r, w)| w.map(|w| (r.id.clone(), w)))
        .collect();
    (done.into_iter().map(|(_, r, _)| r).collect(), walls)
}

/// Summarise every recording in `paths` ([`run::summarize_recording`]),
/// `jobs` at once; the records in `paths` order.
pub fn summarize_all(
    paths: &[std::path::PathBuf],
    ctx: &RunContext,
    jobs: usize,
) -> Vec<RunRecord> {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, Vec<RunRecord>)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1).min(paths.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = paths.get(i) else { break };
                    let records = run::summarize_recording(path, ctx);
                    done.lock()
                        .expect("no worker panics holding the lock")
                        .push((i, records));
                }
            });
        }
    });
    let mut done = done
        .into_inner()
        .expect("no worker panicked holding the lock");
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().flat_map(|(_, r)| r).collect()
}

/// Every run record in `out/runs/`, by id.
pub fn load_records(out: &Path) -> Result<Vec<RunRecord>, String> {
    let dir = out.join("runs");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    paths.iter().map(|p| RunRecord::load(p)).collect()
}

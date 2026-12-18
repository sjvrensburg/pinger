//! `pinger-playtest`: run a matrix of bot playtests against the game
//! binary and write a Markdown report (P6-10). See the crate docs and
//! `docs/playtests/telemetry.md`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use pinger_playtest::matrix::{Agent, SectorKind, expand, parse_agents, parse_seeds};
use pinger_playtest::metrics::MetricRules;
use pinger_playtest::report::{ReportMeta, Timing, render};
use pinger_playtest::tunables::{Axis, NamedVariant, file_reader, variants_with};
use pinger_playtest::{RunContext, RunRecord, load_records, run_all};
use serde::{Deserialize, Serialize};

const USAGE: &str = "\
pinger-playtest: bot playtests against the game, with a report (P6-10)

USAGE:
  pinger-playtest [OPTIONS]
  pinger-playtest --report-only --out DIR
  pinger-playtest --from-recordings REC_DIR --out DIR

OPTIONS:
  --agents A,B,...     cautious, reckless, waypoint_pilot, quiet, stealthy, navigator,
                       navigator_sparing, completionist (default cautious,reckless,waypoint_pilot)
  --seeds S            run seeds: 1..=50, 1..51 (end excluded), 3, or a comma list (default 1..=10)
  --tunables K=V1,V2   a tunable axis (repeatable; the variants are the product).
                       K: stem.field.path in assets/tuning/<stem>.ron (nested structs and
                       Some((..)) options are walked: fauna.listener.hearing.threshold_db),
                       or an alias: speed (wave.sound_speed_mps), courant. One {a,b} group sets
                       several fields to the same value:
                       fauna.listener.brain.{patrol,investigate,hunt}_speed_mps=*0.7,*1.0
                       V: a RON value, or *K to scale the shipped number (*0.7)
  --variant NAME=K=V;K=V;...
                       a named variant setting several fields together (repeatable; a bare NAME
                       is the shipped tunables); the --tunables axes multiply each named variant
  --sector test|generated|generated:N
                       the dive's sector (default test). Generated: sector 0 of campaign SEED
                       (generated:N: sector N, a later and harder one, Q245 and Q246);
                       the fair bots fly a chart of the contract there (open question Q180)
  --contract           in the test sector the fair bots fly the contract too (the ring route
                       with a stop at each recorder, ending at the buoy), not the plain ring
  --jobs N             games at once (default: half the cores, at most 8)
  --out DIR            output directory (default playtest_logs/<UTC date>)
  --game PATH          the game binary (default: pinger next to this executable)
  --tuning DIR         the shipped tunables the variants start from (default assets/tuning)
  --fresh              play every run again (default: keep runs whose runs/<id>.json exists)
  --report-only        only render DIR/report.md from DIR/runs/*.json
  --from-recordings D  summarise every .pingrec in D (e.g. human playtests recorded with
                       --record-dir, P6-06) into DIR with the same metrics (agent `human`,
                       one record per dive, variant from the recorded sound speed)
  -h, --help           this text

Run from the repository root (the game reads assets/). Writes DIR/replays/*.pingrec,
DIR/summaries/*.json, DIR/runs/*.json, DIR/timing.tsv and DIR/report.md.
";

/// The matrix as asked for, kept in `meta.json` for `--report-only`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Meta {
    command: String,
    sector: String,
    variants: Vec<String>,
    skipped: Vec<(String, String)>,
}

#[derive(Debug)]
struct Args {
    agents: Vec<Agent>,
    seeds: Vec<u64>,
    axes: Vec<Axis>,
    named: Vec<NamedVariant>,
    sector: SectorKind,
    jobs: usize,
    out: PathBuf,
    game: PathBuf,
    tuning: PathBuf,
    contract: bool,
    fresh: bool,
    report_only: bool,
    recordings: Option<PathBuf>,
}

fn default_game() -> PathBuf {
    let name = format!("pinger{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Today's UTC date, `YYYY-MM-DD` (a file name, not a game input).
fn utc_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn parse_args(args: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args {
        agents: vec![Agent::Cautious, Agent::Reckless, Agent::WaypointPilot],
        seeds: parse_seeds("1..=10")?,
        axes: Vec::new(),
        named: Vec::new(),
        sector: SectorKind::Test,
        jobs: std::thread::available_parallelism()
            .map_or(1, |n| n.get() / 2)
            .clamp(1, 8),
        out: PathBuf::from("playtest_logs").join(utc_date()),
        game: default_game(),
        tuning: PathBuf::from("assets/tuning"),
        contract: false,
        fresh: false,
        report_only: false,
        recordings: None,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--agents" => a.agents = parse_agents(&value()?)?,
            "--seeds" => a.seeds = parse_seeds(&value()?)?,
            "--tunables" => a.axes.push(Axis::parse(&value()?)?),
            "--variant" => a.named.push(NamedVariant::parse(&value()?)?),
            "--sector" => a.sector = SectorKind::parse(&value()?)?,
            "--jobs" => {
                let v = value()?;
                a.jobs = v
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("--jobs `{v}`: expected a positive number"))?;
            }
            "--out" => a.out = PathBuf::from(value()?),
            "--game" => a.game = PathBuf::from(value()?),
            "--tuning" => a.tuning = PathBuf::from(value()?),
            "--fresh" => a.fresh = true,
            "--contract" => a.contract = true,
            "--report-only" => a.report_only = true,
            "--from-recordings" => a.recordings = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument `{other}` (see --help)")),
        }
    }
    Ok(Some(a))
}

/// `timing.tsv`: `run <id> <wall_s>` and `batch <jobs> <runs> <wall_s>` lines.
fn read_timing(out: &Path) -> Option<Timing> {
    let text = std::fs::read_to_string(out.join("timing.tsv")).ok()?;
    let mut t = Timing::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["run", id, wall] => {
                if let Ok(w) = wall.parse() {
                    t.run_wall_s.insert((*id).to_owned(), w);
                }
            }
            ["batch", jobs, runs, wall] => {
                t.jobs = jobs.parse().unwrap_or(t.jobs);
                t.batch_runs = runs.parse().unwrap_or(0);
                t.batch_wall_s = wall.parse().unwrap_or(0.0);
            }
            _ => {}
        }
    }
    Some(t)
}

fn append(path: &Path, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

fn write_report(out: &Path, records: &[RunRecord], meta: &Meta) -> Result<PathBuf, String> {
    let report = render(
        records,
        &ReportMeta {
            title: format!(
                " ({})",
                out.file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            ),
            command: meta.command.clone(),
            out_dir: out.display().to_string(),
            sector: meta.sector.clone(),
            variants: meta.variants.clone(),
            skipped: meta.skipped.clone(),
            timing: read_timing(out),
        },
    );
    let path = out.join("report.md");
    std::fs::write(&path, report).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// `--from-recordings DIR`: summarise every `.pingrec` in it.
fn from_recordings(args: &Args, argv: &[String], dir: &Path) -> Result<(), String> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "pingrec"))
        .collect();
    paths.sort();
    if paths.is_empty() {
        return Err(format!("no .pingrec files in {}", dir.display()));
    }
    let out = std::fs::canonicalize(&args.out).unwrap_or_else(|_| args.out.clone());
    let ctx = RunContext {
        game: args.game.clone(),
        out,
        rules: MetricRules::default(),
        tuning: args.tuning.clone(),
        contract: args.contract,
    };
    println!(
        "pinger-playtest: summarising {} recordings from {} into {}",
        paths.len(),
        dir.display(),
        args.out.display()
    );
    let records = pinger_playtest::summarize_all(&paths, &ctx, args.jobs);
    let meta = Meta {
        command: std::iter::once("pinger-playtest".to_string())
            .chain(argv.iter().cloned())
            .collect::<Vec<_>>()
            .join(" "),
        sector: "as recorded".into(),
        variants: Vec::new(),
        skipped: Vec::new(),
    };
    let _ = std::fs::write(
        args.out.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    );
    for r in &records {
        println!(
            "{}: {} {}{}",
            r.id,
            r.variant,
            r.bot.kind,
            if r.errors.is_empty() {
                String::new()
            } else {
                format!(" ERRORS: {}", r.errors.join("; "))
            }
        );
    }
    let path = write_report(&args.out, &records, &meta)?;
    println!("{} dives; report: {}", records.len(), path.display());
    Ok(())
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&argv) {
        Ok(Some(a)) => a,
        Ok(None) => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("pinger-playtest: {e}");
            return ExitCode::from(2);
        }
    };
    match real_main(&args, &argv) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pinger-playtest: {e}");
            ExitCode::FAILURE
        }
    }
}

fn real_main(args: &Args, argv: &[String]) -> Result<(), String> {
    std::fs::create_dir_all(&args.out).map_err(|e| format!("{}: {e}", args.out.display()))?;
    let meta_path = args.out.join("meta.json");
    if args.report_only {
        let meta: Meta = std::fs::read_to_string(&meta_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let records = load_records(&args.out)?;
        let path = write_report(&args.out, &records, &meta)?;
        println!("report: {} ({} runs)", path.display(), records.len());
        return Ok(());
    }
    if !args.game.exists() {
        return Err(format!(
            "{} not found: build it (cargo build --release -p pinger) or pass --game",
            args.game.display()
        ));
    }
    if let Some(dir) = &args.recordings {
        return from_recordings(args, argv, dir);
    }
    let vars = variants_with(&args.named, &args.axes, &file_reader(&args.tuning))
        .map_err(|e| format!("{e} (run from the repository root, or pass --tuning DIR)"))?;
    let (specs, skipped) = expand(&args.agents, &vars, &args.seeds, args.sector);
    let meta = Meta {
        command: std::iter::once("pinger-playtest".to_string())
            .chain(argv.iter().cloned())
            .collect::<Vec<_>>()
            .join(" "),
        sector: args.sector.name().into(),
        variants: vars.iter().map(|v| v.label.clone()).collect(),
        skipped: skipped
            .iter()
            .map(|a| {
                (
                    a.name().to_string(),
                    "flies a briefing, and a generated sector has none yet (open question Q180)"
                        .to_string(),
                )
            })
            .collect(),
    };
    let _ = std::fs::write(
        &meta_path,
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    );
    for a in &skipped {
        println!("skipping {a}: it flies a briefing, and a generated sector has none (Q180)");
    }
    if specs.is_empty() {
        return Err("no runs to play".into());
    }
    let out = std::fs::canonicalize(&args.out).unwrap_or_else(|_| args.out.clone());
    let ctx = RunContext {
        game: args.game.clone(),
        out: out.clone(),
        rules: MetricRules::default(),
        tuning: args.tuning.clone(),
        contract: args.contract,
    };
    println!(
        "pinger-playtest: {} runs ({} agents x {} variants x {} seeds, sector {}), {} games at once, into {}",
        specs.len(),
        args.agents.len() - skipped.len(),
        vars.len(),
        args.seeds.len(),
        args.sector.name(),
        args.jobs,
        args.out.display()
    );
    let started = Instant::now();
    let count = AtomicUsize::new(0);
    let total = specs.len();
    let timing = out.join("timing.tsv");
    let progress = |r: &RunRecord, wall: Option<f64>| {
        let n = count.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(w) = wall {
            append(&timing, &format!("run\t{}\t{w:.1}", r.id));
        }
        let death = r
            .death_cause()
            .map(|c| format!(", lost: {c}"))
            .unwrap_or_default();
        println!(
            "[{n}/{total}] {}: {}{}{death}, {:.0} game s{}{}",
            r.id,
            r.bot.kind,
            if r.goal_met() { " (goal met)" } else { "" },
            r.bot.game_s,
            wall.map_or_else(|| " (kept)".to_string(), |w| format!(", {w:.0} s wall")),
            if r.errors.is_empty() {
                String::new()
            } else {
                format!(" ERRORS: {}", r.errors.join("; "))
            }
        );
    };
    let (records, walls) = run_all(&specs, &ctx, args.jobs, !args.fresh, &progress);
    let wall = started.elapsed().as_secs_f64();
    append(
        &timing,
        &format!("batch\t{}\t{}\t{wall:.1}", args.jobs, walls.len()),
    );
    let path = write_report(&args.out, &records, &meta)?;
    let goal = records.iter().filter(|r| r.goal_met()).count();
    println!(
        "done: {} runs ({} played now) in {:.1} min; goal met in {goal}; report: {}",
        records.len(),
        walls.len(),
        wall / 60.0,
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn arguments() {
        let a = parse_args(&argv(
            "--agents cautious,completionist --seeds 1..=3 --tunables speed=60,90 --sector generated --jobs 2 --out x --fresh",
        ))
        .expect("valid")
        .expect("not help");
        assert_eq!(a.agents, [Agent::Cautious, Agent::Completionist]);
        assert_eq!(a.seeds, [1, 2, 3]);
        assert_eq!(a.axes.len(), 1);
        assert_eq!(a.sector, SectorKind::Generated);
        assert_eq!((a.jobs, a.fresh), (2, true));
        assert_eq!(a.out, PathBuf::from("x"));
        assert!(parse_args(&argv("--help")).expect("help").is_none());
        let r = parse_args(&argv("--from-recordings recs --out o"))
            .expect("valid")
            .expect("not help");
        assert_eq!(r.recordings, Some(PathBuf::from("recs")));
        let n = parse_args(&argv(
            "--variant slow=fauna.listener.brain.hunt_speed_mps=*0.7;clatter.charges=5 --variant normal",
        ))
        .expect("valid")
        .expect("not help");
        assert_eq!(n.named.len(), 2);
        assert_eq!(n.named[0].settings.len(), 2);
        for bad in [
            "--jobs 0",
            "--jobs",
            "--agents x",
            "--bogus",
            "--tunables speed",
        ] {
            assert!(parse_args(&argv(bad)).is_err(), "{bad}");
        }
        let d = parse_args(&[]).expect("defaults").expect("not help");
        assert_eq!(d.agents.len(), 3);
        assert_eq!(d.seeds.len(), 10);
        assert!(d.out.starts_with("playtest_logs"));
        assert!((1..=8).contains(&d.jobs));
    }

    #[test]
    fn utc_date_is_a_date() {
        let d = utc_date();
        assert_eq!(d.len(), 10);
        assert_eq!(&d[4..5], "-");
        assert!(d[..4].parse::<u32>().expect("year") >= 2024);
    }
}

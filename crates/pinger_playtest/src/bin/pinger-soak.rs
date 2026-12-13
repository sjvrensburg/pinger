//! `pinger-soak`: the P6-07 soak test. One game process (`pinger --agent
//! stdio --perf-log`) plays dive after dive through the dive flow for a
//! wall-clock duration; then its perf log is checked for leaks and a
//! report is written. See [`pinger_playtest::soak`] and `scripts/soak.sh`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

use pinger_agent_protocol::Request;
use pinger_agent_protocol::client::ProcessClient;
use pinger_bots::Transport;
use pinger_playtest::matrix::SectorKind;
use pinger_playtest::soak::{
    COUNT_COLUMNS, LeakCheck, MEMORY_COLUMNS, PerfLog, SoakConfig, SoakRun, run_soak,
};

const USAGE: &str = "\
pinger-soak: many dives in one game process, checked for leaks (P6-07)

USAGE:
  pinger-soak [OPTIONS]

OPTIONS:
  --minutes M          wall-clock minutes (default 30); the soak stops on the next title screen
  --dives N            stop after N dives instead (whichever comes first)
  --seed S             run seed (default 1)
  --sector test|generated
                       the dive's sector (default generated: sector 0 of campaign SEED,
                       a rejected seed retried as pinger-playtest does; built again on
                       every dive)
  --headless cpu|gpu   the game's mode (default gpu: renders every frame offscreen)
  --screen-size WxH    headless-gpu render target (default 1600x900)
  --max-dive-s S       abandon a dive after S game seconds (default 900)
  --pace-hz HZ         cap the game at HZ updates per second (the game's --pace-hz): with
                       --dives 1, a whole-dive perf measurement at 60 Hz (scripts/perf-dive.sh)
  --out DIR            perf.csv, soak.md (and soak.pingrec with --record) (default out/soak)
  --record             save the soak's replay (DIR/soak.pingrec), e.g. to watch it windowed
  --tolerance-mb X     memory growth allowed from the 2nd to the last title (default 48)
  --game PATH          the game binary (default: pinger next to this executable)
  -h, --help           this text

Exit status 1 when a leak is found (entity or asset counts grow, or memory grows past the
tolerance), 2 on bad arguments or when the game fails.
";

#[derive(Debug)]
struct Args {
    minutes: f64,
    dives: Option<u32>,
    seed: u64,
    generated: bool,
    gpu: bool,
    screen_size: String,
    max_dive_s: f64,
    pace_hz: Option<u32>,
    out: PathBuf,
    record: bool,
    tolerance_mb: f64,
    game: PathBuf,
}

fn default_game() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let name = if cfg!(windows) {
        "pinger.exe"
    } else {
        "pinger"
    };
    exe.parent()
        .map_or_else(|| PathBuf::from(name), |d| d.join(name))
}

fn parse_args(argv: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args {
        minutes: 30.0,
        dives: None,
        seed: 1,
        generated: true,
        gpu: true,
        screen_size: "1600x900".into(),
        max_dive_s: 900.0,
        pace_hz: None,
        out: PathBuf::from("out/soak"),
        record: false,
        tolerance_mb: 48.0,
        game: default_game(),
    };
    let mut it = argv.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        let num = |v: String| {
            v.parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && *x > 0.0)
                .ok_or_else(|| format!("{flag} `{v}`: expected a positive number"))
        };
        match flag.as_str() {
            "-h" | "--help" => return Ok(None),
            "--minutes" => a.minutes = num(value()?)?,
            "--dives" => {
                let v = value()?;
                a.dives = Some(
                    v.parse()
                        .map_err(|_| format!("--dives `{v}`: expected a count"))?,
                );
            }
            "--seed" => {
                let v = value()?;
                a.seed = v
                    .parse()
                    .map_err(|_| format!("--seed `{v}`: expected u64"))?;
            }
            "--sector" => {
                a.generated = match value()?.as_str() {
                    "test" => false,
                    "generated" => true,
                    v => return Err(format!("--sector `{v}`: expected test or generated")),
                };
            }
            "--headless" => {
                a.gpu = match value()?.as_str() {
                    "cpu" => false,
                    "gpu" => true,
                    v => return Err(format!("--headless `{v}`: expected cpu or gpu")),
                };
            }
            "--screen-size" => a.screen_size = value()?,
            "--max-dive-s" => a.max_dive_s = num(value()?)?,
            "--pace-hz" => {
                let v = value()?;
                a.pace_hz =
                    Some(v.parse().ok().filter(|hz| *hz > 0).ok_or_else(|| {
                        format!("--pace-hz `{v}`: expected a positive whole number")
                    })?);
            }
            "--out" => a.out = PathBuf::from(value()?),
            "--record" => a.record = true,
            "--tolerance-mb" => a.tolerance_mb = num(value()?)?,
            "--game" => a.game = PathBuf::from(value()?),
            other => return Err(format!("unknown argument `{other}` (see --help)")),
        }
    }
    Ok(Some(a))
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
            eprintln!("pinger-soak: {e}");
            return ExitCode::from(2);
        }
    };
    match real_main(&args, &argv) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("pinger-soak: {e}");
            ExitCode::from(2)
        }
    }
}

fn real_main(args: &Args, argv: &[String]) -> Result<bool, String> {
    if !args.game.exists() {
        return Err(format!(
            "{} not found: build it (cargo build --release -p pinger) or pass --game",
            args.game.display()
        ));
    }
    std::fs::create_dir_all(&args.out).map_err(|e| format!("{}: {e}", args.out.display()))?;
    let perf = args.out.join("perf.csv");
    if perf.exists() {
        std::fs::remove_file(&perf).map_err(|e| format!("{}: {e}", perf.display()))?;
    }
    let mut cmd = Command::new(&args.game);
    cmd.args(["--agent", "stdio", "--no-record", "--perf-log"])
        .arg(&perf)
        .args(["--headless", if args.gpu { "gpu" } else { "cpu" }]);
    if args.gpu {
        cmd.args(["--screen-size", &args.screen_size]);
    }
    if let Some(hz) = args.pace_hz {
        cmd.args(["--pace-hz", &hz.to_string()]);
    }
    cmd.env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stderr(Stdio::null());
    let mut game =
        ProcessClient::spawn(cmd).map_err(|e| format!("{}: {e}", args.game.display()))?;

    // A rejected generated seed is retried with derived seeds, as
    // `pinger-playtest --sector generated` does (retries 0 would fall back to
    // the test sector).
    let sector = if args.generated {
        SectorKind::Generated
    } else {
        SectorKind::Test
    };
    let tunables: BTreeMap<String, String> = sector
        .dive_override(args.seed)
        .map(|t| ("dive".to_string(), t))
        .into_iter()
        .collect();
    let cfg = SoakConfig {
        seed: args.seed,
        tunables,
        max_dives: args.dives,
        max_wall_s: args.minutes * 60.0,
        max_dive_s: args.max_dive_s,
        ..SoakConfig::default()
    };
    let run = run_soak(&mut game, &cfg, &mut |line| println!("{line}"));
    if args.record {
        let path = args.out.join("soak.pingrec");
        match game.send(&Request::SaveReplay {
            path: path.display().to_string(),
        }) {
            Ok(r) => println!("replay: {} ({r:?})", path.display()),
            Err(e) => eprintln!("pinger-soak: replay not saved: {e}"),
        }
    }
    let _ = game.close();
    println!("{run}");

    let text = std::fs::read_to_string(&perf).map_err(|e| format!("{}: {e}", perf.display()))?;
    let log = PerfLog::parse(&text);
    let check = LeakCheck::check(&log, args.tolerance_mb, 0.10);
    let report = render(args, argv, &run, &log, &check);
    let md = args.out.join("soak.md");
    std::fs::write(&md, &report).map_err(|e| format!("{}: {e}", md.display()))?;
    println!("{check}\nreport: {}", md.display());
    if run.error.is_some() {
        return Err(format!("the soak stopped early: {run}"));
    }
    Ok(check.passed())
}

fn render(args: &Args, argv: &[String], run: &SoakRun, log: &PerfLog, check: &LeakCheck) -> String {
    let mut s = String::from("# Soak test (P6-07)\n\n");
    s += &format!(
        "`pinger-soak {}`, game `{}`.\n\n{run}.\n\n",
        argv.join(" "),
        args.game.display()
    );
    s += "## Dives\n\n| # | Game s | Abandoned | Outcome | Cause | Recorders |\n|---|---|---|---|---|---|\n";
    for lap in &run.laps {
        let (outcome, cause, rec) = lap.debrief.map_or_else(
            || ("-".to_string(), "-".to_string(), "-".to_string()),
            |d| {
                (
                    format!("{:?}", d.outcome),
                    d.cause
                        .map_or_else(|| "-".to_string(), |c| format!("{c:?}")),
                    format!("{}/{}", d.recorders_recovered, d.recorders_total),
                )
            },
        );
        s += &format!(
            "| {} | {:.0} | {} | {outcome} | {cause} | {rec} |\n",
            lap.index,
            lap.end_s - lap.start_s,
            if lap.abandoned { "yes" } else { "no" },
        );
    }
    s += "\n## Curves (every perf-log row)\n\n| Column | Start | End | Min | Max |\n|---|---|---|---|---|\n";
    let rows: Vec<&Vec<String>> = log.rows.iter().collect();
    for col in COUNT_COLUMNS.iter().chain(MEMORY_COLUMNS).chain(&[
        "sys_vram_mb",
        "sys_gtt_mb",
        "frame_ms_mean",
        "fixed_ms_mean",
        "gpu_total_mean",
    ]) {
        if let Some(r) = log.range(&rows, col) {
            s += &format!(
                "| {col} | {:.1} | {:.1} | {:.1} | {:.1} |\n",
                r.start, r.end, r.min, r.max
            );
        }
    }
    s += "\n## Leak check (title screens)\n\n";
    s += &check.to_string();
    s += "\n";
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn argv(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn args_parse() {
        let a = parse_args(&argv(
            "--minutes 2 --dives 3 --seed 9 --sector test --headless cpu --out x --record --pace-hz 60",
        ))
        .expect("parses")
        .expect("not help");
        assert_eq!(a.minutes, 2.0);
        assert_eq!(a.dives, Some(3));
        assert_eq!(a.seed, 9);
        assert!(!a.generated && !a.gpu && a.record);
        assert_eq!(a.out, Path::new("x"));
        assert_eq!(a.pace_hz, Some(60));
        assert!(parse_args(&argv("--help")).expect("help").is_none());
        for bad in [
            "--minutes 0",
            "--minutes",
            "--sector x",
            "--pace-hz 0",
            "--bogus",
        ] {
            assert!(parse_args(&argv(bad)).is_err(), "{bad}");
        }
    }
}

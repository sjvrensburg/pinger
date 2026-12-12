//! Fly a briefing with `waypoint_pilot` against a game binary over stdio.
//!
//! ```text
//! cargo run --release -p pinger_bots --example fly -- \
//!     --game target/release/pinger --briefing route.json [--seed N] [--replay out/run.pingrec]
//! ```
//!
//! The briefing is a [`pinger_bots::Briefing`] as JSON. Prints the run
//! report; the replay keeps the pilot's notes (`pinger --replay` re-runs it).

use std::process::{Command, ExitCode, Stdio};

use pinger_agent_protocol::client::ProcessClient;
use pinger_bots::{Briefing, WaypointPilot, run_with_hook};

fn main() -> ExitCode {
    let mut game = "pinger".to_string();
    let mut briefing = None;
    let mut seed = 0u64;
    let mut replay = None;
    let mut verbose = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().unwrap_or_default();
        match a.as_str() {
            "--game" => game = value(),
            "--briefing" => briefing = Some(value()),
            "--seed" => seed = value().parse().unwrap_or(0),
            "--replay" => replay = Some(value()),
            "--verbose" => verbose = true,
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(path) = briefing else {
        eprintln!("--briefing FILE is required");
        return ExitCode::FAILURE;
    };
    let briefing: Briefing = match std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
    {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut cmd = Command::new(&game);
    // The flight saves its own replay (`--replay`), so the server's
    // automatic session recording (P2-19) would only write a duplicate.
    cmd.args(["--agent", "stdio", "--headless", "cpu", "--no-record"])
        .stderr(Stdio::null());
    let mut client = match ProcessClient::spawn(cmd) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{game}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut pilot = WaypointPilot::new(briefing);
    let mut cfg = WaypointPilot::run_config(seed);
    cfg.replay_path = replay;
    let mut last_print = f64::NEG_INFINITY;
    let report = run_with_hook(&mut client, &mut pilot, &cfg, &mut |obs| {
        if verbose
            && obs.time_s - last_print >= 5.0
            && let Some(h) = &obs.hud
        {
            last_print = obs.time_s;
            eprintln!(
                "t {:7.1}  depth {:7.1}  hdg {:3}  spd {:4.1}  hull {:5.1}",
                obs.time_s, h.depth_m, h.heading_deg, h.speed_mps, h.hull_pct
            );
        }
        None
    });
    let _ = client.close();
    println!("{report}");
    println!("pilot stats: {:?}", pilot.stats());
    if report.is_success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

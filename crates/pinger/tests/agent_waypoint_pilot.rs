//! P2-16, the phase-2 agent gate: the scripted `waypoint_pilot` bot
//! (`pinger_bots`) flies the P2-04 test sector headlessly through all four
//! chambers, down the chimney across the thermocline and back up the ramp,
//! from the fair channel only, over JSON-lines (`pinger --agent stdio`), at
//! least 5x real time on the CPU backend.
//!
//! The bot gets a **briefing** computed here from the fixture's landmark
//! table, the way a pilot gets a chart: bearings, distances and depths, never
//! coordinates during the run. The **oracle** is used by this harness only,
//! after the flight: the saved `.pingrec` is played into a separate oracle
//! session to check where the sub really went (each chamber visited in turn,
//! the thermocline crossed both ways), and `pinger --replay` checks that the
//! replay reproduces the run.
//!
//! Gated (`#[ignore]`, `agent_` prefix): `PINGER_AGENT_TESTS=1 scripts/check.sh`
//! runs it in release. By hand:
//! `cargo test --release -p pinger --test agent_waypoint_pilot -- --ignored --nocapture`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use pinger::agent::SessionMode;
use pinger::agent::transport::{Server, ServerDefaults};
use pinger_agent_protocol::client::ProcessClient;
use pinger_agent_protocol::{
    Channel, ObsConfig, Observation, OracleVessel, PingRec, Request, Response,
};
use pinger_bots::{Briefing, FnTransport, Leg, LegKind, RunReport, WaypointPilot, Xy, run};
use pinger_core::TrenchPos;
use pinger_trench::fixtures::{Chamber, TestSector, shared_test_sector};

const SEED: u64 = 16;
/// The gate's speed requirement: game seconds per wall second.
const MIN_SPEEDUP: f64 = 5.0;

fn pinger(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pinger"));
    cmd.args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stderr(Stdio::null());
    cmd
}

fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-waypoint-pilot");
    std::fs::create_dir_all(&dir).expect("out dir");
    dir
}

/// A leg from `from` to `to`, rounded as a chart gives it (whole degrees
/// and metres).
fn leg(
    name: &str,
    kind: LegKind,
    from: TrenchPos,
    to: TrenchPos,
    arrives_in: Option<&Chamber>,
) -> Leg {
    let off = Xy::new(to.x - from.x, to.y - from.y);
    Leg {
        name: name.into(),
        kind,
        bearing_deg: off.bearing_deg().round() % 360.0,
        distance_m: off.length().round(),
        depth_m: to.z.round(),
        arrives_in: arrives_in.map(|c| c.name.to_string()),
        radius_m: None,
    }
}

/// The route A → B → (chimney) → C → D → (ramp) → A, on paper, from the
/// fixture's landmark table.
fn briefing(s: &TestSector) -> Briefing {
    let [a, b, c, d] = &s.chambers;
    let ab = &s.tunnel_ab;
    let ch = &s.chimney;
    let cd = &s.tunnel_cd;
    let ramp = &s.ramp;
    // Hover in B over the chimney mouth, sink to the middle of C.
    let chimney_top = TrenchPos::new(ch.a.x, ch.a.y, ch.a.z);
    let c_mid = (c.ceiling_m + c.floor_m) / 2.0;
    let mut shaft = leg(
        "chimney B-C",
        LegKind::Shaft,
        chimney_top,
        TrenchPos::new(ch.a.x, ch.a.y, c_mid),
        Some(c),
    );
    shaft.bearing_deg = 0.0;
    shaft.distance_m = 0.0;
    shaft.radius_m = Some(ch.radius_m);
    Briefing {
        name: "test sector ring".into(),
        start: format!("centre of {}", a.name),
        start_depth_m: s.spawn.z.round(),
        thermoclines_m: vec![s.thermocline.depth_m],
        legs: vec![
            leg("A to tunnel A-B", LegKind::Transit, s.spawn, ab.a, None),
            leg(ab.name, LegKind::Passage, ab.a, ab.b, Some(b)),
            leg(
                "B to the chimney",
                LegKind::Transit,
                ab.b,
                chimney_top,
                None,
            ),
            shaft,
            leg("C to tunnel C-D", LegKind::Transit, chimney_top, cd.a, None),
            leg(cd.name, LegKind::Passage, cd.a, cd.b, Some(d)),
            leg("D to the ramp", LegKind::Transit, cd.b, ramp.a, None),
            leg(ramp.name, LegKind::Passage, ramp.a, ramp.b, Some(a)),
            leg("A centre", LegKind::Transit, ramp.b, s.spawn, None),
        ],
    }
}

/// Fly the briefing over `transport`, saving the replay to `replay`.
fn fly(transport: &mut dyn pinger_bots::Transport, replay: &Path) -> (RunReport, WaypointPilot) {
    let sector = shared_test_sector();
    let b = briefing(sector);
    println!("{}", b.describe());
    let chart = out_dir().join("briefing.json");
    std::fs::write(&chart, serde_json::to_string_pretty(&b).expect("json"))
        .expect("write briefing");
    println!("briefing written to {}", chart.display());
    let mut pilot = WaypointPilot::new(b);
    let mut cfg = WaypointPilot::run_config(SEED);
    cfg.replay_path = Some(replay.display().to_string());
    let report = run(transport, &mut pilot, &cfg);
    println!("{report}");
    println!("pilot: {:?}", pilot.stats());
    (report, pilot)
}

/// Which chamber (index) `v` is in, if any.
fn chamber_of(s: &TestSector, v: &OracleVessel) -> Option<usize> {
    s.chambers.iter().position(|c| {
        let d = (v.x_m - c.centre.x).hypot(v.y_m - c.centre.y);
        d <= c.radius_m && v.z_m >= c.ceiling_m && v.z_m <= c.floor_m
    })
}

/// Play `rec` into a new oracle session and return the true track, one
/// sample at most every 15 ticks, and the final observation.
fn oracle_track(rec: &PingRec) -> (Vec<OracleVessel>, Observation) {
    let mut game = ProcessClient::spawn(pinger(&["--agent", "stdio", "--headless", "cpu"]))
        .expect("spawn oracle game");
    game.hello("waypoint-harness").expect("hello");
    let mut obs = game
        .request_observation(&Request::Reset {
            seed: Some(rec.header.seed),
            tunables: Default::default(),
            backend: None,
            channel: Channel::Oracle,
            obs: ObsConfig {
                scope: false,
                fathometer_trace: false,
                ..Default::default()
            },
            salient: vec![],
        })
        .expect("oracle reset");
    let mut track = Vec::new();
    for run in &rec.commands.runs {
        let per_tick = !run.commands.pilot.actions.is_empty() || !run.commands.ui.is_empty();
        let mut left = run.ticks;
        while left > 0 {
            if per_tick || left == run.ticks {
                game.request_ok(&Request::Act {
                    pilot: Some(run.commands.pilot.clone()),
                    ui: run.commands.ui.clone(),
                })
                .expect("act");
            }
            let n = if per_tick { 1 } else { left.min(15) };
            obs = game
                .request_observation(&Request::Step { ticks: n })
                .expect("step");
            left -= n;
            if let Some(v) = obs.oracle.as_ref().and_then(|o| o.vessel) {
                track.push(v);
            }
        }
    }
    game.close().expect("close oracle game");
    (track, obs)
}

/// The harness's oracle checks on a finished flight.
fn check_with_oracle(report: &RunReport, replay: &Path) {
    let sector = shared_test_sector();
    let rec = PingRec::load(replay).expect("load the replay");
    assert_eq!(
        rec.header.channel, "fair",
        "the bot flew on the fair channel"
    );
    let (track, last) = oracle_track(&rec);

    // Same run: the oracle replay ends where the fair flight did.
    let flown = report.last_observation.as_ref().expect("last observation");
    assert_eq!(last.tick, flown.tick, "replayed to the same tick");
    assert_eq!(last.hud, flown.hud, "the oracle replay is the same run");

    // Chambers in order, and the thermocline both ways.
    let mut visits: Vec<usize> = Vec::new();
    for v in &track {
        if let Some(c) = chamber_of(sector, v)
            && visits.last() != Some(&c)
        {
            visits.push(c);
        }
    }
    let names: Vec<&str> = visits.iter().map(|&i| sector.chambers[i].name).collect();
    println!("chambers visited in order: {names:?}");
    let route = [0usize, 1, 2, 3, 0];
    let mut it = visits.iter();
    for want in route {
        assert!(
            it.any(|&c| c == want),
            "chamber {} not visited in route order; visits {names:?}; replay {}",
            sector.chambers[want].name,
            replay.display()
        );
    }
    let thermo = sector.thermocline.depth_m;
    let (mut down, mut up) = (0, 0);
    for w in track.windows(2) {
        if w[0].z_m < thermo && w[1].z_m >= thermo {
            down += 1;
        }
        if w[0].z_m >= thermo && w[1].z_m < thermo {
            up += 1;
        }
    }
    println!("thermocline crossings: {down} down, {up} up");
    assert!(
        down >= 1 && up >= 1,
        "crossed the thermocline {down} down, {up} up"
    );
    let end = track.last().expect("a track");
    println!(
        "true end: ({:.1}, {:.1}, {:.1}) vs A centre ({:.0}, {:.0}, {:.0})",
        end.x_m, end.y_m, end.z_m, sector.spawn.x, sector.spawn.y, sector.spawn.z
    );

    // The replay reproduces the run.
    let status = pinger(&[
        "--headless",
        "cpu",
        "--replay",
        &replay.display().to_string(),
    ])
    .stdout(Stdio::null())
    .status()
    .expect("run --replay");
    assert!(status.success(), "replay {} diverged", replay.display());
}

fn assert_gate(report: &RunReport, replay: &Path) {
    assert!(
        report.is_success(),
        "waypoint_pilot failed: {report}\nreplay: {}",
        replay.display()
    );
    assert!(report.hull_pct >= 75.0, "too much hull damage: {report}");
}

#[test]
#[ignore = "full flight (agent gate): PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_waypoint_pilot() {
    let replay = out_dir().join("waypoint_pilot_stdio.pingrec");
    let mut game = ProcessClient::spawn(pinger(&["--agent", "stdio", "--headless", "cpu"]))
        .expect("spawn the game");
    let (report, _) = fly(&mut game, &replay);
    game.close().expect("close the game");
    assert_gate(&report, &replay);
    assert!(
        report.speedup() >= MIN_SPEEDUP,
        "{:.1}x real time, the gate needs {MIN_SPEEDUP}x: {report}",
        report.speedup()
    );
    check_with_oracle(&report, &replay);
}

/// The same flight in process (session API through the transport's request
/// handler): the bot is transport-agnostic and the run is the same.
#[test]
#[ignore = "full flight: PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_waypoint_pilot_in_process() {
    let replay = out_dir().join("waypoint_pilot_in_process.pingrec");
    let mut server = Server::new(ServerDefaults {
        mode: SessionMode::HeadlessCpu,
        seed: 0,
        tunables_dir: None,
        wave_threads: None,
        screen_size: None,
    });
    let mut transport = FnTransport(
        |req: &Request| -> Result<Response, pinger_bots::TransportError> {
            Ok(server.handle(req.clone()).0)
        },
    );
    let (report, _) = fly(&mut transport, &replay);
    assert_gate(&report, &replay);
    let rec = PingRec::load(&replay).expect("load");
    assert_eq!(rec.header.channel, "fair");
}

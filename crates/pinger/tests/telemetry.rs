//! P6-05: local playtest telemetry.
//!
//! * The summary of a short scripted dive (re-run from its `.pingrec`) has
//!   the pings by kind, the dry click, the impacts, the depth samples, the
//!   chamber visit, the creatures and the death cause, and a second,
//!   unfinished dive; it is deterministic (same recording, same bytes, in
//!   process and through the binary).
//! * Humans are not recorded unless they opt in (`--record-dir`); with it,
//!   the session is written after a dive and when the game closes, and the
//!   file summarises like an agent's. Agent sessions are unchanged.
//! * Nothing an agent can reach reads the telemetry.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use bevy::prelude::*;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::cli::LaunchOptions;
use pinger::command::PendingCommands;
use pinger::runtime::{HeadlessRunner, RuntimeMode, build_app};
use pinger::telemetry::record::{HumanRecording, HumanRecordingPlugin, human_recording_dir};
use pinger::telemetry::summary::{load_config, summarize};
use pinger::trench::sector::test_sector_chambers;
use pinger_agent_protocol::telemetry::{
    ChamberShape, DiveTelemetryOutcome, SectorRef, TelemetryConfig, TelemetrySummary,
};
use pinger_agent_protocol::{
    DiveEndCause, DiveOutcome, GameEventKind, PilotCommand, PingKind, PingRec, UiCommand, WaitEvent,
};
use pinger_trench::shared_test_sector;

const SEED: u64 = 23;

/// O2 for 30 s (100 % at 200 %/min).
const FAST_O2: &str = "(o2_use_pct_per_min: 200.0)";

struct Scripted {
    rec: PingRec,
    impacts: usize,
    end_tick: u64,
}

/// A quick dive in the test sector with O2 for 30 s: two Sweeps and
/// two Ticks at once (the second Tick refused: a dry click), a wait, a Tick and a Sweep, full
/// ahead into chamber A's wall, then drift until the O2 runs out; through
/// the death sequence to the debrief, a new briefing and a second dive cut
/// short by the end of the recording.
fn scripted() -> &'static Scripted {
    static REC: OnceLock<Scripted> = OnceLock::new();
    REC.get_or_init(|| {
        let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, SEED);
        cfg.wave_threads = Some(1);
        cfg.salient = Vec::new();
        cfg.tunables.insert("resources".into(), FAST_O2.into());
        let mut s = AgentSession::new(cfg).expect("session");
        s.act(UiCommand::Select { id: "dive".into() });
        s.step(5);
        assert_eq!(s.observe().screen, "dive");
        for _ in 0..2 {
            s.ping_and_listen(PingKind::Sweep, None, 0.0)
                .expect("sweep");
        }
        s.ping_and_listen(PingKind::Tick, None, 0.0).expect("tick");
        s.ping_and_listen(PingKind::Tick, None, 0.0).expect("tick");
        s.step(9 * 60);
        s.ping_and_listen(PingKind::Tick, None, 1.0).expect("tick");
        s.ping_and_listen(PingKind::Sweep, Some(30.0), 1.0)
            .expect("sweep");
        s.act(PilotCommand {
            throttle: 1.0,
            ..Default::default()
        });
        s.wait_until(WaitEvent::Impact, 30.0).expect("ram");
        s.act(PilotCommand::default());
        let mut end_tick = 0;
        for _ in 0..200 {
            s.step(10);
            if let Some(end) = s.observe().dive_end {
                end_tick = end.tick;
                break;
            }
        }
        assert!(end_tick > 0, "the O2 runs out");
        for _ in 0..60 {
            s.step(10);
            if s.observe().screen == "debrief" {
                break;
            }
        }
        assert_eq!(s.observe().screen, "debrief");
        s.act(UiCommand::Select {
            id: "new_dive".into(),
        });
        s.step(2);
        s.act(UiCommand::Select {
            id: "start_dive".into(),
        });
        s.step(120);
        assert_eq!(s.observe().screen, "dive");
        let impacts = s
            .events()
            .iter()
            .filter(|e| matches!(e.kind, GameEventKind::Impact { .. }))
            .count();
        Scripted {
            rec: s.recording(),
            impacts,
            end_tick,
        }
    })
}

fn headless() -> LaunchOptions {
    LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    }
}

fn summary() -> &'static TelemetrySummary {
    static S: OnceLock<TelemetrySummary> = OnceLock::new();
    S.get_or_init(|| {
        summarize(&headless(), &scripted().rec, TelemetryConfig::default()).expect("summary")
    })
}

#[test]
fn summary_of_a_scripted_dive() {
    let sc = scripted();
    let s = summary();
    assert_eq!(s.recording.seed, SEED);
    assert_eq!(s.recording.ticks, sc.rec.commands.next_tick() - 1);
    assert!(s.replay.comparable && s.replay.ok(), "{:?}", s.replay);
    assert!(s.replay.compared > 0 && s.replay.matched == s.replay.compared);
    assert_eq!(s.dives.len(), 2, "the lost dive and the unfinished one");

    let d = &s.dives[0];
    assert_eq!(d.outcome, DiveTelemetryOutcome::Lost);
    assert_eq!(d.death_cause, Some(DiveEndCause::O2Exhausted));
    assert_eq!(d.end_tick, sc.end_tick, "the dive ends when the O2 does");
    let debrief = d.debrief.expect("the debrief");
    assert_eq!(debrief.outcome, DiveOutcome::Lost);
    assert_eq!(debrief.cause, Some(DiveEndCause::O2Exhausted));
    assert_eq!(d.sector, SectorRef::Test);
    let chambers = test_sector_chambers(shared_test_sector());
    assert_eq!(d.chambers, chambers);
    assert_eq!(d.chambers[0].name, "A antechamber");
    assert_eq!(d.chambers[0].shape, ChamberShape::Cylinder);

    // Pings by kind and position: from the sub, in chamber A.
    assert_eq!(d.pings_of(PingKind::Sweep), 3);
    assert_eq!(d.pings_of(PingKind::Tick), 2, "one Tick refused");
    assert_eq!(d.dry_clicks.len(), 1);
    assert_eq!(d.dry_clicks[0].kind, PingKind::Tick);
    let spawn = shared_test_sector().spawn;
    let first = d
        .pings
        .iter()
        .find(|p| p.kind == PingKind::Sweep)
        .expect("a sweep");
    assert!((first.pos[0] - spawn.x).abs() < 0.5 && (first.pos[1] - spawn.y).abs() < 0.5);
    assert!((first.depth - spawn.z).abs() < 0.5);
    assert!(d.pings.iter().all(|p| p.chamber == Some(0)));
    assert_eq!(d.impacts.len(), sc.impacts);
    assert!(!d.impacts.is_empty());

    // Depth over time: every 30 ticks from the first tick, and the last.
    assert_eq!(d.sample_every_ticks, 30);
    let first = d.samples[0];
    assert_eq!(first.tick, d.start_tick + 1);
    assert!((first.depth - spawn.z).abs() < 0.5);
    assert_eq!(d.samples.last().expect("samples").tick, d.end_tick);
    let ticks = d.end_tick - first.tick;
    assert_eq!(
        d.samples.len() as u64,
        ticks / 30 + 1 + u64::from(!ticks.is_multiple_of(30))
    );
    for w in d.samples.windows(2) {
        assert!(w[1].tick > w[0].tick && w[1].tick - w[0].tick <= 30);
    }
    let last = d.samples.last().expect("samples");
    assert!(
        (last.pos[1] - first.pos[1]) > 10.0,
        "it rammed the north wall: {first:?} -> {last:?}"
    );

    // Chamber visits: the whole dive in A (it never left).
    assert_eq!(d.visits.len(), 1, "{:?}", d.visits);
    assert_eq!(d.visits[0].chamber, 0);
    assert_eq!(d.visits[0].enter_tick, first.tick);
    assert_eq!(d.visits[0].exit_tick, d.end_tick + 1);
    assert_eq!(d.chamber_time[0].ticks, d.ticks());
    assert_eq!(d.passage_ticks, 0);
    assert_eq!(d.lost_rooms.chambers_visited, 1);
    assert_eq!(d.lost_rooms.lost, 0);
    assert!(!d.lost_rooms.over_share);

    // Creatures: each from its first state, ticks accounted for.
    assert!(!d.creatures.is_empty(), "the test sector has creatures");
    for c in &d.creatures {
        assert_eq!(c.states[0].tick, first.tick, "{c:?}");
        let logged: u64 = c.state_ticks.values().sum();
        assert_eq!(logged, d.end_tick - first.tick + 1, "{c:?}");
        assert!(c.closest_m.is_some());
    }

    // The second dive: entered from the briefing, cut short.
    let d2 = &s.dives[1];
    assert_eq!(d2.index, 1);
    assert_eq!(d2.outcome, DiveTelemetryOutcome::Unfinished);
    assert_eq!(d2.death_cause, None);
    assert!(d2.debrief.is_none());
    assert_eq!(d2.end_tick, s.recording.ticks);
    assert!(d2.start_tick > d.end_tick);
    assert!(d2.pings.is_empty() && d2.samples.len() >= 4);
}

/// Same recording, same bytes: twice in process, and through the binary
/// (`--headless cpu --replay FILE --summary OUT`, with the shipped
/// `telemetry.ron`).
#[test]
fn summaries_are_deterministic() {
    let sc = scripted();
    let a = summary().to_json().expect("json");
    let b = summarize(&headless(), &sc.rec, TelemetryConfig::default())
        .expect("summary")
        .to_json()
        .expect("json");
    assert_eq!(a, b);

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("telemetry-summary");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let rec = dir.join("scripted.pingrec");
    sc.rec.save(&rec).expect("save");
    let out = dir.join("sub/summary.json");
    let run = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--headless", "cpu", "--wave-threads", "1", "--replay"])
        .arg(&rec)
        .arg("--summary")
        .arg(&out)
        .output()
        .expect("run pinger");
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(stdout.contains("dives=2"), "{stdout}");
    assert!(stdout.contains("replay=ok"), "{stdout}");
    let written = std::fs::read_to_string(&out).expect("summary written");
    assert_eq!(written, a, "the binary writes the same bytes");
    assert_eq!(
        TelemetrySummary::load(&out).expect("load"),
        *summary(),
        "and it reads back"
    );
}

/// The shipped `telemetry.ron` holds the defaults.
#[test]
fn shipped_telemetry_config_is_the_default() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning");
    assert_eq!(
        load_config(Some(&dir)).expect("telemetry.ron"),
        TelemetryConfig::default()
    );
    let missing = std::env::temp_dir().join("pinger-no-such-tuning-dir");
    assert_eq!(
        load_config(Some(&missing)).expect("defaults"),
        TelemetryConfig::default()
    );
}

/// Humans are recorded only when they opt in; agent sessions keep their
/// own recording and get no human recorder.
#[test]
fn human_recording_is_opt_in() {
    let windowed = LaunchOptions::default();
    assert_eq!(windowed.mode, RuntimeMode::Windowed);
    assert_eq!(human_recording_dir(&windowed), None, "off by default");
    let parse = |line: &str| LaunchOptions::parse(line.split_whitespace()).expect("valid");
    assert_eq!(
        human_recording_dir(&parse("--dive --record-dir playtests")),
        Some(Path::new("playtests"))
    );
    assert_eq!(human_recording_dir(&parse("--replay r.pingrec")), None);
    assert_eq!(
        human_recording_dir(&parse("--headless cpu --agent stdio --record-dir runs")),
        None,
        "agents record through their own path"
    );
    // A headless app and an agent's game have no human recorder.
    let app = build_app(&headless());
    assert!(app.world().get_resource::<HumanRecording>().is_none());
    let s = AgentSession::new(SessionConfig::new(SessionMode::HeadlessCpu, 1)).expect("session");
    assert!(s.world().get_resource::<HumanRecording>().is_none());
}

/// With `--record-dir` the session is written when a dive's report is
/// taken and again when the game closes; it replays and summarises like an
/// agent's recording. Nothing before the first dive.
#[test]
fn opted_in_session_is_recorded_after_a_dive_and_on_exit() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("telemetry-human");
    let _ = std::fs::remove_dir_all(&dir);
    let mut app = build_app(&LaunchOptions {
        seed: 5,
        ..headless()
    });
    pinger::tuning::apply_tunable_text(app.world_mut(), "resources", FAST_O2).expect("o2");
    app.add_plugins(HumanRecordingPlugin { dir: dir.clone() });
    let mut runner = HeadlessRunner::new(app);
    let path = runner
        .app()
        .world()
        .resource::<HumanRecording>()
        .path
        .clone();
    assert!(path.starts_with(&dir));
    let name = path
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(
        name.contains("-seed5-") && name.ends_with("-human.pingrec"),
        "{name}"
    );
    runner.step(30);
    assert!(!path.exists(), "nothing before a dive");

    let push = |runner: &mut HeadlessRunner, id: &str| {
        runner
            .app_mut()
            .world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::Select { id: id.into() });
    };
    push(&mut runner, "dive");
    for _ in 0..300 {
        runner.step(10);
        if runner.app().world().resource::<HumanRecording>().saves > 0 {
            break;
        }
    }
    let rec = runner.app().world().resource::<HumanRecording>().clone();
    assert_eq!(rec.saves, 1, "written once the dive's report is taken");
    let written = PingRec::load(&path).expect("a .pingrec");
    assert_eq!(written.header.seed, 5);

    // Closing the game writes it again, with every tick so far.
    runner.step(20);
    runner.app_mut().world_mut().write_message(AppExit::Success);
    pinger::runtime::update_once(runner.app_mut());
    assert_eq!(runner.app().world().resource::<HumanRecording>().saves, 2);
    let written = PingRec::load(&path).expect("a .pingrec");
    assert_eq!(written.commands.next_tick() - 1, runner.tick());

    let s = summarize(&headless(), &written, TelemetryConfig::default()).expect("summary");
    assert!(s.replay.ok(), "{:?}", s.replay);
    assert_eq!(s.dives.len(), 1);
    assert_eq!(s.dives[0].death_cause, Some(DiveEndCause::O2Exhausted));
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Telemetry is oracle data for offline analysis: nothing an agent can
/// reach (perception, the agent API) reads it.
#[test]
fn nothing_agent_facing_reads_telemetry() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in [root.join("src/perception"), root.join("src/agent")] {
        rust_files(&dir, &mut files);
    }
    assert!(files.len() > 10);
    for f in files {
        let text = std::fs::read_to_string(&f).expect("read");
        for needle in [
            "telemetry",
            "TelemetryLog",
            "TelemetryPlugin",
            "ChamberRegion",
        ] {
            assert!(
                !text.contains(needle),
                "{} mentions {needle}: telemetry must not reach agents",
                f.display()
            );
        }
    }
}

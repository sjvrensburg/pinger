//! P6-10: the `pinger-playtest` batch runner end to end, through the game
//! binary (`pinger --agent stdio --headless cpu`, one process per run, then
//! `--replay ... --summary` per run), on a tiny matrix: 2 agents × 2 sound
//! speeds × 2 seeds. Every run must leave a replay, a summary and a run
//! record with metrics, the report must render, and a run played twice must
//! give a byte-identical record.
//!
//! Gated (`#[ignore]`, `agent_` prefix): `PINGER_AGENT_TESTS=1 scripts/check.sh`
//! runs it. By hand:
//! `cargo test --release -p pinger --test agent_playtest -- --ignored --nocapture`.

use std::path::{Path, PathBuf};

use pinger_playtest::matrix::{Agent, SectorKind, expand};
use pinger_playtest::metrics::MetricRules;
use pinger_playtest::report::{ReportMeta, render};
use pinger_playtest::tunables::{Axis, file_reader, variants};
use pinger_playtest::{RunContext, RunRecord, execute, load_records, run_all};

fn out_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("out dir");
    dir
}

fn context(out: &Path) -> RunContext {
    RunContext {
        game: PathBuf::from(env!("CARGO_BIN_EXE_pinger")),
        out: out.to_path_buf(),
        rules: MetricRules::default(),
        tuning: tuning_dir(),
        contract: false,
    }
}

fn tuning_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning")
}

#[test]
#[ignore = "agent test: plays 9 dives through the game binary (PINGER_AGENT_TESTS=1)"]
fn agent_playtest_tiny_matrix() {
    let out = out_dir("agent-playtest");
    let tuning = tuning_dir();
    let vars = variants(
        &[Axis::parse("speed=60,120").expect("axis")],
        &file_reader(&tuning),
    )
    .expect("variants");
    let (specs, skipped) = expand(
        &[Agent::Cautious, Agent::Reckless],
        &vars,
        &[1, 2],
        SectorKind::Test,
    );
    assert!(skipped.is_empty());
    assert_eq!(specs.len(), 8);
    let ctx = context(&out);
    let (records, walls) = run_all(&specs, &ctx, 4, false, &|r, w| {
        println!(
            "{}: {} goal {} death {:?} metrics {} errors {:?} ({w:?} s)",
            r.id,
            r.bot.kind,
            r.goal_met(),
            r.death_cause(),
            r.metrics.is_some(),
            r.errors
        );
    });
    assert_eq!(records.len(), 8);
    assert_eq!(walls.len(), 8);
    for r in &records {
        assert!(r.errors.is_empty(), "{}: {:?}", r.id, r.errors);
        assert_eq!(r.replay_ok, Some(true), "{}", r.id);
        let m = r.metrics.as_ref().expect("metrics");
        assert!(m.dive_s > 0.0, "{}", r.id);
        assert!(m.resources.is_some(), "{}: no resource trace", r.id);
        assert!(
            out.join(r.replay.as_deref().expect("replay")).exists(),
            "{}",
            r.id
        );
        assert!(out.join(r.summary.as_deref().expect("summary")).exists());
    }
    // The variants reached the game: the replays record the sound speed.
    let rec = pinger_agent_protocol::PingRec::load(
        out.join(records[0].replay.as_deref().expect("replay")),
    )
    .expect("replay");
    assert!(
        rec.header.tunables["wave"].contains("sound_speed_mps: 60.0"),
        "{}",
        rec.header.tunables["wave"]
    );
    assert_eq!(pinger_playtest::run::recording_variant(&rec), "speed=60");
    // Records load back as written, and the report renders.
    let loaded = load_records(&out).expect("records");
    assert_eq!(loaded.len(), 8);
    let report = render(
        &loaded,
        &ReportMeta {
            sector: "test".into(),
            out_dir: out.display().to_string(),
            variants: vars.iter().map(|v| v.label.clone()).collect(),
            ..ReportMeta::default()
        },
    );
    std::fs::write(out.join("report.md"), &report).expect("report");
    for needle in [
        "## Headline",
        "| cautious | speed=60 | 2 |",
        "## Worst replays to watch",
    ] {
        assert!(report.contains(needle), "missing {needle}:\n{report}");
    }

    // Determinism: the first run again, elsewhere, gives the same bytes.
    let again = out_dir("agent-playtest-again");
    let (r2, _) = execute(&specs[0], &context(&again));
    let first = std::fs::read_to_string(ctx.record_path(&specs[0].id())).expect("first");
    let second =
        std::fs::read_to_string(context(&again).record_path(&specs[0].id())).expect("second");
    assert_eq!(first, second, "a run's record is deterministic");
    assert_eq!(
        r2,
        RunRecord::load(&ctx.record_path(&specs[0].id())).expect("load")
    );

    // A recording summarised as a human's gives the same metrics.
    let human = out_dir("agent-playtest-human");
    let hs = pinger_playtest::summarize_all(
        &[out.join(records[0].replay.as_deref().expect("replay"))],
        &context(&human),
        1,
    );
    assert_eq!(hs.len(), 1);
    assert_eq!(hs[0].agent, "human");
    assert_eq!(hs[0].variant, "speed=60");
    assert_eq!(hs[0].metrics, records[0].metrics);
}

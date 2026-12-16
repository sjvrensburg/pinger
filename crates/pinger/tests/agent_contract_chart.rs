//! Open question Q180: the fair bots fly the contract from a chart, in a
//! generated sector (`pinger_procgen::chart::contract_chart`) and in the
//! test sector (`test_sector_contract`). The `waypoint_pilot` follows the
//! chart from the fair channel, works the arm on each recorder when the
//! cargo panel shows one in reach, docks at the buoy, and the game ends
//! the dive in extraction. No creatures: this is about the chart and the
//! arm, not the stealth.
//!
//! Gated (`#[ignore]`, `agent_` prefix): `PINGER_AGENT_TESTS=1 scripts/check.sh`
//! runs it in release. By hand:
//! `cargo test --release -p pinger --test agent_contract_chart -- --ignored --nocapture`.

use std::path::{Path, PathBuf};

use pinger_playtest::matrix::{Agent, RunSpec, SectorKind};
use pinger_playtest::metrics::MetricRules;
use pinger_playtest::run::{RunContext, RunRecord, execute};
use pinger_playtest::tunables::{NamedVariant, file_reader, variants_with};

fn tuning_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning")
}

/// Fly `sector` for `seed` with no creatures; the run's record.
fn fly(name: &str, sector: SectorKind, seed: u64, contract: bool) -> RunRecord {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("out dir");
    let tuning = tuning_dir();
    let vars = variants_with(
        &[NamedVariant::parse("still=creatures.spawn=false").expect("variant")],
        &[],
        &file_reader(&tuning),
    )
    .expect("variants");
    let spec = RunSpec {
        agent: Agent::WaypointPilot,
        seed,
        variant: vars[0].clone(),
        sector,
    };
    let ctx = RunContext {
        game: PathBuf::from(env!("CARGO_BIN_EXE_pinger")),
        out,
        rules: MetricRules::default(),
        tuning,
        contract,
    };
    let (record, _) = execute(&spec, &ctx);
    println!(
        "{}: {} ({}), stats {}",
        record.id, record.bot.kind, record.bot.detail, record.bot.stats
    );
    record
}

/// The pilot's side and the game's side agree: every recorder aboard, the
/// dive ended in extraction, and the replay reproduces it.
fn assert_extracted(r: &RunRecord) {
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert!(r.goal_met(), "{}: {}", r.bot.kind, r.bot.detail);
    assert_eq!(r.bot.stats["extracted"], true);
    assert_eq!(r.replay_ok, Some(true));
    let m = r.metrics.as_ref().expect("metrics");
    assert!(m.extracted, "the game's summary: {:?}", m.outcome);
    assert_eq!(m.recorders_total, 3);
    assert_eq!(m.recorders_recovered, 3);
    assert_eq!(r.bot.stats["recorders_aboard"], 3);
}

#[test]
#[ignore = "agent test: one full dive through the game binary (PINGER_AGENT_TESTS=1)"]
fn agent_contract_chart_generated_sector() {
    assert_extracted(&fly(
        "agent-contract-chart-generated",
        SectorKind::Generated,
        1,
        false,
    ));
}

#[test]
#[ignore = "agent test: one full dive through the game binary (PINGER_AGENT_TESTS=1)"]
fn agent_contract_chart_test_sector() {
    assert_extracted(&fly("agent-contract-chart-test", SectorKind::Test, 1, true));
}

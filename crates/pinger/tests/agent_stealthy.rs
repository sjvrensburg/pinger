//! Open question Q243: the `stealthy` bot plays the contract the way the
//! game means it to be played: at speed, dark while it hears the Listener,
//! and leaving on the Listener's warning call. With the shipped tunables
//! and creatures, on the generated sector of seed 24, it hears the Listener in time
//! (Q244), goes dark, is not struck, and extracts with every recorder.
//! (Seed 1 until Q333, seed 3 until Q354. Since then the Listener is not held
//! up by rock, and on seed 3 it feeds beside a recorder for minutes: the bot
//! lies dark there, unbitten, until it counts as stalled. That is no rare
//! thing: of 24 seeds this bot got home on 18 before Q354 and on 13 after.
//! This test shows that going dark works, not how often. The bot's unit tests
//! cover the reactions.)
//!
//! Gated (`#[ignore]`, `agent_` prefix): `PINGER_AGENT_TESTS=1 scripts/check.sh`
//! runs it in release. By hand:
//! `cargo test --release -p pinger --test agent_stealthy -- --ignored --nocapture`.

use std::path::{Path, PathBuf};

use pinger_playtest::matrix::{Agent, RunSpec, SectorKind};
use pinger_playtest::metrics::MetricRules;
use pinger_playtest::run::{RunContext, execute};
use pinger_playtest::tunables::{file_reader, variants_with};

#[test]
#[ignore = "agent test: one full dive through the game binary (PINGER_AGENT_TESTS=1)"]
fn agent_stealthy_goes_dark_in_time_and_extracts() {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-stealthy");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("out dir");
    let tuning = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning");
    let vars = variants_with(&[], &[], &file_reader(&tuning)).expect("variants");
    let spec = RunSpec {
        agent: Agent::Stealthy,
        seed: 24,
        variant: vars[0].clone(),
        sector: SectorKind::Generated,
    };
    let ctx = RunContext {
        game: PathBuf::from(env!("CARGO_BIN_EXE_pinger")),
        out,
        rules: MetricRules::default(),
        tuning,
        contract: false,
    };
    let (r, _) = execute(&spec, &ctx);
    println!(
        "{}: {} ({}), stats {}",
        r.id, r.bot.kind, r.bot.detail, r.bot.stats
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert!(r.goal_met(), "{}: {}", r.bot.kind, r.bot.detail);
    assert_eq!(r.replay_ok, Some(true));
    let m = r.metrics.as_ref().expect("metrics");
    assert!(m.extracted, "the game's summary: {:?}", m.outcome);
    assert_eq!(m.recorders_recovered, 3);
    // It was not luck: it heard the Listener and went dark. Since the Q284
    // air clock (CO2 from a dark spell stays) it may have to flee a warning
    // once (on seed 24 it need not, 2027-01-01, with the Listener 3 m off);
    // more would mean going dark no longer works.
    assert!(r.bot.stats["darks"].as_u64() >= Some(1), "{}", r.bot.stats);
    assert!(r.bot.stats["flees"].as_u64() <= Some(1), "{}", r.bot.stats);
}

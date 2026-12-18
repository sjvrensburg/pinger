//! Open question Q260: the `navigator` bot flies the contract with no
//! briefing, as a player must since Q259: on Moss's calls (a compass point
//! and a rough distance from the last fix), the scope, the fathometer and
//! the hydrophone. On generated sector 0 of campaign 4 it gets every
//! recorder and extracts, buying its fixes with its own pings.
//!
//! Gated (`#[ignore]`, `agent_` prefix): `PINGER_AGENT_TESTS=1 scripts/check.sh`
//! runs it in release. By hand:
//! `cargo test --release -p pinger --test agent_navigator -- --ignored --nocapture`.
//! The game runs as `--agent stdio --no-record` (`pinger_bots::playability::agent_command`);
//! the bot asks for the replay itself.

use std::path::{Path, PathBuf};

use pinger_playtest::matrix::{Agent, RunSpec, SectorKind};
use pinger_playtest::metrics::MetricRules;
use pinger_playtest::run::{RunContext, execute};
use pinger_playtest::tunables::{file_reader, variants_with};

#[test]
#[ignore = "agent test: one full dive through the game binary (PINGER_AGENT_TESTS=1)"]
fn agent_navigator_flies_the_contract_on_moss_and_pings() {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-navigator");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("out dir");
    let tuning = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning");
    let vars = variants_with(&[], &[], &file_reader(&tuning)).expect("variants");
    let spec = RunSpec {
        agent: Agent::Navigator,
        seed: 4,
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
        "{}: {} ({}), pings {:?}, stats {}",
        r.id, r.bot.kind, r.bot.detail, r.bot.pings_requested, r.bot.stats
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert!(r.goal_met(), "{}: {}", r.bot.kind, r.bot.detail);
    assert_eq!(r.replay_ok, Some(true));
    let m = r.metrics.as_ref().expect("metrics");
    assert!(m.extracted, "the game's summary: {:?}", m.outcome);
    assert_eq!(m.recorders_recovered, m.recorders_total);
    // It navigated on calls it bought: many legs, a fix for each ping and
    // the free ones (the start, each recovery), and it said why it pinged.
    let st = &r.bot.stats;
    let n = |k: &str| st[k].as_u64().unwrap_or(0);
    assert!(n("legs") >= 5, "{st}");
    let pings = n("ticks") + n("sweeps");
    assert!(pings > 0, "{st}");
    assert_eq!(
        pings,
        u64::from(r.bot.pings_requested[0] + r.bot.pings_requested[1])
    );
    assert_eq!(
        pings,
        n("pings_run") + n("pings_age") + n("pings_at_end") + n("pings_stuck") + n("pings_look")
    );
    assert!(n("fixes") > 1, "{st}");
}

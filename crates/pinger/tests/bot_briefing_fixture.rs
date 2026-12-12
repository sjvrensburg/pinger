//! P2-19: the test sector's briefing committed for `scripts/watch-bot.sh`
//! (`crates/pinger_bots/examples/test_sector_briefing.json`) is generated
//! from the same code the agent gate flies, so it cannot go stale.
//!
//! `PINGER_BLESS=1 cargo test -p pinger --test bot_briefing_fixture`
//! rewrites it.

#[path = "support/test_sector_briefing.rs"]
mod test_sector_briefing;

use std::path::Path;

use pinger_bots::Briefing;
use pinger_trench::fixtures::shared_test_sector;

#[test]
fn committed_briefing_equals_the_generated_one() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join(test_sector_briefing::FIXTURE);
    let want = test_sector_briefing::fixture_text(shared_test_sector());
    if std::env::var("PINGER_BLESS").is_ok_and(|v| v == "1") {
        std::fs::write(&path, &want).expect("write the fixture");
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        have == want,
        "{}: stale; rewrite it with PINGER_BLESS=1 cargo test -p pinger --test bot_briefing_fixture",
        path.display()
    );
    // It parses as what fly.rs reads.
    let parsed: Briefing = serde_json::from_str(&have).expect("a briefing");
    assert_eq!(parsed.legs.len(), 9);
}

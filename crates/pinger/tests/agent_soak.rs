//! P6-07: short soaks. One game process (`pinger --agent stdio --perf-log`)
//! plays four dives through the whole flow (title → briefing → generated
//! sector, built again each time → abandoned from the pause menu or ended →
//! debrief → title), and its perf log must show no leak: the entity and
//! asset counts come back to the same values on every title screen, and the
//! resident memory grows by less than the tolerance. The 30-minute version is
//! `scripts/soak.sh` (headless GPU).
//!
//! * `agent_soak_short`: headless CPU, dives of up to 90 s (the rules,
//!   procgen, the flow). `PINGER_AGENT_TESTS=1 scripts/check.sh` runs it.
//! * `gpu_soak_short`: headless GPU, dives of up to 20 s (also the
//!   presentation: the CRT, the menu screens and their font; the 30-minute
//!   soak found the font loaded again on every title, which leaked glyph
//!   atlases). `PINGER_GPU_TESTS=1 scripts/check.sh` runs it.
//!
//! By hand:
//! `cargo test --release -p pinger --test agent_soak -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use pinger_agent_protocol::client::ProcessClient;
use pinger_playtest::matrix::SectorKind;
use pinger_playtest::soak::{LeakCheck, PerfLog, SoakConfig, run_soak};

/// Four dives in one `--headless MODE` game; `columns` must be measured, and
/// the Q203 criterion must hold (counts flat, memory within 48 MiB + 10 %).
fn soak(name: &str, mode: &str, max_dive_s: f64, columns: &[&str]) {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("out dir");
    let perf = out.join("perf.csv");

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pinger"));
    cmd.args(["--agent", "stdio", "--headless", mode, "--no-record"])
        .args(["--wave-threads", "1", "--perf-log"])
        .arg(&perf)
        // Four dives take seconds, and glibc's per-thread malloc arenas are
        // still growing to their peak meanwhile (+100 MB after the first
        // generated sectors, levelling off): one arena makes the RSS curve
        // flat by the second lap, so a leak stands out. (The 30-minute soak
        // runs with the default allocator.)
        .env("MALLOC_ARENA_MAX", "1")
        .stderr(Stdio::null());
    let mut game = ProcessClient::spawn(cmd).expect("start the game");
    let seed = 3;
    let cfg = SoakConfig {
        seed,
        tunables: BTreeMap::from([(
            "dive".to_string(),
            SectorKind::Generated
                .dive_override(seed)
                .expect("a generated sector"),
        )]),
        max_dives: Some(4),
        max_wall_s: 600.0,
        max_dive_s,
        ..SoakConfig::default()
    };
    let run = run_soak(&mut game, &cfg, &mut |line| println!("{line}"));
    let _ = game.close();
    println!("{run}");
    assert_eq!(run.error, None, "{run}");
    assert_eq!(run.laps.len(), 4, "{run}");
    for lap in &run.laps {
        assert!(
            lap.debrief.is_some(),
            "every dive reaches the debrief: {lap:?}"
        );
        assert!(lap.end_s - lap.start_s <= max_dive_s + 30.0, "{lap:?}");
    }

    let log = PerfLog::parse(&std::fs::read_to_string(&perf).expect("perf log"));
    assert!(log.rows.len() > 10, "{} perf rows", log.rows.len());
    let check = LeakCheck::check(&log, 48.0, 0.10);
    println!("{check}");
    assert!(check.passed(), "{check}");
    assert!(
        check.title_rows >= 5,
        "a title row before and after every dive: {}",
        check.title_rows
    );
    for col in columns {
        assert!(check.columns.contains_key(*col), "{col} measured");
    }
}

#[test]
#[ignore = "agent test: four dives in one game process (PINGER_AGENT_TESTS=1)"]
fn agent_soak_short() {
    soak("agent-soak", "cpu", 90.0, &["entities", "rss_mb"]);
}

#[test]
#[ignore = "needs a GPU: four rendered dives in one game process (PINGER_GPU_TESTS=1)"]
fn gpu_soak_short() {
    // The font leak showed here as +5 images per dive.
    soak(
        "gpu-soak",
        "gpu",
        20.0,
        &["entities", "images", "fonts", "materials", "rss_mb"],
    );
}

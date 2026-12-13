//! P6-07: the performance and soak log (`--perf-log`) and headless pacing
//! (`--pace-hz`) on real apps, and that neither touches the simulation.

use std::path::PathBuf;
use std::time::Instant;

use pinger::cli::LaunchOptions;
use pinger::determinism::WorldChecksum;
use pinger::perf::{SAMPLE_FRAMES, header};
use pinger::runtime::{HeadlessRunner, RuntimeMode, build_app};

fn out(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("perf-log");
    std::fs::create_dir_all(&dir).expect("out dir");
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn opts(perf_log: Option<PathBuf>, pace_hz: Option<u32>) -> LaunchOptions {
    LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: 4,
        dive: true,
        perf_log,
        pace_hz,
        ..Default::default()
    }
}

fn checksum(opts: &LaunchOptions, ticks: u64) -> u64 {
    let mut runner = HeadlessRunner::new(build_app(opts));
    assert_eq!(runner.step(ticks), None);
    let sum = runner.app().world().resource::<WorldChecksum>();
    assert!(!sum.history().is_empty(), "checkpoints taken");
    sum.chain().0
}

#[test]
fn a_headless_dive_writes_one_row_per_sample_interval() {
    let path = out("dive.csv");
    let ticks = 2 * u64::from(SAMPLE_FRAMES) + 10;
    let mut runner = HeadlessRunner::new(build_app(&opts(Some(path.clone()), None)));
    assert_eq!(runner.step(ticks), None);
    drop(runner);

    let text = std::fs::read_to_string(&path).expect("log written");
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some(header().as_str()));
    let cols: Vec<&str> = header().leak().split(',').collect();
    let rows: Vec<Vec<&str>> = lines.map(|l| l.split(',').collect()).collect();
    assert_eq!(rows.len(), 2, "{text}");
    let get = |row: &[&str], name: &str| {
        let i = cols.iter().position(|c| *c == name).expect("column");
        row[i].to_owned()
    };
    for row in &rows {
        assert_eq!(row.len(), cols.len());
        assert_eq!(get(row, "state"), "Dive");
        assert!(get(row, "entities").parse::<u32>().expect("entities") > 10);
        assert!(get(row, "fixed_ms_mean").parse::<f64>().expect("fixed ms") > 0.0);
        // No renderer: no GPU column and no image assets.
        assert_eq!(get(row, "gpu_total_mean"), "");
        assert_eq!(get(row, "images"), "");
        if cfg!(target_os = "linux") {
            assert!(get(row, "rss_mb").parse::<f64>().expect("rss") > 1.0);
        }
    }
    // The first row is 60 frames in, the second 120. The very first update
    // only starts the clock, so the first row holds one tick fewer.
    assert_eq!(get(&rows[1], "frames"), (2 * SAMPLE_FRAMES).to_string());
    assert_eq!(
        get(&rows[0], "fixed_ticks"),
        (SAMPLE_FRAMES - 1).to_string()
    );
    assert_eq!(get(&rows[1], "fixed_ticks"), SAMPLE_FRAMES.to_string());

    // A second app appends without a second header.
    let mut runner = HeadlessRunner::new(build_app(&opts(Some(path.clone()), None)));
    assert_eq!(runner.step(u64::from(SAMPLE_FRAMES)), None);
    drop(runner);
    let text = std::fs::read_to_string(&path).expect("log");
    assert_eq!(text.lines().count(), 4, "{text}");
    assert_eq!(text.matches("wall_s").count(), 1);
}

#[test]
fn logging_and_pacing_leave_the_simulation_alone() {
    let ticks = 90;
    let plain = checksum(&opts(None, None), ticks);
    let logged = checksum(&opts(Some(out("checksum.csv")), Some(600)), ticks);
    assert_eq!(plain, logged);
}

#[test]
fn pacing_holds_updates_to_the_rate() {
    // 100 Hz: 21 updates are at least 20 periods (200 ms) apart. Only the
    // lower bound is checked (a loaded machine is slower, never faster).
    let mut runner = HeadlessRunner::new(build_app(&opts(None, Some(100))));
    assert_eq!(runner.step(1), None);
    let start = Instant::now();
    assert_eq!(runner.step(20), None);
    let elapsed = start.elapsed().as_secs_f64();
    assert!(elapsed >= 0.19, "20 paced updates took {elapsed:.3} s");
}

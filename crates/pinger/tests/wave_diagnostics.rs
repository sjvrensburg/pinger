//! P1-10: wave timing diagnostics and the GPU perf bench.
//!
//! The `gpu_perf_` bench is `#[ignore]`d (it needs a GPU with timestamp
//! queries). It prints the table recorded in `docs/perf.md`; run it in release:
//! `cargo test --release -p pinger --test wave_diagnostics -- --ignored gpu_perf --nocapture`.
//! By default ticks run back to back (the GPU stays busy and clocked up); set
//! `PINGER_PERF_PACE_HZ=60` to pace them like the game, idle GPU between frames.

use bevy::diagnostic::{DiagnosticPath, DiagnosticsStore};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::render::render_resource::WgpuFeatures;
use bevy::render::renderer::RenderDevice;
use pinger::LaunchOptions;
use pinger::command::PendingCommands;
use pinger::runtime::{RuntimeMode, build_app, prepare_manual};
use pinger::testing::step_fixed;
use pinger::tuning::Tuned;
use pinger::wave::WaveTick;
use pinger::wave::diagnostics::{
    FDTD_MS, GPU_MS, PHOSPHOR_MS, SUBSTEP_MS, SUBSTEPS, TimingSummary, WaveDiagnosticsPlugin,
};
use pinger_acoustics::timing::WaveTiming;
use pinger_agent_protocol::{PilotAction, PingKind};

fn app_with_diagnostics(mode: RuntimeMode) -> App {
    let mut app = build_app(&LaunchOptions {
        mode,
        // The P1-10 numbers were taken with a 1600×900 target.
        screen_size: mode.renders().then_some(pinger::runtime::WINDOW_SIZE),
        ..Default::default()
    });
    app.add_plugins(WaveDiagnosticsPlugin);
    prepare_manual(&mut app);
    app
}

fn values(app: &App, path: &DiagnosticPath) -> Vec<f64> {
    app.world()
        .resource::<DiagnosticsStore>()
        .get(path)
        .map(|d| d.values().copied().collect())
        .unwrap_or_default()
}

/// Without a renderer the plugin still measures N per tick, and publishes no
/// GPU timings.
#[test]
fn headless_cpu_measures_substeps_only() {
    let mut app = app_with_diagnostics(RuntimeMode::HeadlessCpu);
    step_fixed(&mut app, 10);
    // 90 m/s, Courant 0.8, 60 Hz: 1.875 substeps per tick, so 1 or 2.
    let n = values(&app, &SUBSTEPS);
    assert_eq!(n.len(), 10);
    assert!(n.iter().all(|&v| v == 1.0 || v == 2.0), "{n:?}");
    let total: f64 = n.iter().sum();
    assert!((total - 18.75).abs() <= 1.0, "{n:?}");
    for path in [FDTD_MS, PHOSPHOR_MS, GPU_MS, SUBSTEP_MS] {
        assert!(values(&app, &path).is_empty(), "{path:?} without a GPU");
    }
}

/// One bench configuration: the timing that gives exactly `n` substeps per 60 Hz tick.
struct Config {
    n: u32,
    timing: WaveTiming,
}

const CONFIGS: [Config; 3] = [
    Config {
        n: 3,
        timing: WaveTiming {
            sound_speed_mps: 90.0,
            courant: 0.5,
        },
    },
    Config {
        n: 8,
        timing: WaveTiming {
            sound_speed_mps: 240.0,
            courant: 0.5,
        },
    },
    Config {
        n: 16,
        timing: WaveTiming {
            sound_speed_mps: 240.0,
            courant: 0.25,
        },
    },
];

const WARMUP_TICKS: u64 = 120;
const MEASURE_TICKS: u64 = 300;
/// A Sweep every this many ticks while "pinging" (8 elements, so 8–16 emitters most ticks).
const PING_EVERY: u64 = 4;

struct Row {
    n: u32,
    pinging: bool,
    emitters: f64,
    substeps: TimingSummary,
    fdtd: TimingSummary,
    per_substep: TimingSummary,
    phosphor: TimingSummary,
    frame: TimingSummary,
}

/// Wall-clock length of a tick when pacing (`PINGER_PERF_PACE_HZ`), else none.
fn pace() -> Option<Duration> {
    let hz: f64 = std::env::var("PINGER_PERF_PACE_HZ").ok()?.parse().ok()?;
    (hz > 0.0).then(|| Duration::from_secs_f64(1.0 / hz))
}

/// One tick, then sleep out the rest of the paced tick length.
fn tick(app: &mut App) {
    let start = Instant::now();
    step_fixed(app, 1);
    if let Some(left) = pace().and_then(|p| p.checked_sub(start.elapsed())) {
        std::thread::sleep(left);
    }
}

fn measure(app: &mut App, config: &Config, pinging: bool) -> Option<Row> {
    **app.world_mut().resource_mut::<Tuned<WaveTiming>>() = config.timing;
    let ping = |app: &mut App, t: u64| {
        if pinging && t.is_multiple_of(PING_EVERY) {
            app.world_mut()
                .resource_mut::<PendingCommands>()
                .push_action(PilotAction::Ping {
                    kind: PingKind::Sweep,
                    aim_deg: Some((t * 37 % 360) as f32),
                });
        }
    };
    for t in 0..WARMUP_TICKS {
        ping(app, t);
        tick(app);
    }
    // Readbacks still in flight are from warm-up ticks at the same N: keep them.
    let mut store = app.world_mut().resource_mut::<DiagnosticsStore>();
    for path in [FDTD_MS, PHOSPHOR_MS, GPU_MS, SUBSTEP_MS, SUBSTEPS] {
        store.get_mut(&path).expect("registered").clear_history();
    }
    let mut emitters = Vec::new();
    for t in 0..MEASURE_TICKS {
        ping(app, t);
        tick(app);
        emitters.push(f64::from(
            app.world().resource::<WaveTick>().0.emitter_width,
        ));
    }
    let summary = |path| TimingSummary::of(values(app, &path));
    Some(Row {
        n: config.n,
        pinging,
        emitters: emitters.iter().sum::<f64>() / emitters.len() as f64,
        substeps: summary(SUBSTEPS)?,
        fdtd: summary(FDTD_MS)?,
        per_substep: summary(SUBSTEP_MS)?,
        phosphor: summary(PHOSPHOR_MS)?,
        frame: summary(GPU_MS)?,
    })
}

/// The perf bench (P1-10): GPU time of the FDTD substeps and the phosphor pass
/// at 3, 8 and 16 substeps per tick, quiet and with pings in flight, in
/// `headless-gpu` (512² window, 1600×900 offscreen target). Skips without a
/// GPU or without timestamp queries.
#[test]
#[ignore = "needs a GPU with timestamp queries"]
fn gpu_perf_wave_substeps() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let built = catch_unwind(AssertUnwindSafe(|| {
        app_with_diagnostics(RuntimeMode::HeadlessGpu)
    }));
    let mut app = match built {
        Ok(app) if app.world().contains_resource::<RenderDevice>() => app,
        _ => {
            eprintln!("gpu_perf_wave_substeps: no GPU adapter; skipped");
            return;
        }
    };
    let needed = WgpuFeatures::TIMESTAMP_QUERY
        | WgpuFeatures::TIMESTAMP_QUERY_INSIDE_ENCODERS
        | WgpuFeatures::TIMESTAMP_QUERY_INSIDE_PASSES;
    let features = app.world().resource::<RenderDevice>().features();
    if !features.contains(needed) {
        eprintln!(
            "gpu_perf_wave_substeps: adapter lacks {:?}; skipped",
            needed - features
        );
        return;
    }
    let adapter = app
        .world()
        .get_resource::<bevy::render::renderer::RenderAdapterInfo>()
        .map_or_else(
            || "?".to_string(),
            |a| format!("{} ({:?})", a.name, a.backend),
        );
    // Some ticks first, so the shaders are loaded and the pipelines built.
    app.world_mut()
        .spawn(pinger::wave::WaveFocus::at(Vec2::ZERO));
    step_fixed(&mut app, 30);

    let mut rows = Vec::new();
    for pinging in [false, true] {
        for config in &CONFIGS {
            let row = measure(&mut app, config, pinging).expect("GPU timings were published");
            assert_eq!(
                row.substeps.min,
                f64::from(config.n),
                "N = {} every tick",
                config.n
            );
            assert_eq!(row.substeps.max, f64::from(config.n));
            for s in [row.fdtd, row.phosphor, row.frame] {
                assert!(s.count > 0 && s.min > 0.0 && s.max.is_finite(), "{s:?}");
            }
            rows.push(row);
        }
    }
    let fdtd = |n: u32| {
        rows.iter()
            .find(|r| r.n == n && !r.pinging)
            .expect("row")
            .fdtd
            .median
    };
    assert!(fdtd(16) > fdtd(3), "16 substeps must cost more than 3");

    println!(
        "\nwave GPU timings on {adapter}, {} build, {}; {WARMUP_TICKS} warm-up + {MEASURE_TICKS} measured ticks; ms",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        pace().map_or_else(
            || "ticks back to back".to_string(),
            |p| format!("paced at {:.0} Hz", 1.0 / p.as_secs_f64())
        )
    );
    println!(
        "| N | pings | emitters | fdtd median | fdtd mean | fdtd p95 | per substep | phosphor median | phosphor p95 | wave/frame median | samples |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    for r in &rows {
        println!(
            "| {} | {} | {:.1} | {:.3} | {:.3} | {:.3} | {:.4} | {:.3} | {:.3} | {:.3} | {} |",
            r.n,
            if r.pinging { "yes" } else { "no" },
            r.emitters,
            r.fdtd.median,
            r.fdtd.mean,
            r.fdtd.p95,
            r.per_substep.median,
            r.phosphor.median,
            r.phosphor.p95,
            r.frame.median,
            r.fdtd.count,
        );
    }
}

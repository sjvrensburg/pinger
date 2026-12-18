//! P1-12: the `WaveBackend` choice and the in-game CPU backend, driven
//! headlessly through `build_app` and `PendingCommands`.
//!
//! `perf_` tests are `#[ignore]`d; run them in release:
//! `cargo test --release -p pinger --test wave_cpu -- --ignored perf_ --nocapture`.
//! `gpu_` tests need an adapter (`PINGER_GPU_TESTS=1 scripts/check.sh`).

use std::process::Command;

use bevy::prelude::*;
use pinger::LaunchOptions;
use pinger::cli::CliError;
use pinger::command::PendingCommands;
use pinger::determinism::{ChecksumSettings, WorldChecksum, install_replay, recording};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, step_fixed};
use pinger::tuning::Tuned;
use pinger::wave::{
    CpuWave, CpuWaveSettings, GPU_READBACK_LAG_TICKS, ListenerSamples, PendingEmissions,
    PhosphorField, WaveBackend, WaveClock, WaveFocus, WaveTick, WaveTickInput, WaveWorldSource,
};
use pinger_acoustics::fdtd::FdtdParams;
use pinger_acoustics::fixtures::{TestCavern, test_cavern};
use pinger_acoustics::phosphor::PhosphorTuning;
use pinger_acoustics::timing::WaveTiming;
use pinger_agent_protocol::{Checkpoint, PilotAction, PingKind, PingRec};
use pinger_core::{CellCoord, MaterialPalette};

mod common;
use common::{CpuReference, bits, survey_omni};

fn app_with(settings: CpuWaveSettings) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    });
    app.insert_resource(settings);
    app
}

fn app() -> App {
    app_with(CpuWaveSettings::default())
}

/// A focus (the stand-in for the sub) at the test cavern's start.
fn focus_at_start(app: &mut App) -> Entity {
    app.world_mut()
        .spawn(WaveFocus::at(TestCavern::START.center()))
        .id()
}

fn ping(app: &mut App, kind: PingKind, aim_deg: Option<f32>) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping { kind, aim_deg });
}

fn set_speed(app: &mut App, speed: f32) {
    app.world_mut()
        .resource_mut::<Tuned<WaveTiming>>()
        .sound_speed_mps = speed;
}

fn field(app: &App) -> &PhosphorField {
    app.world().resource::<PhosphorField>()
}

// ---------------------------------------------------------------------------
// Backend selection
// ---------------------------------------------------------------------------

#[test]
fn headless_cpu_runs_the_cpu_backend_by_default() {
    let mut app = app();
    assert_eq!(*app.world().resource::<WaveBackend>(), WaveBackend::Cpu);
    assert!(!field(&app).is_available());
    step_fixed(&mut app, 3);
    let cpu = app.world().resource::<CpuWave>();
    assert_eq!(cpu.stats().ticks, 3);
    assert_eq!(cpu.stats().rebuilds, 1);
    let f = field(&app);
    assert!(f.is_available());
    assert_eq!(f.tick(), 3);
    assert_eq!(f.n(), 512);
    assert_eq!(f.origin(), TestCavern::WINDOW_ORIGIN);
    assert_eq!(f.texels().len(), 512 * 512);
    // No GPU half exists in headless-cpu.
    assert!(
        !app.world()
            .contains_resource::<pinger::wave::WavePhosphorImage>()
    );
}

#[test]
fn cli_picks_and_rejects_wave_backends() {
    let parse = |s: &str| LaunchOptions::parse(s.split_whitespace());
    let cases = [
        ("--headless cpu --ticks 1", WaveBackend::Cpu),
        ("--headless gpu --ticks 1", WaveBackend::Gpu),
        ("", WaveBackend::Gpu),
        (
            "--headless gpu --ticks 1 --wave-backend cpu",
            WaveBackend::Cpu,
        ),
        ("--wave-backend cpu", WaveBackend::Cpu),
        (
            "--headless cpu --ticks 1 --wave-backend cpu",
            WaveBackend::Cpu,
        ),
    ];
    for (line, want) in cases {
        let opts = parse(line).expect(line);
        assert_eq!(opts.wave_backend(), Ok(want), "{line}");
    }
    let err = parse("--headless cpu --ticks 1 --wave-backend gpu").expect_err("no GPU");
    assert!(matches!(err, CliError::NoGpu(_)));
    assert!(err.to_string().contains("--headless gpu"), "{err}");

    // build_app inserts the resolved backend and the thread count.
    let app = headless_app_with(
        &parse("--headless cpu --ticks 1 --wave-backend cpu --wave-threads 2").expect("valid"),
    );
    assert_eq!(*app.world().resource::<WaveBackend>(), WaveBackend::Cpu);
    assert_eq!(app.world().resource::<CpuWaveSettings>().threads, 2);
}

#[test]
#[should_panic(expected = "headless-cpu has none")]
fn build_app_refuses_gpu_waves_without_a_gpu() {
    let _ = pinger::build_app(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        wave_backend: Some(WaveBackend::Gpu),
        ..Default::default()
    });
}

/// The process rejects `--wave-backend gpu` in headless-cpu with exit code 2.
#[test]
fn process_rejects_gpu_waves_in_headless_cpu() {
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--headless", "cpu", "--ticks", "1", "--wave-backend", "gpu"])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn pinger");
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("headless-cpu has none"), "{err}");
}

/// With the backend switched off nothing runs: the CPU backend's systems
/// check [`WaveBackend`] every tick.
#[test]
fn only_the_selected_backend_runs() {
    let mut app = app();
    app.insert_resource(WaveBackend::Gpu);
    step_fixed(&mut app, 5);
    assert_eq!(app.world().resource::<CpuWave>().stats().ticks, 0);
    assert!(!field(&app).is_available());
    assert_eq!(app.world().resource::<ListenerSamples>().tick, None);
    // The CPU state is part of the checksum only while the CPU backend runs.
    let sums = |backend| {
        let mut other = self::app();
        other
            .insert_resource(backend)
            .insert_resource(ChecksumSettings { every: 5 });
        step_fixed(&mut other, 5);
        other.world().resource::<WorldChecksum>().history().to_vec()
    };
    assert_ne!(sums(WaveBackend::Cpu), sums(WaveBackend::Gpu));
}

// ---------------------------------------------------------------------------
// The field
// ---------------------------------------------------------------------------

/// Water cells with a solid 4-neighbour (the lit outline of a wall).
fn is_edge(world: &impl Fn(CellCoord) -> pinger_core::Cell, at: CellCoord) -> bool {
    let solid = |c: CellCoord| world(c).density >= 128;
    !solid(at)
        && [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .any(|&(dx, dy)| solid(CellCoord::new(at.0.x + dx, at.0.y + dy)))
}

/// A survey-strength omni ping fired through `PendingCommands` at the start
/// lights the west chamber's walls and the wreck in the CPU phosphor, and leaves solid rock
/// and the far east chamber dark.
#[test]
fn pulse_lights_the_west_chamber_walls() {
    let mut app = app();
    survey_omni(&mut app);
    focus_at_start(&mut app);
    step_fixed(&mut app, 2);
    ping(&mut app, PingKind::Tick, None);
    // 90 m/s: 1.5 m per tick; the west chamber's walls are within ~110 m.
    step_fixed(&mut app, 95);
    let world = test_cavern();
    let f = field(&app);
    let start = TestCavern::START;
    let peak = f.texels().iter().fold(0.0f32, |m, t| m.max(t.green));
    assert!(peak > 0.05, "barely lit: {peak}");

    // Edge cells within 110 cells of the start, west half of the cavern.
    let near_edges: Vec<CellCoord> = (start.0.y - 110..start.0.y + 110)
        .flat_map(|y| (30..200).map(move |x| CellCoord::new(x, y)))
        .filter(|&c| c.0.as_vec2().distance(start.0.as_vec2()) < 110.0 && is_edge(&world, c))
        .collect();
    let lit = near_edges
        .iter()
        .filter(|&&c| f.green_at(c) > 0.02 * peak)
        .count();
    assert!(
        lit * 10 >= near_edges.len() * 8,
        "only {lit} of {} west-chamber wall cells lit",
        near_edges.len()
    );
    // The wreck's outline (metal) glows.
    let wreck = TestCavern::WRECK;
    let wreck_edges: Vec<CellCoord> = (wreck.0.y - 30..wreck.0.y + 30)
        .flat_map(|y| (wreck.0.x - 30..wreck.0.x + 30).map(move |x| CellCoord::new(x, y)))
        .filter(|&c| {
            is_edge(&world, c)
                && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dy)| {
                    world(CellCoord::new(c.0.x + dx, c.0.y + dy)).material
                        == pinger_core::MaterialId::Metal as u8
                })
        })
        .collect();
    assert!(wreck_edges.len() > 20);
    let wreck_lit = wreck_edges
        .iter()
        .filter(|&&c| f.green_at(c) > 0.05 * peak)
        .count();
    assert!(
        wreck_lit * 10 >= wreck_edges.len() * 9,
        "wreck: {wreck_lit} of {} lit",
        wreck_edges.len()
    );
    // Solid cells never glow; the east chamber (through the passage, > 250 m
    // of travel) is still dark.
    for y in (0..512).step_by(3) {
        for x in (0..512).step_by(3) {
            let c = CellCoord::new(x, y);
            if world(c).density >= 128 {
                assert_eq!(f.green_at(c), 0.0, "solid {c:?} lit");
            }
        }
    }
    for c in [
        TestCavern::VENT,
        TestCavern::EAST_CHAMBER,
        TestCavern::SILT_PATCH,
    ] {
        for dy in -12..=12 {
            for dx in -12..=12 {
                let at = CellCoord::new(c.0.x + dx, c.0.y + dy);
                assert_eq!(f.green_at(at), 0.0, "{at:?} lit");
            }
        }
    }
}

/// The CPU backend reproduces the step-by-step CPU reference bit for bit on
/// the same tick inputs (ping and Sweep, a live sound-speed change, a
/// drifting focus that scrolls the window, a pause), with every thread
/// setting, and its listener samples arrive in the same tick.
#[test]
fn cpu_backend_matches_the_reference_bit_for_bit() {
    for threads in [1, 3, 0] {
        let mut app = app_with(CpuWaveSettings {
            threads,
            phosphor_flush_below: 0.0,
            ..Default::default()
        });
        let focus = focus_at_start(&mut app);
        let w = app.world();
        let fdtd = w.resource::<Tuned<FdtdParams>>().0;
        let palette: MaterialPalette = w.resource::<Tuned<MaterialPalette>>().0.clone();
        let tuning = w.resource::<Tuned<PhosphorTuning>>().0;
        let world = test_cavern();
        let mut reference = None;
        let mut step = |app: &mut App, n: u64| {
            for _ in 0..n {
                step_fixed(app, 1);
                let t: WaveTickInput = app.world().resource::<WaveTick>().0.clone();
                let want = CpuReference::apply(&mut reference, &t, fdtd, &palette, &tuning, &world);
                let got = app.world().resource::<ListenerSamples>();
                assert_eq!(got.tick, Some(t.tick), "listener samples are synchronous");
                assert_eq!(got.first_substep, t.first_substep);
                assert_eq!(got.cell, CellCoord::from_world(t.listener_pos));
                assert_eq!(bits(&got.pressure), bits(&want), "tick {}", t.tick);
            }
        };
        set_speed(&mut app, 30.0);
        step(&mut app, 3);
        ping(&mut app, PingKind::Sweep, None);
        step(&mut app, 15);
        set_speed(&mut app, 240.0);
        step(&mut app, 10);
        for _ in 0..8 {
            app.world_mut()
                .get_mut::<WaveFocus>(focus)
                .expect("focus")
                .pos += Vec2::new(1.5, -0.5);
            step(&mut app, 1);
        }
        ping(&mut app, PingKind::Sweep, Some(30.0));
        step(&mut app, 20);
        app.world_mut().resource_mut::<WaveClock>().paused = true;
        step(&mut app, 3);

        let reference = reference.expect("reference ran");
        let cpu = app.world().resource::<CpuWave>();
        let grid = cpu.grid().expect("grid");
        assert_eq!(grid.origin(), reference.grid.origin());
        assert_eq!(
            bits(grid.p()),
            bits(reference.grid.p()),
            "threads {threads}"
        );
        assert_eq!(bits(grid.p_prev()), bits(reference.grid.p_prev()));
        let f = field(&app);
        assert_eq!(f.origin(), reference.phosphor.origin());
        assert_eq!(
            bytemuck::cast_slice::<_, u32>(f.texels()),
            bytemuck::cast_slice::<_, u32>(reference.phosphor.texels()),
            "phosphor, threads {threads}"
        );
        assert!(f.texels().iter().any(|t| t.green > 0.1));
        // Something was heard at the listener.
        assert!(cpu.stats().substeps_stepped > 100);
    }
}

/// `emulate_gpu_lag` delivers each tick's samples exactly
/// `GPU_READBACK_LAG_TICKS` ticks later, and nothing before that.
#[test]
fn emulated_gpu_lag_delays_listener_samples() {
    let run = |emulate_gpu_lag| {
        let mut app = app_with(CpuWaveSettings {
            emulate_gpu_lag,
            ..Default::default()
        });
        focus_at_start(&mut app);
        ping(&mut app, PingKind::Tick, None);
        (0..40)
            .map(|_| {
                step_fixed(&mut app, 1);
                app.world().resource::<ListenerSamples>().clone()
            })
            .collect::<Vec<_>>()
    };
    let now = run(false);
    let late = run(true);
    let lag = GPU_READBACK_LAG_TICKS as usize;
    assert!(lag > 0);
    for s in &late[..lag] {
        assert_eq!(*s, ListenerSamples::default());
    }
    for (i, s) in late.iter().enumerate().skip(lag) {
        assert_eq!(*s, now[i - lag], "tick {}", i + 1);
        assert_eq!(s.tick, Some((i + 1 - lag) as u64));
    }
    assert!(now.iter().any(|s| s.pressure.iter().any(|&p| p != 0.0)));
}

// ---------------------------------------------------------------------------
// Phosphor lifetime (P1-16)
// ---------------------------------------------------------------------------

/// After one survey-strength omni ping fired through `PendingCommands`, the last glow goes dark a
/// fixed time after the last first arrival, at 60 and 120 m/s alike (within
/// a frame), and then the whole scope is dark.
#[test]
fn pulse_glow_runs_out_a_fixed_time_after_the_last_first_arrival() {
    let tuning = PhosphorTuning::default();
    let mut tails = Vec::new();
    for speed in [60.0f32, 120.0] {
        let mut app = app();
        focus_at_start(&mut app);
        survey_omni(&mut app);
        set_speed(&mut app, speed);
        step_fixed(&mut app, 2);
        ping(&mut app, PingKind::Tick, None);
        let (mut last_strike, mut last_glow) = (0u32, 0u32);
        let ticks = (9.0 * 60.0 * 60.0 / speed) as u32;
        for tick in 1..=ticks {
            step_fixed(&mut app, 1);
            for t in field(&app).texels() {
                if t.peak > tuning.lock_min_peak {
                    if t.age == 0.0 {
                        last_strike = tick;
                    }
                    if t.green > 0.0 {
                        last_glow = tick;
                    }
                }
            }
        }
        assert!(last_strike > 0, "{speed} m/s: nothing lit");
        assert!(last_glow < ticks, "{speed} m/s: still glowing at the end");
        // Only invisible glow is left (cells whose first arrival was too dim to
        // lock still take dim reverb).
        assert!(
            field(&app)
                .texels()
                .iter()
                .all(|t| t.green <= tuning.lock_min_peak)
        );
        let tail = (last_glow - last_strike) as f32 / 60.0;
        println!(
            "{speed} m/s: last first arrival {:.3} s, glow out {:.3} s after it",
            last_strike as f32 / 60.0,
            tail
        );
        // Dark on the first tick at or after the lifetime (scaled by the
        // material's hold: silt 0.6 .. metal 1.8).
        assert!(
            tail >= 0.6 * tuning.glow_lifetime_s - 1.0 / 60.0
                && tail <= 1.8 * tuning.glow_lifetime_s + 1.0 / 60.0,
            "{speed} m/s: {tail} s"
        );
        tails.push(tail);
    }
    assert!((tails[0] - tails[1]).abs() <= 0.1 * tails[0], "{tails:?}");
}

/// Darkness between pings: the walls near the start go dark a few seconds
/// after a ping while the cavern still rings, and the next ping lights them
/// again as its front passes (it re-arms them; the record holds both pings).
#[test]
fn the_next_ping_lights_the_walls_again() {
    let mut app = app();
    focus_at_start(&mut app);
    let world = test_cavern();
    let start = TestCavern::START;
    let near_edges: Vec<CellCoord> = (start.0.y - 80..start.0.y + 80)
        .flat_map(|y| (start.0.x - 80..start.0.x + 80).map(move |x| CellCoord::new(x, y)))
        .filter(|&c| c.0.as_vec2().distance(start.0.as_vec2()) < 80.0 && is_edge(&world, c))
        .collect();
    assert!(near_edges.len() > 50);
    let lit = |app: &App| {
        near_edges
            .iter()
            .filter(|&&c| field(app).green_at(c) > 0.02)
            .count()
    };
    let mut most = 0;
    ping(&mut app, PingKind::Sweep, None);
    for _ in 0..120 {
        step_fixed(&mut app, 1);
        most = most.max(lit(&app));
    }
    assert!(
        most * 2 > near_edges.len(),
        "{most} of {} lit",
        near_edges.len()
    );
    // A few seconds after the ping, the near walls are dark although the
    // cavern still rings (walls lit only by late reflections go out last).
    let mut dark_after = 120;
    while lit(&app) > 0 {
        assert!(dark_after < 8 * 60, "near walls still lit after 8 s");
        step_fixed(&mut app, 1);
        dark_after += 1;
    }
    println!(
        "near walls dark {:.2} s after the ping",
        dark_after as f32 / 60.0
    );
    assert!(
        app.world()
            .resource::<CpuWave>()
            .grid()
            .is_some_and(|g| !g.is_quiet()),
        "the reverb is still there"
    );
    ping(&mut app, PingKind::Sweep, None);
    let mut again = 0;
    for _ in 0..120 {
        step_fixed(&mut app, 1);
        again = again.max(lit(&app));
    }
    assert!(
        again * 2 > near_edges.len(),
        "{again} of {} lit again",
        near_edges.len()
    );
    let recent: Vec<u32> = app
        .world()
        .resource::<PendingEmissions>()
        .recent
        .iter()
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(recent, [2, 1]);
}

// ---------------------------------------------------------------------------
// Quiescence
// ---------------------------------------------------------------------------

/// Without pings nothing is stepped or updated after the first tick; after a
/// ping the glow runs out, every cell locks, and the backend goes back to
/// skipping.
#[test]
fn quiet_ticks_skip_the_solver_and_the_phosphor() {
    let mut app = app();
    focus_at_start(&mut app);
    step_fixed(&mut app, 30);
    let s = app.world().resource::<CpuWave>().stats();
    assert_eq!(s.substeps_stepped, 0);
    assert_eq!(s.phosphor_updates, 0);
    assert_eq!(s.phosphor_skipped, 30);

    // A quick tick ping in a short-lived cavern: a short glow so the test is short.
    app.world_mut()
        .resource_mut::<Tuned<PhosphorTuning>>()
        .glow_lifetime_s = 0.1;
    app.world_mut()
        .resource_mut::<Tuned<FdtdParams>>()
        .quiet_epsilon = 1.0e-3;
    ping(&mut app, PingKind::Tick, None);
    let quiet = pinger::testing::run_until(
        &mut app,
        |w| {
            let s = w.resource::<CpuWave>().stats();
            s.phosphor_updates > 0
                && w.resource::<PhosphorField>()
                    .texels()
                    .iter()
                    .all(|t| t.green == 0.0)
        },
        3_000,
    );
    assert!(quiet.is_some(), "never went quiet");
    let before = app.world().resource::<CpuWave>().stats();
    // The field may still be settling below the solver's epsilon; give it time.
    pinger::testing::run_until(
        &mut app,
        |w| {
            w.resource::<CpuWave>().grid().is_some_and(|g| g.is_quiet())
                && w.resource::<PhosphorField>()
                    .grid()
                    .is_some_and(|g| g.is_idle())
        },
        3_000,
    )
    .expect("field quiet, phosphor idle");
    step_fixed(&mut app, 1);
    let mid = app.world().resource::<CpuWave>().stats();
    step_fixed(&mut app, 20);
    let after = app.world().resource::<CpuWave>().stats();
    assert!(before.phosphor_updates > 0);
    assert_eq!(after.substeps_stepped, mid.substeps_stepped);
    assert_eq!(after.phosphor_skipped - mid.phosphor_skipped, 20);
    assert_eq!(after.phosphor_updates, mid.phosphor_updates);
}

// ---------------------------------------------------------------------------
// Determinism
// ---------------------------------------------------------------------------

fn run_with_pings(app: &mut App) -> Vec<Checkpoint> {
    app.insert_resource(ChecksumSettings { every: 30 });
    focus_at_start(app);
    for tick in 0..240u64 {
        match tick {
            5 => ping(app, PingKind::Sweep, None),
            70 => ping(app, PingKind::Sweep, Some(-60.0)),
            150 => ping(app, PingKind::Tick, None),
            _ => {}
        }
        step_fixed(app, 1);
    }
    app.world().resource::<WorldChecksum>().history().to_vec()
}

#[test]
fn same_pings_same_checksums_and_replay_reproduces_them() {
    let mut a = app();
    let sums_a = run_with_pings(&mut a);
    let sums_b = run_with_pings(&mut app());
    assert_eq!(sums_a.len(), 8);
    assert_eq!(sums_a, sums_b);
    // Another thread count gives the same bits.
    let sums_c = run_with_pings(&mut app_with(CpuWaveSettings {
        threads: 1,
        ..Default::default()
    }));
    assert_eq!(sums_a, sums_c);

    // Record and replay in-process (focus included: it is spawned the same way).
    let rec = recording(a.world());
    assert_eq!(rec.header.backend, "headless-cpu");
    let mut replay = app();
    focus_at_start(&mut replay);
    let ticks = install_replay(&mut replay, &rec).expect("install replay");
    step_fixed(&mut replay, ticks.max(240));
    let got = replay
        .world()
        .resource::<WorldChecksum>()
        .history()
        .to_vec();
    assert_eq!(rec.first_divergence(&got), None);
    assert_eq!(got, sums_a);
}

/// A run's pings replayed by another process (`--replay`) reproduce its
/// checksums, at any rayon thread count. No focus here: the pings fire from
/// the window centre.
#[test]
fn process_replay_of_a_run_with_pings_verifies() {
    let mut app = app();
    app.insert_resource(ChecksumSettings { every: 30 });
    for tick in 0..150u64 {
        if tick == 3 {
            ping(&mut app, PingKind::Sweep, None);
        }
        if tick == 60 {
            ping(&mut app, PingKind::Sweep, Some(45.0));
        }
        step_fixed(&mut app, 1);
    }
    // The pings ran through the solver. (Without a focus they fire from the
    // window centre, which is solid in the test cavern, so only their emission
    // substeps step: 31 + 41 at the default timing. Before P1-17 the count
    // was ~115 only because Courant 0.5 spreads a wavelet over more substeps.)
    let stepped = app.world().resource::<CpuWave>().stats().substeps_stepped;
    assert!(stepped >= 60, "{stepped}");
    let rec = recording(app.world());
    assert_eq!(rec.checkpoints.len(), 5);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("wave_cpu");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("pings.pingrec");
    rec.save(&path).expect("save");
    for threads in ["1", "4"] {
        let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
            .args([
                "--headless",
                "cpu",
                "--replay",
                path.to_str().expect("utf8"),
            ])
            .env("RAYON_NUM_THREADS", threads)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .expect("spawn pinger");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(0), "{stdout}");
        assert!(stdout.contains("replay ok checkpoints=5"), "{stdout}");
    }
    // A tampered field checksum is caught.
    let mut bad = PingRec::load(&path).expect("load");
    bad.checkpoints[2].checksum.0 ^= 1 << 40;
    let bad_path = dir.join("pings-tampered.pingrec");
    bad.save(&bad_path).expect("save");
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args([
            "--headless",
            "cpu",
            "--replay",
            bad_path.to_str().expect("utf8"),
        ])
        .output()
        .expect("spawn pinger");
    assert_eq!(out.status.code(), Some(1));
}

// ---------------------------------------------------------------------------
// Throughput (release only)
// ---------------------------------------------------------------------------

/// Real-time factor of `headless-cpu` in the test cavern at the start: while
/// quiet and with a ping in flight. Acceptance: ≥ 50× quiet, ≥ 5× in flight
/// (dev box, `--release`).
#[test]
#[ignore = "perf: run with --release -- --ignored perf_ --nocapture"]
fn perf_cpu_backend_real_time_factor() {
    use std::time::Instant;
    let factor = |ticks: u64, secs: f64| ticks as f64 / 60.0 / secs;
    for threads in [0usize, 1] {
        let mut app = app_with(CpuWaveSettings {
            threads,
            ..Default::default()
        });
        focus_at_start(&mut app);
        step_fixed(&mut app, 2); // build the window
        let t0 = Instant::now();
        step_fixed(&mut app, 1200);
        let quiet = factor(1200, t0.elapsed().as_secs_f64());

        let mut in_flight = Vec::new();
        for (kind, speed) in [
            (PingKind::Sweep, 90.0),
            (PingKind::Sweep, 90.0),
            (PingKind::Sweep, 240.0),
        ] {
            set_speed(&mut app, speed);
            ping(&mut app, kind, None);
            let t0 = Instant::now();
            step_fixed(&mut app, 180);
            in_flight.push((kind, speed, factor(180, t0.elapsed().as_secs_f64())));
        }
        set_speed(&mut app, 90.0);
        // The tail: until the field and the phosphor are quiet again.
        let t0 = Instant::now();
        let tail = pinger::testing::run_until(
            &mut app,
            |w| {
                w.resource::<CpuWave>().grid().is_some_and(|g| g.is_quiet())
                    && w.resource::<PhosphorField>()
                        .grid()
                        .is_some_and(|g| g.peak() == 0.0)
            },
            60 * 120,
        );
        let tail_secs = t0.elapsed().as_secs_f64();
        let t0 = Instant::now();
        step_fixed(&mut app, 1200);
        let quiet_after = factor(1200, t0.elapsed().as_secs_f64());
        eprintln!(
            "threads {threads} (rayon {}): quiet {quiet:.0}x, in flight {}, tail {} ticks in {tail_secs:.2} s, quiet again {quiet_after:.0}x, stats {:?}",
            rayon_threads(),
            in_flight
                .iter()
                .map(|(k, s, f)| format!("{k:?}@{s}: {f:.1}x"))
                .collect::<Vec<_>>()
                .join(", "),
            tail.map_or("> 7200".to_string(), |t| t.to_string()),
            app.world().resource::<CpuWave>().stats()
        );
        if !cfg!(debug_assertions) && threads == 0 {
            assert!(quiet >= 50.0, "quiet {quiet:.1}x < 50x");
            assert!(
                quiet_after >= 50.0,
                "quiet after pings {quiet_after:.1}x < 50x"
            );
            for (k, s, f) in in_flight {
                assert!(f >= 5.0, "{k:?} at {s} m/s: {f:.1}x < 5x");
            }
        }
    }
}

fn rayon_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter)
// ---------------------------------------------------------------------------

fn gpu_app(wave_backend: Option<WaveBackend>) -> Option<App> {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            wave_backend,
            ..Default::default()
        })
    }));
    match built {
        Ok(app)
            if app
                .world()
                .contains_resource::<bevy::render::renderer::RenderDevice>() =>
        {
            Some(app)
        }
        _ => {
            eprintln!("no GPU adapter; skipped");
            None
        }
    }
}

/// Counts GPU ticks queued in `FixedUpdate` (before extraction drains them).
#[derive(Resource, Default)]
struct GpuTicksQueued(usize);

fn count_gpu_ticks(queue: Option<Res<pinger::wave::WaveGpuQueue>>, mut n: ResMut<GpuTicksQueued>) {
    n.0 += queue.map_or(0, |q| q.ticks.len());
}

/// In `headless-gpu` exactly one backend runs: the default GPU one queues
/// ticks and the CPU one stays idle; `--wave-backend cpu` runs the CPU
/// backend, queues nothing for the GPU, and shows the CPU field in the
/// display texture.
#[test]
#[ignore = "needs a GPU"]
fn gpu_headless_gpu_runs_exactly_one_backend() {
    for backend in [None, Some(WaveBackend::Cpu)] {
        let Some(mut app) = gpu_app(backend) else {
            return;
        };
        app.init_resource::<GpuTicksQueued>()
            .add_systems(FixedLast, count_gpu_ticks);
        focus_at_start(&mut app);
        ping(&mut app, PingKind::Sweep, None);
        step_fixed(&mut app, 60);
        let queued = app.world().resource::<GpuTicksQueued>().0;
        let cpu_ticks = app.world().resource::<CpuWave>().stats().ticks;
        match backend {
            None => {
                assert_eq!(*app.world().resource::<WaveBackend>(), WaveBackend::Gpu);
                assert!(queued >= 60, "GPU queued {queued}");
                assert_eq!(cpu_ticks, 0);
                assert!(!field(&app).is_available());
            }
            Some(_) => {
                assert_eq!(*app.world().resource::<WaveBackend>(), WaveBackend::Cpu);
                assert_eq!(queued, 0);
                assert_eq!(cpu_ticks, 60);
                app.world_mut().resource_mut::<WaveClock>().paused = true;
                let shown = read_display(&mut app);
                let f = field(&app);
                let peak = f.texels().iter().fold(0.0f32, |m, t| m.max(t.green));
                assert!(peak > 0.05);
                let worst = shown
                    .iter()
                    .zip(f.texels())
                    .map(|(s, t)| (s[0] - t.green).abs() + (s[1] - t.amber).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    worst <= 2e-3 * peak,
                    "display differs by {worst} (peak {peak})"
                );
            }
        }
    }
}

/// Measures the GPU readback lag: the world is swapped for solid rock at tick
/// `T`, which clears the GPU phosphor in tick `T`'s frame; the first readback
/// of a dark texture must become visible to `FixedUpdate` exactly
/// `GPU_READBACK_LAG_TICKS` ticks later.
#[test]
#[ignore = "needs a GPU"]
fn gpu_readback_lag_is_the_documented_constant() {
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    use std::sync::{Arc, Mutex};
    let Some(mut app) = gpu_app(None) else {
        return;
    };
    focus_at_start(&mut app);
    ping(&mut app, PingKind::Sweep, None);
    step_fixed(&mut app, 40);
    let image = app
        .world()
        .resource::<pinger::wave::WavePhosphorImage>()
        .0
        .clone();
    // (tick at arrival, all dark?) per readback.
    let log: Arc<Mutex<Vec<(u64, bool)>>> = Arc::default();
    let sink = log.clone();
    app.world_mut().spawn(Readback::texture(image)).observe(
        move |event: On<ReadbackComplete>, tick: Res<pinger::SimTick>| {
            // `r` (green) and `g` (amber) of every rgba16float texel are zero.
            let dark = event
                .data
                .as_chunks::<8>()
                .0
                .iter()
                .all(|t| t[..4] == [0; 4]);
            sink.lock().expect("lock").push((tick.0, dark));
        },
    );
    step_fixed(&mut app, 10);
    assert!(
        log.lock().expect("lock").iter().all(|&(_, dark)| !dark),
        "lit before the swap"
    );
    app.world_mut()
        .resource_mut::<WaveWorldSource>()
        .set(|_| pinger_core::Cell::solid(pinger_core::MaterialId::Rock));
    let swap_tick = pinger::testing::sim_tick(&app) + 1;
    step_fixed(&mut app, 10);
    let log = log.lock().expect("lock").clone();
    let arrival = log
        .iter()
        .find(|&&(_, dark)| dark)
        .map(|&(tick, _)| tick)
        .unwrap_or_else(|| panic!("no dark readback: {log:?}"));
    // Delivered during update `arrival` (at extraction); FixedUpdate sees it next tick.
    let lag = arrival + 1 - swap_tick;
    eprintln!(
        "readback lag: swap at tick {swap_tick}, arrival during tick {arrival}, lag {lag}; log {log:?}"
    );
    assert_eq!(lag, GPU_READBACK_LAG_TICKS);
}

#[derive(Resource, Default, Clone)]
struct ReadbackData(std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>);

/// `f16` bits to `f32`.
fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1f);
    let frac = f32::from(bits & 0x3ff);
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 => f32::INFINITY * sign,
        _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

/// Read the display texture back once, stepping ticks until it arrives.
fn read_display(app: &mut App) -> Vec<[f32; 2]> {
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    let image = app
        .world()
        .resource::<pinger::wave::WavePhosphorImage>()
        .0
        .clone();
    let slot = ReadbackData::default();
    let sink = slot.0.clone();
    let reader = app
        .world_mut()
        .spawn(Readback::texture(image))
        .observe(move |event: On<ReadbackComplete>| {
            *sink.lock().expect("lock") = Some(event.data.clone());
        })
        .id();
    for _ in 0..20 {
        step_fixed(app, 1);
        if let Some(bytes) = slot.0.lock().expect("lock").take() {
            app.world_mut().despawn(reader);
            return bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|t| {
                    let r = u16::from_le_bytes([t[0], t[1]]);
                    let g = u16::from_le_bytes([t[2], t[3]]);
                    [f16_to_f32(r), f16_to_f32(g)]
                })
                .collect();
        }
    }
    panic!("display texture readback never completed");
}

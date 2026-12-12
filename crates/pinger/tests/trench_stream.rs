//! P2-09: slice-window streaming. While a `CurrentSector` exists the wave
//! window's material is the sector sampled at the `WaveFocus` depth: strips on
//! scroll, the whole window in place (field kept) when the depth moves more
//! than `SLICE_RESAMPLE_EPSILON_M`. Driven headlessly by inserting the sector
//! and moving a focus directly (the vessel is P2-08).
//!
//! `perf_` tests are `#[ignore]`d; run them in release:
//! `cargo test --release -p pinger --test trench_stream -- --ignored perf_ --nocapture`.
//! `gpu_` tests need an adapter (`PINGER_GPU_TESTS=1 scripts/check.sh`).

use std::sync::Arc;

use bevy::prelude::*;
use pinger::LaunchOptions;
use pinger::command::PendingCommands;
use pinger::determinism::{ChecksumSettings, WorldChecksum};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, step_fixed};
use pinger::trench::{CurrentSector, SliceStream};
use pinger::tuning::Tuned;
use pinger::wave::{CpuWave, WaveFocus, WaveTick, WaveTickInput, WaveWindow, WaveWorldSource};
use pinger_acoustics::fdtd::FdtdParams;
use pinger_acoustics::fixtures::test_cavern;
use pinger_acoustics::gpu::solid_density_min;
use pinger_acoustics::phosphor::PhosphorTuning;
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::units::SLICE_RESAMPLE_EPSILON_M;
use pinger_core::{Cell, MaterialPalette};
use pinger_trench::TrenchSectorVolume;
use pinger_trench::fixtures::shared_test_sector;
use pinger_trench::window::sample_window;

mod common;
use common::CpuReference;

const N: u32 = 512;
/// In chamber B, above the chimney (open 3095–3120 m) down to chamber C.
const CHIMNEY: Vec2 = Vec2::new(310.5, 335.5);
const TOP_M: f32 = 3075.0;

fn sector() -> Arc<TrenchSectorVolume> {
    static SECTOR: std::sync::OnceLock<Arc<TrenchSectorVolume>> = std::sync::OnceLock::new();
    SECTOR
        .get_or_init(|| Arc::new(shared_test_sector().volume.clone()))
        .clone()
}

fn cpu_app() -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    })
}

/// Start a dive: the sector, and a focus at `pos` / `depth`.
fn dive(app: &mut App, pos: Vec2, depth: f32) -> Entity {
    app.insert_resource(CurrentSector { volume: sector() });
    app.world_mut()
        .spawn(WaveFocus {
            pos,
            heading: Vec2::X,
            depth,
        })
        .id()
}

fn focus(app: &mut App, e: Entity) -> Mut<'_, WaveFocus> {
    app.world_mut().get_mut::<WaveFocus>(e).expect("focus")
}

fn ping(app: &mut App, kind: PingKind) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind,
            aim_deg: None,
        });
}

fn tick_input(app: &App) -> WaveTickInput {
    app.world().resource::<WaveTick>().0.clone()
}

fn stream(app: &App) -> &SliceStream {
    app.world().resource::<SliceStream>()
}

fn cpu_material(app: &App) -> Vec<Cell> {
    app.world()
        .resource::<CpuWave>()
        .grid()
        .expect("grid")
        .material()
        .to_vec()
}

/// What the window must hold: a fresh sample at the stream's origin and depth.
fn fresh(app: &App) -> Vec<Cell> {
    let s = stream(app);
    sample_window(s.sector(), s.origin(), N, s.depth())
}

fn solid(c: Cell) -> bool {
    c.density >= solid_density_min()
}

/// Outside a dive (title, sandbox) nothing streams: the window comes from the
/// world source exactly as before.
#[test]
fn without_a_sector_the_world_source_fills_the_window() {
    let mut app = cpu_app();
    step_fixed(&mut app, 3);
    assert!(tick_input(&app).streamed.is_none());
    assert!(!app.world().contains_resource::<SliceStream>());
    let cavern = test_cavern();
    let grid_cells = cpu_material(&app);
    let grid = app.world().resource::<CpuWave>().grid().expect("grid");
    for (i, c) in grid_cells.iter().enumerate() {
        assert_eq!(*c, cavern(grid.world_of(i)));
    }
}

/// Entering the sector refills the window from it; scrolling samples only the
/// strips; a depth change past the epsilon resamples the whole window in
/// place (no rebuild). After each, the CPU backend's material equals a fresh
/// `sample_window`. Leaving restores the world source.
#[test]
fn dive_streams_scrolls_and_resamples_the_cpu_window() {
    let mut app = cpu_app();
    step_fixed(&mut app, 2);
    let gen0 = app.world().resource::<WaveWorldSource>().generation();
    let f = dive(&mut app, CHIMNEY, TOP_M);
    step_fixed(&mut app, 1);
    let t = tick_input(&app);
    let s = t.streamed.as_ref().expect("streamed");
    assert!(!s.resampled);
    assert_eq!(t.entered.len(), 1, "the dive refills the whole window");
    assert_eq!(t.entered[0].size, UVec2::splat(N));
    assert_eq!(t.window_origin, WaveWindow::origin_for(CHIMNEY, N));
    assert_eq!(stream(&app).depth(), TOP_M);
    assert_eq!(*s.window.as_ref(), fresh(&app));
    assert_eq!(cpu_material(&app), fresh(&app));
    assert_eq!(
        app.world().resource::<WaveWorldSource>().generation(),
        gen0 + 1
    );
    let rebuilds = app.world().resource::<CpuWave>().stats().rebuilds;

    // Within the epsilon: nothing changes.
    focus(&mut app, f).depth += SLICE_RESAMPLE_EPSILON_M;
    step_fixed(&mut app, 1);
    let t = tick_input(&app);
    assert!(t.entered.is_empty());
    assert!(!t.streamed.as_ref().expect("streamed").resampled);
    assert_eq!(stream(&app).depth(), TOP_M);

    // Scroll diagonally: two strips, sampled at the sampled depth.
    focus(&mut app, f).pos += Vec2::new(3.0, -2.0);
    step_fixed(&mut app, 1);
    let t = tick_input(&app);
    assert_eq!(t.entered.len(), 2);
    assert!(!t.streamed.as_ref().expect("streamed").resampled);
    assert_eq!(
        stream(&app).stats().strip_cells,
        u64::from(3 * N + 2 * (N - 3))
    );
    assert_eq!(cpu_material(&app), fresh(&app));

    // Past the epsilon: a resample in place.
    focus(&mut app, f).depth += 0.1;
    step_fixed(&mut app, 1);
    let t = tick_input(&app);
    assert!(t.streamed.as_ref().expect("streamed").resampled);
    assert_eq!(stream(&app).depth(), TOP_M + SLICE_RESAMPLE_EPSILON_M + 0.1);
    assert_eq!(cpu_material(&app), fresh(&app));
    let cpu = app.world().resource::<CpuWave>().stats();
    assert_eq!(cpu.rebuilds, rebuilds, "a resample must not rebuild");
    assert_eq!(cpu.resamples, 1);

    // Scroll and resample in the same tick.
    focus(&mut app, f).pos += Vec2::new(-5.0, 7.0);
    focus(&mut app, f).depth += 2.0;
    step_fixed(&mut app, 1);
    assert!(tick_input(&app).streamed.expect("streamed").resampled);
    assert_eq!(cpu_material(&app), fresh(&app));

    // Leaving the sector refills from the world source.
    app.world_mut().remove_resource::<CurrentSector>();
    step_fixed(&mut app, 1);
    let t = tick_input(&app);
    assert!(t.streamed.is_none());
    assert_eq!(t.entered[0].size, UVec2::splat(N));
    assert!(!app.world().contains_resource::<SliceStream>());
    let source = app.world().resource::<WaveWorldSource>().clone();
    let grid = app.world().resource::<CpuWave>().grid().expect("grid");
    for (i, c) in grid.material().iter().enumerate() {
        assert_eq!(*c, source.cell(grid.world_of(i)));
    }
}

/// Sinking 50 m through the chimney at 3 m/s (B, across the thermocline, into
/// C): walls open and close progressively. Material changes only on resample
/// ticks (every 0.25 m), each matches a fresh sample, and no single resample
/// flips more than a small part of the window.
#[test]
fn sinking_through_the_chimney_opens_and_closes_walls_smoothly() {
    let mut app = cpu_app();
    let f = dive(&mut app, CHIMNEY, TOP_M);
    step_fixed(&mut app, 1);
    let per_tick = 3.0 / 60.0;
    let mut prev = cpu_material(&app);
    let first: Vec<bool> = prev.iter().map(|&c| solid(c)).collect();
    let (mut resamples, mut max_flips, mut total_flips) = (0u32, 0usize, 0usize);
    let mut moving = 0u32;
    let mut since = 0u32;
    let mut max_gap = 0u32;
    while focus(&mut app, f).depth < TOP_M + 50.0 {
        focus(&mut app, f).depth += per_tick;
        step_fixed(&mut app, 1);
        since += 1;
        let now = cpu_material(&app);
        let resampled = tick_input(&app).streamed.expect("streamed").resampled;
        if resampled {
            assert_eq!(now, fresh(&app));
            let flips = now
                .iter()
                .zip(&prev)
                .filter(|(a, b)| solid(**a) != solid(**b))
                .count();
            max_flips = max_flips.max(flips);
            total_flips += flips;
            moving += u32::from(flips > 0);
            resamples += 1;
            max_gap = max_gap.max(since);
            since = 0;
        } else {
            assert_eq!(now, prev, "material changed without a resample");
        }
        prev = now;
    }
    let last: Vec<bool> = prev.iter().map(|&c| solid(c)).collect();
    let net = first.iter().zip(&last).filter(|(a, b)| a != b).count();
    let window = (N * N) as usize;
    eprintln!(
        "chimney: {resamples} resamples (max gap {max_gap} ticks, {moving} changed walls), flips \
         per resample max {max_flips} ({:.2} % of the window), total {total_flips}, net {net}",
        100.0 * max_flips as f64 / window as f64
    );
    // 0.05 m per tick: a resample every 5 or 6 ticks (0.25 m and a hair).
    assert!(max_gap <= 6, "{max_gap} ticks between resamples");
    assert!((160..=200).contains(&resamples), "{resamples} resamples");
    assert!(
        net > window / 50,
        "the descent must change the walls ({net})"
    );
    // Progressive: the walls move in many small steps (the stored density
    // ramp is quantised, so not every 0.25 m moves a wall). The largest step
    // is a flat floor or ceiling, which the slice plane crosses at one depth
    // everywhere (chamber B's floor around the chimney mouth); never more
    // than a few percent of the window.
    assert!(
        moving >= resamples / 4,
        "only {moving} of {resamples} resamples changed walls"
    );
    assert!(
        max_flips <= window / 20,
        "{max_flips} flips in one resample"
    );
    assert!(total_flips >= 2 * max_flips);
}

/// Max |p| and the number of clearly moving cells of the CPU field.
fn field_stats(app: &App) -> (f32, usize) {
    let g = app.world().resource::<CpuWave>().grid().expect("grid");
    let peak = g.max_abs();
    let moving = g.p().iter().filter(|p| p.abs() > 1e-3 * peak).count();
    (peak, moving)
}

/// A ping fired before a depth change keeps propagating after it: the field
/// is not cleared by resamples, only cells that turned solid lose theirs.
#[test]
fn a_ping_survives_depth_changes() {
    let run = |sink: f32| {
        let mut app = cpu_app();
        let f = dive(&mut app, CHIMNEY, TOP_M);
        step_fixed(&mut app, 1);
        ping(&mut app, PingKind::Pulse);
        step_fixed(&mut app, 20);
        let before = field_stats(&app);
        for _ in 0..4 {
            focus(&mut app, f).depth += sink;
            step_fixed(&mut app, 1);
        }
        let stats = app.world().resource::<CpuWave>().stats();
        (before, field_stats(&app), stats)
    };
    let (before, still, s0) = run(0.0);
    let (before_b, sunk, s1) = run(0.3);
    assert_eq!(before, before_b);
    assert_eq!(s0.resamples, 0);
    assert_eq!(s1.resamples, 4);
    assert_eq!(s1.rebuilds, s0.rebuilds);
    assert!(s1.resampled_cells > 0, "1.2 m of sinking must move a wall");
    eprintln!("ping after 1.2 m: still {still:?}, sunk {sunk:?}");
    assert!(
        sunk.0 > 0.5 * still.0,
        "the ping lost its pressure: {sunk:?} vs {still:?}"
    );
    assert!(
        sunk.1 * 10 >= still.1 * 9,
        "the moving field shrank: {sunk:?} vs {still:?}"
    );
}

fn dive_checksums(sink: f32) -> Vec<pinger_agent_protocol::Checkpoint> {
    let mut app = cpu_app();
    app.insert_resource(ChecksumSettings { every: 20 });
    let f = dive(&mut app, CHIMNEY, TOP_M);
    for tick in 0..80 {
        if tick == 5 {
            ping(&mut app, PingKind::Pulse);
        }
        let mut sub = focus(&mut app, f);
        sub.depth += sink;
        sub.pos += Vec2::new(0.4, -0.3);
        step_fixed(&mut app, 1);
    }
    app.world().resource::<WorldChecksum>().history().to_vec()
}

#[test]
fn dive_checksums_are_stable_and_see_the_depth() {
    let a = dive_checksums(0.1);
    assert_eq!(a.len(), 4);
    assert_eq!(a, dive_checksums(0.1));
    let other = dive_checksums(0.11);
    assert_ne!(
        a[3], other[3],
        "a different depth path must change the checksum"
    );
}

// ---------------------------------------------------------------------------
// Perf (release)
// ---------------------------------------------------------------------------

/// Per-tick main-thread cost of the streaming: `SliceStream::advance` (with
/// a snapshot held elsewhere, as `WaveTick` does, so scrolls pay the
/// copy-on-write) while sinking at 3 m/s and drifting at 3 m/s, and the CPU
/// backend's in-place `set_material` on a resample. Must stay under 2 ms.
#[test]
#[ignore = "perf: run with --release -- --ignored perf_ --nocapture"]
fn perf_slice_streaming() {
    use pinger_acoustics::fdtd::WaveGrid;
    use std::time::{Duration, Instant};
    for parallel in [true, false] {
        let mut s = SliceStream::new(sector());
        let mut pos = Vec2::new(150.5, 250.5);
        let mut depth = 3040.0;
        s.advance(WaveWindow::origin_for(pos, N), depth, N, true, parallel);
        let (mut worst_resample, mut worst_scroll, mut total) =
            (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let ticks = 1000;
        let mut resample_times = Vec::new();
        for _ in 0..ticks {
            pos += Vec2::new(0.035, 0.035);
            depth += 0.05;
            let held = s.active().cloned();
            let t0 = Instant::now();
            let step = s.advance(WaveWindow::origin_for(pos, N), depth, N, false, parallel);
            let dt = t0.elapsed();
            drop(held);
            total += dt;
            match step {
                pinger::trench::stream::StreamStep::Resampled => {
                    worst_resample = worst_resample.max(dt);
                    resample_times.push(dt);
                }
                _ => worst_scroll = worst_scroll.max(dt),
            }
        }
        resample_times.sort();
        let median = resample_times[resample_times.len() / 2];
        eprintln!(
            "slice streaming (parallel {parallel}): mean {:.3} ms/tick, resample median {:.3} ms, \
             worst {:.3} ms, worst other tick {:.3} ms, {:?}",
            total.as_secs_f64() * 1e3 / f64::from(ticks),
            median.as_secs_f64() * 1e3,
            worst_resample.as_secs_f64() * 1e3,
            worst_scroll.as_secs_f64() * 1e3,
            s.stats()
        );
        if !cfg!(debug_assertions) && parallel {
            assert!(worst_resample < Duration::from_millis(2));
            assert!(worst_scroll < Duration::from_millis(2));
        }
    }
    // The CPU backend's share of a resample (headless CPU only).
    let a = sample_window(&sector(), WaveWindow::origin_for(CHIMNEY, N), N, 3100.0);
    let b = sample_window(&sector(), WaveWindow::origin_for(CHIMNEY, N), N, 3100.3);
    let mut grid = WaveGrid::new(
        N,
        WaveWindow::origin_for(CHIMNEY, N),
        &MaterialPalette::default(),
        FdtdParams::default(),
    );
    grid.set_material(&a);
    let mut worst = Duration::ZERO;
    for i in 0..20 {
        let t0 = Instant::now();
        let changed = grid.set_material(if i % 2 == 0 { &b } else { &a });
        worst = worst.max(t0.elapsed());
        assert!(changed > 0);
    }
    eprintln!(
        "WaveGrid::set_material (512², 0.3 m step): worst {:.3} ms",
        worst.as_secs_f64() * 1e3
    );
    // The GPU backend's share (render world, Prepare): packing the snapshot.
    let input = WaveTickInput {
        grid_size: N,
        window_origin: WaveWindow::origin_for(CHIMNEY, N),
        streamed: Some(pinger::wave::StreamedMaterial {
            window: Arc::new(b),
            resampled: true,
            patched: Vec::new(),
            ghosts: None,
        }),
        ..Default::default()
    };
    let tick = pinger::wave::GpuTick::build(
        &input,
        &FdtdParams::default(),
        &MaterialPalette::default(),
        &PhosphorTuning::default(),
    );
    let source = WaveWorldSource::default();
    let mut worst = Duration::ZERO;
    for _ in 0..20 {
        let t0 = Instant::now();
        let (frame, _) = pinger::wave::PackedFrame::pack(std::slice::from_ref(&tick), &source, 0);
        worst = worst.max(t0.elapsed());
        assert_eq!(frame.material.len(), (N * N) as usize);
    }
    eprintln!(
        "PackedFrame::pack of a resample tick (512²): worst {:.3} ms",
        worst.as_secs_f64() * 1e3
    );
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter)
// ---------------------------------------------------------------------------

/// `f16` bits to `f32` (the display texture is `rgba16float`).
fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1f);
    let frac = f32::from(bits & 0x3ff);
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 => {
            if frac == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

#[derive(Resource, Default, Clone)]
struct ReadbackData(Arc<std::sync::Mutex<Option<Vec<u8>>>>);

/// Read the phosphor display texture back, stepping ticks until it arrives.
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

/// The real kernels in `headless-gpu` during a dive: a Pulse in chamber B,
/// then sinking into the chimney (in-place resamples: material upload and
/// `zero_solid`) while drifting (streamed strips), then paused. The GPU
/// phosphor matches the CPU reference run on the same tick inputs.
#[test]
#[ignore = "needs a GPU"]
fn gpu_dive_matches_the_cpu_reference() {
    use pinger::wave::WaveClock;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            ..Default::default()
        })
    }));
    let mut app = match built {
        Ok(app)
            if app
                .world()
                .contains_resource::<bevy::render::renderer::RenderDevice>() =>
        {
            app
        }
        _ => {
            eprintln!("gpu_dive_matches_the_cpu_reference: no GPU adapter; skipped");
            return;
        }
    };
    let w = app.world();
    let fdtd = w.resource::<Tuned<FdtdParams>>().0;
    let palette = w.resource::<Tuned<MaterialPalette>>().0.clone();
    let tuning: PhosphorTuning = w.resource::<Tuned<PhosphorTuning>>().0;
    let cavern = test_cavern();
    let mut cpu = None;
    let mut step = |app: &mut App, n: u64| {
        for _ in 0..n {
            step_fixed(app, 1);
            let t = tick_input(app);
            CpuReference::apply(&mut cpu, &t, fdtd, &palette, &tuning, &cavern);
        }
    };
    step(&mut app, 3);
    let f = dive(&mut app, CHIMNEY + Vec2::new(-20.0, 15.0), 3085.0);
    step(&mut app, 3);
    ping(&mut app, PingKind::Pulse);
    step(&mut app, 15);
    let mut resamples = 0;
    for _ in 0..60 {
        let mut sub = focus(&mut app, f);
        sub.depth += 0.1;
        sub.pos += Vec2::new(0.4, -0.3);
        step(&mut app, 1);
        resamples += u32::from(
            app.world()
                .resource::<WaveTick>()
                .streamed
                .as_ref()
                .is_some_and(|s| s.resampled),
        );
    }
    assert!(resamples >= 15, "{resamples} resamples");
    app.world_mut().resource_mut::<WaveClock>().paused = true;
    step(&mut app, 10);

    let gpu = read_display(&mut app);
    let cpu = cpu.expect("cpu ran");
    assert_eq!(gpu.len(), (N * N) as usize);
    let cpu_green: Vec<f32> = cpu.phosphor.texels().iter().map(|t| t.green).collect();
    let peak = cpu_green.iter().fold(0.0f32, |m, &g| m.max(g));
    assert!(peak > 0.1, "CPU reference barely lit: {peak}");
    let lit = gpu.iter().filter(|t| t[0] > 0.01 * peak).count();
    assert!(lit > 2_000, "only {lit} lit texels");
    // Same tolerance as `gpu_wave_rings_match_cpu_and_pause_freezes`.
    let tol = 2e-3 * peak + 1e-4;
    let mut worst = (0.0f32, 0usize);
    let mut flipped = 0usize;
    for (i, (g, c)) in gpu.iter().zip(&cpu_green).enumerate() {
        let d = (g[0] - c).abs();
        if d > tol {
            flipped += 1;
        }
        if d > worst.0 {
            worst = (d, i);
        }
    }
    eprintln!(
        "gpu vs cpu (dive): peak {peak}, lit {lit}, {resamples} resamples, worst |d| {} at \
         storage {} (tol {tol}), {flipped} texels beyond tol",
        worst.0, worst.1
    );
    assert!(
        flipped <= lit / 10_000 + 1 && worst.0 <= 0.05 * peak,
        "GPU phosphor differs from the CPU reference in {flipped} texels, worst {} at storage \
         cell {} (gpu {}, cpu {})",
        worst.0,
        worst.1,
        gpu[worst.1][0],
        cpu_green[worst.1]
    );
}

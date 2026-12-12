//! P1-06: the wave clock, commands → pings, the window and the per-tick
//! backend input, driven headlessly through `build_app` and `PendingCommands`.
//! The `gpu_` test runs the real kernels in `headless-gpu` and checks them
//! against the CPU reference.

use bevy::prelude::*;
use pinger::LaunchOptions;
use pinger::command::PendingCommands;
use pinger::determinism::{ChecksumSettings, WorldChecksum};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, step_fixed};
use pinger::tuning::Tuned;
use pinger::wave::{
    GpuTick, PendingEmissions, WaveClock, WaveFocus, WaveTick, WaveTickInput, WaveWindow,
    WaveWorldSource,
};
use pinger_acoustics::fdtd::{FdtdParams, WaveGrid};
use pinger_acoustics::gpu::ClearRect;
use pinger_acoustics::timing::{MAX_SUBSTEPS_PER_FRAME, WaveTiming};
use pinger_acoustics::waveform::{self, PingSchedule, PingTuning};
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::{Cell, CellCoord, MaterialId, MaterialPalette};

mod common;
use common::CpuReference;

fn app() -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    })
}

fn set_speed(app: &mut App, speed: f32) {
    app.world_mut()
        .resource_mut::<Tuned<WaveTiming>>()
        .sound_speed_mps = speed;
}

fn ping(app: &mut App, kind: PingKind, aim_deg: Option<f32>) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping { kind, aim_deg });
}

fn tick_input(app: &App) -> WaveTickInput {
    app.world().resource::<WaveTick>().0.clone()
}

/// Step `ticks` ticks, collecting each tick's backend input.
fn run(app: &mut App, ticks: u64) -> Vec<WaveTickInput> {
    (0..ticks)
        .map(|_| {
            step_fixed(app, 1);
            tick_input(app)
        })
        .collect()
}

#[test]
fn substeps_per_tick_follow_the_sound_speed() {
    for speed in [30.0f32, 60.0, 90.0, 120.0, 240.0] {
        let mut app = app();
        set_speed(&mut app, speed);
        let inputs = run(&mut app, 120);
        let timing = app.world().resource::<Tuned<WaveTiming>>().0;
        let total: u64 = inputs.iter().map(|t| u64::from(t.substeps)).sum();
        let expected = 2.0 / timing.substep_dt();
        assert!(
            (total as f32 - expected).abs() <= 1.0,
            "{speed} m/s: {total} substeps in 2 s, expected {expected}"
        );
        // Substeps are contiguous and the clock agrees.
        let mut next = 0;
        for t in &inputs {
            assert_eq!(t.first_substep, next);
            assert!(t.substeps <= MAX_SUBSTEPS_PER_FRAME);
            assert_eq!(t.timing, timing);
            next += u64::from(t.substeps);
        }
        assert_eq!(app.world().resource::<WaveClock>().substep, next);
    }
}

/// The fixed timestep makes the frame rate a clock question: at 30, 60 and
/// 144 Hz ticks one simulated second runs `1 / substep_dt` substeps.
#[test]
fn substep_rate_is_correct_at_30_60_144_hz() {
    for hz in [30.0f64, 60.0, 144.0] {
        let mut app = app();
        app.insert_resource(Time::<Fixed>::from_hz(hz));
        let inputs = run(&mut app, hz as u64 * 3);
        let total: u64 = inputs.iter().map(|t| u64::from(t.substeps)).sum();
        let expected = 3.0 / WaveTiming::default().substep_dt();
        assert!(
            (total as f32 - expected).abs() <= 1.0,
            "{hz} Hz: {total} substeps in 3 s, expected {expected}"
        );
        assert!((inputs[0].sim_dt - (1.0 / hz) as f32).abs() < 1e-6);
    }
}

#[test]
fn too_many_substeps_are_clamped() {
    let mut app = app();
    set_speed(&mut app, 240.0);
    // 10 Hz ticks at 240 m/s would need 48 substeps each.
    app.insert_resource(Time::<Fixed>::from_hz(10.0));
    let inputs = run(&mut app, 5);
    assert!(inputs.iter().all(|t| t.substeps == MAX_SUBSTEPS_PER_FRAME));
    let clock = app.world().resource::<WaveClock>();
    assert_eq!(clock.clamped_ticks, 5);
    assert!(clock.accumulator < WaveTiming::default().substep_dt());
}

/// Changing the sound speed mid-ping changes the substep rate on the next
/// tick, and the ping's samples still come out exactly as scheduled (same
/// sequence, no gap or repeat): only how many substeps a tick holds changes.
#[test]
fn live_sound_speed_change_mid_ping() {
    let mut app = app();
    set_speed(&mut app, 30.0);
    ping(&mut app, PingKind::Pulse, None);
    let mut inputs = run(&mut app, 6);
    assert!(inputs.iter().all(|t| t.substeps <= 2));
    set_speed(&mut app, 240.0);
    let after = run(&mut app, 12);
    // 240 m/s at the default Courant 0.8: 5 substeps per 60 Hz tick.
    let fast = WaveTiming {
        sound_speed_mps: 240.0,
        ..WaveTiming::default()
    };
    let per_tick = (1.0 / 60.0 / fast.substep_dt()).round() as u32;
    // The first fast tick also turns the slow remainder (under one 30 m/s
    // substep, i.e. up to 8 fast ones) into fast substeps.
    let slow = WaveTiming {
        sound_speed_mps: 30.0,
        ..WaveTiming::default()
    };
    let first_most = ((1.0 / 60.0 + slow.substep_dt()) / fast.substep_dt()).ceil() as u32;
    assert!((per_tick..=first_most).contains(&after[0].substeps));
    assert!(
        after[1..]
            .iter()
            .all(|t| t.substeps.abs_diff(per_tick) <= 1),
        "{:?}",
        after.iter().map(|t| t.substeps).collect::<Vec<_>>()
    );
    inputs.extend(after);

    let schedule = PingSchedule::new(
        &PingTuning::default(),
        waveform::PingKind::Pulse,
        WaveWindow::default().centre(512),
        Vec2::X,
        0,
    );
    let timing = WaveTiming::default();
    let emitted: Vec<_> = inputs
        .iter()
        .flat_map(|t| (0..t.substeps).map(move |i| (t.first_substep + u64::from(i), t.row(i))))
        // The ping is retired after the tick of its last sample; later
        // substeps of that tick carry inactive padding.
        .filter(|(s, row)| !row.is_empty() && *s < schedule.end_substep(&timing))
        .map(|(s, row)| (s, row.to_vec()))
        .collect();
    assert_eq!(emitted, schedule.samples(&timing));
    assert!(
        inputs
            .iter()
            .flat_map(|t| (0..t.substeps).map(move |i| (t.first_substep + u64::from(i), t.row(i))))
            .filter(|(s, _)| *s >= schedule.end_substep(&timing))
            .all(|(_, row)| row.iter().all(|e| !e.is_active()))
    );
    // Finished pings are retired.
    assert!(app.world().resource::<PendingEmissions>().pings.is_empty());
}

#[test]
fn pause_freezes_the_clock_and_keeps_pings() {
    let mut app = app();
    step_fixed(&mut app, 10);
    let before = app.world().resource::<WaveClock>().clone();
    app.world_mut().resource_mut::<WaveClock>().paused = true;
    ping(&mut app, PingKind::Tick, None);
    let paused = run(&mut app, 30);
    assert!(paused.iter().all(|t| t.substeps == 0 && t.sim_dt == 0.0));
    assert!(paused.iter().all(|t| t.emitters.is_empty()));
    let clock = app.world().resource::<WaveClock>();
    assert_eq!(clock.substep, before.substep);
    assert_eq!(clock.accumulator, before.accumulator);
    let pending = &app.world().resource::<PendingEmissions>().pings;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].start_substep(), before.substep);
    // Single steps run while paused.
    app.world_mut().resource_mut::<WaveClock>().single_steps = 1;
    let t = run(&mut app, 1).remove(0);
    assert_eq!(t.substeps, 1);
    assert_eq!(t.first_substep, before.substep);
    assert!((t.sim_dt - WaveTiming::default().substep_dt()).abs() < 1e-9);
}

#[test]
fn ping_commands_become_schedules_at_the_focus() {
    let mut app = app();
    // No focus: the window centre, facing east.
    ping(&mut app, PingKind::Pulse, None);
    let t = run(&mut app, 1).remove(0);
    let pending = app.world().resource::<PendingEmissions>().clone();
    assert_eq!(pending.pings.len(), 1);
    assert_eq!(pending.fired, 1);
    let p = pending.pings[0];
    assert_eq!(p.kind(), waveform::PingKind::Pulse);
    assert_eq!(p.origin(), Vec2::new(256.0, 256.0));
    assert_eq!(p.start_substep(), 0);
    assert_eq!(t.emitter_width, 1);
    for i in 0..t.substeps {
        assert_eq!(t.row(i), &p.emitters_at(u64::from(i), &t.timing)[..]);
    }
    assert_eq!(t.listener_pos, Vec2::new(256.0, 256.0));

    // With a focus facing north, a Sweep aimed 90° clockwise points east.
    let pos = Vec2::new(152.5, 220.5);
    app.world_mut().spawn(WaveFocus {
        pos,
        heading: Vec2::Y,
        depth: 0.0,
    });
    let start = app.world().resource::<WaveClock>().substep;
    ping(&mut app, PingKind::Sweep, Some(90.0));
    let t = run(&mut app, 1).remove(0);
    let sweep = *app
        .world()
        .resource::<PendingEmissions>()
        .pings
        .iter()
        .find(|p| p.kind() == waveform::PingKind::Sweep)
        .expect("sweep queued");
    assert_eq!(sweep.origin(), pos);
    assert!((sweep.heading() - Vec2::X).length() < 1e-6);
    assert_eq!(sweep.start_substep(), start);
    let elements = PingTuning::default().sweep_elements as usize;
    assert_eq!(t.emitter_width as usize, 1 + elements);
    assert_eq!(t.listener_pos, pos);
    assert_eq!(
        t.emitters.len(),
        t.substeps as usize * t.emitter_width as usize
    );
}

#[test]
fn moving_focus_scrolls_the_window() {
    let mut app = app();
    let t = run(&mut app, 1).remove(0);
    // First tick: the whole window, at the cavern origin.
    assert_eq!(t.window_origin, CellCoord::new(0, 0));
    assert_eq!(t.entered.len(), 1);
    assert_eq!(t.entered[0].size, UVec2::splat(512));
    assert!(run(&mut app, 1)[0].entered.is_empty());

    let focus = app
        .world_mut()
        .spawn(WaveFocus::at(Vec2::new(300.5, 300.5)))
        .id();
    let t = run(&mut app, 1).remove(0);
    assert_eq!(t.window_origin, CellCoord::new(44, 44));
    assert_eq!(
        t.entered,
        ClearRect::scroll_strips(CellCoord::new(0, 0), CellCoord::new(44, 44), 512)
    );
    app.world_mut()
        .get_mut::<WaveFocus>(focus)
        .expect("focus")
        .pos += Vec2::new(3.0, -2.0);
    let t = run(&mut app, 1).remove(0);
    assert_eq!(t.window_origin, CellCoord::new(47, 42));
    assert_eq!(
        t.entered,
        ClearRect::scroll_strips(CellCoord::new(44, 44), CellCoord::new(47, 42), 512)
    );
    assert_eq!(t.entered.len(), 2);
    // A new world refills the whole window.
    app.world_mut()
        .resource_mut::<WaveWorldSource>()
        .set(|_| Cell::WATER);
    let t = run(&mut app, 1).remove(0);
    assert_eq!(t.entered.len(), 1);
    assert_eq!(t.entered[0].origin, IVec2::new(47, 42));
    assert_eq!(t.entered[0].size, UVec2::splat(512));
}

/// The GPU form of a tick: one `SimParams` per substep, identical to the
/// canonical `WaveGrid::sim_params` for a grid at the tick's origin.
#[test]
fn gpu_tick_matches_the_cpu_reference_params() {
    let mut app = app();
    app.world_mut()
        .spawn(WaveFocus::at(Vec2::new(152.5, 220.5)));
    ping(&mut app, PingKind::Sweep, None);
    let t = run(&mut app, 1).remove(0);
    let w = app.world();
    let fdtd = w.resource::<Tuned<FdtdParams>>().0;
    let palette = w.resource::<Tuned<MaterialPalette>>().0.clone();
    let gpu = GpuTick::build(
        &t,
        &fdtd,
        &palette,
        &w.resource::<Tuned<pinger_acoustics::phosphor::PhosphorTuning>>()
            .0,
    );
    let grid = WaveGrid::new(512, t.window_origin, &palette, fdtd);
    assert_eq!(gpu.sim_params.len(), t.substeps as usize);
    assert!(t.substeps > 0);
    for (i, p) in gpu.sim_params.iter().enumerate() {
        let want = grid.sim_params(&t.timing, t.tick as u32, i as u32, t.emitter_width);
        assert_eq!(*p, want, "substep {i}");
    }
    assert_eq!(gpu.emitters, t.emitters);
    assert_eq!(gpu.phosphor.window_origin, t.window_origin.0);
    assert_eq!(gpu.phosphor.dt, t.sim_dt);
    assert_eq!(gpu.phosphor.listener_pos, t.listener_pos);
    assert_eq!(gpu.palette, *grid.gpu_palette());
}

fn checksums(ping_at: Option<u64>) -> Vec<pinger_agent_protocol::Checkpoint> {
    let mut app = app();
    app.insert_resource(ChecksumSettings { every: 30 });
    for tick in 0..120 {
        if Some(tick) == ping_at {
            ping(&mut app, PingKind::Sweep, Some(45.0));
        }
        step_fixed(&mut app, 1);
    }
    app.world().resource::<WorldChecksum>().history().to_vec()
}

#[test]
fn same_commands_same_checksums_and_a_ping_changes_them() {
    let a = checksums(Some(10));
    let b = checksums(Some(10));
    assert_eq!(a.len(), 4);
    assert_eq!(a, b);
    let quiet = checksums(None);
    assert_ne!(a[0], quiet[0], "a ping in flight must change the checksum");
    assert_ne!(a[3], quiet[3], "a fired ping must stay in the checksum");
    let later = checksums(Some(11));
    assert_ne!(a, later);
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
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
struct ReadbackData(std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>);

/// Read the phosphor display texture back (one-shot), stepping ticks until it arrives.
fn read_display(app: &mut App) -> Vec<[f32; 2]> {
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    let image = app
        .world()
        .resource::<pinger::wave::WavePhosphorImage>()
        .0
        .clone();
    let slot = ReadbackData::default();
    let sink = slot.0.clone();
    // Not `ReadbackOnce`: it is removed in `First`, before an update spawned
    // from outside a system ever extracts it.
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

/// The real kernels in `headless-gpu`: a Pulse and a Sweep from a moving focus
/// in the test cavern light the phosphor, with the sound speed switched from
/// 30 to 240 m/s mid-ping; the result matches the CPU reference run on the
/// same tick inputs (strips, emitters, ping-pong and all), and pausing (N = 0)
/// freezes the display.
#[test]
#[ignore = "needs a GPU"]
fn gpu_wave_rings_match_cpu_and_pause_freezes() {
    use pinger_acoustics::fixtures::{TestCavern, test_cavern};
    use pinger_acoustics::phosphor::PhosphorTuning;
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
            eprintln!("gpu_wave_rings_match_cpu_and_pause_freezes: no GPU adapter; skipped");
            return;
        }
    };
    let start = TestCavern::START.center();
    let focus = app.world_mut().spawn(WaveFocus::at(start)).id();
    let world = test_cavern();
    let w = app.world();
    let fdtd = w.resource::<Tuned<FdtdParams>>().0;
    let palette = w.resource::<Tuned<MaterialPalette>>().0.clone();
    let tuning: PhosphorTuning = w.resource::<Tuned<PhosphorTuning>>().0;
    let mut cpu = None;
    let mut step = |app: &mut App, n: u64| {
        for t in run(app, n) {
            CpuReference::apply(&mut cpu, &t, fdtd, &palette, &tuning, &world);
        }
    };

    // Start slow and switch to 240 m/s mid-ping (ADR 0004: a live dial).
    set_speed(&mut app, 30.0);
    step(&mut app, 5);
    ping(&mut app, PingKind::Pulse, None);
    step(&mut app, 20);
    set_speed(&mut app, 240.0);
    step(&mut app, 10);
    // Drift east-north-east (scrolls the window, refills strips mid-ping).
    for _ in 0..10 {
        app.world_mut()
            .get_mut::<WaveFocus>(focus)
            .expect("focus")
            .pos += Vec2::new(1.5, 0.5);
        step(&mut app, 1);
    }
    ping(&mut app, PingKind::Sweep, Some(30.0));
    step(&mut app, 30);
    app.world_mut().resource_mut::<WaveClock>().paused = true;
    // Paused ticks: no substeps, phosphor dt 0. Let the GPU catch up.
    step(&mut app, 10);

    let gpu = read_display(&mut app);
    let again = read_display(&mut app);
    let cpu = cpu.expect("cpu ran");
    let n = 512usize;
    assert_eq!(gpu.len(), n * n);
    assert_eq!(gpu, again, "a paused wave field must not change");

    let cpu_green: Vec<f32> = cpu.phosphor.texels().iter().map(|t| t.green).collect();
    let peak = cpu_green.iter().fold(0.0f32, |m, &g| m.max(g));
    assert!(peak > 0.1, "CPU reference barely lit: {peak}");
    let lit = gpu.iter().filter(|t| t[0] > 0.01 * peak).count();
    assert!(lit > 5_000, "only {lit} lit texels");
    // f16 display quantisation (2^-11 relative) plus GPU FMA/division rounding.
    let tol = 2e-3 * peak + 1e-4;
    // The GPU's own FDTD rounds differently (FMA), and the phosphor's strike
    // decisions (does a return restart the glow?) turn a rounding-level
    // envelope difference at a threshold into a whole glow's difference. So
    // a few texels (at most 1 in 10,000 lit; 1 at the P1-17 defaults: a dim
    // reverb strike restarted the glow on the CPU only) may differ by more,
    // but never by more than a dim glow.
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
        "gpu vs cpu: peak {peak}, lit {lit}, worst |d| {} at storage {} (tol {tol}), \
         {flipped} texels beyond tol",
        worst.0, worst.1
    );
    assert!(
        flipped <= lit / 10_000 && worst.0 <= 0.05 * peak,
        "GPU phosphor differs from the CPU reference in {flipped} texels, worst {} at storage \
         cell {} (gpu {}, cpu {})",
        worst.0,
        worst.1,
        gpu[worst.1][0],
        cpu_green[worst.1]
    );
    // Walls near the start are lit (water cells along the rock face).
    let wall_lit = (0..n * n).filter(|&i| {
        let at = cpu.grid.world_of(i);
        let solid = |c: CellCoord| world(c).density >= 128;
        !solid(at)
            && [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(dx, dy)| solid(CellCoord::new(at.0.x + dx, at.0.y + dy)))
            && gpu[i][0] > 0.05 * peak
    });
    assert!(wall_lit.count() > 100, "cavern walls not lit");
    let _ = MaterialId::Rock;
}

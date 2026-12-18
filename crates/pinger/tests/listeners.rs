//! P3-02: wave-field listener sampling ([`WaveListener`] → [`WaveHearing`])
//! on both backends, driven headlessly through `build_app` and commands.
//!
//! * CPU backend: stamping, `None` outside the window interior / off the
//!   slice / beyond 64, arrival time against `WaveTiming`, and listeners
//!   leave the determinism checksum unchanged (hearing is diagnostic only, Q30).
//! * `calibration_test_sector_tl_table`: wave-field transmission loss in
//!   `test_sector`, open water and behind rock, against free field, for
//!   tuning the ledger (P3-01). Print the table with
//!   `cargo test -p pinger --test listeners calibration_ -- --nocapture`.
//! * `gpu_` tests need an adapter (`PINGER_GPU_TESTS=1 scripts/check.sh`):
//!   CPU/GPU parity and the readback latency, and the GPU cost of 64 listeners.
//! * `perf_listener_bank_cost` (ignored, release): CPU cost per substep.

use bevy::prelude::*;
use pinger::LaunchOptions;
use pinger::command::PendingCommands;
use pinger::determinism::WorldChecksum;
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, sim_tick, step_fixed};
use pinger::tuning::Tuned;
use pinger::wave::{
    ListenerEnvelope, PendingEmissions, WaveFocus, WaveHearing, WaveListener, WaveTick,
    WaveWorldSource,
};
use pinger_acoustics::fixtures::open_water;
use pinger_acoustics::timing::WaveTiming;
use pinger_agent_protocol::{PilotAction, PingKind};

fn cpu_app() -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    })
}

fn ping(app: &mut App, kind: PingKind) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind,
            aim_deg: None,
        });
}

fn set_speed(app: &mut App, speed: f32) {
    app.world_mut()
        .resource_mut::<Tuned<WaveTiming>>()
        .sound_speed_mps = speed;
}

fn timing(app: &App) -> WaveTiming {
    app.world().resource::<Tuned<WaveTiming>>().0
}

/// Open water, a focus at the origin (depth 0), one tick to fill the window.
fn open_water_app() -> App {
    let mut app = cpu_app();
    app.world_mut()
        .resource_mut::<WaveWorldSource>()
        .set(open_water());
    app.world_mut().spawn(WaveFocus::at(Vec2::ZERO));
    // The omni ping these measurements use is the long survey wavelet (the
    // Pulse until Q258 dropped it), fired as the Tick. Scenario setup only.
    app.world_mut()
        .resource_mut::<pinger::tuning::Tuned<pinger_acoustics::waveform::PingTuning>>()
        .0
        .tick = pinger_acoustics::waveform::PingSpec::SURVEY;
    step_fixed(&mut app, 1);
    app
}

fn spawn(app: &mut App, id: u32, pos: Vec2, depth: f32) -> Entity {
    app.world_mut().spawn(WaveListener { id, pos, depth }).id()
}

fn hearing(app: &App, e: Entity) -> WaveHearing {
    *app.world()
        .get::<WaveHearing>(e)
        .expect("listeners get a hearing")
}

/// Step `ticks` ticks, keeping each listener's loudest envelope.
fn run_peaks(app: &mut App, listeners: &[Entity], ticks: u64) -> Vec<Option<ListenerEnvelope>> {
    let mut peaks = vec![None; listeners.len()];
    for _ in 0..ticks {
        step_fixed(app, 1);
        for (peak, &e) in peaks.iter_mut().zip(listeners) {
            if let Some(env) = hearing(app, e).envelope {
                *peak = Some(peak.map_or(env, |p: ListenerEnvelope| p.merge(env)));
            }
        }
    }
    peaks
}

/// The newest ping's emission centre (absolute substep, fractional).
fn ping_centre(app: &App) -> f64 {
    let timing = timing(app);
    app.world()
        .resource::<PendingEmissions>()
        .recent
        .iter()
        .last()
        .expect("a ping was fired")
        .1
        .centre_substep(&timing)
}

// ---------------------------------------------------------------------------
// CPU backend
// ---------------------------------------------------------------------------

/// Every tick with substeps stamps every listener with that tick and its
/// substeps; listeners outside the window interior, off the slice or beyond
/// the 64 lowest ids hear `None`; the ones inside hear the ping.
#[test]
fn cpu_hearing_is_stamped_every_tick_and_none_outside() {
    let mut app = open_water_app();
    let inside = spawn(&mut app, 1, Vec2::new(20.0, 0.0), 0.0);
    let outside = spawn(&mut app, 2, Vec2::new(300.0, 0.0), 0.0);
    // In the window (256 m half-width) but in the 24-cell sponge.
    let sponge = spawn(&mut app, 3, Vec2::new(0.0, 240.0), 0.0);
    let deep = spawn(&mut app, 4, Vec2::new(0.0, 20.0), 5.5);
    let near_slice = spawn(&mut app, 5, Vec2::new(-20.0, 0.0), -5.0);
    ping(&mut app, PingKind::Tick);
    let all = [inside, outside, sponge, deep, near_slice];
    let mut loudest = [0.0f32; 2];
    for _ in 0..60 {
        step_fixed(&mut app, 1);
        let t = app.world().resource::<WaveTick>().0.clone();
        if t.substeps == 0 {
            continue;
        }
        for e in all {
            let h = hearing(&app, e);
            assert_eq!(h.tick, sim_tick(&app));
            assert_eq!(h.first_tick, h.tick, "one tick per window on the CPU");
            assert_eq!(h.first_substep, t.first_substep);
            assert_eq!(h.substeps, t.substeps);
        }
        for e in [outside, sponge, deep] {
            assert_eq!(hearing(&app, e).envelope, None);
        }
        for (k, e) in [inside, near_slice].into_iter().enumerate() {
            let env = hearing(&app, e).envelope.expect("sampled");
            loudest[k] = loudest[k].max(env.max_env);
            assert_eq!(env.samples, t.substeps);
            assert!(
                (t.first_substep..t.first_substep + u64::from(t.substeps))
                    .contains(&env.substep_of_max)
            );
        }
    }
    assert!(loudest.iter().all(|&e| e > 0.05), "{loudest:?}");

    // More than 64 listeners: the 64 lowest ids are sampled, the rest hear None.
    let extra: Vec<(u32, Entity)> = (100..170u32)
        .rev()
        .map(|id| (id, spawn(&mut app, id, Vec2::new(5.0, 5.0), 0.0)))
        .collect();
    step_fixed(&mut app, 2);
    // Ids 1..=5 take five of the 64 slots, so 100..159 are in.
    for (id, e) in extra {
        let heard = hearing(&app, e).envelope.is_some();
        assert_eq!(heard, id < 159, "listener {id}");
    }
}

/// The peak arrives at a listener `r` metres away `r / c` after the ping's
/// emission centre, within two cells, at several sound speeds and Courant
/// numbers and in several directions (the timing in force is read, never
/// cached: a different Courant number changes the substeps per metre).
#[test]
fn arrival_matches_the_sound_speed() {
    for (speed, courant) in [(60.0f32, 0.8f32), (90.0, 0.6), (150.0, 0.8)] {
        let mut app = open_water_app();
        set_speed(&mut app, speed);
        app.world_mut().resource_mut::<Tuned<WaveTiming>>().courant = courant;
        let dirs = [
            Vec2::X,
            Vec2::Y,
            Vec2::new(-1.0, 0.0),
            Vec2::new(1.0, 1.0).normalize(),
            Vec2::new(-0.6, -0.8),
        ];
        // Grid dispersion slows the survey wavelet by ~1.5-2 % of the range (more at
        // lower Courant numbers; +2.3 m at 100 m at Courant 0.6), so the
        // two-cell bound holds out to ~80 m.
        let radii = [10.0f32, 30.0, 50.0, 70.0];
        let mut listeners = Vec::new();
        let mut want = Vec::new();
        for (i, &r) in radii.iter().enumerate() {
            for (j, &d) in dirs.iter().enumerate() {
                let id = (i * dirs.len() + j) as u32;
                // Off the cell centres on purpose (bilinear).
                listeners.push(spawn(&mut app, id, d * r + Vec2::new(0.5, 0.5), 0.0));
                want.push(r);
            }
        }
        ping(&mut app, PingKind::Tick);
        step_fixed(&mut app, 1);
        let centre = ping_centre(&app);
        let t = timing(&app);
        let ticks = (1.5 * 80.0 / speed * 60.0) as u64 + 30;
        let peaks = run_peaks(&mut app, &listeners, ticks);
        let mut worst = 0.0f32;
        let mut report = Vec::new();
        for ((peak, &r), &e) in peaks.iter().zip(&want).zip(&listeners) {
            let peak = peak.expect("heard");
            let pos = app.world().get::<WaveListener>(e).expect("listener").pos;
            // Distance from the ping (fired at the focus, the origin) to the listener.
            let r_true = pos.length();
            let travelled = ((peak.substep_of_max as f64 - centre) as f32)
                * t.courant
                * pinger_core::units::CELL_SIZE_M;
            let err = travelled - r_true;
            worst = worst.max(err.abs());
            report.push(format!(
                "r {r:5.1} ({r_true:6.2}): {travelled:7.2} m ({err:+.2})"
            ));
        }
        eprintln!("{speed} m/s, Courant {courant}:\n  {}", report.join("\n  "));
        assert!(
            worst <= 2.0,
            "{speed} m/s, Courant {courant}: worst arrival error {worst} m"
        );
    }
}

/// Hearing is diagnostic only: a run with listeners has exactly the
/// checksums of the same run without them.
#[test]
fn listeners_do_not_change_the_checksum() {
    let run = |listeners: bool| {
        let mut app = cpu_app();
        app.world_mut().spawn(WaveFocus::at(
            pinger_acoustics::fixtures::TestCavern::START.center(),
        ));
        if listeners {
            let c = pinger_acoustics::fixtures::TestCavern::START.center();
            for id in 0..12u32 {
                let a = id as f32 * 0.5;
                spawn(
                    &mut app,
                    id,
                    c + Vec2::from_angle(a) * (10.0 + 7.0 * id as f32),
                    0.0,
                );
            }
        }
        for k in 0..4 {
            ping(
                &mut app,
                [PingKind::Sweep, PingKind::Tick, PingKind::Sweep][k % 3],
            );
            step_fixed(&mut app, 75);
        }
        app.world().resource::<WorldChecksum>().history().to_vec()
    };
    let without = run(false);
    let with = run(true);
    assert!(without.len() >= 4, "{} checkpoints", without.len());
    assert_eq!(with, without);
}

// ---------------------------------------------------------------------------
// Calibration (P3-01's constants): wave-field TL in test_sector
// ---------------------------------------------------------------------------

/// Where a calibration listener sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Path {
    /// Line of sight through open water.
    Open,
    /// Water-connected in the slice, but the straight line crosses rock
    /// (sound reaches it around corners, down the tunnel).
    Corner,
    /// No water path in the slice at all (chamber B at this depth).
    Sealed,
}

/// The slice and the source of the calibration run: chamber A at 3055 m,
/// where the A-B tunnel is open for most of its length but does not reach B.
const CAL_DEPTH_M: f32 = 3055.0;
const CAL_SOURCE: Vec2 = Vec2::new(100.5, 222.5);
/// Substeps to run: the farthest listener (~250 m) plus the pulse and its tail.
const CAL_SUBSTEPS: u64 = 700;

/// A ping fired in chamber A of `test_sector`, run on the canonical CPU
/// solver in that slice and in an all-water window at the same origin, with
/// listeners in open water, around corners and in sealed-off rock. Prints the
/// wave-field transmission loss (re the free-field envelope at 1 m), the 2D
/// free-field TL at the same range, the excess over it, the spherical
/// `20·log10 r` the ledger uses, the cylindrical `10·log10 r` a 2D slice
/// actually spreads with, and the metres of rock on the straight path.
#[test]
fn calibration_test_sector_tl_table() {
    use pinger_acoustics::fdtd::{FdtdParams, WaveGrid};
    use pinger_acoustics::listener::{GpuListener, ListenerBank, ListenerStep};
    use pinger_acoustics::waveform::{PingSchedule, PingTuning};
    use pinger_core::{CellCoord, MaterialPalette};
    use pinger_trench::fixtures::shared_test_sector;
    use pinger_trench::window::SliceSampler;

    // The tunables in force (assets/tuning), as the game loads them.
    let app = cpu_app();
    let w = app.world();
    let fdtd = w.resource::<Tuned<FdtdParams>>().0;
    let palette = w.resource::<Tuned<MaterialPalette>>().0.clone();
    let timing = w.resource::<Tuned<WaveTiming>>().0;
    // The omni wavelet of the table: the survey ping (the Pulse until Q258).
    let pings = w
        .resource::<Tuned<PingTuning>>()
        .0
        .with_omni(pinger_acoustics::waveform::PingSpec::SURVEY);
    let n = 512u32;
    // A window holding A, the tunnel and B, clear of the sponge.
    let origin = pinger::wave::WaveWindow::origin_for(Vec2::new(200.0, 300.0), n);
    let sector = shared_test_sector();
    let slice = SliceSampler::active(&sector.volume, CAL_DEPTH_M).window(origin, n);
    let solid_min = pinger_acoustics::gpu::solid_density_min();
    let cell_at = |p: Vec2| slice[CellCoord::from_world(p).toroidal_index(n)];
    let rock_m = |to: Vec2| {
        let steps = ((to - CAL_SOURCE).length() / 0.25).ceil() as usize;
        (0..steps)
            .filter(|&k| {
                let p = CAL_SOURCE.lerp(to, (k as f32 + 0.5) / steps as f32);
                cell_at(p).density >= solid_min
            })
            .count() as f32
            * (to - CAL_SOURCE).length()
            / steps.max(1) as f32
    };

    let mut sites: Vec<(Path, &str, Vec2)> = Vec::new();
    for r in [1.0f32, 2.0, 5.0, 10.0, 20.0, 30.0] {
        sites.push((Path::Open, "A east", CAL_SOURCE + Vec2::new(r, 0.0)));
    }
    for r in [10.0f32, 25.0, 40.0, 60.0] {
        sites.push((Path::Open, "A north", CAL_SOURCE + Vec2::new(0.0, r)));
    }
    let tunnel = &sector.tunnel_ab;
    // The tunnel's first point is still in sight of the source; the others
    // are around its bend (the table's rock column says which).
    for t in [0.15f32, 0.3, 0.45, 0.6] {
        let p = tunnel.point(t);
        sites.push((Path::Corner, "tunnel", Vec2::new(p.x, p.y)));
    }
    for p in [
        Vec2::new(270.0, 350.0),
        Vec2::new(300.0, 370.0),
        Vec2::new(320.0, 400.0),
    ] {
        sites.push((Path::Sealed, "B", p));
    }
    let listeners: Vec<GpuListener> = sites
        .iter()
        .enumerate()
        .map(|(i, &(_, _, p))| GpuListener::resolve(i as u32, p, origin, n, fdtd.sponge_width))
        .collect();
    assert!(listeners.iter().all(GpuListener::is_active));

    let run = |grid: &mut WaveGrid| {
        let ping = PingSchedule::new(
            &pings,
            pinger_acoustics::waveform::PingKind::Tick,
            CAL_SOURCE,
            Vec2::X,
            0,
        );
        let mut bank = ListenerBank::default();
        for s in 0..CAL_SUBSTEPS {
            grid.step_par(&timing, &ping.emitters_at(s, &timing));
            let p = grid.p();
            bank.record(
                &ListenerStep::new(0, listeners.len() as u32, s, 0),
                &listeners,
                |k| p[k],
            );
        }
        bank
    };
    let t0 = std::time::Instant::now();
    let mut free = WaveGrid::new(n, origin, &palette, fdtd);
    let free = run(&mut free);
    let mut sliced = WaveGrid::new(n, origin, &palette, fdtd);
    sliced.set_material(&slice);
    let sliced = run(&mut sliced);
    let elapsed = t0.elapsed();

    let reference = free.slots[0].max_env;
    let db = |e: f32| 20.0 * (reference / e.max(1e-30)).log10();
    println!(
        "\nWave-field TL in test_sector at {CAL_DEPTH_M} m: a survey ping at ({}, {}) in chamber A, \
         {} m/s, Courant {}, {CAL_SUBSTEPS} substeps ({:.1} s); TL re the free-field \
         envelope at 1 m ({reference:.4})",
        CAL_SOURCE.x,
        CAL_SOURCE.y,
        timing.sound_speed_mps,
        timing.courant,
        elapsed.as_secs_f64()
    );
    println!(
        "| where | path | r m | rock m | TL wave dB | TL free 2D dB | excess dB | excess / rock m | 20 log r | 10 log r | arrival m |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    let centre = PingSchedule::new(
        &pings,
        pinger_acoustics::waveform::PingKind::Tick,
        CAL_SOURCE,
        Vec2::X,
        0,
    )
    .centre_substep(&timing);
    let mut rows = Vec::new();
    for (i, &(path, name, p)) in sites.iter().enumerate() {
        let r = (p - CAL_SOURCE).length();
        let (w, f) = (sliced.slots[i], free.slots[i]);
        let rock = rock_m(p);
        let water = cell_at(p).density < solid_min;
        let excess = db(w.max_env) - db(f.max_env);
        let heard = w.max_env > 1e-20;
        let path = match path {
            Path::Corner if rock == 0.0 => Path::Open,
            p => p,
        };
        let show = |s: String| if heard { s } else { "silent".to_string() };
        let arrival = (w.substep_of_max() as f64 - centre) as f32 * timing.courant;
        println!(
            "| {name}{} | {path:?} | {r:.1} | {rock:.1} | {} | {:.1} | {} | {} | {:.1} | {:.1} | {} |",
            if water { "" } else { " (in rock)" },
            show(format!("{:.1}", db(w.max_env))),
            db(f.max_env),
            show(format!("{excess:+.1}")),
            if rock > 0.0 && heard {
                format!("{:.2}", excess / rock)
            } else {
                "-".to_string()
            },
            20.0 * r.max(1.0).log10(),
            10.0 * r.max(1.0).log10(),
            show(format!("{arrival:.1}")),
        );
        rows.push((path, r, rock, excess, water));
    }
    // Sanity: every listener is in water; open water in chamber A is within a
    // few dB of the 2D free field (reflections add or cancel); around the
    // bend the tunnel loses more; the sealed chamber hears nothing at all
    // (rigid-mirror walls transmit nothing).
    for &(path, r, rock, excess, water) in &rows {
        assert!(water, "listener at r {r} is in rock");
        match path {
            Path::Open => assert!(excess.abs() < 6.0, "open water at {r} m: {excess} dB"),
            Path::Corner if rock > 0.0 => {
                assert!(excess > 3.0, "around the corner at {r} m: {excess} dB");
            }
            Path::Corner => {}
            Path::Sealed => assert!(excess > 100.0, "sealed at {r} m: {excess} dB"),
        }
    }
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter)
// ---------------------------------------------------------------------------

/// A `headless-gpu` app, or `None` without an adapter.
fn gpu_app(build: impl FnOnce() -> App) -> Option<App> {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    match catch_unwind(AssertUnwindSafe(build)) {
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

/// Listeners around the test cavern's start: several ranges and bearings,
/// sub-cell positions, plus one outside the window and one off the slice.
fn cavern_listeners(app: &mut App) -> Vec<Entity> {
    let c = pinger_acoustics::fixtures::TestCavern::START.center();
    let mut out = Vec::new();
    for (i, (r, deg)) in [
        (4.0f32, 0.0f32),
        (10.0, 30.0),
        (18.0, 200.0),
        (25.0, 95.0),
        (33.0, 270.0),
        (47.0, 140.0),
        (60.0, 320.0),
    ]
    .into_iter()
    .enumerate()
    {
        let pos = c + Vec2::from_angle(deg.to_radians()) * r + Vec2::new(0.3, -0.2);
        out.push(spawn(app, 10 + i as u32, pos, 0.0));
    }
    out.push(spawn(app, 3, c + Vec2::new(400.0, 0.0), 0.0));
    out.push(spawn(app, 4, c + Vec2::new(5.0, 0.0), 30.0));
    out
}

/// The same scenario on both backends (the CPU one in `headless-cpu`, the
/// GPU one in `headless-gpu`, fed identical ticks): a ping in the test
/// cavern heard by nine listeners. The GPU hearing of tick `T` is on the
/// entities when the update of tick `T + 2` returns (two frames), each frame
/// window is exactly one tick, and every tick's `max_env` and
/// `substep_of_max` match the CPU's to a tight tolerance, as do the whole
/// ping's peaks.
#[test]
#[ignore = "needs a GPU"]
fn gpu_listeners_match_cpu_two_frames_late() {
    let Some(mut gpu) = gpu_app(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            ..Default::default()
        })
    }) else {
        return;
    };
    let mut cpu = cpu_app();
    let start = pinger_acoustics::fixtures::TestCavern::START.center();
    let mut ears = Vec::new();
    for app in [&mut cpu, &mut gpu] {
        app.world_mut().spawn(WaveFocus::at(start));
        ears.push(cavern_listeners(app));
    }
    let (cpu_ears, gpu_ears) = (&ears[0], &ears[1]);
    // Let the GPU pipelines compile (its first frame runs the backlog).
    for app in [&mut cpu, &mut gpu] {
        step_fixed(app, 60);
        ping(app, PingKind::Sweep);
    }
    use std::collections::BTreeMap;
    let mut cpu_by_tick: BTreeMap<u64, Vec<WaveHearing>> = BTreeMap::new();
    let mut gpu_by_tick: BTreeMap<u64, Vec<WaveHearing>> = BTreeMap::new();
    let mut latencies = Vec::new();
    for _ in 0..150 {
        step_fixed(&mut cpu, 1);
        step_fixed(&mut gpu, 1);
        let (tc, tg) = (
            cpu.world().resource::<WaveTick>().0.clone(),
            gpu.world().resource::<WaveTick>().0.clone(),
        );
        assert_eq!(tc.tick, tg.tick);
        assert_eq!(tc.listeners, tg.listeners, "same listener sites");
        assert_eq!(tc.emitters, tg.emitters, "same emitters");
        if tc.substeps > 0 {
            cpu_by_tick.insert(
                tc.tick,
                cpu_ears.iter().map(|&e| hearing(&cpu, e)).collect(),
            );
        }
        let g: Vec<WaveHearing> = gpu_ears.iter().map(|&e| hearing(&gpu, e)).collect();
        let t = g[0].tick;
        if t > 0 && !gpu_by_tick.contains_key(&t) {
            assert!(g.iter().all(|h| h.tick == t), "one bank stamps all");
            latencies.push(sim_tick(&gpu) - t);
            gpu_by_tick.insert(t, g);
        }
    }
    eprintln!(
        "readback latency (frames): min {:?} max {:?} over {} hearings",
        latencies.iter().min(),
        latencies.iter().max(),
        latencies.len()
    );
    assert!(latencies.len() >= 100, "{} GPU hearings", latencies.len());
    assert!(latencies.iter().all(|&l| l == 2), "{latencies:?}");

    // Per tick.
    let peak = cpu_by_tick
        .values()
        .flatten()
        .filter_map(|h| h.envelope)
        .fold(0.0f32, |m, e| m.max(e.max_env));
    assert!(peak > 0.1, "the ping was heard: {peak}");
    let tol = 1e-4 * peak;
    let (mut compared, mut argmax_differs, mut worst) = (0, 0, 0.0f32);
    for (tick, g) in &gpu_by_tick {
        let Some(c) = cpu_by_tick.get(tick) else {
            continue;
        };
        for (gh, ch) in g.iter().zip(c) {
            assert_eq!(gh.first_tick, *tick, "one tick per GPU frame window");
            assert_eq!(
                (gh.first_substep, gh.substeps),
                (ch.first_substep, ch.substeps)
            );
            match (gh.envelope, ch.envelope) {
                (None, None) => {}
                (Some(ge), Some(ce)) => {
                    compared += 1;
                    let d = (ge.max_env - ce.max_env).abs();
                    worst = worst.max(d);
                    assert!(d <= tol, "tick {tick}: gpu {ge:?} cpu {ce:?}");
                    assert_eq!(ge.samples, ce.samples);
                    if ge.substep_of_max != ce.substep_of_max {
                        argmax_differs += 1;
                    }
                }
                other => panic!("tick {tick}: one backend heard, the other not: {other:?}"),
            }
        }
    }
    eprintln!(
        "per tick: {compared} envelopes compared, worst |d max_env| {worst:e} (peak {peak}), \
         substep of max differs in {argmax_differs}"
    );
    assert!(compared >= 700, "{compared}");
    // The peak substep may only flip between near-equal substeps of a tick.
    assert!(
        argmax_differs * 100 <= compared,
        "{argmax_differs} of {compared}"
    );

    // The whole ping: the peaks and their substeps agree exactly.
    let merged = |by_tick: &BTreeMap<u64, Vec<WaveHearing>>, i: usize| {
        by_tick
            .values()
            .filter_map(|v| v[i].envelope)
            .reduce(ListenerEnvelope::merge)
    };
    for i in 0..cpu_ears.len() {
        let (g, c) = (merged(&gpu_by_tick, i), merged(&cpu_by_tick, i));
        match (g, c) {
            (Some(g), Some(c)) => {
                eprintln!(
                    "listener {i}: cpu {:.5} at {}, gpu {:.5} at {}",
                    c.max_env, c.substep_of_max, g.max_env, g.substep_of_max
                );
                assert!((g.max_env - c.max_env).abs() <= tol);
                assert_eq!(g.substep_of_max, c.substep_of_max, "listener {i}");
                assert!(
                    (g.grad_at_max - c.grad_at_max).length()
                        <= 1e-3 * c.grad_at_max.length() + 1e-4 * peak
                );
            }
            (None, None) => {}
            other => panic!("listener {i}: {other:?}"),
        }
    }
    // The last two are outside the window and off the slice.
    let n = cpu_ears.len();
    assert!(merged(&gpu_by_tick, n - 1).is_none() && merged(&gpu_by_tick, n - 2).is_none());
}

/// GPU cost of 64 listeners: the wave frame's GPU time (timestamp queries,
/// `wave/gpu_ms`, which contains the listener dispatches) with 64 listeners
/// minus without any, in alternating blocks, at the default timing and at
/// 16 substeps per tick. Acceptance: at most 0.2 ms per frame.
#[test]
#[ignore = "needs a GPU with timestamp queries"]
fn gpu_perf_listener_cost() {
    use bevy::diagnostic::DiagnosticsStore;
    use bevy::render::render_resource::WgpuFeatures;
    use bevy::render::renderer::RenderDevice;
    use pinger::runtime::{build_app, prepare_manual};
    use pinger::wave::diagnostics::{FDTD_MS, GPU_MS, TimingSummary, WaveDiagnosticsPlugin};

    let Some(mut app) = gpu_app(|| {
        let mut app = build_app(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            ..Default::default()
        });
        app.add_plugins(WaveDiagnosticsPlugin);
        prepare_manual(&mut app);
        app
    }) else {
        return;
    };
    let needed = WgpuFeatures::TIMESTAMP_QUERY
        | WgpuFeatures::TIMESTAMP_QUERY_INSIDE_ENCODERS
        | WgpuFeatures::TIMESTAMP_QUERY_INSIDE_PASSES;
    if !app
        .world()
        .resource::<RenderDevice>()
        .features()
        .contains(needed)
    {
        eprintln!("gpu_perf_listener_cost: no timestamp queries; skipped");
        return;
    }
    app.world_mut().spawn(WaveFocus::at(Vec2::ZERO));
    step_fixed(&mut app, 60);
    let take = |app: &mut App, path| {
        let mut store = app.world_mut().resource_mut::<DiagnosticsStore>();
        let d = store.get_mut(&path).expect("registered");
        let v: Vec<f64> = d.values().copied().collect();
        d.clear_history();
        v
    };
    let mut rows = Vec::new();
    for (label, timing) in [
        ("default", WaveTiming::default()),
        (
            "16 substeps",
            WaveTiming {
                sound_speed_mps: 240.0,
                courant: 0.25,
            },
        ),
    ] {
        **app.world_mut().resource_mut::<Tuned<WaveTiming>>() = timing;
        let mut frame = [Vec::new(), Vec::new()];
        let mut fdtd = [Vec::new(), Vec::new()];
        for block in 0..8 {
            let with = block % 2 == 1;
            let ears: Vec<Entity> = if with {
                (0..64u32)
                    .map(|id| {
                        let a = id as f32 * 0.7;
                        spawn(
                            &mut app,
                            id,
                            Vec2::from_angle(a) * (5.0 + 3.0 * id as f32),
                            0.0,
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };
            step_fixed(&mut app, 30);
            take(&mut app, GPU_MS);
            take(&mut app, FDTD_MS);
            for t in 0..120u64 {
                if t % 20 == 0 {
                    ping(&mut app, PingKind::Sweep);
                }
                step_fixed(&mut app, 1);
            }
            step_fixed(&mut app, 6);
            frame[usize::from(with)].extend(take(&mut app, GPU_MS));
            fdtd[usize::from(with)].extend(take(&mut app, FDTD_MS));
            for e in ears {
                app.world_mut().despawn(e);
            }
        }
        let med = |v: &Vec<f64>| {
            TimingSummary::of(v.iter().copied())
                .expect("timings")
                .median
        };
        rows.push((
            label,
            med(&frame[0]),
            med(&frame[1]),
            med(&fdtd[0]),
            med(&fdtd[1]),
            frame[1].len(),
        ));
    }
    println!("\nGPU time with and without 64 listeners (medians, ms, timestamp queries)");
    println!(
        "| timing | wave/frame none | wave/frame 64 | delta | fdtd+sampling none | 64 | delta | samples |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for &(label, f0, f1, d0, d1, n) in &rows {
        println!(
            "| {label} | {f0:.4} | {f1:.4} | {:+.4} | {d0:.4} | {d1:.4} | {:+.4} | {n} |",
            f1 - f0,
            d1 - d0
        );
        assert!(f1 - f0 <= 0.2, "{label}: 64 listeners cost {} ms", f1 - f0);
    }
}

/// CPU cost of sampling 64 listeners after one substep (the CPU backend's
/// share, `ListenerBank::record`), in release:
/// `cargo test --release -p pinger --test listeners -- --ignored perf_ --nocapture`.
#[test]
#[ignore = "perf: run in release"]
fn perf_listener_bank_cost() {
    use pinger_acoustics::listener::{GpuListener, ListenerBank, ListenerStep};
    use pinger_core::CellCoord;
    let n = 512u32;
    let origin = CellCoord::new(-256, -256);
    let field: Vec<f32> = (0..n * n)
        .map(|i| (i.wrapping_mul(2_654_435_761) % 1000) as f32 * 1e-3)
        .collect();
    let listeners: Vec<GpuListener> = (0..64u32)
        .map(|id| {
            let a = id as f32 * 0.7;
            GpuListener::resolve(
                id,
                Vec2::from_angle(a) * (5.0 + 3.0 * id as f32),
                origin,
                n,
                24,
            )
        })
        .collect();
    let mut bank = ListenerBank::default();
    let rounds = 200_000u64;
    let t0 = std::time::Instant::now();
    for s in 0..rounds {
        if s % 2 == 0 {
            bank.clear();
        }
        bank.record(&ListenerStep::new(0, 64, s, s / 2), &listeners, |k| {
            field[k]
        });
    }
    let per = t0.elapsed().as_secs_f64() / rounds as f64;
    std::hint::black_box(&bank);
    println!(
        "\nCPU listener sampling: {:.3} µs per substep for 64 listeners ({:.1} ns each)",
        per * 1e6,
        per * 1e9 / 64.0
    );
}

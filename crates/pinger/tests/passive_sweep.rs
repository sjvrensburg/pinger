//! P2-18: the passive ambient sweep, driven headlessly (`headless-cpu`)
//! through `build_app` and `PendingCommands`, read through the fair agent
//! observation: walls near a still sub are painted within a turn and nothing
//! behind them, full throttle shrinks the range, dots fade by `fade_s`, and
//! the sweep is deterministic and replays.

use bevy::prelude::*;
use pinger::agent::observe::observation;
use pinger::command::PendingCommands;
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::perception::AmbientSweep;
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::trench::SliceStream;
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger::{AppState, LaunchOptions};
use pinger_acoustics::passive::{PassiveTuning, first_hit};
use pinger_agent_protocol::{
    Channel, ObsConfig, PassiveReadout, PilotAction, PilotCommand, PingKind,
};
use pinger_core::units::{FIXED_TICK_HZ, SOLID_DENSITY_THRESHOLD};
use pinger_core::{CellCoord, TrenchPos};
use pinger_trench::shared_test_sector;
use pinger_vessel::{MotionTuning, ResourceTuning};

fn launch(seed: u64, dive: bool) -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed,
        dive,
        ..Default::default()
    })
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

fn enter(app: &mut App) {
    run_until(app, in_dive, 10).expect("dive entered");
    step_fixed(app, 1);
}

fn tuning(app: &App) -> PassiveTuning {
    app.world().resource::<Tuned<PassiveTuning>>().0.clone()
}

fn turn_ticks(app: &App) -> u64 {
    (f64::from(tuning(app).period_s) * FIXED_TICK_HZ).round() as u64
}

fn sub_xy(app: &mut App) -> Vec2 {
    let mut q = app.world_mut().query::<&Vessel>();
    let v = q.single(app.world()).expect("one sub");
    Vec2::new(v.state.pos.x, v.state.pos.y)
}

/// Put the sub at `pos`, at rest and trimmed neutral there (no teleport
/// command exists; scenario setup only).
fn place(app: &mut App, pos: TrenchPos) {
    let motion = app.world().resource::<Tuned<MotionTuning>>().0.clone();
    let resources = app.world().resource::<Tuned<ResourceTuning>>().0.clone();
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    *v = Vessel::new(pos, 0.0, &motion, &resources);
}

fn readout(app: &App) -> PassiveReadout {
    observation(app.world(), Channel::Fair, &ObsConfig::default())
        .passive
        .expect("a passive readout in a dive")
}

/// 30 m east of chamber A's centre would be the tunnel side; 30 m west is
/// plain rock: A's west wall is about 15 m away, everything else further
/// than the 30 m range.
fn near_west_wall() -> TrenchPos {
    let a = shared_test_sector().chambers[0].centre;
    TrenchPos::new(a.x - 30.0, a.y, a.z)
}

/// The first wall along `bearing` from `from` in the streamed active slice
/// (the test's oracle), metres.
fn wall_distance(app: &App, from: Vec2, bearing: f32) -> Option<f32> {
    let stream = app.world().resource::<SliceStream>();
    let active = stream.active().expect("streamed");
    let n = (active.len() as f64).sqrt() as u32;
    let origin = stream.origin();
    let cell = |c: IVec2| {
        let d = c - origin.0;
        if d.x < 0 || d.y < 0 || d.x >= n as i32 || d.y >= n as i32 {
            return Some(0.0);
        }
        let cell = active[CellCoord(c).toroidal_index(n)];
        (cell.density_f32() >= SOLID_DENSITY_THRESHOLD).then_some(1.0)
    };
    first_hit(from, bearing, 200.0, &cell).map(|h| h.distance_m)
}

#[test]
fn a_still_sub_sees_the_near_wall_within_a_turn_and_nothing_behind_it() {
    let mut app = launch(1, true);
    enter(&mut app);
    place(&mut app, near_west_wall());
    let turn = turn_ticks(&app);
    step_fixed(&mut app, turn);
    let t = tuning(&app);
    let r = readout(&app);
    assert_eq!(
        r.range_m, t.full_range_m,
        "an idle sub hears the full range"
    );
    assert!(r.dots.len() > 30, "{} dots after a turn", r.dots.len());

    let sub = sub_xy(&mut app);
    // Jitter plus the 0.5 m quantisation of each coordinate.
    let tol = t.jitter_quiet_m + 0.5;
    let mut west = 0;
    for d in &r.dots {
        let rel = Vec2::new(d.east_m, d.north_m);
        let dist = rel.length();
        assert!(dist <= t.full_range_m + tol, "dot beyond the range: {d:?}");
        // On a wall the sub can see: some ray near the dot's bearing first
        // meets a wall within `tol` of it. A dot behind a wall has none.
        let bearing = rel.x.atan2(rel.y);
        let spread = (tol / dist.max(1.0)).min(0.5);
        let seen = (-20..=20).any(|k| {
            let b = bearing + spread * k as f32 / 20.0;
            wall_distance(&app, sub, b).is_some_and(|w| {
                let hit = Vec2::new(b.sin(), b.cos()) * w;
                (hit - rel).length() <= tol
            })
        });
        assert!(seen, "dot {d:?} is not on a visible wall");
        assert!(d.intensity > 0);
        if d.east_m < 0.0 {
            west += 1;
        }
    }
    assert!(
        west * 10 >= r.dots.len() * 9,
        "the dots are on the west wall"
    );
    // Faint: far below a ping's glow (persistence 0.5 shows as 135).
    let max = r.dots.iter().map(|d| d.intensity).max().unwrap_or(0);
    assert!(max < 64, "brightest dot {max}");
}

#[test]
fn full_throttle_shrinks_the_observed_range() {
    let mut app = launch(1, true);
    enter(&mut app);
    place(&mut app, near_west_wall());
    step_fixed(&mut app, 2);
    let still = readout(&app).range_m;
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            throttle: 0.5,
            ..Default::default()
        });
    step_fixed(&mut app, 2);
    let half = readout(&app).range_m;
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            throttle: 1.0,
            ..Default::default()
        });
    step_fixed(&mut app, 2);
    let full = readout(&app).range_m;
    assert_eq!(still, 30.0);
    assert!((18.0..=22.0).contains(&half), "half throttle {half} m");
    assert!(full < 10.5 && full < half, "full throttle {full} m");
    // An own ping masks the sweep for the ping's duration. Since Q220 the
    // ledger's Tick is 110 dB, so it shortens the range rather than
    // deafening it to the floor.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            actions: vec![PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            }],
            ..Default::default()
        });
    step_fixed(&mut app, 1);
    let t = tuning(&app);
    let masked = readout(&app).range_m;
    assert!(
        masked >= t.min_range_m && masked < still,
        "a ping masks: {masked} m"
    );
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand::default());
    step_fixed(&mut app, 5);
    assert_eq!(readout(&app).range_m, 30.0, "and it passes");
}

#[test]
fn dots_fade_by_fade_s() {
    let mut app = launch(2, true);
    enter(&mut app);
    place(&mut app, near_west_wall());
    let turn = turn_ticks(&app);
    step_fixed(&mut app, turn);
    assert!(!readout(&app).dots.is_empty());
    // Into open water: nothing new is painted, the old dots fade.
    let a = shared_test_sector().chambers[0].centre;
    place(&mut app, a);
    let t0 = sim_tick(&app);
    let fade_ticks = (f64::from(tuning(&app).fade_s) * FIXED_TICK_HZ).round() as u64;
    step_fixed(&mut app, 1);
    let before = readout(&app);
    let mean = |r: &PassiveReadout| {
        r.dots.iter().map(|d| f32::from(d.intensity)).sum::<f32>() / r.dots.len().max(1) as f32
    };
    assert!(!before.dots.is_empty());
    step_fixed(&mut app, fade_ticks / 2);
    let mid = readout(&app);
    assert!(!mid.dots.is_empty() && mean(&mid) < mean(&before));
    // The newest dot was painted at t0 at the latest: gone fade_s later.
    let now = sim_tick(&app);
    step_fixed(&mut app, t0 + fade_ticks - now);
    assert!(readout(&app).dots.is_empty(), "every dot gone by fade_s");
    assert_eq!(
        app.world().resource::<AmbientSweep>().dot_count(),
        0,
        "and dropped"
    );
}

/// A dive along A's west wall with throttle and a ping.
fn scripted(app: &mut App) {
    enter(app);
    let pending = |app: &mut App, cmd: PilotCommand| {
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .set_pilot(cmd);
    };
    // Turn west and run at it, ping once, then sit and listen.
    pending(
        app,
        PilotCommand {
            throttle: 1.0,
            yaw: -1.0,
            ..Default::default()
        },
    );
    step_fixed(app, 150);
    pending(
        app,
        PilotCommand {
            throttle: 1.0,
            actions: vec![PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            }],
            ..Default::default()
        },
    );
    step_fixed(app, 600);
    pending(app, PilotCommand::default());
    step_fixed(app, 600);
}

#[test]
fn the_sweep_is_deterministic_and_replays() {
    let mut a = launch(7, true);
    scripted(&mut a);
    let mut b = launch(7, true);
    scripted(&mut b);
    let ra = readout(&a);
    assert!(!ra.dots.is_empty(), "the scripted dive reaches a wall");
    assert_eq!(ra, readout(&b));
    assert_eq!(
        a.world().resource::<AmbientSweep>(),
        b.world().resource::<AmbientSweep>()
    );
    let ca = a.world().resource::<WorldChecksum>().history().to_vec();
    assert_eq!(ca, b.world().resource::<WorldChecksum>().history().to_vec());

    // Another seed: other grain, same range and beam.
    let mut c = launch(8, true);
    scripted(&mut c);
    let rc = readout(&c);
    assert_eq!((rc.bearing_deg, rc.range_m), (ra.bearing_deg, ra.range_m));
    assert_ne!(rc.dots, ra.dots);

    // A replay of the recording reproduces the checksums and the readout.
    let rec = recording(a.world());
    let mut replay = launch(7, false);
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    assert_eq!(
        rec.first_divergence(replay.world().resource::<WorldChecksum>().history()),
        None
    );
    assert_eq!(readout(&replay), ra);
}

#[test]
fn the_sweep_is_in_the_checksum() {
    let run = |dropout: f32| {
        let mut app = launch(1, true);
        enter(&mut app);
        app.world_mut()
            .resource_mut::<Tuned<PassiveTuning>>()
            .dropout_quiet = dropout;
        place(&mut app, near_west_wall());
        let now = sim_tick(&app);
        step_fixed(&mut app, 660 - now);
        app.world()
            .resource::<WorldChecksum>()
            .history()
            .last()
            .expect("checkpoint")
            .checksum
    };
    assert_eq!(run(0.35), run(0.35));
    assert_ne!(run(0.35), run(0.5));
}

#[test]
fn no_sweep_outside_a_dive() {
    let mut app = launch(1, false);
    step_fixed(&mut app, 30);
    assert!(app.world().get_resource::<AmbientSweep>().is_none());
    let obs = observation(app.world(), Channel::Fair, &ObsConfig::default());
    assert!(obs.passive.is_none());
}

#[test]
fn the_cpu_scope_raster_draws_the_dots() {
    use pinger::perception::{ScopeObservation, ScopeTuning};
    use pinger::wave::{PhosphorField, WaveFocus};

    let mut app = launch(1, true);
    enter(&mut app);
    place(&mut app, near_west_wall());
    let turn = turn_ticks(&app);
    step_fixed(&mut app, turn);
    let scope = ScopeTuning {
        size: 440,
        ..ScopeTuning::default()
    };
    let mut q = app.world_mut().query::<&WaveFocus>();
    let focus = *q.single(app.world()).expect("focus");
    let w = app.world();
    let crt = w.resource::<Tuned<pinger::crt::CrtTuning>>();
    let field = w.resource::<PhosphorField>();
    let plain = ScopeObservation::from_field(field, Some(&focus), crt.view_cells, &scope)
        .expect("CPU scope");
    let sweep = w.resource::<AmbientSweep>();
    let t = w.resource::<Tuned<PassiveTuning>>();
    let drawn = plain
        .clone()
        .with_sweep(sweep, focus.pos, t, crt.green_gain);
    let lit = drawn.passive.iter().filter(|&&b| b > 0).count();
    assert!(lit > 30, "{lit} lit pixels");
    // No ping: the phosphor planes are dark, the raster shows only the sweep.
    assert!(plain.green.iter().all(|&g| g == 0));
    assert_ne!(drawn.raster_rgb(crt), plain.raster_rgb(crt));
    // The wire planes are unchanged: the sweep is its own readout.
    assert_eq!(drawn.to_frame(None).ok(), plain.to_frame(None).ok());
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
// ---------------------------------------------------------------------------

/// One `headless-gpu` frame of a still sub near A's west wall after a turn
/// of the sweep, with the sweep at `brightness` × its default strength (0:
/// off). `None` without an adapter.
fn gpu_frame(brightness: f32) -> Option<pinger::perception::ScreenshotObservation> {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use pinger::perception::{LatestScreenshot, ScreenshotCapture};

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            dive: true,
            seed: 1,
            screen_size: Some(UVec2::new(1600, 900)),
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
        _ => return None,
    };
    {
        let mut t = app.world_mut().resource_mut::<Tuned<PassiveTuning>>();
        t.dot_brightness *= brightness;
        t.sweep_line_brightness *= brightness;
    }
    enter(&mut app);
    place(&mut app, near_west_wall());
    let turn = turn_ticks(&app);
    step_fixed(&mut app, turn + 75);
    app.world_mut().insert_resource(ScreenshotCapture::Once);
    step_fixed(&mut app, 4);
    app.world().resource::<LatestScreenshot>().0.clone()
}

/// The composite draws the sweep where the CPU model put it: faint green
/// near the sub on the west wall side (and the beam line), nothing else
/// changes. The frame is written to the test tmp dir for eyeballing.
#[test]
#[ignore = "needs a GPU adapter (PINGER_GPU_TESTS=1)"]
fn gpu_the_scope_draws_the_sweep_faintly_near_the_sub() {
    let Some(on) = gpu_frame(1.0) else {
        eprintln!("gpu_the_scope_draws_the_sweep_faintly_near_the_sub: no GPU adapter; skipped");
        return;
    };
    let off = gpu_frame(0.0).expect("adapter");
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(dir.join("passive-sweep.png"), on.to_png().expect("png")).expect("write");
    eprintln!("sweep frame: {}", dir.join("passive-sweep.png").display());

    // The PPI centre (the sub) and scale at 1600 x 900 with the shipped crt.ron.
    let crt = pinger::crt::CrtTuning::default();
    // The range the dive starts on (the close view, Q288).
    let crt = crt.for_range(crt.start_close);
    let centre = Vec2::new(1600.0 * crt.scope_fraction * 0.5, 450.0);
    let px_per_m = crt.ppi_radius * 450.0 / (crt.view_cells * 0.5);
    let reach_px = (PassiveTuning::default().full_range_m + 4.0) * px_per_m;
    let (mut changed, mut west, mut max_rise) = (0usize, 0usize, 0u8);
    for y in 0..on.size.y {
        for x in 0..on.size.x {
            let a = on.pixel(x, y).expect("in frame");
            let b = off.pixel(x, y).expect("in frame");
            if a == b {
                continue;
            }
            changed += 1;
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - centre;
            assert!(
                p.length() <= reach_px,
                "pixel ({x}, {y}) changed {:.0} px from the sub",
                p.length()
            );
            assert!(a[1] >= b[1], "the sweep only adds green");
            max_rise = max_rise.max(a[1] - b[1]);
            if p.x < 0.0 {
                west += 1;
            }
        }
    }
    assert!(changed > 40, "{changed} pixels show the sweep");
    assert!(west * 4 >= changed * 3, "mostly west: {west} of {changed}");
    assert!(max_rise < 100, "faint: green rises by at most {max_rise}");
}

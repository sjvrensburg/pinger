//! P2-10: ghost contours in a real dive (`headless-cpu`, and `headless-gpu`
//! for the `gpu_` test), driven through `build_app` and `PendingCommands`.
//!
//! The sub enters the dive through the command log (`--dive`), is placed
//! under the overhang shelf of `test_sector` (`under_shelf`, 12 m below it;
//! the shelf lies in the upper ghost slice, 15 m up) and fires a ping. The
//! shelf's outline must appear as dashed amber in the fair scope observation,
//! nothing amber before the ping, and the green glow of the active slice must
//! appear too.
//!
//! `gpu_` tests need an adapter (`PINGER_GPU_TESTS=1 scripts/check.sh`).

use std::sync::Arc;

use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::crt::CrtTuning;
use pinger::perception::{LatestScope, ScopeCapture, ScopeObservation};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::trench::SliceStream;
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger::wave::{PhosphorField, WaveTick};
use pinger::{AppState, LaunchOptions};
use pinger_acoustics::ghost::{GHOST_ABOVE, GhostInput, ghost_contour};
use pinger_acoustics::phosphor::{PhosphorTexel, PhosphorTuning};
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::{CellCoord, TrenchPos};
use pinger_trench::shared_test_sector;

/// Ticks after the ping at which the scope is checked (0.5 s).
const AFTER_PULSE: u64 = 30;

mod common;

fn launch(mode: RuntimeMode) -> App {
    headless_app_with(&LaunchOptions {
        mode,
        dive: true,
        ..Default::default()
    })
}

/// Enter the dive and put the sub at rest at `pos`, then let the window and
/// the slices settle.
fn dive_to(app: &mut App, pos: TrenchPos) {
    run_until(
        app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(app, 1);
    let mut q = app.world_mut().query::<&mut Vessel>();
    let mut v = q.single_mut(app.world_mut()).expect("one sub");
    v.state.pos = pos;
    v.state.vel = Vec3::ZERO;
    step_fixed(app, 5);
}

fn pulse(app: &mut App) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind: PingKind::Tick,
            aim_deg: None,
        });
}

fn scope(app: &App) -> ScopeObservation {
    app.world()
        .resource::<LatestScope>()
        .0
        .clone()
        .expect("CPU scope observation")
}

fn count(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b > 0).count()
}

fn texels(app: &App) -> (u32, CellCoord, Vec<PhosphorTexel>) {
    let g = app
        .world()
        .resource::<PhosphorField>()
        .grid()
        .expect("CPU phosphor");
    (g.n(), g.origin(), g.texels().to_vec())
}

/// The layers whose dashed contour covers world cell `at` this tick, from the
/// tick's ghost slices and phosphor parameters.
fn contour_at(app: &App, at: CellCoord) -> u32 {
    let w = app.world();
    let tick = w.resource::<WaveTick>();
    let streamed = tick.streamed.as_ref().expect("diving");
    let params = tick.phosphor_params(
        w.resource::<Tuned<PhosphorTuning>>(),
        w.resource::<Tuned<pinger_core::MaterialPalette>>(),
    );
    let g = streamed.ghosts.as_ref().expect("ghost slices");
    ghost_contour(
        &params.ghost_contour_params(),
        &GhostInput {
            above: &g.above,
            below: &g.below,
        },
        at,
    )
}

/// The acceptance scenario on the CPU backend (the fair channel).
#[test]
fn a_tick_under_the_shelf_reveals_it_as_dashed_amber() {
    let sector = shared_test_sector();
    let mut app = launch(RuntimeMode::HeadlessCpu);
    dive_to(&mut app, sector.under_shelf);
    app.world_mut().insert_resource(ScopeCapture::EveryTick);
    step_fixed(&mut app, 2);
    let before = scope(&app);
    assert_eq!(count(&before.amber), 0, "nothing amber before the ping");
    assert_eq!(count(&before.green), 0, "nothing green before the ping");

    pulse(&mut app);
    let mut green_seen = 0;
    for _ in 0..AFTER_PULSE {
        step_fixed(&mut app, 1);
        green_seen = green_seen.max(count(&scope(&app).green));
    }
    let obs = scope(&app);
    let (green, amber) = (count(&obs.green), count(&obs.amber));
    eprintln!(
        "after the Tick: {green} green px ({green_seen} at most), {amber} amber px of {}",
        obs.size * obs.size
    );
    assert!(green > 50, "the active slice glows green: {green} px");
    // A Tick reaches 30 m: 17 px of the shelf's contour (the Pulse, dropped
    // by Q258, lit far more).
    assert!(amber > 10, "ghost contours lit: {amber} px");

    // Every amber texel is on a ghost contour; the shelf's south edge (ghost
    // row 194, world rows 388, 389, 10 m north of the sub) is lit in long
    // dashes along x, anchored to world x.
    let (n, origin, tx) = texels(&app);
    let mut above = 0;
    for (i, t) in tx.iter().enumerate() {
        if t.amber > 0.0 {
            let ni = n as i32;
            let s = IVec2::new((i % n as usize) as i32, (i / n as usize) as i32);
            let w = origin.0 + (s - origin.0).rem_euclid(IVec2::splat(ni));
            let mask = contour_at(&app, CellCoord(w));
            assert_ne!(mask, 0, "amber off a contour at {w}");
            above += usize::from(mask & (1 << GHOST_ABOVE) != 0);
        }
    }
    assert!(above > 20, "{above} lit cells of the upper slice");
    let field = app.world().resource::<PhosphorField>();
    let grid = field.grid().expect("CPU phosphor");
    let edge_y = (388..392)
        .find(|&y| (290..310).any(|x| contour_at(&app, CellCoord::new(x, y)) & 1 != 0))
        .expect("shelf edge north of the sub");
    let dash = app
        .world()
        .resource::<Tuned<PhosphorTuning>>()
        .ghost
        .dash_above;
    let mut on = 0;
    for x in 285..315 {
        let lit = grid.amber_at(CellCoord::new(x, edge_y)) > 0.0;
        let in_dash = (x.rem_euclid(dash.period_cells as i32) as u32) < dash.on_cells;
        assert_eq!(lit, in_dash, "dash at ({x}, {edge_y})");
        on += usize::from(lit);
    }
    assert!(on >= 15, "{on} lit cells along the shelf edge");
    // The observation shows them where the scope shows those world cells.
    let px = obs
        .pixel_of(CellCoord::new(302, edge_y))
        .expect("on the scope");
    assert!(obs.amber_at(px.x, px.y).is_some_and(|a| a > 0));

    // It fades: dark a lifetime and a bit later.
    let life = app
        .world()
        .resource::<Tuned<PhosphorTuning>>()
        .ghost
        .amber_lifetime_s;
    step_fixed(&mut app, (life * 60.0) as u64 + 90);
    assert_eq!(count(&scope(&app).amber), 0, "the contours faded");
}

/// The dash phase belongs to the world cell: moving the sub (and the window)
/// a few cells leaves each world cell's contour mask unchanged.
#[test]
fn dashes_do_not_crawl_when_the_sub_moves() {
    let sector = shared_test_sector();
    let mut app = launch(RuntimeMode::HeadlessCpu);
    dive_to(&mut app, sector.under_shelf);
    let probe: Vec<CellCoord> = (260..340)
        .flat_map(|x| (380..400).map(move |y| CellCoord::new(x, y)))
        .collect();
    let before: Vec<u32> = probe.iter().map(|&c| contour_at(&app, c)).collect();
    assert!(before.iter().any(|&m| m & 1 != 0));
    let origin_before = app.world().resource::<SliceStream>().origin();
    for shift in [Vec3::new(3.0, 0.0, 0.0), Vec3::new(0.0, -5.0, 0.0)] {
        let mut q = app.world_mut().query::<&mut Vessel>();
        let mut v = q.single_mut(app.world_mut()).expect("one sub");
        v.state.pos = TrenchPos::new(
            v.state.pos.x + shift.x,
            v.state.pos.y + shift.y,
            sector.under_shelf.z,
        );
        v.state.vel = Vec3::ZERO;
        step_fixed(&mut app, 1);
        let after: Vec<u32> = probe.iter().map(|&c| contour_at(&app, c)).collect();
        assert_eq!(before, after, "shift {shift}");
    }
    assert_ne!(
        app.world().resource::<SliceStream>().origin(),
        origin_before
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

/// Read the phosphor display texture back (`[green, amber]` per storage
/// cell), stepping ticks with `step` until it arrives.
fn read_display(app: &mut App, step: &mut impl FnMut(&mut App)) -> Vec<[f32; 2]> {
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
        step(app);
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

/// The lit trace on screen (as in `sandbox.rs`).
fn green_lit(p: &image::Rgb<u8>) -> bool {
    // The trace is cyan-teal (Q270): green and blue both well above red.
    let [r, g, b] = p.0;
    g >= 100 && u16::from(g) > 2 * u16::from(r) && u16::from(b) > 2 * u16::from(r)
}

/// Phosphor amber on screen: red leads, green follows, little blue.
fn amber_lit(p: &image::Rgb<u8>) -> bool {
    let [r, g, b] = p.0;
    r >= 100 && r > g && g > b && b < r / 2
}

/// The acceptance scenario in `headless-gpu`: the GPU phosphor (green and
/// the amber ghost channel) matches the CPU reference run on the same tick
/// inputs while paused after the ping, and the screenshot observation shows
/// green and amber about 1 s after it.
#[test]
#[ignore = "needs a GPU"]
fn gpu_ghost_contours_match_the_cpu_reference() {
    use pinger::perception::{LatestScreenshot, SCREENSHOT_LAG_TICKS, ScreenshotCapture};
    use pinger::wave::WaveClock;
    use pinger_acoustics::fdtd::FdtdParams;
    use pinger_acoustics::fixtures::test_cavern;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let name = "gpu_ghost_contours_match_the_cpu_reference";
    let built = catch_unwind(AssertUnwindSafe(|| launch(RuntimeMode::HeadlessGpu)));
    let mut app = match built {
        Ok(app)
            if app
                .world()
                .contains_resource::<bevy::render::renderer::RenderDevice>() =>
        {
            app
        }
        _ => {
            eprintln!("{name}: no GPU adapter; skipped");
            return;
        }
    };
    app.world_mut()
        .insert_resource(Tuned(CrtTuning::default().effects_off()));
    dive_to(&mut app, shared_test_sector().under_shelf);

    // From here on every tick also runs through the CPU reference; it
    // starts from the streamed window with the field at rest and the
    // phosphor dark, which is where the GPU is before the first ping.
    let w = app.world();
    let fdtd = w.resource::<Tuned<FdtdParams>>().0;
    let palette = w
        .resource::<Tuned<pinger_core::MaterialPalette>>()
        .0
        .clone();
    let tuning: PhosphorTuning = w.resource::<Tuned<PhosphorTuning>>().0;
    let cavern = test_cavern();
    let mut cpu = None;
    let mut step = |app: &mut App| {
        step_fixed(app, 1);
        let t = app.world().resource::<WaveTick>().0.clone();
        common::CpuReference::apply(&mut cpu, &t, fdtd, &palette, &tuning, &cavern);
    };
    step(&mut app);
    pulse(&mut app);
    for _ in 0..59 {
        step(&mut app);
    }
    // The screenshot of the next tick (1 s after the ping).
    app.world_mut().insert_resource(ScreenshotCapture::Once);
    step(&mut app);
    for _ in 0..SCREENSHOT_LAG_TICKS {
        step(&mut app);
    }
    let shot = app
        .world()
        .resource::<LatestScreenshot>()
        .0
        .clone()
        .expect("screenshot arrived");
    let frame = shot.to_frame().expect("png");
    let img = image::load_from_memory_with_format(&frame.png, image::ImageFormat::Png)
        .expect("PNG")
        .into_rgb8();
    let green_px = img.pixels().filter(|p| green_lit(p)).count();
    let amber_px = img.pixels().filter(|p| amber_lit(p)).count();
    eprintln!("{name}: screenshot 1 s after the ping: {green_px} green px, {amber_px} amber px");
    // At 1 s the walls struck first have faded to a third (1.5 s lifetime);
    // chamber B's walls are 40-55 m away, so ~300 texels are still above
    // the 0.09 that reads as clearly green on screen (the CPU reference agrees).
    assert!(
        green_px > 150,
        "the scope shows the green glow: {green_px} px"
    );
    assert!(
        amber_px > 50,
        "the scope shows ghost contours: {amber_px} px"
    );

    // Freeze and compare the display texture with the reference.
    app.world_mut().resource_mut::<WaveClock>().paused = true;
    for _ in 0..5 {
        step(&mut app);
    }
    let gpu = read_display(&mut app, &mut step);
    let cpu = cpu.expect("cpu ran");
    let tx = cpu.phosphor.texels();
    assert_eq!(gpu.len(), tx.len());
    let peak = tx.iter().fold(0.0f32, |m, t| m.max(t.green));
    let tol = 2e-3 * peak + 1e-3;
    let lit_amber = tx.iter().filter(|t| t.amber > 0.0).count();
    let green_off = gpu
        .iter()
        .zip(tx)
        .filter(|(g, c)| (g[0] - c.green).abs() > tol)
        .count();
    let amber_off = gpu
        .iter()
        .zip(tx)
        .filter(|(g, c)| (g[1] - c.amber).abs() > 2e-3 * c.amber.max(0.01))
        .count();
    eprintln!(
        "{name}: peak green {peak}, {lit_amber} amber texels on the CPU, {} on the GPU; \
         {green_off} green and {amber_off} amber texels differ",
        gpu.iter().filter(|g| g[1] > 0.0).count()
    );
    assert!(lit_amber > 100, "CPU reference: {lit_amber} amber texels");
    // FDTD rounding (1e-5 relative) may flip a threshold decision at a few
    // cells; anything systematic would show in many.
    assert!(green_off <= 10, "{green_off} green texels differ");
    assert!(
        amber_off <= lit_amber / 50 + 2,
        "{amber_off} amber texels differ"
    );
}

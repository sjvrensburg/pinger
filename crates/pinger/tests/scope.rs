//! P1-13: the scope observation in the running game (`headless-cpu`), driven
//! through `PendingCommands` only.

use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::crt::CrtTuning;
use pinger::perception::{LatestScope, ScopeCapture, ScopeObservation, ScopeTuning};
use pinger::runtime::RuntimeMode;
use pinger::sandbox::SandboxFocus;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::tuning::{Tuned, apply_tunable_text};
use pinger::wave::{PhosphorField, WaveFocus, WaveWorldSource};
use pinger::{AppState, LaunchOptions};
use pinger_acoustics::fixtures::{TestCavern, test_cavern};
use pinger_agent_protocol::{PilotAction, PingKind, ScopeOrientation};
use pinger_core::{Cell, CellCoord, MaterialId};

fn sandbox() -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        sandbox: true,
        ..Default::default()
    });
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Sandbox,
        10,
    )
    .expect("sandbox entered");
    step_fixed(&mut app, 1);
    app
}

fn pulse(app: &mut App) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind: PingKind::Pulse,
            aim_deg: None,
        });
}

fn capture(app: &mut App, mode: ScopeCapture) {
    app.world_mut().insert_resource(mode);
}

fn latest(app: &App) -> Option<ScopeObservation> {
    app.world().resource::<LatestScope>().0.clone()
}

fn on_demand(app: &mut App) -> Option<ScopeObservation> {
    let focus = app
        .world_mut()
        .query_filtered::<&WaveFocus, With<SandboxFocus>>()
        .single(app.world())
        .ok()
        .copied();
    let w = app.world();
    ScopeObservation::from_field(
        w.resource::<PhosphorField>(),
        focus.as_ref(),
        w.resource::<Tuned<CrtTuning>>().view_cells,
        w.resource::<Tuned<ScopeTuning>>(),
    )
}

fn lit_pixels(obs: &ScopeObservation) -> usize {
    obs.green.iter().filter(|&&g| g > 0).count()
}

#[test]
fn capture_is_on_request_and_matches_the_on_demand_build() {
    let mut app = sandbox();
    assert_eq!(*app.world().resource::<ScopeCapture>(), ScopeCapture::Off);
    pulse(&mut app);
    step_fixed(&mut app, 30);
    assert_eq!(latest(&app), None, "off by default");

    capture(&mut app, ScopeCapture::Once);
    step_fixed(&mut app, 1);
    let tick = pinger::testing::sim_tick(&app);
    let once = latest(&app).expect("captured once");
    assert_eq!(once.tick, tick);
    assert_eq!(once.size, 128);
    assert_eq!(once.orientation, ScopeOrientation::NorthUp);
    assert_eq!(once.metres_per_px(), 440.0 / 128.0);
    assert_eq!(
        once.geometry.centre,
        TestCavern::START.center().round().as_ivec2()
    );
    assert!(lit_pixels(&once) > 0, "the Pulse is on the scope");
    assert_eq!(Some(once.clone()), on_demand(&mut app));
    assert_eq!(*app.world().resource::<ScopeCapture>(), ScopeCapture::Off);
    step_fixed(&mut app, 2);
    assert_eq!(latest(&app).expect("kept").tick, tick, "once means once");

    capture(&mut app, ScopeCapture::EveryTick);
    for _ in 0..3 {
        step_fixed(&mut app, 1);
        let obs = latest(&app).expect("every tick");
        assert_eq!(obs.tick, pinger::testing::sim_tick(&app));
        assert_eq!(Some(obs), on_demand(&mut app));
    }
}

/// The same seed and commands give the same observation bytes, tick for tick.
#[test]
fn same_run_same_observation_bytes() {
    let run = || {
        let mut app = sandbox();
        capture(&mut app, ScopeCapture::EveryTick);
        pulse(&mut app);
        let mut frames = Vec::new();
        for t in 1..=90u64 {
            step_fixed(&mut app, 1);
            if t % 15 == 0 {
                let obs = latest(&app).expect("captured");
                let png = obs.to_png(&CrtTuning::default()).expect("png");
                frames.push((obs.tick, obs.green, obs.amber, png));
            }
        }
        frames
    };
    let a = run();
    let b = run();
    assert_eq!(a.len(), 6);
    assert!(a.iter().any(|f| f.1.iter().any(|&g| g > 0)));
    assert_eq!(a, b);
}

/// Fair-channel hygiene: two worlds that differ only in geometry the Pulse
/// has not reached give identical observations; once the wave gets there,
/// they differ (so the difference is real geometry in the window).
#[test]
fn unlit_geometry_does_not_reach_the_observation() {
    // A 10 × 10 rock block in open water in the east chamber, > 200 m from
    // START (the first such spot on a coarse scan, so it is deterministic).
    let cavern = test_cavern();
    let start = TestCavern::START.0;
    let open = |x0: i32, y0: i32| {
        (x0..x0 + 10).all(|x| (y0..y0 + 10).all(|y| cavern(CellCoord::new(x, y)) == Cell::WATER))
    };
    let (x0, y0) = (330..390)
        .step_by(5)
        .flat_map(|x| (180..260).step_by(5).map(move |y| (x, y)))
        .find(|&(x, y)| open(x, y) && (IVec2::new(x, y) - start).as_vec2().length() > 205.0)
        .expect("open water in the east chamber");
    let block =
        move |c: CellCoord| (x0..x0 + 10).contains(&c.0.x) && (y0..y0 + 10).contains(&c.0.y);

    let world = |with_block: bool| {
        let mut app = sandbox();
        let cavern = test_cavern();
        app.world_mut()
            .resource_mut::<WaveWorldSource>()
            .set(move |c| {
                if with_block && block(c) {
                    Cell::solid(MaterialId::Rock)
                } else {
                    cavern(c)
                }
            });
        capture(&mut app, ScopeCapture::EveryTick);
        pulse(&mut app);
        app
    };
    let mut plain = world(false);
    let mut blocked = world(true);
    // The block is inside the scope window.
    step_fixed(&mut plain, 1);
    step_fixed(&mut blocked, 1);
    let obs = latest(&plain).expect("captured");
    assert!(obs.pixel_of(CellCoord::new(x0, y0)).is_some());

    // 100 ticks: the front has gone ≤ 150 m.
    for t in 2..=100u64 {
        step_fixed(&mut plain, 1);
        step_fixed(&mut blocked, 1);
        let (a, b) = (latest(&plain), latest(&blocked));
        assert!(a.is_some());
        assert_eq!(a, b, "tick {t}: unlit geometry leaked into the observation");
    }
    let lit = lit_pixels(&latest(&plain).expect("captured"));
    assert!(
        lit > 100,
        "the Pulse lights the west chamber ({lit} pixels)"
    );

    // Through the passage the Pulse reaches the block, and the observations part.
    let mut parted = None;
    for t in 101..=360u64 {
        step_fixed(&mut plain, 1);
        step_fixed(&mut blocked, 1);
        if latest(&plain) != latest(&blocked) {
            parted = Some(t);
            break;
        }
    }
    let t = parted.expect("the block never showed: the test proves nothing");
    eprintln!("scope hygiene: the block at ({x0}, {y0}) shows from tick {t}");
}

/// In the game, heading-up turns the image with the focus heading (east in
/// the sandbox): exactly the north-up image turned a quarter.
#[test]
fn heading_up_in_game_is_the_north_up_image_turned() {
    let observe = |heading_up: bool| {
        let mut app = sandbox();
        if heading_up {
            apply_tunable_text(app.world_mut(), "scope", "(orientation: heading_up)")
                .expect("valid tunable");
        }
        pulse(&mut app);
        step_fixed(&mut app, 59);
        capture(&mut app, ScopeCapture::Once);
        step_fixed(&mut app, 1);
        latest(&app).expect("captured")
    };
    let north = observe(false);
    let east = observe(true);
    assert_eq!(east.orientation, ScopeOrientation::HeadingUp);
    assert_eq!(east.up(), Vec2::X);
    assert_eq!(east.up_deg(), 90.0);
    assert!(lit_pixels(&north) > 100);
    let m = north.size - 1;
    for y in 0..north.size {
        for x in 0..north.size {
            assert_eq!(east.green_at(x, y), north.green_at(m - y, x), "({x}, {y})");
        }
    }
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
// ---------------------------------------------------------------------------

#[derive(Default, Clone)]
struct Sink(std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>);

/// Read the offscreen target back (`Rgba8UnormSrgb`), stepping until it
/// arrives (as in `tests/crt.rs`).
fn read_target(app: &mut App, image: Handle<Image>, size: UVec2) -> Vec<[u8; 4]> {
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    let sink = Sink::default();
    let slot = sink.0.clone();
    let reader = app
        .world_mut()
        .spawn(Readback::texture(image))
        .observe(move |event: On<ReadbackComplete>| {
            *slot.lock().expect("lock") = Some(event.data.clone());
        })
        .id();
    for _ in 0..20 {
        step_fixed(app, 1);
        if let Some(bytes) = sink.0.lock().expect("lock").take() {
            app.world_mut().despawn(reader);
            let row = bytes.len() / size.y as usize;
            return (0..size.y as usize)
                .flat_map(|y| {
                    bytes[y * row..y * row + size.x as usize * 4]
                        .as_chunks::<4>()
                        .0
                        .to_vec()
                })
                .collect();
        }
    }
    panic!("offscreen readback never completed");
}

/// P1-13 acceptance: with the same field (the CPU backend in `headless-gpu`,
/// whose phosphor the composite draws), the CPU raster of a full-resolution
/// observation (one cell per pixel) and the GPU composite with
/// `CrtTuning::effects_off()` agree per pixel. Each screen pixel inside the
/// PPI (rim excluded) is mapped to the cell it shows with `crt::mapping`
/// (the shader's geometry in Rust) and compared with that cell's raster pixel.
#[test]
#[ignore = "needs a GPU"]
fn gpu_cpu_raster_matches_the_crt_composite() {
    use bevy::render::render_resource::TextureUsages;
    use pinger::crt::CrtLayout;
    use pinger::crt::mapping::{ppi_offset, scope_coords};
    use pinger::runtime::{OFFSCREEN_SIZE, OffscreenTarget};
    use pinger::wave::WaveBackend;
    use pinger_agent_protocol::{SandboxAction, UiCommand};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            sandbox: true,
            wave_backend: Some(WaveBackend::Cpu),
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
            eprintln!("gpu_cpu_raster_matches_the_crt_composite: no GPU adapter; skipped");
            return;
        }
    };
    let target = app.world().resource::<OffscreenTarget>().0.clone();
    app.world_mut()
        .resource_mut::<Assets<Image>>()
        .get_mut(&target)
        .expect("offscreen image")
        .texture_descriptor
        .usage |= TextureUsages::COPY_SRC;
    let crt = CrtTuning::default().effects_off();
    app.world_mut().insert_resource(Tuned(crt));
    // Full resolution: one cell per pixel, so no pooling between the two.
    let full = format!("(size: {})", crt.view_cells as u32);
    apply_tunable_text(app.world_mut(), "scope", &full).expect("valid tunable");
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Sandbox,
        10,
    )
    .expect("sandbox entered");
    step_fixed(&mut app, 1);

    pulse(&mut app);
    step_fixed(&mut app, 40);
    // Freeze the field so the frame read back shows the observed tick.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Sandbox {
            action: SandboxAction::SetPaused { paused: true },
        });
    step_fixed(&mut app, 2);
    capture(&mut app, ScopeCapture::Once);
    step_fixed(&mut app, 1);
    let obs = latest(&app).expect("CPU backend observation");
    assert_eq!(obs.cells_per_px(), 1.0);
    let frozen = app.world().resource::<PhosphorField>().texels().to_vec();
    let size = OFFSCREEN_SIZE;
    let gpu = read_target(&mut app, target, size);
    assert_eq!(
        app.world().resource::<PhosphorField>().texels(),
        frozen.as_slice(),
        "the field moved while paused"
    );

    let raster = obs.raster_rgb(&crt);
    let layout = *app.world().resource::<CrtLayout>();
    assert_eq!(layout.viewport, size.as_vec2());
    let aspect = layout.aspect();
    let (mut compared, mut lit, mut bad, mut sum, mut worst) = (0u64, 0u64, 0u64, 0u64, 0u8);
    for y in 0..size.y {
        for x in 0..size.x {
            let uv = (Vec2::new(x as f32, y as f32) + 0.5) / size.as_vec2();
            let Some(c) = scope_coords(uv, layout.scope_fraction) else {
                continue;
            };
            // Skip the rim, where the two discs (exact vs rounded centre) differ.
            if (c * Vec2::new(aspect, 1.0)).length() > 0.95 * layout.ppi_radius {
                continue;
            }
            let Some(off) = ppi_offset(
                c,
                aspect,
                layout.ppi_radius,
                layout.view_cells,
                layout.rotation,
            ) else {
                continue;
            };
            let cell = CellCoord(layout.origin.0 + (layout.view_centre + off).floor().as_ivec2());
            let p = obs.pixel_of(cell).expect("inside the observation");
            let i = (p.y * obs.size + p.x) as usize * 3;
            let want = &raster[i..i + 3];
            let got = gpu[(y * size.x + x) as usize];
            let d = (0..3)
                .map(|ch| want[ch].abs_diff(got[ch]))
                .max()
                .unwrap_or(0);
            compared += 1;
            sum += u64::from(d);
            worst = worst.max(d);
            if want[1] > 40 {
                lit += 1;
            }
            if d > 3 {
                bad += 1;
            }
        }
    }
    let mean = sum as f64 / compared as f64;
    eprintln!(
        "raster vs composite: {compared} pixels, {lit} lit, {bad} off by > 3, mean {mean:.3}, worst {worst}"
    );
    assert!(compared > 400_000, "{compared}");
    assert!(
        lit > 5_000,
        "the Pulse must be on screen ({lit} lit pixels)"
    );
    // Pixels a hair from a cell border can land on the neighbour cell on
    // one side only (f32 on two devices).
    assert!(
        bad * 500 < compared,
        "{bad} of {compared} pixels differ by > 3"
    );
    assert!(mean < 0.5, "mean difference {mean}");
}

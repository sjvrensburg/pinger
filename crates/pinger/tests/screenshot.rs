//! P1-14: screenshots of the `headless-gpu` screen as observations.
//!
//! Without a GPU only the inert path runs (`headless-cpu` has no target). The
//! `gpu_` tests (`PINGER_GPU_TESTS=1 scripts/check.sh`) measure the readback
//! lag, check that two runs give the same PNG bytes, and that the retargeted
//! default CRT view (the windowed code path) draws byte for byte what an
//! explicitly targeted view of the same size draws.

use std::sync::{Arc, Mutex};

use bevy::camera::RenderTarget;
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::crt::{CRT_RENDER_LAYER, CrtTuning};
use pinger::perception::screenshot::ScreenshotRequest;
use pinger::perception::{
    LatestScreenshot, SCREENSHOT_LAG_TICKS, ScreenshotCapture, ScreenshotObservation,
};
use pinger::runtime::{DEFAULT_SCREEN_SIZE, OffscreenTarget, RuntimeMode};
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::tuning::Tuned;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{PilotAction, PingKind};

fn pulse(app: &mut App) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind: PingKind::Pulse,
            aim_deg: None,
        });
}

fn latest(app: &App) -> Option<ScreenshotObservation> {
    app.world().resource::<LatestScreenshot>().0.clone()
}

#[test]
fn screenshots_are_inert_in_headless_cpu() {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        sandbox: true,
        ..Default::default()
    });
    app.world_mut()
        .insert_resource(ScreenshotCapture::EveryTick);
    step_fixed(&mut app, 10);
    assert_eq!(latest(&app), None);
    let world = app.world_mut();
    assert_eq!(world.query::<&ScreenshotRequest>().iter(world).count(), 0);
    assert!(world.get_resource::<OffscreenTarget>().is_none());
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
// ---------------------------------------------------------------------------

/// A `headless-gpu` sandbox at START, or `None` without an adapter.
fn gpu_sandbox(name: &str, crt: Option<CrtTuning>) -> Option<App> {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            sandbox: true,
            seed: 7,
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
            eprintln!("{name}: no GPU adapter; skipped");
            return None;
        }
    };
    if let Some(crt) = crt {
        app.world_mut().insert_resource(Tuned(crt));
    }
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Sandbox,
        10,
    )
    .expect("sandbox entered");
    step_fixed(&mut app, 1);
    Some(app)
}

/// Scope pixels with visible green (effects off: phosphor only).
fn lit(shot: &ScreenshotObservation) -> usize {
    shot.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[1] > 40)
        .count()
}

/// The lag, measured: capture every tick while a Pulse is on the scope, then
/// replace the world with solid rock (which clears the phosphor in the tick it
/// applies, as in `gpu_readback_lag_is_the_documented_constant`). After
/// `step` returns at tick `N`, the newest screenshot is of tick
/// `N − SCREENSHOT_LAG_TICKS`; frames tagged before the swap are lit, frames
/// tagged with the swap tick or later are dark, so the tag is the tick drawn.
#[test]
#[ignore = "needs a GPU"]
fn gpu_screenshot_lag_is_the_documented_constant() {
    let name = "gpu_screenshot_lag_is_the_documented_constant";
    let Some(mut app) = gpu_sandbox(name, Some(CrtTuning::default().effects_off())) else {
        return;
    };
    let target = app.world().resource::<OffscreenTarget>().clone();
    assert_eq!(target.size, DEFAULT_SCREEN_SIZE);
    pulse(&mut app);
    step_fixed(&mut app, 40);
    app.world_mut()
        .insert_resource(ScreenshotCapture::EveryTick);
    let mut log = Vec::new();
    let record = |app: &mut App, log: &mut Vec<(u64, u64, usize)>| {
        step_fixed(app, 1);
        if let Some(shot) = latest(app) {
            assert_eq!(shot.size, DEFAULT_SCREEN_SIZE);
            log.push((sim_tick(app), shot.tick, lit(&shot)));
        }
    };
    for _ in 0..6 {
        record(&mut app, &mut log);
    }
    app.world_mut()
        .resource_mut::<pinger::wave::WaveWorldSource>()
        .set(|_| pinger_core::Cell::solid(pinger_core::MaterialId::Rock));
    let swap = sim_tick(&app) + 1;
    for _ in 0..6 {
        record(&mut app, &mut log);
    }
    eprintln!("screenshot lag: swap at tick {swap}; (now, shot tick, lit px) {log:?}");
    assert!(log.len() >= 10, "{log:?}");
    for &(now, shot, lit_px) in &log {
        assert_eq!(now - shot, SCREENSHOT_LAG_TICKS, "{log:?}");
        if shot < swap {
            assert!(lit_px > 1000, "tick {shot} before the swap is lit: {log:?}");
        } else {
            assert_eq!(lit_px, 0, "tick {shot} after the swap is dark: {log:?}");
        }
    }
    assert!(log.iter().any(|&(_, shot, _)| shot >= swap));

    // `Once` takes exactly one frame, of the next tick.
    app.world_mut().insert_resource(ScreenshotCapture::Once);
    step_fixed(&mut app, 1);
    let once = sim_tick(&app);
    assert_eq!(
        *app.world().resource::<ScreenshotCapture>(),
        ScreenshotCapture::Off
    );
    step_fixed(&mut app, SCREENSHOT_LAG_TICKS + 3);
    assert_eq!(latest(&app).expect("once").tick, once);
}

/// Same seed, same commands: byte-identical PNG files, with every CRT effect on
/// (noise and flicker are hashed from the tick and the run seed).
#[test]
#[ignore = "needs a GPU"]
fn gpu_screenshots_are_deterministic() {
    let name = "gpu_screenshots_are_deterministic";
    let run = || -> Option<Vec<(u64, Vec<u8>)>> {
        let mut app = gpu_sandbox(name, None)?;
        assert_eq!(
            app.world().resource::<Tuned<CrtTuning>>().0,
            CrtTuning::default()
        );
        pulse(&mut app);
        step_fixed(&mut app, 30);
        let mut pngs = Vec::new();
        for _ in 0..3 {
            app.world_mut().insert_resource(ScreenshotCapture::Once);
            step_fixed(&mut app, 1 + SCREENSHOT_LAG_TICKS);
            let shot = latest(&app).expect("screenshot");
            assert_eq!(shot.tick, sim_tick(&app) - SCREENSHOT_LAG_TICKS);
            pngs.push((shot.tick, shot.to_png().expect("png")));
            step_fixed(&mut app, 7);
        }
        Some(pngs)
    };
    let Some(a) = run() else { return };
    let b = run().expect("second run");
    let sizes: Vec<_> = a.iter().map(|(t, p)| (*t, p.len())).collect();
    eprintln!("screenshot PNG sizes (tick, bytes): {sizes:?}");
    assert_eq!(a.len(), 3);
    // Consecutive frames differ (the Pulse moves, the noise changes) ...
    assert_ne!(a[0].1, a[1].1);
    // ... but each is reproduced exactly.
    assert_eq!(a, b);
}

#[derive(Resource, Clone, Default)]
struct Mirror {
    /// Read the mirror target back in this update.
    armed: bool,
    image: Handle<Image>,
    got: Arc<Mutex<Option<(u64, Vec<u8>)>>>,
}

#[derive(Component)]
struct MirrorRead(u64);

/// `Last`, like `request_screenshot`: read the mirror image in this frame.
fn read_mirror(mut commands: Commands, mut mirror: ResMut<Mirror>, tick: Res<pinger::SimTick>) {
    if !std::mem::take(&mut mirror.armed) {
        return;
    }
    let got = mirror.got.clone();
    commands
        .spawn((
            bevy::render::gpu_readback::ReadbackOnce::texture(mirror.image.clone()),
            MirrorRead(tick.0),
        ))
        .observe(
            move |done: On<bevy::render::gpu_readback::ReadbackComplete>,
                  reads: Query<&MirrorRead>| {
                let t = reads.get(done.entity).map_or(u64::MAX, |r| r.0);
                *got.lock().expect("lock") = Some((t, done.data.clone()));
            },
        );
}

/// The acceptance's "same layout as a windowed screenshot": the default CRT
/// view is spawned exactly as in the windowed game (`RenderTarget::default()`)
/// and only retargeted to the offscreen image. A second view spawned with
/// `spawn_crt_view` into its own image of the same size (the target the
/// windowed path would have had, made explicit) keeps that target, and its
/// frame is byte-identical to the screenshot of the same tick, effects on.
#[test]
#[ignore = "needs a GPU"]
fn gpu_screenshot_matches_an_explicitly_targeted_crt_view() {
    use bevy::render::render_resource::TextureUsages;
    use pinger::crt::{CrtCamera, CrtMaterial, CrtOverlay, spawn_crt_view};
    use pinger::wave::WavePhosphorImage;

    let name = "gpu_screenshot_matches_an_explicitly_targeted_crt_view";
    let Some(mut app) = gpu_sandbox(name, None) else {
        return;
    };
    let target = app.world().resource::<OffscreenTarget>().clone();

    // The mirror view: same size, its own image and render layer.
    let mut image = Image::new_target_texture(
        target.size.x,
        target.size.y,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        None,
    );
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let world = app.world_mut();
    let mirror = world.resource_mut::<Assets<Image>>().add(image);
    let phosphor = world.resource::<WavePhosphorImage>().0.clone();
    let overlay = world.resource::<CrtOverlay>().image.clone();
    let mirror_id = mirror.id();
    let camera = world.run_system_once(
        move |mut commands: Commands,
              mut meshes: ResMut<Assets<Mesh>>,
              mut materials: ResMut<Assets<CrtMaterial>>| {
            spawn_crt_view(
                &mut commands,
                &mut meshes,
                &mut materials,
                phosphor.clone(),
                overlay.clone(),
                RenderTarget::from(mirror.clone()),
                CRT_RENDER_LAYER + 1,
            )
        },
    );
    let camera = camera.expect("spawn the mirror view");
    // The offscreen runtime did not retarget a camera that chose its target.
    let kept = app
        .world()
        .get::<RenderTarget>(camera)
        .and_then(RenderTarget::as_image)
        .cloned()
        .expect("an image target");
    assert_eq!(kept.id(), mirror_id, "the explicit target was overridden");
    let got = Arc::new(Mutex::new(None));
    app.insert_resource(Mirror {
        armed: false,
        image: kept,
        got: got.clone(),
    })
    .add_systems(Last, read_mirror);
    let mut q = app
        .world_mut()
        .query_filtered::<&RenderTarget, With<CrtCamera>>();
    let crt_targets: Vec<_> = q
        .iter(app.world())
        .map(|t| t.as_image().map(Handle::id))
        .collect();
    assert_eq!(crt_targets.len(), 2);
    assert!(crt_targets.contains(&Some(target.image.id())));

    pulse(&mut app);
    step_fixed(&mut app, 50);
    app.world_mut().insert_resource(ScreenshotCapture::Once);
    app.world_mut().resource_mut::<Mirror>().armed = true;
    step_fixed(&mut app, 1 + SCREENSHOT_LAG_TICKS);
    let shot = latest(&app).expect("screenshot");
    let (mirror_tick, data) = got.lock().expect("lock").take().expect("mirror read back");
    assert_eq!(shot.tick, mirror_tick);
    let mirror_rgba =
        pinger::perception::screenshot::unpad_rows(&data, target.size.x, target.size.y, 4)
            .expect("mirror size");
    let lit_px = lit(&shot);
    let differ = shot
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(mirror_rgba.as_chunks::<4>().0)
        .filter(|(a, b)| a != b)
        .count();
    eprintln!(
        "explicit view vs screenshot at tick {}: {lit_px} lit, {differ} pixels differ",
        shot.tick
    );
    assert!(lit_px > 1000, "the Pulse is on screen ({lit_px})");
    assert!(shot.rgba == mirror_rgba, "{differ} pixels differ");
}

//! P0-08: every runtime mode builds and steps, and the binary runs headless.

use std::process::Command;
use std::time::{Duration, Instant};

use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::renderer::RenderDevice;
use pinger::cli::LaunchOptions;
use pinger::runtime::{HeadlessRunner, OffscreenTarget, RunSeed, RuntimeMode, build_app};

fn opts(mode: RuntimeMode) -> LaunchOptions {
    LaunchOptions {
        mode,
        seed: 9,
        ..Default::default()
    }
}

#[test]
fn headless_cpu_builds_without_render_code() {
    let mut runner = HeadlessRunner::new(build_app(&opts(RuntimeMode::HeadlessCpu)));
    assert_eq!(runner.step(30), None);
    assert_eq!(runner.tick(), 30);
    let world = runner.app().world();
    assert_eq!(*world.resource::<RuntimeMode>(), RuntimeMode::HeadlessCpu);
    assert_eq!(world.resource::<RunSeed>().0.0, 9);
    assert!(world.get_resource::<RenderDevice>().is_none());
    assert!(world.get_resource::<Assets<Image>>().is_none());
    assert!(world.get_resource::<OffscreenTarget>().is_none());
}

/// Needs a GPU: `PINGER_GPU_TESTS=1 scripts/check.sh`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_headless_builds() {
    use bevy::render::render_resource::TextureUsages;
    let app = build_app(&opts(RuntimeMode::HeadlessGpu));
    // P1-14: the target can be read back, at the default screenshot size.
    let target = app.world().resource::<OffscreenTarget>().clone();
    assert_eq!(target.size, pinger::runtime::DEFAULT_SCREEN_SIZE);
    let image = app.world().resource::<Assets<Image>>().get(&target.image);
    let desc = &image.expect("offscreen image").texture_descriptor;
    assert!(
        desc.usage
            .contains(TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT)
    );
    assert_eq!((desc.size.width, desc.size.height), (960, 540));
    let mut runner = HeadlessRunner::new(app);
    assert_eq!(runner.step(5), None);
    assert_eq!(runner.tick(), 5);
    let app = runner.app_mut();
    assert!(app.world().get_resource::<RenderDevice>().is_some());
    let target = app.world().resource::<OffscreenTarget>().image.clone();
    let mut cameras = app.world_mut().query::<(&Camera, &RenderTarget)>();
    let targets: Vec<_> = cameras
        .iter(app.world())
        .map(|(_, t)| t.as_image().cloned())
        .collect();
    assert!(!targets.is_empty(), "presentation spawned no camera");
    for t in targets {
        assert_eq!(t.as_ref().map(|h| h.id()), Some(target.id()));
    }
}

#[test]
fn binary_runs_headless_cpu_without_a_display() {
    let start = Instant::now();
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--headless", "cpu", "--seed", "3", "--ticks", "600"])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn pinger");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("mode=headless-cpu seed=3 ticks=600"),
        "stdout: {stdout}"
    );
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn binary_rejects_bad_arguments() {
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--headless", "cpu"])
        .output()
        .expect("spawn pinger");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage: pinger"));
}

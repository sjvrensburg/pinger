//! P2-11: the fathometer strip's uniform matches its WGSL twin (naga), the
//! material binds where the UI material pipeline expects it, and
//! `headless-cpu` dives without any of it.

use std::mem::{offset_of, size_of};
use std::path::Path;

use bevy::prelude::*;
use naga::{AddressSpace, TypeInner};
use pinger::LaunchOptions;
use pinger::fathometer::{FathometerParams, FathometerStrip, UI_MATERIAL_BIND_GROUP};
use pinger::perception::Fathometer;
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, step_fixed};

fn shader() -> naga::Module {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shaders/fathometer.wgsl");
    let src = std::fs::read_to_string(&path).expect("fathometer.wgsl");
    naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)))
}

#[test]
fn fathometer_params_match_the_wgsl_struct() {
    let module = shader();
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("FathometerParams"))
        .expect("struct FathometerParams");
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("FathometerParams is not a struct");
    };
    assert_eq!(*span as usize, size_of::<FathometerParams>());
    let rust: &[(&str, usize)] = &[
        ("green", offset_of!(FathometerParams, green)),
        ("dim", offset_of!(FathometerParams, dim)),
        ("amber", offset_of!(FathometerParams, amber)),
        ("danger", offset_of!(FathometerParams, danger)),
        ("warm", offset_of!(FathometerParams, warm)),
        ("cold", offset_of!(FathometerParams, cold)),
        ("face", offset_of!(FathometerParams, face)),
        ("thermoclines", offset_of!(FathometerParams, thermoclines)),
        ("range_top_m", offset_of!(FathometerParams, range_top_m)),
        (
            "range_bottom_m",
            offset_of!(FathometerParams, range_bottom_m),
        ),
        ("history_s", offset_of!(FathometerParams, history_s)),
        (
            "sample_period_s",
            offset_of!(FathometerParams, sample_period_s),
        ),
        ("newest_age_s", offset_of!(FathometerParams, newest_age_s)),
        ("sample_count", offset_of!(FathometerParams, sample_count)),
        ("depth_m", offset_of!(FathometerParams, depth_m)),
        ("v_z_mps", offset_of!(FathometerParams, v_z_mps)),
        ("crush_depth_m", offset_of!(FathometerParams, crush_depth_m)),
        ("vz_vector_s", offset_of!(FathometerParams, vz_vector_s)),
        (
            "blip_lifetime_s",
            offset_of!(FathometerParams, blip_lifetime_s),
        ),
        ("frame", offset_of!(FathometerParams, frame)),
        (
            "thermocline_count",
            offset_of!(FathometerParams, thermocline_count),
        ),
        ("blip_count", offset_of!(FathometerParams, blip_count)),
        ("warnings", offset_of!(FathometerParams, warnings)),
        (
            "trace_fraction",
            offset_of!(FathometerParams, trace_fraction),
        ),
        ("water_layer", offset_of!(FathometerParams, water_layer)),
        ("marker_above", offset_of!(FathometerParams, marker_above)),
        ("marker_below", offset_of!(FathometerParams, marker_below)),
        ("leg_on", offset_of!(FathometerParams, leg_on)),
        ("blips", offset_of!(FathometerParams, blips)),
        ("ahead", offset_of!(FathometerParams, ahead)),
        ("ahead_count", offset_of!(FathometerParams, ahead_count)),
        ("ahead_age_s", offset_of!(FathometerParams, ahead_age_s)),
        (
            "ahead_lifetime_s",
            offset_of!(FathometerParams, ahead_lifetime_s),
        ),
        ("ahead_scale_m", offset_of!(FathometerParams, ahead_scale_m)),
        (
            "ahead_advanced_m",
            offset_of!(FathometerParams, ahead_advanced_m),
        ),
        (
            "ahead_blocked_m",
            offset_of!(FathometerParams, ahead_blocked_m),
        ),
        (
            "ahead_fraction",
            offset_of!(FathometerParams, ahead_fraction),
        ),
        ("leg_depth_m", offset_of!(FathometerParams, leg_depth_m)),
    ];
    assert_eq!(members.len(), rust.len(), "member count");
    for (m, (name, offset)) in members.iter().zip(rust) {
        assert_eq!(m.name.as_deref(), Some(*name), "member order");
        assert_eq!(m.offset as usize, *offset, "FathometerParams.{name} offset");
    }
}

#[test]
fn fathometer_bindings_are_the_ui_material_group() {
    let module = shader();
    let mut found = Vec::new();
    for (_, var) in module.global_variables.iter() {
        let b = var.binding.as_ref().expect("every global is bound");
        assert_eq!(b.group, UI_MATERIAL_BIND_GROUP, "{:?}", var.name);
        found.push((b.binding, var.name.clone().expect("named"), var.space));
    }
    found.sort_by_key(|f| f.0);
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].0, found[0].1.as_str()), (0, "params"));
    assert_eq!(found[0].2, AddressSpace::Uniform);
    assert_eq!((found[1].0, found[1].1.as_str()), (1, "trace"));
    let ep: Vec<_> = module
        .entry_points
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(ep, ["fragment"]);
}

#[test]
fn headless_cpu_dives_with_the_data_but_no_strip() {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive: true,
        ..Default::default()
    });
    step_fixed(&mut app, 30);
    let world = app.world_mut();
    assert!(
        world.contains_resource::<Fathometer>(),
        "the data runs headless"
    );
    assert_eq!(world.query::<&FathometerStrip>().iter(world).count(), 0);
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
// ---------------------------------------------------------------------------

/// In a `headless-gpu` dive the strip draws on the right of the screen
/// (only there: the scope keeps its own pixels) and shows the panic-ascent
/// warning. The frame is written to the test tmp dir for eyeballing.
#[test]
#[ignore = "needs a GPU adapter (PINGER_GPU_TESTS=1)"]
fn gpu_strip_draws_in_a_dive() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use pinger::AppState;
    use pinger::command::PendingCommands;
    use pinger::crt::CrtTuning;
    use pinger::perception::{LatestScreenshot, ScreenshotCapture};
    use pinger::testing::run_until;
    use pinger::tuning::Tuned;
    use pinger::vessel::Vessel;
    use pinger_agent_protocol::{PilotAction, PilotCommand, PingKind, TrimSetting};
    use pinger_vessel::{MotionTuning, ResourceTuning};

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            dive: true,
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
        _ => {
            eprintln!("gpu_strip_draws_in_a_dive: no GPU adapter; skipped");
            return;
        }
    };
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 1);
    // Sink from the spawn for 4 s, then under the shelf: ping, panic ascent.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Flood);
    step_fixed(&mut app, 240);
    let shelf = pinger_trench::shared_test_sector().under_shelf;
    let motion = app.world().resource::<Tuned<MotionTuning>>().0.clone();
    let resources = app.world().resource::<Tuned<ResourceTuning>>().0.clone();
    let mut q = app.world_mut().query::<&mut Vessel>();
    *q.single_mut(app.world_mut()).expect("sub") = Vessel::new(shelf, 0.0, &motion, &resources);
    step_fixed(&mut app, 30);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            trim: TrimSetting::Positive,
            actions: vec![
                PilotAction::Blow,
                PilotAction::Ping {
                    kind: PingKind::Sweep,
                    aim_deg: None,
                },
            ],
            ..Default::default()
        });
    run_until(
        &mut app,
        |w| w.resource::<Fathometer>().state().ceiling_warning,
        600,
    )
    .expect("warning");
    step_fixed(&mut app, 20);
    app.world_mut().insert_resource(ScreenshotCapture::Once);
    step_fixed(&mut app, 4);
    let shot = app
        .world()
        .resource::<LatestScreenshot>()
        .0
        .clone()
        .expect("a screenshot");
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fathometer-strip.png");
    std::fs::write(&path, shot.to_png().expect("png")).expect("write");
    eprintln!("strip frame: {}", path.display());

    let strip_x = (shot.size.x as f32 * CrtTuning::default().scope_fraction).ceil() as u32 + 1;
    let (mut amber, mut lit) = (0usize, 0usize);
    for y in 0..shot.size.y {
        for x in strip_x..shot.size.x {
            let [r, g, b, _] = shot.pixel(x, y).expect("in frame");
            if g > 120 {
                lit += 1;
            }
            if r > 150 && g > 80 && b < 60 {
                amber += 1;
            }
        }
    }
    assert!(lit > 200, "the strip draws: {lit} lit pixels");
    assert!(amber > 20, "the ceiling warning shows amber: {amber}");
}

/// The strip tints the water layers (warm above the thermocline, cold and
/// hatched below it) and marks a layer that is off the strip on its edge.
/// Frames go to the test tmp dir for eyeballing.
#[test]
#[ignore = "needs a GPU adapter (PINGER_GPU_TESTS=1)"]
fn gpu_strip_tints_the_water_layers() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use pinger::AppState;
    use pinger::crt::CrtTuning;
    use pinger::perception::{LatestScreenshot, ScreenshotCapture};
    use pinger::testing::run_until;
    use pinger::tuning::Tuned;
    use pinger::vessel::Vessel;
    use pinger_vessel::{MotionTuning, ResourceTuning};

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            dive: true,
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
        _ => {
            eprintln!("gpu_strip_tints_the_water_layers: no GPU adapter; skipped");
            return;
        }
    };
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 30);

    // Mean colour of the strip's trace area between two heights (fractions
    // of the screen), away from the labels and the caret column.
    let frame = |app: &mut App, name: &str, rows: (f32, f32)| -> [f32; 3] {
        app.world_mut().insert_resource(ScreenshotCapture::Once);
        step_fixed(app, 4);
        let shot = app
            .world()
            .resource::<LatestScreenshot>()
            .0
            .clone()
            .expect("a screenshot");
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::write(&path, shot.to_png().expect("png")).expect("write");
        eprintln!("strip frame: {}", path.display());
        let x0 = (shot.size.x as f32 * CrtTuning::default().scope_fraction).ceil() as u32 + 4;
        let x1 = x0 + (shot.size.x - x0) / 2;
        let (y0, y1) = (
            (shot.size.y as f32 * rows.0) as u32,
            (shot.size.y as f32 * rows.1) as u32,
        );
        let mut sum = [0.0f32; 3];
        for y in y0..y1 {
            for x in x0..x1 {
                let [r, g, b, _] = shot.pixel(x, y).expect("in frame");
                sum[0] += f32::from(r);
                sum[1] += f32::from(g);
                sum[2] += f32::from(b);
            }
        }
        let n = ((y1 - y0) * (x1 - x0)) as f32;
        sum.map(|v| v / n)
    };

    // At the spawn (3040 m, strip 2990-3090 m): all warm; the layer at
    // 3100 m is marked amber on the bottom edge.
    let warm = frame(&mut app, "fathometer-layer-warm.png", (0.42, 0.48));
    // The palette's layer tints (Q270): warm water yellow-green
    // (`layer_warm`), cold water violet (`layer_cold`), over the navy glass.
    assert!(
        warm[1] > warm[2],
        "warm water reads green, not blue: {warm:?}"
    );
    let s = app.world().resource::<Fathometer>().state().clone();
    assert_eq!((s.water_layer, s.layer_below_m), (0, Some(3100.0)));

    // In C (3135 m, strip 3090-3190 m): the band at 3100 m is at a tenth of
    // the strip's height, cold below it.
    let c = pinger_trench::shared_test_sector().chambers[2].centre;
    let motion = app.world().resource::<Tuned<MotionTuning>>().0.clone();
    let resources = app.world().resource::<Tuned<ResourceTuning>>().0.clone();
    let mut q = app.world_mut().query::<&mut Vessel>();
    *q.single_mut(app.world_mut()).expect("sub") = Vessel::new(c, 0.0, &motion, &resources);
    step_fixed(&mut app, 30);
    let cold = frame(&mut app, "fathometer-layer-cold.png", (0.2, 0.3));
    assert!(
        cold[2] > cold[1] && cold[2] - cold[1] > warm[2] - warm[1] + 10.0,
        "cold water is bluer: {cold:?} against warm {warm:?}"
    );
}

/// Q356: a silt floor shows as a faint band that fades downwards, a rock floor
/// as a hard bright line. Frames go to the test tmp dir for eyeballing.
#[test]
#[ignore = "needs a GPU adapter (PINGER_GPU_TESTS=1)"]
fn gpu_strip_draws_silt_softer_than_rock() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use pinger::AppState;
    use pinger::crt::CrtTuning;
    use pinger::perception::{LatestScreenshot, ScreenshotCapture};
    use pinger::testing::run_until;
    use pinger::tuning::Tuned;
    use pinger::vessel::Vessel;
    use pinger_vessel::{MotionTuning, ResourceTuning};

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            dive: true,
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
        _ => {
            eprintln!("gpu_strip_draws_silt_softer_than_rock: no GPU adapter; skipped");
            return;
        }
    };
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 1);

    // The sub lies 15 m over the floor of `chamber` for 10 s. Gives how many of
    // the strip's columns have a bright pixel within a metre of the floor.
    let mut bright_columns = |chamber: usize, soft: bool, name: &str| -> usize {
        let c = &pinger_trench::shared_test_sector().chambers[chamber];
        let mut at = c.centre;
        at.z = c.floor_m - 15.0;
        let motion = app.world().resource::<Tuned<MotionTuning>>().0.clone();
        let resources = app.world().resource::<Tuned<ResourceTuning>>().0.clone();
        let mut q = app.world_mut().query::<&mut Vessel>();
        *q.single_mut(app.world_mut()).expect("sub") = Vessel::new(at, 0.0, &motion, &resources);
        step_fixed(&mut app, 600);
        let state = app.world().resource::<Fathometer>().state().clone();
        let last = state.trace.back().expect("a sounding");
        assert_eq!(last.floor_soft, soft, "{name}");
        let depth = last.floor_m.expect("a floor in range");
        app.world_mut().insert_resource(ScreenshotCapture::Once);
        step_fixed(&mut app, 4);
        let shot = app
            .world()
            .resource::<LatestScreenshot>()
            .0
            .clone()
            .expect("a screenshot");
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::write(&path, shot.to_png().expect("png")).expect("write");
        eprintln!("strip frame: {} (floor at {depth} m)", path.display());
        let x0 = (shot.size.x as f32 * CrtTuning::default().scope_fraction).ceil() as u32 + 4;
        // The trace alone: the caret column and the look-ahead have marks of
        // their own.
        let x1 = x0 + (shot.size.x - x0) * 2 / 5;
        let row = |m: f32| {
            let share = (m - state.range.top_m) / (state.range.bottom_m - state.range.top_m);
            (share * shot.size.y as f32) as u32
        };
        (x0..x1)
            .filter(|&x| {
                (row(depth - 1.0)..row(depth + 1.0))
                    .any(|y| shot.pixel(x, y).expect("in frame")[1] > 190)
            })
            .count()
    };
    let rock = bright_columns(0, false, "fathometer-floor-rock.png");
    let silt = bright_columns(2, true, "fathometer-floor-silt.png");
    assert!(rock >= 8, "rock gives a bright line: {rock} columns");
    // The step down from chamber to chamber is a bright column of its own.
    assert!(silt <= 3, "silt gives none: {silt} columns (rock {rock})");
}

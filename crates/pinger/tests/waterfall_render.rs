//! Q254: the passive sonar's bearing-time display. Its uniform matches the
//! WGSL twin (naga), the material binds where the UI material pipeline
//! expects it, the record is written in `headless-cpu` dives from what the
//! hydrophone hears (driven through commands and tunables), and the display
//! draws in a `headless-gpu` dive.

use std::mem::{offset_of, size_of};
use std::path::Path;

use naga::{AddressSpace, TypeInner};
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::perception::waterfall::{WATERFALL_BINS, bearing_bin};
use pinger::perception::{BearingWaterfall, WaterfallRow};
use pinger::waterfall::{UI_MATERIAL_BIND_GROUP, WaterfallDisplay, WaterfallParams};
use pinger_agent_protocol::{Channel, UiCommand};

const HZ: u64 = 60;

fn shader() -> naga::Module {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shaders/waterfall.wgsl");
    let src = std::fs::read_to_string(&path).expect("waterfall.wgsl");
    naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)))
}

#[test]
fn waterfall_params_match_the_wgsl_struct() {
    let module = shader();
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("WaterfallParams"))
        .expect("struct WaterfallParams");
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("WaterfallParams is not a struct");
    };
    assert_eq!(*span as usize, size_of::<WaterfallParams>());
    let rust: &[(&str, usize)] = &[
        ("green", offset_of!(WaterfallParams, green)),
        ("dim", offset_of!(WaterfallParams, dim)),
        ("amber", offset_of!(WaterfallParams, amber)),
        ("danger", offset_of!(WaterfallParams, danger)),
        ("face", offset_of!(WaterfallParams, face)),
        ("rows", offset_of!(WaterfallParams, rows)),
        ("filled", offset_of!(WaterfallParams, filled)),
        ("history_s", offset_of!(WaterfallParams, history_s)),
        ("heading_deg", offset_of!(WaterfallParams, heading_deg)),
        ("brightness", offset_of!(WaterfallParams, brightness)),
        ("oldest_share", offset_of!(WaterfallParams, oldest_share)),
        ("noise", offset_of!(WaterfallParams, noise)),
        (
            "grid_brightness",
            offset_of!(WaterfallParams, grid_brightness),
        ),
        ("head_px", offset_of!(WaterfallParams, head_px)),
        ("foot_px", offset_of!(WaterfallParams, foot_px)),
        ("frame", offset_of!(WaterfallParams, frame)),
        ("_pad0", offset_of!(WaterfallParams, _pad0)),
    ];
    assert_eq!(members.len(), rust.len(), "member count");
    for (m, (name, offset)) in members.iter().zip(rust) {
        assert_eq!(m.name.as_deref(), Some(*name), "member order");
        assert_eq!(m.offset as usize, *offset, "WaterfallParams.{name} offset");
    }
    // The shader's bin count is the record's.
    let bins = module
        .constants
        .iter()
        .find(|(_, c)| c.name.as_deref() == Some("BINS"))
        .map(|(_, c)| &module.global_expressions[c.init])
        .expect("const BINS");
    assert!(
        matches!(bins, naga::Expression::Literal(naga::Literal::I32(n)) if *n as usize == WATERFALL_BINS),
        "{bins:?}"
    );
}

#[test]
fn waterfall_bindings_are_the_ui_material_group() {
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
    assert_eq!((found[1].0, found[1].1.as_str()), (1, "record"));
    let ep: Vec<_> = module
        .entry_points
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(ep, ["fragment"]);
}

/// A creature-free dive in the test sector with the sub at `at`.
fn dive_at(at: [f32; 3], heading_deg: f32) -> AgentSession {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, 5).with_channel(Channel::Fair);
    cfg.wave_threads = Some(1);
    cfg.salient = Vec::new();
    cfg.tunables
        .insert("creatures".into(), "(spawn: false)".into());
    cfg.tunables.insert(
        "dive".into(),
        format!(
            "(start: Some((at: (x: {}, y: {}, z: {}), heading_deg: {heading_deg})))",
            at[0], at[1], at[2]
        ),
    );
    let mut s = AgentSession::new(cfg).expect("session");
    for _ in 0..10 {
        if s.observe().screen == "title" {
            break;
        }
        s.step(1);
    }
    s.act(UiCommand::Select { id: "dive".into() });
    s.step(2);
    assert_eq!(s.observe().screen, "dive");
    s
}

/// How far bin `b` is from the bin of `bearing_deg`, in bins around the circle.
fn bins_off(b: usize, bearing_deg: u16) -> usize {
    let d = b.abs_diff(bearing_bin(bearing_deg));
    d.min(WATERFALL_BINS - d)
}

fn rows(s: &AgentSession) -> Vec<WaterfallRow> {
    s.world()
        .resource::<BearingWaterfall>()
        .rows()
        .copied()
        .collect()
}

/// The B recorder's beacon (test sector, (300, 350, 3092)) writes a
/// trace at its bearing: north of a sub 20 m south of it, east of a sub 20 m
/// west of it. The record scrolls: 4 rows a second, newest first. No display
/// entity exists without a renderer.
#[test]
fn a_beacon_writes_a_trace_at_its_bearing() {
    for (at, heading, bearing) in [
        ([300.0, 330.0, 3087.0], 90.0, 0u16),
        ([280.0, 350.0, 3087.0], 0.0, 90),
    ] {
        let mut s = dive_at(at, heading);
        s.step(8 * HZ);
        let record = rows(&s);
        assert!(
            (30..=33).contains(&record.len()),
            "4 rows a second: {}",
            record.len()
        );
        assert!(record.windows(2).all(|w| w[0].tick > w[1].tick));
        let lit: Vec<&WaterfallRow> = record.iter().filter(|r| !r.is_silent()).collect();
        assert!(lit.len() >= 16, "the beacon sounds: {} lit rows", lit.len());
        for row in lit {
            let (bin, v) = row.loudest_bin().expect("lit");
            assert!(v >= 0.15);
            // The hydrophone's bearing jitter is ±7.5°, rounded to 5°.
            assert!(
                bins_off(bin, bearing) <= 3,
                "bearing {bearing}: bin {bin} in the row of tick {}",
                row.tick
            );
        }
        let w = s.world().resource::<BearingWaterfall>();
        assert!((w.heading_deg() - heading).abs() < 1.0);
        let world = s.world();
        assert!(
            world
                .try_query::<&WaterfallDisplay>()
                .is_none_or(|mut q| q.iter(world).count() == 0)
        );
    }
}

/// Far from every recorder and from the buoy (mid C-D tunnel; since Q301
/// the buoy beacons from the start), the record stays blank, whatever the
/// sub itself does: its own sounds never write.
#[test]
fn the_subs_own_sounds_leave_no_trace() {
    use pinger_agent_protocol::{PilotAction, PilotCommand, PingKind};
    let mut s = dive_at([355.0, 220.0, 3152.0], 0.0);
    s.act(PilotCommand {
        throttle: 1.0,
        actions: vec![PilotAction::Ping {
            kind: PingKind::Sweep,
            aim_deg: None,
        }],
        ..Default::default()
    });
    s.step(4 * HZ);
    let heard = s.observe().heard.expect("hearing in a dive");
    assert!(heard.active.iter().any(|c| c.is_self), "{heard:?}");
    if heard.active.iter().chain(&heard.recent).all(|c| c.is_self) {
        assert!(rows(&s).iter().all(WaterfallRow::is_silent));
    }
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
// ---------------------------------------------------------------------------

/// In a `headless-gpu` dive next to a beacon the display draws beside the
/// scope: its frame and a trace. The frame is written to the test tmp dir
/// for eyeballing.
#[test]
#[ignore = "needs a GPU adapter (PINGER_GPU_TESTS=1)"]
fn gpu_waterfall_draws_in_a_dive() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use bevy::prelude::*;
    use pinger::crt::{CrtLayout, CrtTuning};
    use pinger::hud::HudTuning;
    use pinger::perception::{LatestScreenshot, ScreenshotCapture, WaterfallTuning};
    use pinger::runtime::RuntimeMode;
    use pinger::testing::{headless_app_with, run_until, step_fixed};
    use pinger::vessel::Vessel;
    use pinger::waterfall::waterfall_rect;
    use pinger::{AppState, LaunchOptions};
    use pinger_core::TrenchPos;

    let size = UVec2::new(1600, 900);
    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            dive: true,
            screen_size: Some(size),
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
            eprintln!("gpu_waterfall_draws_in_a_dive: no GPU adapter; skipped");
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
    // Hold the sub 20 m south of the B recorder, heading east, for 20 s.
    for _ in 0..20 * HZ {
        let mut q = app.world_mut().query::<&mut Vessel>();
        let mut v = q.single_mut(app.world_mut()).expect("sub");
        v.state.pos = TrenchPos::new(300.0, 330.0, 3087.0);
        v.state.vel = Vec3::ZERO;
        v.state.heading = std::f32::consts::FRAC_PI_2;
        step_fixed(&mut app, 1);
    }
    assert!(
        app.world()
            .resource::<BearingWaterfall>()
            .rows()
            .any(|r| !r.is_silent()),
        "the beacon is on the record"
    );
    app.world_mut().insert_resource(ScreenshotCapture::Once);
    step_fixed(&mut app, 4);
    let shot = app
        .world()
        .resource::<LatestScreenshot>()
        .0
        .clone()
        .expect("a screenshot");
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("waterfall.png");
    std::fs::write(&path, shot.to_png().expect("png")).expect("write");
    eprintln!("waterfall frame: {}", path.display());

    let crt = CrtLayout::new(
        &CrtTuning::default(),
        size.as_vec2(),
        pinger_core::CellCoord::new(0, 0),
        Vec2::ZERO,
        0.0,
    );
    let rect = waterfall_rect(&WaterfallTuning::default(), &HudTuning::default(), &crt)
        .expect("room at 1600x900");
    // Brightest green in a pixel box.
    let brightest = |x0: f32, x1: f32, y0: f32, y1: f32| {
        let mut best = 0u8;
        for y in y0 as u32..y1 as u32 {
            for x in x0 as u32..x1 as u32 {
                let i = ((y * shot.size.x + x) * 4) as usize;
                best = best.max(shot.rgba[i + 1]);
            }
        }
        best
    };
    // The trace: north is the middle of the record, in its upper part (the
    // last 20 s of 60).
    let mid = rect.center().x;
    let trace = brightest(
        mid - 0.06 * rect.width(),
        mid + 0.06 * rect.width(),
        rect.min.y + 14.0,
        rect.min.y + 0.25 * rect.height(),
    );
    // Open record: the east quarter, same rows.
    let quiet = brightest(
        rect.min.x + 0.80 * rect.width(),
        rect.min.x + 0.95 * rect.width(),
        rect.min.y + 14.0,
        rect.min.y + 0.25 * rect.height(),
    );
    eprintln!("trace {trace}, quiet {quiet}");
    assert!(trace > 100, "the beacon's trace is bright: {trace}");
    assert!(quiet < trace / 2, "the rest of the record is dark: {quiet}");
}

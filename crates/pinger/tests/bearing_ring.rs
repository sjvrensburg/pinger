//! P5-06: the accessibility bearing ring and the heard-bearing smear on the
//! passive sweep, driven headlessly (`headless-cpu`) through `build_app` and
//! `PendingCommands`. World sounds are injected the way `tests/hearing.rs`
//! does it (a test system writing `SoundEmitted` before the sounds in flight
//! record them).
//!
//! Covers: the ring is off by default and a `SetSetting` command (what the
//! `H` key and agents send) turns it on and off; it lights exactly the
//! sectors of the heard non-self cues (nothing before the travel time,
//! nothing masked, nothing for the sub's own sounds); arcs fade; the smear
//! follows heard bearings out to the sweep's masked range; replays reproduce
//! both; and (`gpu_`, needs an adapter) the composite draws them faintly
//! where the data says.

use bevy::prelude::*;
use pinger::acoustics::AcousticsSystems;
use pinger::command::PendingCommands;
use pinger::determinism::{install_replay, recording};
use pinger::emission::SoundEmitted;
use pinger::perception::{AmbientSweep, BearingRing, BearingRingTuning, HearingState, SweepSmear};
use pinger::runtime::RuntimeMode;
use pinger::settings::{BEARING_RING_KEY, Settings};
use pinger::sim::SimTick;
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{PilotCommand, SettingValue, UiCommand};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind, TrenchPos};

/// Sounds to inject: (first tick, last tick, offset from the sub east /
/// north / down, kind, level). Emitted every tick from first to last.
#[derive(Resource, Default)]
struct Inject(Vec<(u64, u64, Vec3, EmissionKind, f32)>);

fn inject(
    tick: Res<SimTick>,
    plan: Res<Inject>,
    subs: Query<&Vessel>,
    mut out: MessageWriter<SoundEmitted>,
) {
    let Ok(sub) = subs.single() else {
        return;
    };
    for &(from, to, off, kind, level) in &plan.0 {
        if !(from..=to).contains(&tick.0) {
            continue;
        }
        let p = sub.state.pos;
        out.write(SoundEmitted(Emission {
            kind,
            pos: TrenchPos::new(p.x + off.x, p.y + off.y, p.z + off.z),
            t: (tick.0 - 1) as f64 / FIXED_TICK_HZ,
            source_level_db: level,
            band: Band::Low,
            duration_s: if kind.is_continuous() {
                (1.0 / FIXED_TICK_HZ) as f32
            } else {
                0.3
            },
            directivity: None,
        }));
    }
}

fn launch_with(mode: RuntimeMode, seed: u64, dive: bool) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode,
        seed,
        dive,
        screen_size: (mode == RuntimeMode::HeadlessGpu).then_some(UVec2::new(1600, 900)),
        ..Default::default()
    });
    // These tests place their own sounds. The buoy's beacon sounds from the
    // start of a dive (Q301) and is heard from the test sector's spawn, so
    // it is switched off here.
    pinger::tuning::apply_tunable_text(
        app.world_mut(),
        "recorders",
        "(buoy_beacon: (level_db: 0.0, band: High, duration_s: 0.3, period_s: 2.5))",
    )
    .expect("recorders override");
    app.init_resource::<Inject>()
        .add_systems(FixedUpdate, inject.before(AcousticsSystems::Record));
    app
}

fn launch(seed: u64, dive: bool) -> App {
    launch_with(RuntimeMode::HeadlessCpu, seed, dive)
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

fn enter(app: &mut App) {
    run_until(app, in_dive, 10).expect("dive entered");
    step_fixed(app, 1);
}

fn dark() -> PilotCommand {
    PilotCommand {
        scrubber: false,
        heater: false,
        thrusters: false,
        ..Default::default()
    }
}

fn set_ring(app: &mut App, on: bool) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::SetSetting {
            key: BEARING_RING_KEY.into(),
            value: SettingValue::Bool(on),
        });
}

/// Emit `kind` at `level` dB `off` from the sub, from `ahead` ticks from now
/// for `ticks` ticks.
fn schedule(app: &mut App, ahead: u64, ticks: u64, off: Vec3, kind: EmissionKind, level: f32) {
    let at = sim_tick(app) + ahead;
    app.world_mut()
        .resource_mut::<Inject>()
        .0
        .push((at, at + ticks - 1, off, kind, level));
}

fn ring(app: &App) -> BearingRing {
    app.world().resource::<BearingRing>().clone()
}

fn lit_sectors(app: &App) -> Vec<u16> {
    ring(app).arcs.iter().map(|a| a.sector).collect()
}

fn tuning(app: &App) -> BearingRingTuning {
    app.world().resource::<Tuned<BearingRingTuning>>().0.clone()
}

/// The sectors of the non-self cues the hydrophone hears right now.
fn heard_sectors(app: &App) -> Vec<u16> {
    let t = tuning(app);
    let mut s: Vec<u16> = app
        .world()
        .resource::<HearingState>()
        .active()
        .filter(|c| !c.is_self)
        .filter_map(|c| c.bearing_deg)
        .map(|b| t.sector_of(b) as u16)
        .collect();
    s.sort_unstable();
    s.dedup();
    s
}

/// 30 m east of the spawn (chamber A's centre, radius 45 m): open water.
const EAST_30: Vec3 = Vec3::new(30.0, 0.0, 0.0);
/// 30 m west.
const WEST_30: Vec3 = Vec3::new(-30.0, 0.0, 0.0);

#[test]
fn the_ring_is_off_by_default_and_a_setting_command_switches_it() {
    let mut app = launch(1, true);
    enter(&mut app);
    assert!(!app.world().resource::<Settings>().bearing_ring);
    schedule(
        &mut app,
        1,
        600,
        EAST_30,
        EmissionKind::ListenerPresence,
        115.0,
    );
    step_fixed(&mut app, 60);
    assert!(!heard_sectors(&app).is_empty(), "the contact is heard");
    let r = ring(&app);
    assert!(!r.on && r.arcs.is_empty(), "off by default: {r:?}");

    set_ring(&mut app, true);
    step_fixed(&mut app, 1);
    assert!(app.world().resource::<Settings>().bearing_ring);
    assert_eq!(lit_sectors(&app), vec![3], "east");
    assert!(ring(&app).on);

    set_ring(&mut app, false);
    step_fixed(&mut app, 1);
    let r = ring(&app);
    assert!(!r.on && r.arcs.is_empty());
}

#[test]
fn the_ring_shows_exactly_the_heard_non_self_cues() {
    let mut app = launch(2, true);
    enter(&mut app);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(dark());
    set_ring(&mut app, true);
    step_fixed(&mut app, 30);
    // The sub's own scrubber etc. are off; its own blow is a self cue.
    assert!(lit_sectors(&app).is_empty(), "nothing heard yet");

    // An audible contact east (continuous, ~85 dB at the hydrophone) and an
    // inaudible one west (~45 dB, under the 68 dB dark threshold).
    schedule(
        &mut app,
        1,
        240,
        EAST_30,
        EmissionKind::ListenerPresence,
        115.0,
    );
    schedule(
        &mut app,
        1,
        240,
        WEST_30,
        EmissionKind::ListenerPresence,
        75.0,
    );
    let travel = (30.0 / 90.0 * FIXED_TICK_HZ).ceil() as u64;
    let fade = (f64::from(tuning(&app).fade_s) * FIXED_TICK_HZ).round() as u64;
    let mut first_lit = None;
    let start = sim_tick(&app);
    // The last front arrives ~20 ticks after it stops, and the cue is held 0.25 s.
    for _ in 0..240 + fade + 80 {
        step_fixed(&mut app, 1);
        let lit = lit_sectors(&app);
        let heard = heard_sectors(&app);
        // Everything heard is lit ...
        for s in &heard {
            assert!(lit.contains(s), "heard sector {s} not lit: {lit:?}");
        }
        // ... and only what was heard: the east contact (its jitter may
        // reach a neighbouring sector edge-on: 90 ± 7.5 stays in sector 3).
        assert!(lit.iter().all(|&s| s == 3), "lit {lit:?}");
        if first_lit.is_none() && !lit.is_empty() {
            first_lit = Some(sim_tick(&app));
        }
    }
    let first = first_lit.expect("the east contact lit its sector");
    assert!(
        first >= start + travel,
        "not before the travel time: {first} vs {}",
        start + travel
    );
    assert!(
        lit_sectors(&app).is_empty(),
        "faded after the contact stopped"
    );
    // No cue from the west, ever.
    assert!(
        app.world()
            .resource::<HearingState>()
            .recent()
            .all(|c| c.bearing_deg.is_none_or(|b| !(225..=315).contains(&b)))
    );
}

#[test]
fn full_throttle_masks_the_contact_off_the_ring_and_shortens_the_smear() {
    let run = |cmd: PilotCommand| {
        let mut app = launch(3, true);
        enter(&mut app);
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .set_pilot(cmd);
        set_ring(&mut app, true);
        step_fixed(&mut app, 30);
        // A 110 dB thud 30 m east: ~80 dB at the hydrophone, heard idling,
        // masked at full throttle (~91 dB needed).
        schedule(&mut app, 1, 1, EAST_30, EmissionKind::Impact, 110.0);
        let mut lit = Vec::new();
        let mut longest = 0.0f32;
        for _ in 0..60 {
            step_fixed(&mut app, 1);
            lit.extend(lit_sectors(&app));
            for s in &app.world().resource::<SweepSmear>().streaks {
                longest = longest.max(s.length_m);
                assert_eq!(
                    s.length_m,
                    app.world().resource::<AmbientSweep>().range_m(),
                    "the smear reaches the sweep's range"
                );
            }
        }
        lit.dedup();
        (lit, longest)
    };
    let (idle, idle_len) = run(PilotCommand::default());
    assert_eq!(idle, vec![3], "heard idling");
    assert_eq!(idle_len, 30.0, "a full-length smear");
    let (loud, loud_len) = run(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    assert!(loud.is_empty(), "masked at full throttle: {loud:?}");
    assert_eq!(loud_len, 0.0, "no smear for a sound nobody heard");
}

#[test]
fn the_smear_follows_heard_bearings_whatever_the_setting() {
    let mut app = launch(4, true);
    enter(&mut app);
    schedule(
        &mut app,
        1,
        120,
        EAST_30,
        EmissionKind::ListenerPresence,
        115.0,
    );
    step_fixed(&mut app, 60);
    let smear = app.world().resource::<SweepSmear>().clone();
    assert!(!smear.streaks.is_empty(), "smeared with the ring off");
    for s in &smear.streaks {
        assert!((75..=105).contains(&s.bearing_deg), "east: {s:?}");
        assert!(s.intensity > 0.0 && s.intensity <= 1.0);
    }
    // Every streak is a bearing a cue was heard on (5° steps).
    assert!(smear.streaks.iter().all(|s| s.bearing_deg % 5 == 0));
    // It fades out after the contact stops.
    let fade = (f64::from(tuning(&app).smear_fade_s) * FIXED_TICK_HZ).round() as u64;
    step_fixed(&mut app, 60 + fade + 80);
    assert!(app.world().resource::<SweepSmear>().streaks.is_empty());
}

#[test]
fn the_cpu_scope_raster_draws_the_smear() {
    use pinger::perception::{ScopeObservation, ScopeTuning};
    use pinger::wave::{PhosphorField, WaveFocus};

    let mut app = launch(5, true);
    enter(&mut app);
    schedule(
        &mut app,
        1,
        120,
        EAST_30,
        EmissionKind::ListenerPresence,
        115.0,
    );
    step_fixed(&mut app, 60);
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
    let smear = w.resource::<SweepSmear>();
    assert!(!smear.streaks.is_empty());
    let drawn = plain
        .clone()
        .with_smear(smear, focus.pos, &tuning(&app), crt.green_gain);
    // One cell per pixel, the sub at the centre: lit pixels east of it,
    // within the sweep's 30 m.
    let size = 440i32;
    let mut lit = 0;
    for (i, &b) in drawn.passive.iter().enumerate() {
        if b == 0 {
            continue;
        }
        lit += 1;
        let (x, y) = (i as i32 % size - size / 2, size / 2 - i as i32 / size);
        assert!((0..=31).contains(&x) && y.abs() <= 6, "lit at ({x}, {y})");
    }
    assert!(lit > 20, "{lit} lit pixels");
    assert_ne!(drawn.raster_rgb(crt), plain.raster_rgb(crt));
}

#[test]
fn ring_and_smear_replay() {
    let scripted = |app: &mut App| {
        enter(app);
        set_ring(app, true);
        schedule(app, 5, 90, EAST_30, EmissionKind::ListenerPresence, 115.0);
        schedule(
            app,
            50,
            1,
            Vec3::new(0.0, -25.0, 0.0),
            EmissionKind::Impact,
            120.0,
        );
        step_fixed(app, 150);
    };
    let mut a = launch(9, true);
    scripted(&mut a);
    let (ring_a, smear_a) = (ring(&a), a.world().resource::<SweepSmear>().clone());
    assert!(!ring_a.arcs.is_empty() && !smear_a.streaks.is_empty());

    // The replay has the same injected sounds (they are not commands) and
    // replays the setting from the command log.
    let rec = recording(a.world());
    let mut replay = launch(9, false);
    let plan = std::mem::take(&mut a.world_mut().resource_mut::<Inject>().0);
    replay.world_mut().resource_mut::<Inject>().0 = plan;
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    assert!(replay.world().resource::<Settings>().bearing_ring);
    assert_eq!(ring(&replay), ring_a);
    assert_eq!(*replay.world().resource::<SweepSmear>(), smear_a);
}

#[test]
fn nothing_outside_a_dive() {
    let mut app = launch(1, false);
    set_ring(&mut app, true);
    step_fixed(&mut app, 30);
    assert!(app.world().resource::<Settings>().bearing_ring);
    assert_eq!(ring(&app), BearingRing::default());
    assert_eq!(*app.world().resource::<SweepSmear>(), SweepSmear::default());
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
// ---------------------------------------------------------------------------

/// One `headless-gpu` 1600 × 900 frame of a still sub with a loud contact
/// 30 m east and a thud 25 m south-west, with the ring `ring` and the smear
/// at `smear` × its default brightness. `None` without an adapter.
fn gpu_frame(ring: bool, smear: f32) -> Option<pinger::perception::ScreenshotObservation> {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use pinger::perception::{LatestScreenshot, ScreenshotCapture};

    let built = catch_unwind(AssertUnwindSafe(|| {
        launch_with(RuntimeMode::HeadlessGpu, 1, true)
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
    app.world_mut()
        .resource_mut::<Tuned<BearingRingTuning>>()
        .smear_brightness *= smear;
    enter(&mut app);
    if ring {
        set_ring(&mut app, true);
    }
    schedule(
        &mut app,
        1,
        900,
        EAST_30,
        EmissionKind::ListenerPresence,
        125.0,
    );
    let sw = Vec3::new(-17.7, -17.7, 0.0);
    for k in 0..6 {
        schedule(&mut app, 30 + 60 * k, 1, sw, EmissionKind::Impact, 112.0);
    }
    step_fixed(&mut app, 420);
    app.world_mut().insert_resource(ScreenshotCapture::Once);
    step_fixed(&mut app, 4);
    app.world().resource::<LatestScreenshot>().0.clone()
}

/// The composite draws the ring as faint arcs at the PPI rim in the heard
/// sectors only (east, and dimmer south-west), and the smear as a faint
/// streak east of the sub within the sweep's range; nothing else changes.
/// The frames are written to the test tmp dir for eyeballing.
#[test]
#[ignore = "needs a GPU adapter (PINGER_GPU_TESTS=1)"]
fn gpu_the_scope_draws_the_ring_and_smear_faintly_where_heard() {
    let Some(on) = gpu_frame(true, 1.0) else {
        eprintln!(
            "gpu_the_scope_draws_the_ring_and_smear_faintly_where_heard: no GPU adapter; skipped"
        );
        return;
    };
    let off = gpu_frame(false, 1.0).expect("adapter");
    let bare = gpu_frame(false, 0.0).expect("adapter");
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (name, shot) in [
        ("bearing-ring-on.png", &on),
        ("bearing-ring-off.png", &off),
        ("bearing-ring-no-smear.png", &bare),
    ] {
        std::fs::write(dir.join(name), shot.to_png().expect("png")).expect("write");
        eprintln!("frame: {}", dir.join(name).display());
    }

    // The PPI centre (the sub) and scale at 1600 x 900 with the shipped crt.ron.
    let crt = pinger::crt::CrtTuning::default();
    // The range the dive starts on (the close view, Q288).
    let crt = crt.for_range(crt.start_close);
    let t = BearingRingTuning::default();
    let centre = Vec2::new(1600.0 * crt.scope_fraction * 0.5, 450.0);
    let ppi_px = crt.ppi_radius * 450.0;
    let ring_px = ppi_px * t.radius;
    let px_per_m = ppi_px / (crt.view_cells * 0.5);
    let compass = |p: Vec2| p.x.atan2(-p.y).to_degrees().rem_euclid(360.0);

    // Ring on vs off: only pixels near the ring radius change, only green
    // rises, and the lit sectors are east (60-120) and south-west (195-255);
    // elsewhere at most the faint track.
    let (mut east, mut sw, mut elsewhere_max, mut max_rise) = (0usize, 0usize, 0u8, 0u8);
    for y in 0..on.size.y {
        for x in 0..on.size.x {
            let a = on.pixel(x, y).expect("in frame");
            let b = off.pixel(x, y).expect("in frame");
            if a == b {
                continue;
            }
            // Screen y grows down: north is -y.
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - centre;
            let r = p.length();
            assert!(
                (r - ring_px).abs() <= 3.0 * t.width_px + 4.0,
                "pixel ({x}, {y}) changed {r:.0} px from the centre (ring at {ring_px:.0})"
            );
            assert!(a[1] >= b[1], "the ring only adds green");
            let rise = a[1] - b[1];
            max_rise = max_rise.max(rise);
            let deg = compass(p);
            if (60.0..=120.0).contains(&deg) {
                east += 1;
            } else if (195.0..=255.0).contains(&deg) {
                sw += 1;
            } else {
                elsewhere_max = elsewhere_max.max(rise);
            }
        }
    }
    assert!(east > 200, "east arc: {east} pixels");
    assert!(sw > 100, "south-west arc: {sw} pixels");
    // sRGB lifts dark values: the track (0.006 persistence) rises by ~20.
    assert!(
        elsewhere_max * 3 < max_rise,
        "only the faint track elsewhere: {elsewhere_max} vs {max_rise}"
    );
    assert!(
        max_rise < 150,
        "subtle phosphor, not a bright HUD: {max_rise}"
    );

    // Smear on vs off (ring off in both): a streak east of the sub, within
    // the sweep's range, faint.
    let reach = 30.0 * px_per_m + 4.0;
    let (mut changed, mut eastward, mut smear_rise) = (0usize, 0usize, 0u8);
    for y in 0..off.size.y {
        for x in 0..off.size.x {
            let a = off.pixel(x, y).expect("in frame");
            let b = bare.pixel(x, y).expect("in frame");
            if a == b {
                continue;
            }
            changed += 1;
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - centre;
            assert!(
                p.length() <= reach,
                "smear pixel ({x}, {y}) beyond the range"
            );
            assert!(a[1] >= b[1], "the smear only adds green");
            smear_rise = smear_rise.max(a[1] - b[1]);
            if p.x > 0.0 {
                eastward += 1;
            }
        }
    }
    assert!(changed > 20, "{changed} smear pixels");
    assert!(
        eastward * 10 >= changed * 6,
        "mostly east: {eastward} of {changed}"
    );
    // Dimmer than a fresh sweep dot (which rises by ~95 on screen).
    assert!(
        smear_rise < 90,
        "faint: green rises by at most {smear_rise}"
    );
}

/// A sound from across the thermocline (the sub at 3040 m, the layer at
/// 3100 m, the source 30 m east and 75 m down) is drawn in the fathometer's
/// cold tint, not green: where the ring and smear change the frame, blue
/// rises above red. The frame is written to the test tmp dir for eyeballing.
#[test]
#[ignore = "needs a GPU adapter (PINGER_GPU_TESTS=1)"]
fn gpu_a_sound_from_across_the_layer_is_drawn_in_the_cold_tint() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use pinger::perception::{LatestScreenshot, ScreenshotCapture};

    let frame = |sound: bool| {
        let mut app = catch_unwind(AssertUnwindSafe(|| {
            launch_with(RuntimeMode::HeadlessGpu, 1, true)
        }))
        .ok()
        .filter(|app| {
            app.world()
                .contains_resource::<bevy::render::renderer::RenderDevice>()
        })?;
        enter(&mut app);
        set_ring(&mut app, true);
        if sound {
            let below = Vec3::new(30.0, 0.0, 75.0);
            schedule(
                &mut app,
                1,
                900,
                below,
                EmissionKind::ListenerPresence,
                170.0,
            );
        }
        step_fixed(&mut app, 420);
        if sound {
            let r = ring(&app);
            assert!(
                !r.arcs.is_empty() && r.arcs.iter().all(|a| a.across),
                "heard across the layer: {r:?}"
            );
        }
        app.world_mut().insert_resource(ScreenshotCapture::Once);
        step_fixed(&mut app, 4);
        app.world().resource::<LatestScreenshot>().0.clone()
    };
    let Some(on) = frame(true) else {
        eprintln!(
            "gpu_a_sound_from_across_the_layer_is_drawn_in_the_cold_tint: no GPU adapter; skipped"
        );
        return;
    };
    let off = frame(false).expect("adapter");
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("bearing-across-layer.png");
    std::fs::write(&path, on.to_png().expect("png")).expect("write");
    eprintln!("frame: {}", path.display());

    // The passive sonar's display beside the scope (Q254) draws the same
    // sound in its own colours: leave its rectangle out (with its labels).
    let waterfall = pinger::waterfall::waterfall_rect(
        &pinger::perception::WaterfallTuning::default(),
        &pinger::hud::HudTuning::default(),
        &pinger::crt::CrtLayout::new(
            &pinger::crt::CrtTuning::default(),
            on.size.as_vec2(),
            pinger_core::CellCoord::new(0, 0),
            Vec2::ZERO,
            0.0,
        ),
    )
    .map(|r| r.inflate(24.0));
    let (mut changed, mut blue) = (0usize, 0usize);
    for y in 0..on.size.y {
        for x in 0..on.size.x {
            if waterfall.is_some_and(|r| r.contains(Vec2::new(x as f32, y as f32))) {
                continue;
            }
            let a = on.pixel(x, y).expect("in frame");
            let b = off.pixel(x, y).expect("in frame");
            if a[2] > b[2].saturating_add(20) {
                changed += 1;
                if a[2] > a[0] && a[2] > a[1] {
                    blue += 1;
                }
            }
        }
    }
    assert!(changed > 200, "the mark is drawn: {changed} pixels");
    assert!(
        blue * 10 > changed * 8,
        "and it is blue: {blue} of {changed}"
    );
}

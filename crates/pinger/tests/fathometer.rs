//! P2-11: the fathometer, driven headlessly (`headless-cpu`) through
//! `build_app` and `PendingCommands`: the panic ascent under the shelf, echo
//! blips of own pings at `2·d / c`, the trace in the test sector, and
//! determinism. No renderer is involved.

use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::perception::{EchoSurface, Fathometer, FathometerState};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger::{AppState, LaunchOptions};
use pinger_acoustics::timing::WaveTiming;
use pinger_agent_protocol::{PilotAction, PilotCommand, PingKind, TrimSetting};
use pinger_core::TrenchPos;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_trench::{column, shared_test_sector};
use pinger_vessel::{MotionTuning, ResourceTuning};

fn launch(dive: bool) -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive,
        ..Default::default()
    })
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

/// Step until the dive is entered and the sub has had one tick.
fn enter(app: &mut App) {
    run_until(app, in_dive, 10).expect("dive entered");
    step_fixed(app, 1);
}

fn sub(app: &mut App) -> Vessel {
    let mut q = app.world_mut().query::<&Vessel>();
    q.single(app.world()).expect("one sub").clone()
}

fn state(app: &App) -> FathometerState {
    app.world()
        .get_resource::<Fathometer>()
        .expect("fathometer in a dive")
        .state()
        .clone()
}

fn pending(app: &mut App) -> Mut<'_, PendingCommands> {
    app.world_mut().resource_mut::<PendingCommands>()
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

fn now(app: &App) -> f64 {
    sim_tick(app) as f64 / FIXED_TICK_HZ
}

#[test]
fn panic_ascent_under_the_shelf_warns_before_contact() {
    let sector = shared_test_sector();
    let mut app = launch(true);
    enter(&mut app);
    place(&mut app, sector.under_shelf);
    step_fixed(&mut app, 6);
    let start = state(&app);
    let shelf = start
        .latest()
        .and_then(|s| s.ceiling_m)
        .expect("the shelf is in the trace");
    // The shelf's underside, 12 m above the sub.
    let true_ceiling = column(&sector.volume, sector.under_shelf.cell())
        .ceiling_depth(sector.under_shelf.z)
        .expect("shelf above");
    assert!(
        (shelf - true_ceiling).abs() < 0.5,
        "{shelf} vs {true_ceiling}"
    );
    assert!((sector.under_shelf.z - shelf - 12.0).abs() < 1.0, "{shelf}");
    assert!(!start.ceiling_warning, "at rest: no warning");
    let trace_seen_s = now(&app);

    // Panic: positive trim and a blow, held.
    pending(&mut app).set_pilot(PilotCommand {
        trim: TrimSetting::Positive,
        actions: vec![PilotAction::Blow],
        ..Default::default()
    });
    let mut warned_s = None;
    let mut max_rise = 0.0f32;
    let contact_s = loop {
        step_fixed(&mut app, 1);
        let v = sub(&mut app);
        let s = state(&app);
        max_rise = max_rise.max(-v.state.vel.z);
        if s.ceiling_warning && warned_s.is_none() {
            warned_s = Some(now(&app));
            // The trace still shows the shelf above the caret.
            let c = s.latest().and_then(|l| l.ceiling_m).expect("ceiling");
            assert!((c - shelf).abs() < 0.5);
        }
        if v.state.in_contact || v.last_events.impact.is_some() {
            break now(&app);
        }
        assert!(now(&app) - trace_seen_s < 60.0, "never reached the shelf");
    };
    let warned_s = warned_s.expect("the ceiling warning fired");
    let warning_lead = contact_s - warned_s;
    let trace_lead = contact_s - trace_seen_s;
    println!(
        "panic ascent: max rise {max_rise:.2} m/s, trace lead {trace_lead:.2} s, \
         warning lead {warning_lead:.2} s"
    );
    assert!(max_rise > 1.0, "a real panic ascent: {max_rise} m/s");
    assert!(trace_lead >= 2.0, "trace lead {trace_lead} s");
    assert!(warning_lead >= 2.0, "warning lead {warning_lead} s");
}

/// Ping on the next tick; returns the tick the ping goes out on.
fn ping(app: &mut App) -> u64 {
    pending(app).push_action(PilotAction::Ping {
        kind: PingKind::Tick,
        aim_deg: None,
    });
    step_fixed(app, 1);
    sim_tick(app)
}

/// Ping at the spawn point at sound speed `c`; returns (ping start, depth of
/// the sub, ceiling blip, floor blip) as heard.
fn ping_and_listen(c: f32) -> (f64, f32, (f32, f64), (f32, f64)) {
    let mut app = launch(true);
    enter(&mut app);
    app.world_mut()
        .resource_mut::<Tuned<WaveTiming>>()
        .sound_speed_mps = c;
    let z = sub(&mut app).state.pos.z;
    let tick = ping(&mut app);
    let ping_t = (tick - 1) as f64 / FIXED_TICK_HZ;
    let heard = |app: &App, surface| {
        state(app)
            .blips
            .iter()
            .find(|b| b.surface == surface)
            .map(|b| (b.depth_m, b.heard_t_s))
    };
    let mut ceiling = None;
    let mut floor = None;
    for _ in 0..600 {
        ceiling = ceiling.or(heard(&app, EchoSurface::Ceiling));
        floor = floor.or(heard(&app, EchoSurface::Floor));
        if ceiling.is_some() && floor.is_some() {
            break;
        }
        step_fixed(&mut app, 1);
    }
    for b in &state(&app).blips {
        assert_eq!(b.ping_t_s, ping_t);
    }
    (
        ping_t,
        z,
        ceiling.expect("ceiling return"),
        floor.expect("floor return"),
    )
}

#[test]
fn own_ping_returns_after_two_d_over_c_at_the_tuned_speed() {
    // Chamber A: open 3020–3060 m, the sub at 3040 m (rounded walls).
    let mut delays = Vec::new();
    for c in [90.0, 60.0] {
        let (ping_t, z, (cd, ct), (fd, ft)) = ping_and_listen(c);
        assert!(cd < z && fd > z, "{cd} < {z} < {fd}");
        let want_c = 2.0 * f64::from(z - cd) / f64::from(c);
        let want_f = 2.0 * f64::from(fd - z) / f64::from(c);
        assert!((ct - ping_t - want_c).abs() < 0.02, "c {c}: ceiling {ct}");
        assert!((ft - ping_t - want_f).abs() < 0.02, "c {c}: floor {ft}");
        delays.push(ct - ping_t);
    }
    // Slower sound, later echoes: 1.5x at 60 vs 90 m/s.
    assert!((delays[1] / delays[0] - 1.5).abs() < 0.02, "{delays:?}");
}

#[test]
fn headless_dive_fathometer_follows_the_sub() {
    let mut app = launch(false);
    step_fixed(&mut app, 3);
    assert!(app.world().get_resource::<Fathometer>().is_none(), "title");
    pending(&mut app).push_ui(pinger_agent_protocol::UiCommand::Select {
        id: pinger::vessel::DIVE_SELECT_ID.into(),
    });
    enter(&mut app);
    // Sink for 3 s: the caret and v_z follow, the trace fills at 10 Hz.
    pending(&mut app).set_pilot(PilotCommand {
        actions: vec![PilotAction::Flood],
        ..Default::default()
    });
    step_fixed(&mut app, 180);
    let v = sub(&mut app);
    let s = state(&app);
    assert_eq!(s.depth_m, v.state.pos.z);
    assert_eq!(s.v_z_mps, v.state.vel.z);
    assert!(s.v_z_mps > 0.0, "sinking");
    assert!((30..=32).contains(&s.trace.len()), "{}", s.trace.len());
    assert_eq!(s.crush_depth_m, ResourceTuning::default().depth_rating_m);
    assert!(s.range.contains(s.depth_m));
    assert!((s.range.bottom_m - s.range.top_m - 100.0).abs() < 1e-3);
    // Chamber A has a ceiling and a floor; the trace reports both.
    let l = s.latest().expect("sample");
    assert!(l.ceiling_m.is_some() && l.floor_m.is_some(), "{l:?}");
    // Leaving the dive removes it.
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(AppState::Title);
    step_fixed(&mut app, 2);
    assert!(app.world().get_resource::<Fathometer>().is_none());
}

#[test]
fn thermocline_band_shows_near_it() {
    let sector = shared_test_sector();
    let mut app = launch(true);
    enter(&mut app);
    // At the spawn (3040 m) the 3100 m thermocline is off the ±50 m scale.
    assert!(state(&app).thermoclines_m.is_empty());
    place(&mut app, sector.under_shelf);
    step_fixed(&mut app, 1);
    assert_eq!(
        state(&app).thermoclines_m,
        [sector.thermocline.depth_m],
        "3080 m: the band at 3100 m is on the scale"
    );
}

#[test]
fn water_layer_tint_and_edge_markers_follow_the_sub() {
    let sector = shared_test_sector();
    let layer = sector.thermocline.depth_m;
    let mut app = launch(true);
    enter(&mut app);
    // At the spawn (3040 m): the warm layer; the band is below the strip,
    // marked on its bottom edge.
    let s = state(&app);
    assert_eq!(
        (s.water_layer, s.layer_above_m, s.layer_below_m),
        (0, None, Some(layer))
    );
    // In C, under the layer: the cold layer, the band on the strip itself.
    place(&mut app, sector.chambers[2].centre);
    step_fixed(&mut app, 1);
    let s = state(&app);
    assert_eq!(
        (s.water_layer, s.layer_above_m, s.layer_below_m),
        (1, None, None)
    );
    assert_eq!(s.thermoclines_m, [layer]);
    // Deep in D: still cold, the band now above the strip's top edge.
    place(&mut app, sector.chambers[3].centre);
    step_fixed(&mut app, 1);
    let s = state(&app);
    assert!(!s.range.contains(layer), "{:?}", s.range);
    assert_eq!(
        (s.water_layer, s.layer_above_m, s.layer_below_m),
        (1, Some(layer), None)
    );
    // The same reaches an agent.
    let frame = pinger::agent::observe::fathometer_frame(&s, false);
    assert_eq!(
        (frame.water_layer, frame.layer_above_m, frame.layer_below_m),
        (1, Some(layer), None)
    );
}

/// A dive with pings and vertical motion.
fn scripted(app: &mut App) {
    enter(app);
    pending(app).set_pilot(PilotCommand {
        throttle: 0.5,
        actions: vec![
            PilotAction::Flood,
            PilotAction::Ping {
                kind: PingKind::Sweep,
                aim_deg: None,
            },
        ],
        ..Default::default()
    });
    step_fixed(app, 90);
    pending(app).set_pilot(PilotCommand {
        trim: TrimSetting::Positive,
        actions: vec![PilotAction::Ping {
            kind: PingKind::Tick,
            aim_deg: None,
        }],
        ..Default::default()
    });
    step_fixed(app, 90);
}

#[test]
fn fathometer_is_deterministic_and_replays() {
    let mut a = launch(true);
    scripted(&mut a);
    let mut b = launch(true);
    scripted(&mut b);
    let sa = state(&a);
    assert!(!sa.blips.is_empty() || !sa.trace.is_empty());
    assert_eq!(sa, state(&b));
    let ca = a.world().resource::<WorldChecksum>().history().to_vec();
    assert_eq!(ca, b.world().resource::<WorldChecksum>().history().to_vec());

    // A replay of the recording reproduces the observation.
    let rec = recording(a.world());
    let mut replay = launch(false);
    let ticks = install_replay(&mut replay, &rec).expect("install");
    step_fixed(&mut replay, ticks);
    assert_eq!(
        rec.first_divergence(replay.world().resource::<WorldChecksum>().history()),
        None
    );
    assert_eq!(state(&replay), sa);
}

#[test]
fn fathometer_is_in_the_checksum() {
    // A different sample rate changes only the fathometer (and the tunables
    // text, which this bypasses by editing the resource).
    let run = |hz: f32| {
        let mut app = launch(true);
        enter(&mut app);
        app.world_mut()
            .resource_mut::<Tuned<pinger::perception::FathometerTuning>>()
            .sample_hz = hz;
        let now = sim_tick(&app);
        step_fixed(&mut app, 120 - now);
        app.world()
            .resource::<WorldChecksum>()
            .history()
            .last()
            .expect("checkpoint")
            .checksum
    };
    assert_eq!(run(10.0), run(10.0));
    assert_ne!(run(10.0), run(5.0));
}

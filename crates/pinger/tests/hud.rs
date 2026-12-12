//! P2-12: the cockpit gauges as data ([`HudState`]), driven headlessly
//! (`headless-cpu`) through `build_app` and `PendingCommands` only.
//!
//! Every value follows the vessel live, and warnings light on the tick the
//! P2-06 alarm fires, with its severity.

use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::perception::hud::{HudImpact, PumpActivity, SwitchLamp, WarningKind};
use pinger::perception::{HudState, ImpactSeverity, ImpactSide, PerceptionSystems};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::vessel::{ResourceAlarm, Vessel};
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{PilotAction, PilotCommand, TrimSetting};
use pinger_vessel::{ResourceKind, ResourceTuning, Severity};

/// The alarms fired on the latest tick, as the HUD system saw them.
#[derive(Resource, Default)]
struct LastAlarms(Vec<ResourceAlarm>);

fn collect_alarms(mut alarms: MessageReader<ResourceAlarm>, mut last: ResMut<LastAlarms>) {
    last.0 = alarms.read().copied().collect();
}

/// A dive in `headless-cpu` with the tunables in `tunables` (if any), on the
/// first tick with the sub.
fn dive(tunables: Option<std::path::PathBuf>) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive: true,
        tunables,
        ..Default::default()
    });
    app.init_resource::<LastAlarms>()
        .add_systems(FixedUpdate, collect_alarms.after(PerceptionSystems::Hud));
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 1);
    app
}

fn hud(app: &App) -> HudState {
    app.world().resource::<HudState>().clone()
}

fn sub(app: &mut App) -> Vessel {
    let mut q = app.world_mut().query::<&Vessel>();
    q.single(app.world()).expect("one sub").clone()
}

fn set(app: &mut App, cmd: PilotCommand) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(cmd);
}

/// A tunables directory where the cabin air goes bad in seconds, not minutes.
fn fast_co2_dir() -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hud-fast-co2");
    std::fs::create_dir_all(&dir).expect("mkdir");
    // +30 %/min = 0.5 %/s with the scrubber off: warning (2 %) after 3 s,
    // critical (3.5 %) after 6 s; the scrubber clears 1 %/s net.
    std::fs::write(
        dir.join("resources.ron"),
        "(co2_production_pct_per_min: 30.0, scrubber_removal_pct_per_min: 90.0)",
    )
    .expect("write");
    dir
}

#[test]
fn scrubber_off_lights_the_co2_warning_then_critical_on_the_alarm_ticks() {
    let mut app = dive(Some(fast_co2_dir()));
    let start = hud(&app);
    assert!(start.warnings.is_empty(), "{start:?}");
    assert_eq!(start.systems.scrubber, SwitchLamp::On);
    assert!((start.co2_pct - 0.5).abs() < 1e-6);

    set(
        &mut app,
        PilotCommand {
            scrubber: false,
            ..Default::default()
        },
    );
    let co2_alarm = |app: &App| {
        app.world()
            .resource::<LastAlarms>()
            .0
            .iter()
            .filter(|a| a.kind == ResourceKind::Co2)
            .map(|a| a.severity)
            .max()
    };
    let mut seen = Vec::new();
    let mut last_co2 = start.co2_pct;
    for _ in 0..600 {
        step_fixed(&mut app, 1);
        let h = hud(&app);
        assert_eq!(h.systems.scrubber, SwitchLamp::Off);
        assert!(
            h.co2_pct >= last_co2,
            "CO2 only rises with the scrubber off"
        );
        last_co2 = h.co2_pct;
        let shown = h.warning(WarningKind::Co2);
        // The warning lights on exactly the tick the alarm fires.
        if let Some(fired) = co2_alarm(&app) {
            assert_eq!(shown, Some(fired), "{h:?}");
            seen.push((fired, h.co2_pct));
        }
        if seen.is_empty() {
            assert_eq!(shown, None, "no warning before the alarm: {h:?}");
        }
        if shown == Some(Severity::Critical) {
            break;
        }
    }
    let tuning = ResourceTuning::default();
    assert_eq!(seen.len(), 2, "warning, then critical: {seen:?}");
    assert_eq!(seen[0].0, Severity::Warning);
    assert!(seen[0].1 >= tuning.co2_alarms.warning - 0.05, "{seen:?}");
    assert_eq!(seen[1].0, Severity::Critical);
    assert!(seen[1].1 >= tuning.co2_alarms.critical - 0.05, "{seen:?}");
    // Every lit warning is CO2's.
    assert!(
        hud(&app)
            .warnings
            .iter()
            .all(|w| w.kind == WarningKind::Co2)
    );

    // Scrubber back on: the air clears and the warning goes out.
    set(&mut app, PilotCommand::default());
    let cleared = run_until(
        &mut app,
        |w| w.resource::<HudState>().warnings.is_empty(),
        600,
    );
    assert!(cleared.is_some(), "{:?}", hud(&app));
    assert_eq!(hud(&app).systems.scrubber, SwitchLamp::On);
}

#[test]
fn a_ram_drops_the_hull_gauge_and_lights_the_impact_lamp() {
    let mut app = dive(None);
    set(
        &mut app,
        PilotCommand {
            throttle: 1.0,
            ..Default::default()
        },
    );
    let mut fastest = 0.0_f32;
    let mut hit = None;
    for _ in 0..1500 {
        step_fixed(&mut app, 1);
        let h = hud(&app);
        assert_eq!(h.heading_deg, 0, "straight north");
        if h.impact.is_some() {
            hit = Some(h);
            break;
        }
        fastest = fastest.max(h.speed_mps);
        assert_eq!(h.throttle_pct, 100);
        assert_eq!(h.hull_pct, 100.0);
    }
    let hit = hit.expect("rammed the north wall");
    assert!(fastest >= 2.8, "the speed log showed {fastest} m/s");
    assert_eq!(
        hit.impact,
        Some(HudImpact {
            side: ImpactSide::Bow,
            severity: ImpactSeverity::Damaging
        })
    );
    let hull = sub(&mut app).resources.hull_pct as f32;
    assert_eq!(hit.hull_pct, hull.round());
    assert!((80.0..=90.0).contains(&hit.hull_pct), "{}", hit.hull_pct);

    // The lamp goes out a few seconds after the last hit (throttle off).
    set(&mut app, PilotCommand::default());
    let out = run_until(&mut app, |w| w.resource::<HudState>().impact.is_none(), 600);
    assert!(out.is_some());
}

#[test]
fn trim_flood_and_yaw_move_the_gauges_live_and_deterministically() {
    let run = || {
        let mut app = dive(None);
        let mut trace = Vec::new();
        let z0 = hud(&app).depth_m;
        // Negative trim runs the pumps; a flood makes it heavier still; yaw
        // turns the compass; silent running caps the throttle.
        set(
            &mut app,
            PilotCommand {
                trim: TrimSetting::Negative,
                yaw: 1.0,
                throttle: 1.0,
                silent_running: true,
                heater: false,
                ..Default::default()
            },
        );
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .push_action(PilotAction::Flood);
        let mut pumped = false;
        for _ in 0..600 {
            step_fixed(&mut app, 1);
            let h = hud(&app);
            let v = sub(&mut app);
            // Every gauge is the vessel's value at gauge precision.
            assert!((h.depth_m - v.state.pos.z).abs() <= 0.05 + 1e-3);
            let deg = (v.state.heading_deg().round() as i32).rem_euclid(360);
            assert_eq!(i32::from(h.heading_deg), deg);
            assert_eq!(h.throttle_pct, (v.state.throttle * 100.0).round() as i16);
            pumped |= h.pumps == PumpActivity::Filling;
            trace.push(serde_json::to_string(&h).expect("json"));
        }
        let h = hud(&app);
        assert!(pumped, "the pumps ran to trim down");
        assert!(h.depth_m > z0 + 1.0, "sank: {z0} → {}", h.depth_m);
        assert_ne!(h.heading_deg, 0, "turned");
        assert!(h.silent_running);
        assert!(
            h.throttle_pct > 0 && h.throttle_pct < 100,
            "{}",
            h.throttle_pct
        );
        assert_eq!(h.systems.heater, SwitchLamp::Off);
        assert_eq!(h.systems.thrusters, SwitchLamp::On);
        trace
    };
    let a = run();
    let b = run();
    assert_eq!(a, b, "the same commands give the same gauges");
}

//! P2-17: the sonar capacitor, driven headlessly (`headless-cpu`) through
//! `build_app` and `PendingCommands` only: refusals (no emission, no wave
//! ping, a dry click, a fair refusal entry), the jittered refire time per
//! seed, the gauge and its lamps in `HudState`, a flat battery, the
//! checksum and `.pingrec` replays.

use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::emission::SoundEmitted;
use pinger::perception::hud::{SonarGauge, SonarReady};
use pinger::perception::{HudState, PerceptionSystems, PingRefused, SonarObservation};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::vessel::{DryClick, Vessel};
use pinger::wave::PendingEmissions;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{PilotAction, PingKind, PingRec};
use pinger_core::EmissionKind;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_vessel::SonarTuning;
use proptest::prelude::*;

/// The sounds and dry clicks of the latest tick.
#[derive(Resource, Default)]
struct Latest {
    pings: Vec<pinger_core::PingKind>,
    clicks: Vec<DryClick>,
}

fn listen(
    mut sounds: MessageReader<SoundEmitted>,
    mut clicks: MessageReader<DryClick>,
    mut latest: ResMut<Latest>,
) {
    latest.pings = sounds
        .read()
        .filter_map(|s| match s.0.kind {
            EmissionKind::Ping(k) => Some(k),
            _ => None,
        })
        .collect();
    latest.clicks = clicks.read().copied().collect();
}

fn launch(seed: u64, dive: bool) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive,
        seed,
        ..Default::default()
    });
    app.init_resource::<Latest>()
        .add_systems(FixedUpdate, listen.after(PerceptionSystems::Hud));
    app
}

/// A dive with run seed `seed`, on the first tick with the sub.
fn dive(seed: u64) -> App {
    let mut app = launch(seed, true);
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 1);
    app
}

/// [`dive`] with a Sweep that takes the whole charge (the Pulse did, until
/// Q258 dropped it): one ping empties the capacitor.
fn whole_charge_dive(seed: u64) -> App {
    let mut app = dive(seed);
    pinger::tuning::apply_tunable_text(app.world_mut(), "sonar", "(sweep_cost: 1.0)")
        .expect("sonar override");
    app
}

fn ping(app: &mut App, kind: PingKind) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind,
            aim_deg: None,
        });
}

fn gauge(app: &App) -> SonarGauge {
    app.world()
        .resource::<HudState>()
        .sonar
        .expect("a dive has a sonar gauge")
}

fn sub(app: &mut App) -> Vessel {
    let mut q = app.world_mut().query::<&Vessel>();
    q.single(app.world()).expect("one sub").clone()
}

fn fired(app: &App) -> u64 {
    app.world().resource::<PendingEmissions>().fired
}

fn latest(app: &App) -> &Latest {
    app.world().resource::<Latest>()
}

const FULL: SonarGauge = SonarGauge {
    segments: 5,
    lit: 5,
    ready: SonarReady {
        tick: true,
        sweep: true,
    },
};

#[test]
fn a_ping_without_charge_is_refused_with_a_dry_click() {
    let mut app = whole_charge_dive(1);
    assert_eq!(gauge(&app), FULL, "a dive starts with a full capacitor");

    // A whole-charge Sweep empties it.
    ping(&mut app, PingKind::Sweep);
    step_fixed(&mut app, 1);
    assert_eq!(latest(&app).pings, vec![pinger_core::PingKind::Sweep]);
    assert!(latest(&app).clicks.is_empty());
    assert_eq!(fired(&app), 1);
    let empty = gauge(&app);
    assert_eq!(empty.lit, 0);
    assert_eq!(empty.ready, SonarReady::default());

    // A Tick right after: refused. No emission, no wave ping, a dry click and
    // a fair refusal entry.
    ping(&mut app, PingKind::Tick);
    step_fixed(&mut app, 1);
    let now = sim_tick(&app);
    assert!(latest(&app).pings.is_empty());
    assert_eq!(fired(&app), 1, "a refused ping never reaches the wave");
    assert_eq!(
        latest(&app).clicks,
        vec![DryClick {
            tick: now,
            kind: pinger_core::PingKind::Tick
        }]
    );
    let obs = *app.world().resource::<SonarObservation>();
    assert_eq!(obs.refused_count, 1);
    assert_eq!(
        obs.last_refused,
        Some(PingRefused {
            tick: now,
            kind: PingKind::Tick
        })
    );
    // The refusal changed nothing in the capacitor beyond the recharge.
    assert!(sub(&mut app).sonar.charge < 0.15);
}

/// Ticks from a whole-charge Sweep until a held one (one command per tick)
/// fires again, under run seed `seed`.
fn refire_ticks(seed: u64) -> u64 {
    let mut app = whole_charge_dive(seed);
    ping(&mut app, PingKind::Sweep);
    step_fixed(&mut app, 1);
    assert_eq!(fired(&app), 1);
    let start = sim_tick(&app);
    let mut lamp_seen_at = None;
    for _ in 0..(20.0 * FIXED_TICK_HZ) as u32 {
        ping(&mut app, PingKind::Sweep);
        step_fixed(&mut app, 1);
        if fired(&app) == 2 {
            // The lamp lights at the earliest with the ping (never before).
            assert!(
                lamp_seen_at.is_none(),
                "lamp lit before the Sweep could fire"
            );
            return sim_tick(&app) - start;
        }
        assert_eq!(latest(&app).clicks.len(), 1, "a held Sweep clicks dry");
        if gauge(&app).ready.sweep {
            lamp_seen_at = Some(sim_tick(&app));
        }
    }
    panic!("the Sweep never came back (seed {seed})");
}

#[test]
fn a_held_whole_charge_ping_refires_after_a_jittered_wait_per_seed() {
    let full_s = f64::from(SonarTuning::default().full_charge_s);
    let seeds = [1u64, 2, 3, 42, 1234];
    let ticks: Vec<u64> = seeds.iter().map(|s| refire_ticks(*s)).collect();
    let secs: Vec<f64> = ticks.iter().map(|t| *t as f64 / FIXED_TICK_HZ).collect();
    eprintln!("refire by seed {seeds:?}: {secs:?} s");
    for s in &secs {
        assert!(
            (0.8 * full_s..=1.2 * full_s).contains(s),
            "{s} s outside 0.8..1.2 × {full_s} s"
        );
    }
    let distinct: std::collections::BTreeSet<_> = ticks.iter().collect();
    assert!(
        distinct.len() >= 4,
        "jitter differs across seeds: {ticks:?}"
    );
    // Same seed, same commands: same wait.
    assert_eq!(refire_ticks(42), ticks[3]);
}

#[test]
fn a_tick_is_back_after_about_its_share_of_a_full_charge() {
    let mut app = dive(5);
    // Six Ticks from full leave 0.1: the seventh is refused.
    for _ in 0..6 {
        ping(&mut app, PingKind::Tick);
        step_fixed(&mut app, 1);
        assert!(latest(&app).clicks.is_empty());
    }
    ping(&mut app, PingKind::Tick);
    step_fixed(&mut app, 1);
    assert_eq!(latest(&app).clicks.len(), 1);
    // Held: the next Tick comes within 0.15 × 1.2 × full.
    let start = sim_tick(&app);
    let before = fired(&app);
    let full_s = f64::from(SonarTuning::default().full_charge_s);
    loop {
        ping(&mut app, PingKind::Tick);
        step_fixed(&mut app, 1);
        if fired(&app) > before {
            break;
        }
        assert!(
            ((sim_tick(&app) - start) as f64) < 0.15 * 1.2 * full_s * FIXED_TICK_HZ,
            "no Tick after {} ticks",
            sim_tick(&app) - start
        );
    }
}

#[test]
fn a_flat_battery_stops_charging() {
    let mut app = whole_charge_dive(3);
    // Since P6-01 a dead battery ends the dive; switch that failure off so
    // the sub stays in the dive with a flat battery.
    pinger::tuning::apply_tunable_text(
        app.world_mut(),
        "resources",
        "(battery_alarms: (warning: 25.0, critical: 10.0, failure: None, hysteresis: 2.0))",
    )
    .expect("resources override");
    ping(&mut app, PingKind::Sweep);
    step_fixed(&mut app, 1);
    {
        let mut q = app.world_mut().query::<&mut Vessel>();
        let mut v = q.single_mut(app.world_mut()).expect("sub");
        v.resources.battery_wh = 0.0;
    }
    step_fixed(&mut app, (12.0 * FIXED_TICK_HZ) as u64);
    let v = sub(&mut app);
    assert_eq!(v.sonar.charge, 0.0);
    assert_eq!(gauge(&app).lit, 0);
    ping(&mut app, PingKind::Tick);
    step_fixed(&mut app, 1);
    assert_eq!(latest(&app).clicks.len(), 1, "still refused");
    assert_eq!(fired(&app), 1);
}

#[test]
fn the_capacitor_is_in_the_checksum() {
    let run = |drain: bool| {
        let mut app = dive(9);
        let now = sim_tick(&app);
        step_fixed(&mut app, 60 - now);
        if drain {
            let mut q = app.world_mut().query::<&mut Vessel>();
            q.single_mut(app.world_mut()).expect("sub").sonar.charge = 0.5;
        }
        step_fixed(&mut app, 60);
        app.world().resource::<WorldChecksum>().history().to_vec()
    };
    let (a, b) = (run(false), run(true));
    assert_eq!(a.len(), b.len());
    assert!(a.iter().zip(&b).any(|(x, y)| x.checksum != y.checksum));
    assert_eq!(a.first(), b.first());
}

/// A held Sweep and some Ticks, recorded under seed 77, replays bit for bit
/// (fire ticks, refusals, checksums) from a `.pingrec`.
#[test]
fn a_recorded_capacitor_run_replays() {
    const SEED: u64 = 77;
    let mut original = dive(SEED);
    let mut fire_ticks = Vec::new();
    let mut last = fired(&original);
    for i in 0..(25.0 * FIXED_TICK_HZ) as u32 {
        ping(
            &mut original,
            if i % 7 == 0 {
                PingKind::Tick
            } else {
                PingKind::Sweep
            },
        );
        step_fixed(&mut original, 1);
        if fired(&original) != last {
            last = fired(&original);
            fire_ticks.push(sim_tick(&original));
        }
    }
    assert!(fire_ticks.len() >= 3, "{fire_ticks:?}");
    let refused = original
        .world()
        .resource::<SonarObservation>()
        .refused_count;
    assert!(refused > 100);
    let rec = recording(original.world());
    assert_eq!(rec.header.seed, SEED);
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sonar.pingrec");
    rec.save(&path).expect("save");
    let rec = PingRec::load(&path).expect("load");

    let mut replay = launch(rec.header.seed, false);
    let ticks = install_replay(&mut replay, &rec).expect("install");
    let mut replay_fires = Vec::new();
    let mut last = 0;
    for _ in 0..ticks {
        step_fixed(&mut replay, 1);
        if fired(&replay) != last {
            last = fired(&replay);
            replay_fires.push(sim_tick(&replay));
        }
    }
    let got = replay
        .world()
        .resource::<WorldChecksum>()
        .history()
        .to_vec();
    assert_eq!(rec.first_divergence(&got), None);
    assert_eq!(replay_fires, fire_ticks);
    assert_eq!(sub(&mut replay).sonar, sub(&mut original).sonar);
    assert_eq!(
        replay.world().resource::<SonarObservation>().refused_count,
        refused
    );
}

/// Random command sequences through the app: whenever a ready lamp is lit
/// on the HUD, a ping of that kind on the next tick fires.
fn random_script() -> impl Strategy<Value = (u64, Vec<Option<u8>>)> {
    (
        any::<u64>(),
        prop::collection::vec(
            prop_oneof![
                3 => Just(None),
                1 => (0u8..2).prop_map(Some),
            ],
            200..600,
        ),
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4))]

    #[test]
    fn hud_lamps_are_never_early((seed, script) in random_script()) {
        let mut app = dive(seed);
        for (i, kind) in script.into_iter().enumerate() {
            let lamps = gauge(&app).ready;
            if let Some(k) = kind {
                let kind = [PingKind::Tick, PingKind::Sweep][usize::from(k)];
                ping(&mut app, kind);
                step_fixed(&mut app, 1);
                let lit = match kind {
                    PingKind::Tick => lamps.tick,
                    PingKind::Sweep => lamps.sweep,
                };
                if lit {
                    prop_assert!(latest(&app).clicks.is_empty(), "lamp lit, refused at step {}", i);
                }
            } else {
                step_fixed(&mut app, 1);
            }
        }
    }
}

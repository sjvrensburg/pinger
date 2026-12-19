//! P2-13: hull impacts in the game, driven headlessly (`headless-cpu`)
//! through `build_app` and `PendingCommands` only.
//!
//! The sub spawns at the centre of the P2-04 test sector's chamber A (radius
//! 45 m), facing north, and drives straight at the chamber's north wall
//! (head-on: the worst case for each speed). At crawl speed (silent running)
//! the hits are scrapes: very little hull damage. At full throttle it rams the
//! wall at the 3 m/s top speed, which costs ~17.5 % of the hull.

use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::determinism::WorldChecksum;
use pinger::emission::SoundEmitted;
use pinger::perception::{ImpactObservation, ImpactSeverity, ImpactSide};
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::vessel::{HullImpact, Vessel, VesselSystems};
use pinger::wave::WaveSystems;
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::PilotCommand;
use pinger_core::{Emission, EmissionKind};
use pinger_vessel::{MotionTuning, ResourceTuning};

/// Every hull impact and every impact thud of the run.
#[derive(Resource, Default)]
struct Log {
    impacts: Vec<HullImpact>,
    thuds: Vec<(u64, Emission)>,
}

fn listen(
    tick: Res<pinger::SimTick>,
    mut impacts: MessageReader<HullImpact>,
    mut sounds: MessageReader<SoundEmitted>,
    mut log: ResMut<Log>,
) {
    log.impacts.extend(impacts.read().copied());
    log.thuds.extend(
        sounds
            .read()
            .filter(|s| s.kind == EmissionKind::Impact)
            .map(|s| (tick.0, s.0)),
    );
}

/// What one drive at the north wall did.
struct Run {
    impacts: Vec<HullImpact>,
    thuds: Vec<(u64, Emission)>,
    hull_pct: f64,
    /// Fastest forward speed reached before the first impact, m/s.
    top_speed: f32,
    /// The perception right after the first impact, and at the end.
    first_obs: ImpactObservation,
    obs: ImpactObservation,
    checksums: Vec<u64>,
}

/// Enter a dive, hold `cmd` until the first impact (at most `max_ticks`),
/// then hold it another `after` ticks.
fn drive(cmd: PilotCommand, max_ticks: u64, after: u64) -> Run {
    drive_with(None, cmd, max_ticks, after)
}

/// [`drive`] with the tunables from `tunables` (defaults for missing files).
fn drive_with(
    tunables: Option<std::path::PathBuf>,
    cmd: PilotCommand,
    max_ticks: u64,
    after: u64,
) -> Run {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive: true,
        tunables,
        ..Default::default()
    });
    app.init_resource::<Log>().add_systems(
        FixedUpdate,
        listen
            .after(VesselSystems::Step)
            .before(WaveSystems::Commands),
    );
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 1);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(cmd);
    let mut top_speed = 0.0_f32;
    for _ in 0..max_ticks {
        step_fixed(&mut app, 1);
        if !app.world().resource::<Log>().impacts.is_empty() {
            break;
        }
        let v = sub(&mut app);
        top_speed = top_speed.max(v.state.vel.y);
    }
    assert!(
        !app.world().resource::<Log>().impacts.is_empty(),
        "no impact within {max_ticks} ticks: {:?}",
        sub(&mut app).state.pos
    );
    let first_obs = *app.world().resource::<ImpactObservation>();
    step_fixed(&mut app, after);
    let log = app.world_mut().remove_resource::<Log>().expect("log");
    Run {
        impacts: log.impacts,
        thuds: log.thuds,
        hull_pct: sub(&mut app).resources.hull_pct,
        top_speed,
        first_obs,
        obs: *app.world().resource::<ImpactObservation>(),
        checksums: app
            .world()
            .resource::<WorldChecksum>()
            .history()
            .iter()
            .map(|c| c.checksum.0)
            .collect(),
    }
}

fn sub(app: &mut App) -> Vessel {
    let mut q = app.world_mut().query::<&Vessel>();
    q.single(app.world()).expect("one sub").clone()
}

/// Every impact has exactly one thud, on its tick, at its contact point,
/// as loud as the noise model says.
fn assert_thuds_match(run: &Run) {
    assert_eq!(run.impacts.len(), run.thuds.len());
    let noise = pinger_vessel::NoiseTuning::default();
    for (hit, (tick, thud)) in run.impacts.iter().zip(&run.thuds) {
        assert_eq!(hit.tick, *tick);
        assert_eq!(thud.pos, hit.point);
        assert_eq!(thud.source_level_db, noise.impact_level_db(hit.speed));
    }
}

#[test]
fn crawl_scrapes_do_no_damage_and_a_full_speed_ram_costs_ten_to_twenty_percent() {
    let motion = MotionTuning::default();
    let resources = ResourceTuning::default();

    // Silent running at full lever: a crawl into the wall. Crawl is above
    // the new 0.5 m/s threshold, so it costs a little hull.
    let crawl = drive(
        PilotCommand {
            throttle: 1.0,
            silent_running: true,
            ..Default::default()
        },
        4200,
        240,
    );
    let crawl_speed = motion.speed_at_throttle(motion.crawl_fraction);
    assert!(crawl.top_speed <= crawl_speed + 1e-3, "{}", crawl.top_speed);
    assert!(!crawl.impacts.is_empty());
    for hit in &crawl.impacts {
        assert!(hit.speed <= crawl_speed + 1e-3, "{hit:?}");
        assert_eq!(
            hit.damage_pct,
            resources.impact_damage(hit.speed),
            "{hit:?}"
        );
    }
    // Crawl scrapes cost very little: at most 2 % per hit.
    assert!(
        (100.0 - crawl.hull_pct) < 2.0 * crawl.impacts.len() as f64,
        "crawl scrapes cost very little"
    );
    assert_thuds_match(&crawl);
    let first = crawl.impacts[0];
    assert!(first.normal.y < -0.9, "the north wall: {:?}", first.normal);
    // Felt as a damaging hit on the bow (the new threshold makes crawl hurt).
    let felt = crawl.first_obs.last.expect("felt");
    assert_eq!(crawl.first_obs.count, 1);
    assert_eq!(felt.tick, first.tick);
    assert_eq!(felt.speed_mps, first.speed);
    assert_eq!(felt.severity, ImpactSeverity::Damaging);
    assert_eq!(felt.side, ImpactSide::Bow);
    assert_eq!(crawl.obs.count as usize, crawl.impacts.len());
    let last = crawl.impacts.last().expect("one");
    assert_eq!(crawl.obs.last.map(|f| f.tick), Some(last.tick));

    // Full throttle: a ram at top speed.
    let ram = drive(
        PilotCommand {
            throttle: 1.0,
            ..Default::default()
        },
        1500,
        240,
    );
    let hit = ram.impacts[0];
    assert!(hit.speed > 0.95 * motion.top_speed(), "{hit:?}");
    assert!((10.0..=20.0).contains(&hit.damage_pct), "{hit:?}");
    assert_eq!(hit.damage_pct, resources.impact_damage(hit.speed));
    let lost = 100.0 - ram.hull_pct;
    let charged: f64 = ram.impacts.iter().map(|h| f64::from(h.damage_pct)).sum();
    assert!(
        (lost - charged).abs() < 1e-3,
        "lost {lost}, charged {charged}"
    );
    assert!((10.0..=20.0).contains(&lost), "lost {lost}");
    assert_thuds_match(&ram);
    // Felt as a damaging bow hit; the bounces back into the wall that may
    // follow (the thrusters still push) are slower.
    let felt = ram.first_obs.last.expect("felt");
    assert_eq!(felt.tick, hit.tick);
    assert_eq!(felt.severity, ImpactSeverity::Damaging);
    assert_eq!(felt.side, ImpactSide::Bow);
    assert_eq!(ram.obs.count as usize, ram.impacts.len());
    for later in &ram.impacts[1..] {
        assert!(later.speed < hit.speed, "{later:?}");
    }
    // 6 dB per m/s (Q221): a ~3 m/s ram is ~13 dB over a crawl scrape.
    assert!(ram.thuds[0].1.source_level_db > crawl.thuds[0].1.source_level_db + 10.0);

    println!(
        "crawl: {} impacts, first {:.3} m/s, hull {:.3} %; ram: {} impacts, first {:.3} m/s \
         ({:.3} %), hull {:.3} %",
        crawl.impacts.len(),
        crawl.impacts[0].speed,
        crawl.hull_pct,
        ram.impacts.len(),
        hit.speed,
        hit.damage_pct,
        ram.hull_pct
    );
    assert_ne!(crawl.checksums.last(), ram.checksums.last());
}

#[test]
fn ram_damage_is_tunable() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("impacts-tunable");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(
        dir.join("resources.ron"),
        "(impact_threshold_mps: 1.0, impact_damage_pct_per_mps2: 2.5)",
    )
    .expect("write");
    let ram = drive_with(
        Some(dir),
        PilotCommand {
            throttle: 1.0,
            ..Default::default()
        },
        1500,
        0,
    );
    let hit = ram.impacts[0];
    // 2.5 · (3² − 1²) = 20 % at the 3 m/s top speed.
    assert!((hit.damage_pct - 20.0).abs() < 0.05, "{hit:?}");
    assert!((100.0 - ram.hull_pct - f64::from(hit.damage_pct)).abs() < 1e-3);
}

//! P4-10: dives in generated sectors, driven headlessly through commands.
//!
//! * A generated dive (`--sector generated`, `dive.ron` `sector`) runs and
//!   its replay matches every checksum, in process and across processes.
//! * Campaign seeds (the run seed's `"campaign"` stream, or a named one)
//!   give different sectors; a rejected seed is retried, and when every
//!   attempt is rejected the dive falls back to the test sector.
//! * Creatures spawn at the generated placements; the Listener patrols the
//!   generated graph without entering rock.
//! * The default dive is still the test sector.
//! * Agents pick a generated sector with a `dive` tunables override.
//! * Async generation (the windowed game) runs off the main thread, holds
//!   the fixed clock while it runs, and gives the same ticks as a sync run.

use std::process::Command;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::ai::creature::obstruction;
use pinger::ai::{Creature, CreatureNav, CreatureTuning, Prey, Species};
use pinger::command::PendingCommands;
use pinger::determinism::{WorldChecksum, install_replay, recording};
use pinger::runtime::{RuntimeMode, sector_load_mode};
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::trench::sector::{CAMPAIGN_STREAM, SectorTask, resolve};
use pinger::trench::{
    CurrentSector, SectorChoice, SectorLayout, SectorLoadMode, SectorLoadReport, SectorRequest,
    SectorSource,
};
use pinger::tuning::{Tunable, apply_tunable_text};
use pinger::vessel::{DiveTuning, Vessel};
use pinger::{AppState, LaunchOptions};
use pinger_agent_protocol::{Checkpoint, PilotAction, PilotCommand, PingKind, UiCommand};
use pinger_core::{DensityField, Seed};
use pinger_procgen::GenConfig;
use pinger_trench::shared_test_sector;

const HZ: u64 = 60;

fn opts(seed: u64, sector: Option<SectorChoice>) -> LaunchOptions {
    LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed,
        dive: true,
        sector,
        ..Default::default()
    }
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

/// A headless dive, on its first tick with the sub.
fn dive(seed: u64, sector: Option<SectorChoice>) -> App {
    let mut app = headless_app_with(&opts(seed, sector));
    run_until(&mut app, in_dive, 10).expect("dive entered");
    app
}

fn layout(app: &App) -> &SectorLayout {
    app.world().resource::<SectorLayout>()
}

fn sub(app: &mut App) -> Vessel {
    let mut q = app.world_mut().query::<&Vessel>();
    q.single(app.world()).expect("one sub").clone()
}

fn creatures(app: &mut App) -> Vec<Creature> {
    let mut q = app.world_mut().query::<&Creature>();
    let mut v: Vec<Creature> = q.iter(app.world()).cloned().collect();
    v.sort_by_key(|c| c.id);
    v
}

/// Drive forward, sweeping every two seconds, for `ticks`.
fn drive(app: &mut App, ticks: u64) -> Vec<Checkpoint> {
    let start = sim_tick(app);
    while sim_tick(app) < start + ticks {
        let mut pending = app.world_mut().resource_mut::<PendingCommands>();
        pending.set_pilot(PilotCommand {
            throttle: 0.5,
            ..Default::default()
        });
        if (sim_tick(app) - start).is_multiple_of(2 * HZ) {
            app.world_mut()
                .resource_mut::<PendingCommands>()
                .push_action(PilotAction::Ping {
                    kind: PingKind::Sweep,
                    aim_deg: None,
                });
        }
        step_fixed(app, 1);
    }
    app.world().resource::<WorldChecksum>().history().to_vec()
}

#[test]
fn a_generated_dive_runs_and_replays_bit_for_bit() {
    let mut app = dive(7, Some(SectorChoice::generated(0)));
    let l = layout(&app).clone();
    let SectorSource::Generated {
        campaign, index, ..
    } = l.source
    else {
        panic!("generated, got {:?}", l.source);
    };
    assert_eq!((campaign, index), (Seed(7).derive(CAMPAIGN_STREAM), 0));
    let cfg = GenConfig::default();
    let volume = app.world().resource::<CurrentSector>().volume.clone();
    assert_eq!(volume.width(), cfg.band.width_cells);
    assert_eq!(volume.thermoclines().len(), cfg.thermoclines.len());
    assert!(!l.recorders.is_empty() && l.extraction.is_some());
    // The sub at the generated spawn, facing the first tunnel.
    let s = sub(&mut app);
    assert_eq!(s.state.pos, l.spawn);
    assert_eq!(s.state.heading, l.spawn_heading);
    assert!(volume.density(l.spawn) < 0.5, "the spawn is open water");

    let original = drive(&mut app, 600);
    assert!(original.len() >= 10, "{} checkpoints", original.len());
    let rec = recording(app.world());
    assert!(
        rec.header.tunables["dive"].contains("Generated"),
        "{}",
        rec.header.tunables["dive"]
    );
    assert!(rec.header.tunables.contains_key(GenConfig::NAME));

    // The replay knows nothing but the recording: seed, tunables, commands.
    let mut replay = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        seed: rec.header.seed,
        ..Default::default()
    });
    let ticks = install_replay(&mut replay, &rec).expect("install replay");
    step_fixed(&mut replay, ticks);
    let got = replay
        .world()
        .resource::<WorldChecksum>()
        .history()
        .to_vec();
    assert_eq!(rec.first_divergence(&got), None);
    assert_eq!(layout(&replay).content_hash, l.content_hash);
}

#[test]
fn campaign_seeds_give_different_sectors() {
    let cfg = GenConfig::default();
    let of = |choice: SectorChoice, run: u64| resolve(&SectorRequest::new(choice, Seed(run), &cfg));
    let a = of(SectorChoice::generated(0), 1);
    let b = of(SectorChoice::generated(0), 2);
    let c = of(SectorChoice::generated(1), 1);
    let named = SectorChoice::Generated {
        campaign: Some(42),
        index: 0,
        retries: 8,
    };
    let d = of(named, 1);
    let e = of(named, 2);
    for l in [&a, &b, &c, &d] {
        assert!(
            matches!(l.source, SectorSource::Generated { .. }),
            "{:?}",
            l.source
        );
    }
    let hashes = [
        a.content_hash,
        b.content_hash,
        c.content_hash,
        d.content_hash,
    ];
    for (i, x) in hashes.iter().enumerate() {
        for y in &hashes[i + 1..] {
            assert_ne!(x, y);
        }
    }
    assert_ne!(a.spawn, b.spawn);
    // A named campaign does not depend on the run seed.
    assert_eq!(d.content_hash, e.content_hash);
    // And the same request is the same sector.
    assert_eq!(
        of(SectorChoice::generated(0), 1).content_hash,
        a.content_hash
    );
}

/// Every seed rejected (the band cannot hold 40 chambers): 1 + 16 attempts,
/// then the test sector. A bad config falls back at once.
#[test]
fn rejected_seeds_are_retried_then_fall_back_to_the_test_sector() {
    let mut app = headless_app_with(&opts(3, Some(SectorChoice::generated(0))));
    apply_tunable_text(
        app.world_mut(),
        GenConfig::NAME,
        "(chambers: (count: (min: 40, max: 40), placement_attempts: 400), characters: [])",
    )
    .expect("valid config, impossible sector");
    run_until(&mut app, in_dive, 10).expect("dive entered");
    let l = layout(&app).clone();
    assert!(
        matches!(l.source, SectorSource::Fallback { attempts: 17, .. }),
        "{:?}",
        l.source
    );
    let test = shared_test_sector();
    assert_eq!(sub(&mut app).state.pos, test.spawn);
    assert_eq!(
        app.world().resource::<CurrentSector>().volume.width(),
        test.volume.width()
    );
    assert!(l.creatures.is_none(), "the creatures.ron list");
    // Still deterministic and replayable.
    drive(&mut app, 120);

    let cfg = GenConfig {
        chambers: pinger_procgen::ChamberConfig {
            count: pinger_procgen::Span::new(2, 2),
            ..Default::default()
        },
        ..Default::default()
    };
    let l = resolve(&SectorRequest::new(
        SectorChoice::generated(0),
        Seed(3),
        &cfg,
    ));
    assert!(
        matches!(l.source, SectorSource::Fallback { attempts: 1, .. }),
        "{:?}",
        l.source
    );
}

#[test]
fn creatures_spawn_at_the_placements_and_the_listener_patrols_the_generated_graph() {
    let mut app = dive(11, Some(SectorChoice::generated(0)));
    let l = layout(&app).clone();
    let spawns = l.creatures.clone().expect("generated creatures");
    assert_eq!(
        spawns.iter().map(|s| s.species).collect::<Vec<_>>(),
        [Species::Latcher, Species::Listener]
    );
    let cs = creatures(&mut app);
    assert_eq!(cs.len(), 2);
    for (c, s) in cs.iter().zip(&spawns) {
        assert_eq!((c.species, c.body.pos), (s.species, s.at));
    }
    assert_eq!(app.world().resource::<CreatureNav>().0, l.nav);
    let listener = &spawns[1];
    assert!(listener.patrol.len() >= 2, "{:?}", listener.patrol);
    for name in &listener.patrol {
        assert!(
            l.nav.find(name).is_some(),
            "patrol node {name} in the graph"
        );
    }

    // The prey swarms (P6-12) at their placements, in order.
    let swarms = l.prey.clone().expect("generated swarms");
    assert!(!swarms.is_empty());
    let mut prey: Vec<(u32, pinger_core::TrenchPos)> = app
        .world_mut()
        .query::<&Prey>()
        .iter(app.world())
        .map(|p| (p.id.0, p.body.pos))
        .collect();
    prey.sort_by_key(|p| p.0);
    assert_eq!(
        prey.iter().map(|p| p.1).collect::<Vec<_>>(),
        swarms.iter().map(|s| s.at).collect::<Vec<_>>()
    );

    // The sub sits dark at the spawn; with the swarms gone (one grazes the
    // Listener's home chamber: it would hunt and feed, not patrol), the
    // Listener patrols for 90 s.
    let gone: Vec<Entity> = app
        .world_mut()
        .query_filtered::<Entity, With<Prey>>()
        .iter(app.world())
        .collect();
    for e in gone {
        app.world_mut().despawn(e);
    }
    let extent = app
        .world()
        .resource::<pinger::tuning::Tuned<CreatureTuning>>()
        .listener
        .extent();
    let volume = app.world().resource::<CurrentSector>().volume.clone();
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            scrubber: false,
            heater: false,
            thrusters: false,
            ..Default::default()
        });
    let start = listener.at;
    let mut furthest = 0.0f32;
    for _ in 0..90 * HZ {
        step_fixed(&mut app, 1);
        let c = creatures(&mut app)
            .into_iter()
            .find(|c| c.species == Species::Listener)
            .expect("the listener");
        let p = c.body.pos;
        assert!(
            obstruction(&*volume, p, extent).is_none(),
            "never inside rock: {p:?}"
        );
        furthest = furthest.max((p.x - start.x).hypot(p.y - start.y).hypot(p.z - start.z));
    }
    assert!(
        furthest > 30.0,
        "it patrolled: {furthest} m from home at most"
    );
}

#[test]
fn the_default_dive_is_the_test_sector() {
    assert_eq!(DiveTuning::default().sector, SectorChoice::Test);
    let mut app = dive(1, None);
    let l = layout(&app).clone();
    assert_eq!(l.source, SectorSource::Test);
    assert!(l.creatures.is_none());
    let test = shared_test_sector();
    assert_eq!(sub(&mut app).state.pos, test.spawn);
    assert_eq!(sub(&mut app).state.heading, 0.0);
    assert_eq!(
        app.world().resource::<CurrentSector>().volume.width(),
        test.volume.width()
    );
    let cs = creatures(&mut app);
    let tuned = &app
        .world()
        .resource::<pinger::tuning::Tuned<CreatureTuning>>()
        .spawns;
    assert_eq!(cs.len(), tuned.len());
    for (c, s) in cs.iter().zip(tuned) {
        assert_eq!(c.body.pos, s.at);
    }
}

#[test]
fn an_agent_reset_override_selects_a_generated_sector() {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, 5);
    cfg.tunables.insert(
        DiveTuning::NAME.into(),
        "(sector: Generated(index: 1))".into(),
    );
    let mut s = AgentSession::new(cfg).expect("session");
    s.act(UiCommand::Select { id: "dive".into() });
    s.step(3);
    assert_eq!(s.observe().screen, "dive");
    let l = s.world().resource::<SectorLayout>();
    assert!(
        matches!(
            l.source,
            SectorSource::Generated { campaign, index: 1, .. } if campaign == Seed(5).derive(CAMPAIGN_STREAM)
        ),
        "{:?}",
        l.source
    );
    // And the default session is the test sector.
    let mut s =
        AgentSession::new(SessionConfig::new(SessionMode::HeadlessCpu, 5)).expect("session");
    s.act(UiCommand::Select { id: "dive".into() });
    s.step(3);
    assert_eq!(
        s.world().resource::<SectorLayout>().source,
        SectorSource::Test
    );
}

#[test]
fn only_the_windowed_game_generates_asynchronously() {
    let windowed = LaunchOptions::default();
    assert_eq!(windowed.mode, RuntimeMode::Windowed);
    assert_eq!(sector_load_mode(&windowed), SectorLoadMode::Async);
    let viewer = LaunchOptions {
        replay: Some("r.pingrec".into()),
        ..Default::default()
    };
    assert_eq!(sector_load_mode(&viewer), SectorLoadMode::Sync);
    for mode in [RuntimeMode::HeadlessCpu, RuntimeMode::HeadlessGpu] {
        let o = LaunchOptions {
            mode,
            ..Default::default()
        };
        assert_eq!(sector_load_mode(&o), SectorLoadMode::Sync);
    }
}

/// The windowed path on a headless app: the title's select starts a task on
/// the async compute pool and holds the fixed clock; the main thread keeps
/// running frames (each logged); the dive starts on the next tick once the
/// sector is ready, with the same checksums as a run that generated it
/// between ticks.
#[test]
fn async_generation_runs_off_the_main_thread_and_holds_the_clock() {
    let main = std::thread::current().id();
    let sync_run = {
        let mut app = dive(9, Some(SectorChoice::generated(0)));
        drive(&mut app, 180)
    };

    let mut app = headless_app_with(&opts(9, Some(SectorChoice::generated(0))));
    app.insert_resource(SectorLoadMode::Async);
    run_until(&mut app, |w| w.contains_resource::<SectorTask>(), 10)
        .expect("the select started a task");
    let held_at = sim_tick(&app);
    let mut frames = 0;
    let mut longest = Duration::ZERO;
    let started = Instant::now();
    while app.world().contains_resource::<SectorTask>() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "generation hangs"
        );
        let t = Instant::now();
        app.update();
        longest = longest.max(t.elapsed());
        frames += 1;
        assert_eq!(
            sim_tick(&app),
            held_at,
            "the clock is held while generating"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    eprintln!(
        "async generation: {frames} frames in {:.0} ms, longest frame {:.1} ms",
        1e3 * started.elapsed().as_secs_f64(),
        1e3 * longest.as_secs_f64()
    );
    assert!(frames >= 2, "the main thread kept running frames: {frames}");
    let report = *app.world().resource::<SectorLoadReport>();
    assert_ne!(report.thread, main, "generated off the main thread");
    // The next frame enters the dive and runs tick held_at + 1, the tick a
    // sync run enters it on.
    let first = sim_tick(&dive(9, None));
    assert_eq!(held_at + 1, first);
    app.update();
    assert!(in_dive(app.world()));
    assert_eq!(sim_tick(&app), first);
    let async_run = drive(&mut app, 180);
    assert_eq!(async_run, sync_run);
}

// --- process level ------------------------------------------------------

#[test]
fn the_sector_flag_records_a_replayable_generated_dive() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("procgen-dive");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let rec = dir.join("generated.pingrec");
    let rec_arg = rec.to_str().expect("utf8 path");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
            .args(args)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .expect("spawn pinger");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    let (code, out) = run(&[
        "--headless",
        "cpu",
        "--seed",
        "4",
        "--dive",
        "--sector",
        "generated:2",
        "--ticks",
        "240",
        "--record",
        rec_arg,
    ]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = run(&["--headless", "cpu", "--replay", rec_arg]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("replay ok"), "{out}");
    let text = std::fs::read_to_string(&rec).expect("read");
    assert!(text.contains("index: 2"), "the choice is in the header");
}

// --- GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh) ----------

/// The loading screen draws while a sector generates off the main thread:
/// a screenshot of the `headless-gpu` screen (the windowed path, forced) is
/// dark glass with screen-colour text. Every seed is rejected late (an impossible
/// silt share), so it shows for nine attempts, then the test sector.
/// `PINGER_LOADING_PNG=path` keeps the screenshot there.
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_the_loading_screen_draws_while_the_sector_generates() {
    use bevy::render::view::screenshot::{Screenshot, save_to_disk};
    use pinger::hud::LoadingScreen;
    use pinger::runtime::{OffscreenTarget, update_once};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            ..opts(3, Some(SectorChoice::generated(0)))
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
            eprintln!(
                "gpu_the_loading_screen_draws_while_the_sector_generates: no GPU adapter; skipped"
            );
            return;
        }
    };
    app.insert_resource(SectorLoadMode::Async);
    apply_tunable_text(
        app.world_mut(),
        GenConfig::NAME,
        "(materials: (silt_fraction: (min: 0.99, max: 1.0)))",
    )
    .expect("procgen override");
    run_until(&mut app, |w| w.contains_resource::<SectorTask>(), 10).expect("a task started");
    // Let the font load and the text lay out.
    for _ in 0..20 {
        update_once(&mut app);
    }
    assert!(
        app.world().contains_resource::<SectorTask>(),
        "still generating"
    );
    let screens = {
        let w = app.world_mut();
        w.query_filtered::<Entity, With<LoadingScreen>>()
            .iter(w)
            .count()
    };
    assert_eq!(screens, 1, "the loading screen is up");

    let path = std::env::var_os("PINGER_LOADING_PNG").map_or_else(
        || std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("procgen-loading.png"),
        std::path::PathBuf::from,
    );
    let _ = std::fs::remove_file(&path);
    let image = app.world().resource::<OffscreenTarget>().image.clone();
    app.world_mut()
        .spawn(Screenshot::image(image))
        .observe(save_to_disk(path.clone()));
    for _ in 0..60 {
        update_once(&mut app);
        if path.exists() {
            break;
        }
    }
    // The observer writes the file when the readback lands; give it a moment.
    for _ in 0..50 {
        if image::open(&path).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let shot = image::open(&path).expect("screenshot saved").to_rgb8();
    // Screen-colour (teal, `Palette::screen`) text on the dark glass
    // (`Palette::screen_face`, every channel under 60).
    let (mut green, mut lit) = (0usize, 0usize);
    for p in shot.pixels() {
        let [r, g, b] = p.0.map(u16::from);
        if r > 60 || g > 60 || b > 60 {
            lit += 1;
        }
        if g > 120 && g > 2 * r && b > 2 * r {
            green += 1;
        }
    }
    let total = (shot.width() * shot.height()) as usize;
    assert!(green > 500, "screen-colour text: {green} px");
    assert!(lit < total / 10, "a dark card: {lit} of {total} px lit");

    // Every attempt is rejected: the dive starts in the test sector.
    let started = Instant::now();
    while !in_dive(app.world()) {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "generation hangs"
        );
        update_once(&mut app);
    }
    assert!(
        matches!(
            layout(&app).source,
            SectorSource::Fallback { attempts: 17, .. }
        ),
        "{:?}",
        layout(&app).source
    );
    let w = app.world_mut();
    assert_eq!(
        w.query_filtered::<Entity, With<LoadingScreen>>()
            .iter(w)
            .count(),
        0,
        "the loading screen is gone"
    );
}

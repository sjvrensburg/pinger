use super::*;
use crate::acoustics::acoustic_env;
use crate::ai::{CreatureTuning, ListenerBodyTuning, SpawnPoint, set_creature_tuning};
use crate::cli::LaunchOptions;
use crate::command::PendingCommands;
use crate::determinism::WorldChecksum;
use crate::runtime::RuntimeMode;
use crate::state::AppState;
use crate::testing::{headless_app_with, run_until, step_fixed};
use pinger_acoustics::timing::WaveTiming;
use pinger_agent_protocol::{Checkpoint, PilotAction, PingKind};
use pinger_core::Band;
use pinger_fauna::tuning::HULL_VIBRATION;
use pinger_trench::shared_test_sector;

fn emission(kind: EmissionKind, level: f32, band: Band, pos: TrenchPos) -> Emission {
    Emission {
        kind,
        pos,
        t: 0.0,
        source_level_db: level,
        band,
        duration_s: 1.0 / 60.0,
        directivity: None,
    }
}

#[test]
fn labels_read_species_state_interest_and_depth() {
    assert_eq!(
        creature_label(Species::Latcher, "hunt", 0.6249),
        "LATCHER hunt 0.62"
    );
    assert_eq!(
        creature_label(Species::Listener, "idle", 0.0),
        "LISTENER idle 0.00"
    );
    assert_eq!(depth_offset_label(-27.3), "-27 m");
    assert_eq!(depth_offset_label(4.6), "+5 m");
    assert_eq!(depth_offset_label(-0.4), "0 m");
    assert_eq!(depth_offset_label(0.0), "0 m");
}

#[test]
fn ellipse_points_lie_on_the_footprint() {
    let fp = Footprint {
        centre: Vec2::new(100.0, -40.0),
        axis: Vec2::new(0.6, 0.8),
        semi_major: 15.0,
        semi_minor: 6.0,
    };
    let pts = ellipse_outline(&fp, 64);
    assert_eq!(pts.len(), 64);
    for p in &pts {
        assert!(
            (fp.norm_sq(*p) - 1.0).abs() < 1e-4,
            "{p}: {}",
            fp.norm_sq(*p)
        );
    }
    // Starts at the front of the long axis, a quarter turn later the side.
    assert!(pts[0].distance(fp.centre + fp.axis * 15.0) < 1e-4);
    assert!((pts[16].distance(fp.centre) - 6.0).abs() < 1e-4);
    let c = circle_outline(Vec2::new(3.0, 4.0), 10.0, 40);
    assert!(
        c.iter()
            .all(|p| (p.distance(Vec2::new(3.0, 4.0)) - 10.0).abs() < 1e-4)
    );
    assert_eq!(outline_points(1.0, 2.0), 24);
    assert_eq!(outline_points(100.0, 2.0), 315);
    assert_eq!(outline_points(1e6, 2.0), 720);
    assert_eq!(outline_points(f32::NAN, 2.0), 24);
}

#[test]
fn outline_segments_dash_and_leave_out_what_is_off_the_scope() {
    let pts: Vec<Vec2> = (0..8).map(|i| Vec2::new(i as f32, 0.0)).collect();
    let all = outline_segments(&pts, None, Some);
    assert_eq!(all.len(), 8, "closed: the last point joins the first");
    assert_eq!(all[7], (Vec2::new(7.0, 0.0), Vec2::ZERO));
    let dashed = outline_segments(&pts, Some(0), Some);
    assert_eq!(dashed.len(), 4);
    assert_eq!(dashed[0], (Vec2::ZERO, Vec2::X));
    let other = outline_segments(&pts, Some(1), Some);
    assert_eq!(other.len(), 4);
    assert_eq!(
        other[0],
        (Vec2::X, Vec2::new(2.0, 0.0)),
        "the gaps of phase 0"
    );
    let clipped = outline_segments(&pts, None, |p| (p.x < 3.5).then_some(p));
    // Segments 0-1, 1-2, 2-3 and 7-0 lose an end: 0-1, 1-2, 2-3 remain.
    assert_eq!(clipped.len(), 3);
}

#[test]
fn sub_sources_are_its_running_machinery_this_tick() {
    let sub = TrenchPos::new(10.0, 10.0, 3000.0);
    let far = TrenchPos::new(60.0, 10.0, 3000.0);
    let mut sounds = SoundsInFlight::new();
    sounds.record(
        4,
        emission(EmissionKind::Scrubber, 95.0, Band::Low, sub),
        20.0,
    );
    sounds.record(
        5,
        emission(EmissionKind::Scrubber, 95.0, Band::Low, sub),
        20.0,
    );
    sounds.record(
        5,
        emission(EmissionKind::Thrusters, 105.0, Band::Low, sub),
        40.0,
    );
    sounds.record(
        5,
        emission(
            EmissionKind::Ping(pinger_core::PingKind::Tick),
            160.0,
            Band::High,
            sub,
        ),
        500.0,
    );
    sounds.record(
        5,
        emission(EmissionKind::LatcherScrape, 110.0, Band::Mid, sub),
        60.0,
    );
    sounds.record(5, emission(EmissionKind::Pump, 105.0, Band::Low, far), 40.0);
    let got: Vec<EmissionKind> = sub_running_sources(&sounds, 5, sub, 6.0)
        .iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(got, vec![EmissionKind::Scrubber, EmissionKind::Thrusters]);
}

/// The reach is where the ledger's open-water verdict flips, for the
/// loudest source a species hears, cut to its range.
#[test]
fn hearing_reach_is_the_ledgers_open_water_edge() {
    let tuning = LedgerTuning::default();
    let ledger = Ledger::new(&tuning);
    let spec = tuning.default_listener;
    let at = TrenchPos::new(0.0, 0.0, 3000.0);
    let scrub = emission(EmissionKind::Scrubber, 95.0, Band::Low, at);
    let thrust = emission(EmissionKind::Thrusters, 112.0, Band::Low, at);
    let ping = emission(
        EmissionKind::Ping(pinger_core::PingKind::Sweep),
        190.0,
        Band::Low,
        at,
    );
    let hears_all = PerceptionTuning::default();

    let one = hearing_reach(&ledger, &[scrub], &spec, &hears_all, 2500.0);
    assert_eq!(one.kind, Some(EmissionKind::Scrubber));
    assert!(!one.capped);
    // The ledger agrees: audible just inside, not just outside (open water).
    let env = acoustic_env(None, WaveTiming::default());
    let heard_at = |r: f32| {
        ledger
            .hear(
                &scrub,
                &Listener::new(TrenchPos::new(r, 0.0, 3000.0), &spec),
                &env,
            )
            .audible
    };
    assert!(one.radius_m > 10.0 && one.radius_m < 40.0, "{one:?}");
    assert!(heard_at(one.radius_m - 0.5));
    assert!(!heard_at(one.radius_m + 0.5));

    // The loudest source wins.
    let two = hearing_reach(&ledger, &[scrub, thrust], &spec, &hears_all, 2500.0);
    assert_eq!(two.kind, Some(EmissionKind::Thrusters));
    assert!(two.radius_m > one.radius_m);

    // A species hears only its kinds, within its range.
    let latcher = PerceptionTuning {
        max_range_m: Some(60.0),
        kinds: Some(HULL_VIBRATION.to_vec()),
        ..PerceptionTuning::default()
    };
    let pinged = hearing_reach(&ledger, &[ping], &spec, &latcher, 2500.0);
    assert_eq!(pinged.radius_m, 0.0);
    assert_eq!(pinged.kind, None);
    let loud = emission(EmissionKind::Cavitation, 140.0, Band::Low, at);
    let capped = hearing_reach(&ledger, &[loud, scrub], &spec, &latcher, 2500.0);
    assert_eq!(capped.radius_m, 60.0);
    assert!(capped.capped);
    assert_eq!(capped.kind, Some(EmissionKind::Cavitation));
    // A deafer listener hears less far.
    let deaf = HearingSpec {
        threshold_db: 80.0,
        ..spec
    };
    let less = hearing_reach(&ledger, &[thrust], &deaf, &hears_all, 2500.0);
    assert!(less.radius_m < two.radius_m);
    // Nothing running: no ring.
    assert_eq!(
        hearing_reach(&ledger, &[], &spec, &hears_all, 2500.0).radius_m,
        0.0
    );
}

#[test]
fn the_legend_says_what_the_rings_ignore() {
    let data = AiOverlayData {
        slice_m: Some(3040.4),
        sub: Some(TrenchPos::default()),
        rings: vec![
            HearingRing {
                species: Species::Latcher,
                reach: Reach {
                    radius_m: 60.0,
                    kind: Some(EmissionKind::Thrusters),
                    capped: true,
                },
            },
            HearingRing {
                species: Species::Listener,
                reach: Reach {
                    radius_m: 0.0,
                    kind: None,
                    capped: false,
                },
            },
        ],
        ..Default::default()
    };
    let text = legend(&data);
    assert!(text.contains("open-water"), "{text}");
    assert!(text.contains("ignores rock, thermoclines"), "{text}");
    assert!(text.contains("slice 3040 m"), "{text}");
    assert!(
        text.contains("latcher 60 m (Thrusters, range cap)"),
        "{text}"
    );
    assert!(text.contains("listener -"), "{text}");
}

// ---------------------------------------------------------------------------
// Headless: the overlay reads the world without changing it
// ---------------------------------------------------------------------------

/// A Latcher 14 m east of the spawn, where the idling sub's machinery
/// reaches it.
fn nearby_latcher() -> CreatureTuning {
    let s = shared_test_sector().spawn;
    CreatureTuning {
        spawns: vec![SpawnPoint {
            species: Species::Latcher,
            at: TrenchPos::new(s.x + 14.0, s.y + 4.0, s.z),
            patrol: Vec::new(),
        }],
        ..CreatureTuning::default().no_prey()
    }
}

fn dive(mode: RuntimeMode, seed: u64) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode,
        seed,
        dive: true,
        // The windowed game's size (headless-gpu only).
        screen_size: mode.renders().then_some(UVec2::new(1600, 900)),
        ..Default::default()
    });
    set_creature_tuning(app.world_mut(), &nearby_latcher()).expect("creatures.ron");
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive entered");
    step_fixed(&mut app, 1);
    // A Listener body 27 m above, north-west of the sub.
    let s = shared_test_sector().spawn;
    let tuning = app.world().resource::<Tuned<ListenerBodyTuning>>().0;
    app.world_mut().spawn(ListenerBody::new(
        1,
        TrenchPos::new(s.x - 20.0, s.y + 22.0, s.z - 27.0),
        0.6,
        &tuning,
    ));
    app
}

fn run(overlay: bool) -> (Vec<Checkpoint>, AiOverlayData) {
    let mut app = dive(RuntimeMode::HeadlessCpu, 5);
    if overlay {
        app.insert_resource(AiOverlay { visible: true })
            .init_resource::<AiOverlayData>()
            .add_systems(Update, collect_ai_overlay);
    }
    step_fixed(&mut app, 30);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind: PingKind::Tick,
            aim_deg: None,
        });
    step_fixed(&mut app, 210);
    let data = app
        .world()
        .get_resource::<AiOverlayData>()
        .cloned()
        .unwrap_or_default();
    let history = app.world().resource::<WorldChecksum>().history().to_vec();
    (history, data)
}

#[test]
fn the_overlay_leaves_the_checksum_alone() {
    let (plain, _) = run(false);
    let (with, data) = run(true);
    assert_eq!(plain.len(), 4, "checkpoints at ticks 60..240");
    assert_eq!(plain, with, "building the overlay changed the checksum");

    // And it saw what it should: the Latcher, its estimate, the rings,
    // the Listener's footprint.
    assert_eq!(data.creatures.len(), 1, "{data:?}");
    let c = &data.creatures[0];
    assert!(c.label.starts_with("LATCHER "), "{}", c.label);
    let heard = c.heard.expect("the Latcher heard the sub");
    assert!(heard.sigma_m > 0.0);
    assert_eq!(data.rings.len(), SPECIES.len());
    assert!(
        data.rings.iter().all(|r| r.reach.radius_m > 0.0),
        "{:?}",
        data.rings
    );
    assert_eq!(data.footprints.len(), 1);
    assert!((data.footprints[0].dz_m + 27.0).abs() < 3.0, "{data:?}");
}

// ---------------------------------------------------------------------------
// GPU (PINGER_GPU_TESTS=1): the overlay on the CRT
// ---------------------------------------------------------------------------

/// Pixels of `colour` (within 20 per channel) in an RGBA image.
fn count_colour(rgba: &[u8], colour: Color) -> usize {
    let c = colour.to_srgba();
    let want = [c.red, c.green, c.blue].map(|v| (v * 255.0) as i32);
    rgba.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| (0..3).all(|i| (i32::from(p[i]) - want[i]).abs() <= 20))
        .count()
}

/// A dive with the Latcher near and a Listener above, overlay on; the
/// screenshot shows the overlay's colours (none of the CRT's). Set
/// `PINGER_AI_OVERLAY_PNG=path` to keep the frame.
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_ai_overlay_draws_on_the_scope() {
    use crate::perception::{LatestScreenshot, ScreenshotCapture};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let Ok(mut app) = catch_unwind(AssertUnwindSafe(|| dive(RuntimeMode::HeadlessGpu, 5))) else {
        eprintln!("gpu_ai_overlay_draws_on_the_scope: no GPU adapter; skipped");
        return;
    };
    if !app
        .world()
        .contains_resource::<bevy::render::renderer::RenderDevice>()
    {
        eprintln!("gpu_ai_overlay_draws_on_the_scope: no GPU adapter; skipped");
        return;
    }
    AiOverlayPlugin.build(&mut app);
    let shot = |app: &mut App, ticks: u64| {
        step_fixed(app, ticks);
        app.insert_resource(ScreenshotCapture::Once);
        step_fixed(app, 4);
        app.world()
            .resource::<LatestScreenshot>()
            .0
            .clone()
            .expect("a screenshot")
    };
    let off = shot(&mut app, 60);
    app.insert_resource(AiOverlay { visible: true });
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind: PingKind::Sweep,
            aim_deg: None,
        });
    let on = shot(&mut app, 40);
    if let Ok(path) = std::env::var("PINGER_AI_OVERLAY_PNG") {
        std::fs::write(&path, on.to_png().expect("png")).expect("write the png");
        eprintln!("wrote {path}");
    }
    for colour in [
        CREATURE_COLOUR,
        FOOTPRINT_COLOUR,
        ring_colour(Species::Latcher),
    ] {
        assert_eq!(count_colour(&off.rgba, colour), 0, "hidden: {colour:?}");
        assert!(
            count_colour(&on.rgba, colour) > 20,
            "shown: {colour:?} {}",
            count_colour(&on.rgba, colour)
        );
    }
}

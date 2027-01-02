//! Q324: the briefing's map, driven headlessly through `UiCommand`s.
//!
//! * the map is in the observation on the briefing, and in a dive only while
//!   the pause screen shows (Q357);
//! * it charts the sector the dive is then in, with the recorders in the
//!   rooms the dive has them in;
//! * it shows no side passage, neither as a passage nor as a hole;
//! * the windowed game reads the briefing while the sector is generated, and
//!   holds the clock only once the pilot begins the descent.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use pinger::command::PendingCommands;
use pinger::perception::BriefingMap;
use pinger::recorders::RecorderState;
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::trench::sector::generated_survey;
use pinger::trench::{PreparedSector, SectorLayout, SectorLoadMode, SectorSource, SectorTask};
use pinger::{AppState, LaunchOptions, RuntimeMode};
use pinger_agent_protocol::{Channel, Observation, PilotCommand, UiCommand};
use pinger_core::Seed;
use pinger_procgen::{GenConfig, generate};
use pinger_trench::{WireDetail, Wireframe};

fn app(seed: u64, load: SectorLoadMode) -> App {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        wave_threads: Some(1),
        seed,
        ..Default::default()
    });
    app.insert_resource(load);
    run_until(&mut app, |w| at(w, AppState::Title), 10).expect("title");
    app
}

fn at(world: &World, state: AppState) -> bool {
    *world.resource::<State<AppState>>().get() == state
}

fn push(app: &mut App, id: &str) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Select { id: id.into() });
}

fn go(app: &mut App, id: &str, want: AppState) {
    push(app, id);
    run_until(app, move |w| at(w, want), 5).unwrap_or_else(|| panic!("{want:?} not reached"));
}

fn obs(app: &App) -> Observation {
    pinger::agent::observe::observation(app.world(), Channel::Fair, &Default::default())
}

#[test]
fn the_map_is_on_the_briefing_and_stays_there() {
    let mut app = app(1, SectorLoadMode::Sync);
    assert_eq!(obs(&app).briefing_map, None, "not on the title");
    go(&mut app, "new_dive", AppState::Briefing);
    let map = obs(&app).briefing_map.expect("a map on the briefing");
    assert_eq!((map.rooms.len(), map.passages.len()), (4, 4));
    step_fixed(&mut app, 5);
    assert_eq!(
        obs(&app).briefing_map.as_ref(),
        Some(&map),
        "it holds still"
    );
    go(&mut app, "start_dive", AppState::Dive);
    step_fixed(&mut app, 2);
    assert_eq!(obs(&app).briefing_map, None, "not in the dive");
    assert!(!app.world().contains_resource::<BriefingMap>());
}

/// Q357: pausing unfolds the briefing's map, unchanged however far the sub has
/// come, and it is gone again before the next tick.
#[test]
fn the_pause_screen_shows_the_briefings_map() {
    let mut app = app(3, SectorLoadMode::Sync);
    go(&mut app, "new_campaign", AppState::Briefing);
    let charted = obs(&app).briefing_map.expect("a map on the briefing");
    go(&mut app, "start_dive", AppState::Dive);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .set_pilot(PilotCommand {
            throttle: 1.0,
            ..Default::default()
        });
    step_fixed(&mut app, 300);
    assert_eq!(obs(&app).briefing_map, None);

    let held = sim_tick(&app);
    let select = |app: &mut App, id: &str| {
        push(app, id);
        app.update();
        obs(app)
    };
    let paused = select(&mut app, "pause");
    assert_eq!(paused.screen, "paused");
    assert_eq!(paused.briefing_map.as_ref(), Some(&charted));
    app.update();
    // Behind the settings it is not in view, and it is there on the way back.
    assert_eq!(select(&mut app, "settings").briefing_map, None);
    assert_eq!(select(&mut app, "back").briefing_map, Some(charted));
    assert_eq!(sim_tick(&app), held, "no tick ran");
    let dive = select(&mut app, "resume");
    assert_eq!((dive.screen.as_str(), dive.briefing_map), ("dive", None));
    assert!(!app.world().contains_resource::<BriefingMap>());
}

/// The quick dive skips the briefing; its pause screen has the map too. Giving
/// up from there leaves none behind.
#[test]
fn a_dive_without_a_briefing_has_the_map_on_its_pause_screen() {
    let mut app = app(1, SectorLoadMode::Sync);
    go(&mut app, "dive", AppState::Dive);
    step_fixed(&mut app, 2);
    push(&mut app, "pause");
    app.update();
    let map = obs(&app).briefing_map.expect("a map");
    assert_eq!((map.rooms.len(), map.passages.len()), (4, 4));
    go(&mut app, "quit_to_title", AppState::Title);
    assert!(!app.world().contains_resource::<BriefingMap>());
    assert_eq!(obs(&app).briefing_map, None);
}

#[test]
fn it_charts_the_campaigns_sector_and_the_recorders_rooms() {
    let mut app = app(3, SectorLoadMode::Sync);
    go(&mut app, "new_campaign", AppState::Briefing);
    let map = app.world().resource::<BriefingMap>().clone();
    let frame = obs(&app).briefing_map.expect("a map");
    assert_eq!(frame.rooms.iter().map(|r| r.recorders).sum::<u32>(), 3);
    let ready = app.world().resource::<PreparedSector>().layout.content_hash;
    go(&mut app, "start_dive", AppState::Dive);

    let layout = app.world().resource::<SectorLayout>();
    assert!(matches!(layout.source, SectorSource::Generated { .. }));
    assert_eq!(
        layout.content_hash, ready,
        "the dive is in the sector shown"
    );
    assert_eq!(layout.survey, map.survey);
    assert_eq!(
        (layout.spawn, layout.spawn_heading),
        (map.start, map.heading)
    );
    // The sector has an exit; the map does not say where (Q326).
    assert!(layout.extraction.is_some() && map.buoy.is_none());
    let recorders = app.world().resource::<RecorderState>();
    assert_eq!(recorders.contract, 3);
    let mut rooms = vec![0; map.survey.rooms.len()];
    for &r in &layout.recorders {
        rooms[map.survey.room_at(r).expect("a room")] += 1;
    }
    assert_eq!(rooms, map.recorders);
}

/// The chart does not know the side passages and the clefts: they are no passages on the
/// map, and the walls are drawn closed over their mouths.
#[test]
fn no_side_passage_shows() {
    let config = GenConfig::default();
    let (mut spurs, mut clefts) = (0, 0);
    for seed in 0..4 {
        let config = config.for_sector(Seed(seed), 1);
        let Ok(sector) = generate(Seed(seed), 1, &config) else {
            continue;
        };
        let survey = generated_survey(&sector);
        assert_eq!(survey.passages.len(), sector.graph.passages.len());
        let walls = Wireframe::measure(&survey, &sector.volume, &WireDetail::default());
        spurs += sector.carving.spurs.len();
        clefts += sector.carving.clefts.len();
        let blind = (sector.carving.spurs.iter())
            .map(|s| *s.points.last().expect("points"))
            .chain(sector.carving.clefts.iter().map(|c| c.end));
        for end in blind {
            let end = Vec3::new(end.x, end.y, end.z);
            let near = walls
                .shells()
                .flat_map(|s| s.rings.iter().flatten())
                .map(|c| c.distance(end))
                .fold(f32::INFINITY, f32::min);
            assert!(
                near > 4.0,
                "seed {seed}: a wall {near:.1} m from a blind end"
            );
        }
    }
    assert!(spurs >= 4, "only {spurs} side passages to look for");
    assert!(clefts >= 20, "only {clefts} clefts to look for");
}

/// Update until `done`, for at most two minutes of wall time.
fn wait(app: &mut App, done: impl Fn(&World) -> bool) {
    let started = Instant::now();
    while !done(app.world()) {
        assert!(started.elapsed() < Duration::from_secs(120), "hangs");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn the_windowed_game_reads_the_briefing_while_the_sector_is_made() {
    let mut app = app(5, SectorLoadMode::Async);
    go(&mut app, "new_campaign", AppState::Briefing);
    let task = app.world().resource::<SectorTask>();
    assert!(!task.holds_dive(), "nothing waits for it");
    assert_eq!(obs(&app).briefing_map, None, "not charted yet");
    let opened = sim_tick(&app);
    app.update();
    assert!(sim_tick(&app) > opened, "the clock runs on");
    wait(&mut app, |w| w.contains_resource::<BriefingMap>());
    assert!(at(app.world(), AppState::Briefing), "no dive by itself");
    assert!(!app.world().contains_resource::<SectorTask>());
    let hash = app.world().resource::<PreparedSector>().layout.content_hash;
    // Ready: the descent begins at once.
    go(&mut app, "start_dive", AppState::Dive);
    assert_eq!(app.world().resource::<SectorLayout>().content_hash, hash);
}

#[test]
fn a_pilot_in_a_hurry_waits_for_the_same_sector() {
    let mut app = app(5, SectorLoadMode::Async);
    go(&mut app, "new_campaign", AppState::Briefing);
    push(&mut app, "start_dive");
    app.update();
    if let Some(task) = app.world().get_resource::<SectorTask>() {
        assert!(task.holds_dive());
        let held = sim_tick(&app);
        app.update();
        if app.world().contains_resource::<SectorTask>() {
            assert_eq!(sim_tick(&app), held, "the clock is held");
        }
    }
    wait(&mut app, |w| at(w, AppState::Dive));
    let before = sim_tick(&app);
    step_fixed(&mut app, 3);
    assert_eq!(sim_tick(&app), before + 3, "the clock runs again");
}

#[test]
fn leaving_the_briefing_drops_the_work() {
    let mut app = app(5, SectorLoadMode::Async);
    go(&mut app, "new_campaign", AppState::Briefing);
    go(&mut app, "back", AppState::Title);
    app.update();
    assert!(!app.world().contains_resource::<SectorTask>());
    assert!(!app.world().contains_resource::<BriefingMap>());
    // A single dive is in another sector: its own map, not the campaign's.
    go(&mut app, "new_dive", AppState::Briefing);
    wait(&mut app, |w| w.contains_resource::<BriefingMap>());
    assert_eq!(
        app.world().resource::<PreparedSector>().layout.source,
        SectorSource::Test
    );
}

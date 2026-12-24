//! Q248: the campaign, driven headlessly through `UiCommand`s only.
//!
//! * a whole campaign: each sector is generated from the campaign seed and
//!   the sectors cleared; only a fulfilled contract clears one; the last one
//!   completes it;
//! * a lost sub or a dive given up ends it, and its bottle of air is one for
//!   all its dives (Q326); under the rules before that, a lost contract is
//!   dived again in the same sector;
//! * a single dive beside a campaign leaves it alone;
//! * `load_campaign` restores a save, and the save file is read as that
//!   command and rewritten when the campaign changes;
//! * a session that loaded a campaign is deterministic and replays bit for
//!   bit through the binary.
//! * Moss teaches in the first and every other campaign (Q327);
//! * the first campaign of a seed dives the sectors `--sector generated:N`
//!   dives, and the windowed game's async sector load takes the campaign's
//!   sector.

use std::process::Command;

use bevy::prelude::*;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::campaign::store::{CampaignStore, save, save_on_change};
use pinger::campaign::{Campaign, campaign_seed};
use pinger::command::{PendingCommands, RecordedCommands};
use pinger::flow::{ExtractionRequested, GameText};
use pinger::perception::MossComms;
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::trench::sector::SectorTask;
use pinger::trench::{SectorChoice, SectorLayout, SectorLoadMode, SectorRequest, SectorSource};
use pinger::{AppState, LaunchOptions, RuntimeMode};
use pinger_agent_protocol::{
    AirLamp, CampaignRun, CampaignSave, CampaignStatus, Channel, Observation, PilotAction, PingRec,
    UiCommand,
};
use pinger_core::Seed;

const SEED: u64 = 1;

fn app(opts: LaunchOptions) -> App {
    headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        wave_threads: Some(1),
        ..opts
    })
}

fn state(app: &App) -> AppState {
    *app.world().resource::<State<AppState>>().get()
}

fn obs(app: &App) -> Observation {
    pinger::agent::observe::observation(app.world(), Channel::Fair, &Default::default())
}

/// Send `cmd` and run until the screen is `want`.
fn go(app: &mut App, cmd: UiCommand, want: AppState) -> Observation {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(cmd);
    run_until(
        app,
        move |w| *w.resource::<State<AppState>>().get() == want,
        5,
    )
    .unwrap_or_else(|| panic!("{want:?} not reached"));
    obs(app)
}

fn select(id: &str) -> UiCommand {
    UiCommand::Select { id: id.into() }
}

fn ids(obs: &Observation) -> Vec<&str> {
    obs.ui
        .as_ref()
        .expect("ui")
        .items
        .iter()
        .map(|i| i.id.as_str())
        .collect()
}

fn body(obs: &Observation) -> String {
    obs.ui.as_ref().expect("ui").body.join("\n")
}

fn status(obs: &Observation) -> CampaignStatus {
    obs.campaign.expect("a campaign")
}

fn to_title(app: &mut App) -> Observation {
    run_until(
        app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Title,
        10,
    )
    .expect("title");
    obs(app)
}

/// The dive's sector: where it came from and its content.
fn sector(app: &App) -> (SectorSource, u64) {
    let l = app.world().resource::<SectorLayout>();
    (l.source, l.content_hash)
}

/// From a dive: dock with `recorders` aboard, through the extraction, to
/// the debrief.
fn extract(app: &mut App, recorders: u32) -> Observation {
    step_fixed(app, 30);
    app.world_mut()
        .insert_resource(ExtractionRequested { recorders });
    run_until(
        app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Extraction,
        3,
    )
    .expect("extraction");
    go(app, select("continue"), AppState::Debrief)
}

/// The rules before Q326, under which a lost sub or an abandoned dive leaves
/// the contract standing (what recordings from before it keep).
fn old_rules(app: &mut App) {
    pinger::tuning::apply_tunable_text(app.world_mut(), "flow", "(loss_ends_campaign: false)")
        .expect("override");
}

#[test]
fn a_campaign_advances_a_sector_for_each_fulfilled_contract() {
    let mut app = app(LaunchOptions {
        seed: SEED,
        ..Default::default()
    });
    old_rules(&mut app);
    let text = GameText::default();
    let title = to_title(&mut app);
    // No campaign yet: nothing to continue, and none in the observation.
    assert_eq!(
        ids(&title),
        [
            "new_campaign",
            "new_dive",
            "dive",
            "settings",
            "credits",
            "exit_to_desktop"
        ]
    );
    assert_eq!(title.campaign, None);

    // A new campaign: the briefing of sector 1 of 3.
    let brief = go(&mut app, select("new_campaign"), AppState::Briefing);
    assert!(body(&brief).contains("SECTOR 1 OF 3"), "{}", body(&brief));
    // Why the pilot is there (Q321).
    assert!(
        body(&brief).contains("WE LOST THE TERN'S LINK HERE"),
        "{}",
        body(&brief)
    );
    assert!(body(&brief).contains("RECOVER THE 3 RECORDERS"));
    let s = status(&brief);
    assert!(s.active && !s.complete);
    assert_eq!((s.sector, s.sectors, s.dives, s.lost), (0, 3, 0, 0));
    let seed = campaign_seed(Seed(SEED), 0);
    assert_eq!(
        app.world().resource::<Campaign>().run.expect("run").seed,
        seed.0
    );

    // Its dive is the campaign's generated sector 0, whatever dive.ron says
    // (the default: the test sector).
    go(&mut app, select("start_dive"), AppState::Dive);
    let (first, first_hash) = sector(&app);
    assert!(
        matches!(first, SectorSource::Generated { campaign, index: 0, .. } if campaign == seed),
        "{first:?}"
    );
    assert_eq!(status(&obs(&app)).dives, 1);

    // A partial haul: the contract stands.
    let debrief = extract(&mut app, 2);
    let ui = debrief.ui.as_ref().expect("ui");
    assert_eq!(ui.title, text.debrief.partial_title);
    assert!(
        body(&debrief).contains("THE CONTRACT FOR SECTOR 1 OF 3 STANDS"),
        "{}",
        body(&debrief)
    );
    assert_eq!(ids(&debrief), ["new_dive", "title"]);
    assert_eq!(ui.items[0].label, "DIVE AGAIN");
    let s = status(&debrief);
    assert_eq!((s.sector, s.dives, s.lost, s.recorders), (0, 1, 0, 2));

    // Advance takes the first item: the same sector's briefing, and the
    // same map.
    let brief = go(&mut app, UiCommand::Advance, AppState::Briefing);
    assert!(body(&brief).contains("SECTOR 1 OF 3"), "{}", body(&brief));
    assert_eq!(status(&brief).dives, 1);
    go(&mut app, UiCommand::Advance, AppState::Dive);
    assert_eq!(sector(&app), (first, first_hash));

    // The whole contract: the sector is cleared.
    let debrief = extract(&mut app, 3);
    assert_eq!(
        debrief.ui.as_ref().expect("ui").title,
        text.debrief.extracted_title
    );
    assert!(
        body(&debrief).contains("SECTOR CLEARED. NEXT: SECTOR 2 OF 3"),
        "{}",
        body(&debrief)
    );
    assert_eq!(
        debrief.ui.as_ref().expect("ui").items[0].label,
        "NEXT SECTOR"
    );
    let s = status(&debrief);
    assert_eq!((s.sector, s.dives, s.recorders), (1, 2, 5));

    // Sector 2 is another map, one index on (the threat dial and the
    // Listener's tiers go by it).
    let brief = go(&mut app, select("new_dive"), AppState::Briefing);
    assert!(body(&brief).contains("SECTOR 2 OF 3"), "{}", body(&brief));
    go(&mut app, select("start_dive"), AppState::Dive);
    let (second, second_hash) = sector(&app);
    assert!(
        matches!(second, SectorSource::Generated { campaign, index: 1, .. } if campaign == seed),
        "{second:?}"
    );
    assert_ne!(second_hash, first_hash);
    assert_eq!(
        pinger::ai::sector_index(app.world().get_resource::<SectorLayout>()),
        1
    );

    // Abandoned: nothing cleared, no sub lost. Leaving for the title keeps
    // the campaign, and the title offers to continue it, first.
    let debrief = go(&mut app, select("abandon_dive"), AppState::Debrief);
    let s = status(&debrief);
    assert_eq!((s.sector, s.dives, s.lost), (1, 3, 0));
    let title = go(&mut app, select("title"), AppState::Title);
    assert_eq!(ids(&title)[..2], ["continue_campaign", "new_campaign"]);
    assert!(
        title.ui.as_ref().expect("ui").items[0]
            .label
            .contains("SECTOR 2 OF 3")
    );
    assert!(!status(&title).active);

    // Advance on the title continues; clear sectors 2 and 3.
    go(&mut app, UiCommand::Advance, AppState::Briefing);
    go(&mut app, select("start_dive"), AppState::Dive);
    assert_eq!(sector(&app), (second, second_hash));
    extract(&mut app, 3);
    go(&mut app, UiCommand::Advance, AppState::Briefing);
    go(&mut app, UiCommand::Advance, AppState::Dive);
    assert!(
        matches!(sector(&app).0, SectorSource::Generated { index: 2, .. }),
        "{:?}",
        sector(&app)
    );
    let done = extract(&mut app, 3);
    let ui = done.ui.as_ref().expect("ui");
    assert_eq!(ui.title, text.debrief.campaign_complete_title);
    assert!(
        body(&done).contains("ALL 3 SECTORS CLEARED. DIVES 5"),
        "{}",
        body(&done)
    );
    assert_eq!(ids(&done), ["play_recorder", "title"]);
    let s = status(&done);
    assert!(s.complete);
    assert_eq!((s.sector, s.dives, s.recorders), (3, 5, 11));

    // The story's end (Q321): the Tern's last recorder, its transcript on
    // screen while it plays; back to the debrief after.
    let screen = |app: &App| obs(app).screen;
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Advance);
    step_fixed(&mut app, 2);
    assert_eq!(screen(&app), "recorder");
    let rec = obs(&app);
    let ui = rec.ui.as_ref().expect("ui");
    assert_eq!(ui.title, text.debrief.ending_title);
    assert_eq!(ui.body, text.debrief.ending_lines);
    assert!(body(&rec).contains("TELL MOSS"), "{}", body(&rec));
    assert_eq!(ids(&rec), ["back"]);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Back);
    step_fixed(&mut app, 2);
    assert_eq!(screen(&app), "debrief");
    assert_eq!(state(&app), AppState::Debrief);

    // A complete campaign has no next dive; the title has nothing to
    // continue, and a new campaign has other sectors.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(select("new_dive"));
    step_fixed(&mut app, 3);
    assert_eq!(state(&app), AppState::Debrief);
    let title = go(&mut app, select("title"), AppState::Title);
    assert_eq!(ids(&title)[0], "new_campaign");
    assert!(status(&title).complete);
    let brief = go(&mut app, UiCommand::Advance, AppState::Briefing);
    assert!(body(&brief).contains("SECTOR 1 OF 3"), "{}", body(&brief));
    let c = *app.world().resource::<Campaign>();
    assert_eq!(c.begun, 2);
    assert_eq!(
        c.run.expect("run"),
        CampaignRun {
            seed: campaign_seed(Seed(SEED), 1).0,
            ..Default::default()
        }
    );
}

#[test]
fn before_q326_a_lost_sub_is_counted_and_the_sector_stands() {
    let mut app = app(LaunchOptions {
        seed: SEED,
        ..Default::default()
    });
    old_rules(&mut app);
    pinger::tuning::apply_tunable_text(app.world_mut(), "resources", "(battery_capacity_wh: 0.5)")
        .expect("override");
    to_title(&mut app);
    go(&mut app, select("new_campaign"), AppState::Briefing);
    go(&mut app, select("start_dive"), AppState::Dive);
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Debrief,
        120 * 60,
    )
    .expect("the battery dies");
    let debrief = obs(&app);
    let s = status(&debrief);
    assert_eq!((s.sector, s.dives, s.lost), (0, 1, 1));
    assert_eq!(ids(&debrief), ["new_dive", "title"]);
    assert!(
        body(&debrief).contains("THE CONTRACT FOR SECTOR 1 OF 3 STANDS"),
        "{}",
        body(&debrief)
    );
}

/// Q326: one life. The sub lost, the campaign is over: the debrief offers a
/// new one, with other maps, and the title nothing to continue.
#[test]
fn a_lost_sub_ends_the_campaign() {
    let mut app = app(LaunchOptions {
        seed: SEED,
        ..Default::default()
    });
    pinger::tuning::apply_tunable_text(app.world_mut(), "resources", "(battery_capacity_wh: 0.5)")
        .expect("override");
    to_title(&mut app);
    let brief = go(&mut app, select("new_campaign"), AppState::Briefing);
    assert!(
        body(&brief).contains("ONE DRONE FOR ALL 3 SECTORS"),
        "{}",
        body(&brief)
    );
    go(&mut app, select("start_dive"), AppState::Dive);
    let first = sector(&app);
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Debrief,
        120 * 60,
    )
    .expect("the battery dies");
    let debrief = obs(&app);
    let s = status(&debrief);
    assert!(s.over && !s.complete);
    assert_eq!((s.sector, s.dives, s.lost), (0, 1, 1));
    assert_eq!(ids(&debrief), ["new_campaign", "title"]);
    assert!(
        body(&debrief).contains("THE CAMPAIGN ENDS HERE, IN SECTOR 1 OF 3"),
        "{}",
        body(&debrief)
    );
    // No diving it again.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(select("new_dive"));
    step_fixed(&mut app, 3);
    assert_eq!(state(&app), AppState::Debrief);
    // A new one, straight from the debrief: from sector 1, on other maps.
    let brief = go(&mut app, UiCommand::Advance, AppState::Briefing);
    let s = status(&brief);
    assert!(s.active && !s.over);
    assert_eq!((s.sector, s.dives, s.lost), (0, 0, 0));
    go(&mut app, select("start_dive"), AppState::Dive);
    assert_ne!(sector(&app).1, first.1);
}

/// Q326: giving up is losing, by the pause menu's one item for it (and by the
/// one it no longer shows).
#[test]
fn giving_up_a_campaign_dive_ends_the_campaign() {
    for (id, to) in [
        ("abandon_dive", AppState::Debrief),
        ("quit_to_title", AppState::Title),
    ] {
        let mut app = app(LaunchOptions {
            seed: SEED,
            ..Default::default()
        });
        to_title(&mut app);
        go(&mut app, select("new_campaign"), AppState::Briefing);
        go(&mut app, select("start_dive"), AppState::Dive);
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(select("pause"));
        app.update();
        app.update();
        let paused = obs(&app);
        assert_eq!(ids(&paused), ["resume", "settings", "abandon_dive"]);
        let items = &paused.ui.as_ref().expect("ui").items;
        assert!(items[2].label.contains("ENDS THE CAMPAIGN"), "{items:?}");
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(select("resume"));
        app.update();
        app.update();
        let out = go(&mut app, select(id), to);
        assert!(status(&out).over, "{id}");
        if to == AppState::Debrief {
            go(&mut app, select("title"), AppState::Title);
        }
        // Nothing to continue.
        assert_eq!(ids(&obs(&app))[0], "new_campaign", "{id}");
    }
}

/// Q326: one bottle of air for all the campaign's dives.
#[test]
fn the_bottle_is_one_for_the_whole_campaign() {
    let mut app = app(LaunchOptions {
        seed: SEED,
        ..Default::default()
    });
    pinger::tuning::apply_tunable_text(app.world_mut(), "resources", "(o2_use_pct_per_min: 360.0)")
        .expect("override");
    let lamp = |app: &App| {
        let hud = obs(app).hud.expect("hud");
        hud.cargo.expect("cargo").air
    };
    to_title(&mut app);
    go(&mut app, select("new_campaign"), AppState::Briefing);
    go(&mut app, select("start_dive"), AppState::Dive);
    step_fixed(&mut app, 6 * 60);
    assert_eq!(lamp(&app), AirLamp::Ready);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::CallAir);
    step_fixed(&mut app, 2);
    assert_eq!(lamp(&app), AirLamp::Coming);
    assert!(status(&obs(&app)).bottle_used);
    extract(&mut app, 3);
    let brief = go(&mut app, UiCommand::Advance, AppState::Briefing);
    assert!(status(&brief).bottle_used);
    assert!(body(&brief).contains("NO DRONE LEFT"), "{}", body(&brief));
    go(&mut app, select("start_dive"), AppState::Dive);
    step_fixed(&mut app, 6 * 60);
    assert_eq!(lamp(&app), AirLamp::Spent);
    let cargo = obs(&app).hud.expect("hud").cargo.expect("cargo");
    assert!(!cargo.air_callable);
    // Q327: asked for another, Moss says that there is none; not before.
    assert!(!moss_said(&app).contains(&"bottle_none".to_string()));
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::CallAir);
    step_fixed(&mut app, 6 * 60);
    assert!(
        moss_said(&app).contains(&"bottle_none".to_string()),
        "{:?}",
        moss_said(&app)
    );
}

/// The ids of what Moss has said this dive.
/// Q338, the browser edition (`--demo`): the first dive only. It can be tried
/// again, in the same cave and with its bottle; cleared, it points to the full
/// game and leaves nothing to continue.
#[test]
fn the_demo_is_the_first_dive_until_it_is_cleared() {
    let mut app = app(LaunchOptions {
        seed: SEED,
        demo: true,
        ..Default::default()
    });
    let title = to_title(&mut app);
    assert_eq!(
        ids(&title),
        ["new_campaign", "settings", "credits", "exit_to_desktop"]
    );
    go(&mut app, select("new_campaign"), AppState::Briefing);
    go(&mut app, select("start_dive"), AppState::Dive);
    let first = sector(&app);
    app.world_mut().resource_mut::<Campaign>().use_bottle();

    // Given up: the same dive again, as it was.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(select("abandon_dive"));
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Debrief,
        5,
    )
    .expect("debrief");
    let debrief = obs(&app);
    assert_eq!(ids(&debrief), ["new_dive", "title"]);
    let s = status(&debrief);
    assert!(!s.over && !s.bottle_used, "{s:?}");
    go(&mut app, select("new_dive"), AppState::Briefing);
    go(&mut app, select("start_dive"), AppState::Dive);
    assert_eq!(sector(&app), first);

    // Left for the title: it waits there.
    app.world_mut().resource_mut::<Campaign>().use_bottle();
    let title = go(&mut app, select("quit_to_title"), AppState::Title);
    assert_eq!(ids(&title)[0], "continue_campaign");
    assert!(!status(&title).bottle_used);
    go(&mut app, select("continue_campaign"), AppState::Briefing);
    go(&mut app, select("start_dive"), AppState::Dive);

    // Cleared: the end of this edition, not the end of the story.
    let debrief = extract(&mut app, 3);
    let s = status(&debrief);
    assert!(s.sector == 1 && !s.complete && !s.over, "{s:?}");
    let text = body(&debrief);
    assert!(
        text.contains("THE FULL GAME HOLDS TWO MORE DIVES"),
        "{text}"
    );
    assert!(!text.contains("NEXT: SECTOR"), "{text}");
    assert_eq!(ids(&debrief), ["title"]);
    // No way on by command either.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(select("new_dive"));
    step_fixed(&mut app, 5);
    assert_eq!(state(&app), AppState::Debrief);
    let title = go(&mut app, select("title"), AppState::Title);
    assert_eq!(ids(&title)[0], "new_campaign");
    // Playing it once more starts over, in new waters.
    go(&mut app, select("new_campaign"), AppState::Briefing);
    go(&mut app, select("start_dive"), AppState::Dive);
    assert_ne!(sector(&app), first);
}

fn moss_said(app: &App) -> Vec<String> {
    let lines = &app.world().resource::<GameText>().moss.lines;
    let said = &app.world().resource::<MossComms>().said;
    said.iter().map(|(_, i)| lines[*i].id.clone()).collect()
}

/// Q327: the story opens every campaign, but Moss teaches only in the first
/// and every other one.
#[test]
fn moss_teaches_in_the_first_and_every_other_campaign() {
    let mut app = app(LaunchOptions {
        seed: SEED,
        ..Default::default()
    });
    to_title(&mut app);
    go(&mut app, select("new_campaign"), AppState::Briefing);
    for campaign in 1..=3 {
        go(&mut app, select("start_dive"), AppState::Dive);
        step_fixed(&mut app, 30 * 60);
        let said = moss_said(&app);
        assert_eq!(said[0], "story_1", "campaign {campaign}: {said:?}");
        assert_eq!(
            said.contains(&"teach_scope".to_string()),
            campaign % 2 == 1,
            "campaign {campaign}: {said:?}"
        );
        go(&mut app, select("abandon_dive"), AppState::Debrief);
        go(&mut app, UiCommand::Advance, AppState::Briefing);
    }
}

#[test]
fn a_single_dive_leaves_the_campaign_alone() {
    let mut app = app(LaunchOptions {
        seed: SEED,
        ..Default::default()
    });
    to_title(&mut app);
    go(&mut app, select("new_campaign"), AppState::Briefing);
    go(&mut app, select("back"), AppState::Title);
    let before = *app.world().resource::<Campaign>();
    assert!(before.run.is_some() && !before.active);

    // A single dive: the test sector's briefing and the test sector.
    let brief = go(&mut app, select("new_dive"), AppState::Briefing);
    assert!(body(&brief).contains("TEST SECTOR"), "{}", body(&brief));
    assert!(!status(&brief).active);
    go(&mut app, select("start_dive"), AppState::Dive);
    assert_eq!(sector(&app).0, SectorSource::Test);
    let debrief = extract(&mut app, 3);
    // An ordinary debrief, and nothing counted.
    assert_eq!(ids(&debrief), ["title", "new_dive"]);
    assert!(!body(&debrief).contains("SECTOR"), "{}", body(&debrief));
    let title = go(&mut app, UiCommand::Advance, AppState::Title);
    assert_eq!(*app.world().resource::<Campaign>(), before);
    // The quick dive too.
    assert_eq!(ids(&title)[0], "continue_campaign");
    go(&mut app, select("dive"), AppState::Dive);
    assert_eq!(sector(&app).0, SectorSource::Test);
    assert_eq!(*app.world().resource::<Campaign>(), before);
}

fn saved() -> CampaignSave {
    CampaignSave {
        begun: 4,
        run: Some(CampaignRun {
            seed: 0x0123_4567_89ab_cdef,
            sector: 1,
            dives: 6,
            lost: 3,
            recorders: 7,
            bottle_used: true,
            over: false,
        }),
    }
}

#[test]
fn the_save_file_is_read_as_a_command_and_rewritten_on_change() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("campaign-save");
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("campaign.ron");
    save(&path, saved()).expect("write");

    // Headless with --campaign-save: read (only), as a load_campaign
    // command on the first tick, so a recording holds the save.
    let mut app = app(LaunchOptions {
        seed: SEED,
        campaign_save: Some(path.clone()),
        ..Default::default()
    });
    assert!(app.world().get_resource::<CampaignStore>().is_none());
    let title = to_title(&mut app);
    let log = &app.world().resource::<RecordedCommands>().0;
    assert!(
        log.get(1)
            .expect("tick 1")
            .ui
            .contains(&UiCommand::LoadCampaign { save: saved() })
    );
    assert_eq!(app.world().resource::<Campaign>().save(), saved());
    assert_eq!(ids(&title)[0], "continue_campaign");
    let s = status(&title);
    assert_eq!((s.sector, s.dives, s.lost, s.recorders), (1, 6, 3, 7));

    // Continuing dives the saved campaign's sector.
    let brief = go(&mut app, select("continue_campaign"), AppState::Briefing);
    assert!(body(&brief).contains("SECTOR 2 OF 3"), "{}", body(&brief));
    // Its bottle of air was used in an earlier dive (Q326).
    assert!(body(&brief).contains("NO DRONE LEFT"), "{}", body(&brief));
    go(&mut app, select("start_dive"), AppState::Dive);
    assert!(
        matches!(
            sector(&app).0,
            SectorSource::Generated { campaign, index: 1, .. }
                | SectorSource::Fallback { campaign, index: 1, .. }
                if campaign == Seed(0x0123_4567_89ab_cdef)
        ),
        "{:?}",
        sector(&app)
    );
    // In a dive a load is refused.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::LoadCampaign {
            save: CampaignSave::default(),
        });
    step_fixed(&mut app, 3);
    assert_eq!(
        app.world().resource::<Campaign>().run.map(|r| r.dives),
        Some(7)
    );
    // The headless run never wrote the file.
    assert_eq!(pinger::campaign::store::load(&path), Ok(Some(saved())));

    // Saving: a store rewrites the file when the campaign changes (and not
    // before).
    let out = dir.join("out.ron");
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<Campaign>()
        .insert_resource(CampaignStore { path: out.clone() })
        .add_systems(Last, save_on_change);
    app.update();
    app.world_mut().resource_mut::<Campaign>().active = true;
    app.update();
    assert!(!out.exists(), "nothing a save holds changed");
    app.world_mut().resource_mut::<Campaign>().begin(Seed(9));
    app.update();
    let written = pinger::campaign::store::load(&out)
        .expect("read")
        .expect("written");
    assert_eq!(written, app.world().resource::<Campaign>().save());
    assert_eq!(written.begun, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Load a campaign, continue it, abandon the dive, back to the title.
fn loaded_run(seed: u64) -> AgentSession {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, seed);
    cfg.wave_threads = Some(1);
    cfg.salient = Vec::new();
    let mut s = AgentSession::new(cfg).expect("session");
    let ui = |s: &mut AgentSession, cmd: UiCommand, want: &str| {
        s.act(cmd);
        for _ in 0..5 {
            s.step(1);
            if s.observe().screen == want {
                return;
            }
        }
        panic!("{want} not reached: {}", s.observe().screen);
    };
    s.step(3);
    ui(&mut s, UiCommand::LoadCampaign { save: saved() }, "title");
    ui(&mut s, select("continue_campaign"), "briefing");
    ui(&mut s, select("start_dive"), "dive");
    s.step(120);
    ui(&mut s, select("abandon_dive"), "debrief");
    let o = s.observe();
    assert_eq!(status(&o).dives, 7);
    ui(&mut s, select("title"), "title");
    s.step(60);
    s
}

#[test]
fn a_loaded_campaign_is_deterministic_and_replays() {
    let (a, b) = (loaded_run(8), loaded_run(8));
    assert_eq!(a.checkpoints(), b.checkpoints(), "same commands, same run");
    assert_eq!(a.checksum(), b.checksum());
    // The campaign is in the checksum.
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, 8);
    cfg.wave_threads = Some(1);
    let mut plain = AgentSession::new(cfg.clone()).expect("session");
    let mut loaded = AgentSession::new(cfg).expect("session");
    plain.step(300);
    loaded.act(UiCommand::LoadCampaign { save: saved() });
    loaded.step(300);
    assert_ne!(plain.checksum(), loaded.checksum());

    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("campaign-replay");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("campaign.pingrec");
    a.save_replay(&path).expect("save");
    PingRec::load(&path).expect("load");
    let out = Command::new(env!("CARGO_BIN_EXE_pinger"))
        .args(["--headless", "cpu", "--replay"])
        .arg(&path)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn pinger");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("replay ok"), "{stdout}");
    assert!(
        stdout.contains(&format!("checksum={}", a.checksum())),
        "{stdout}"
    );
}

/// Campaign 0 of a run seed dives the sectors `--sector generated:N` dives
/// for that seed, so the playtest matrices by sector index measure the
/// campaign's sectors.
#[test]
fn the_first_campaign_dives_the_sectors_of_the_sector_option() {
    let mut pinned = app(LaunchOptions {
        seed: SEED,
        dive: true,
        sector: Some(SectorChoice::generated(1)),
        ..Default::default()
    });
    run_until(
        &mut pinned,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("dive");

    let mut app = app(LaunchOptions {
        seed: SEED,
        ..Default::default()
    });
    to_title(&mut app);
    go(
        &mut app,
        UiCommand::LoadCampaign {
            save: CampaignSave {
                begun: 1,
                run: Some(CampaignRun {
                    seed: campaign_seed(Seed(SEED), 0).0,
                    sector: 1,
                    ..Default::default()
                }),
            },
        },
        AppState::Title,
    );
    go(&mut app, select("continue_campaign"), AppState::Briefing);
    go(&mut app, select("start_dive"), AppState::Dive);
    assert_eq!(sector(&app), sector(&pinned));
}

/// The windowed path on a headless app: a campaign's `start_dive` generates
/// the campaign's sector off the main thread with the clock held, and the
/// dive is in it.
#[test]
fn the_windowed_game_loads_the_campaigns_sector() {
    let mut app = app(LaunchOptions {
        seed: SEED,
        ..Default::default()
    });
    app.insert_resource(SectorLoadMode::Async);
    to_title(&mut app);
    go(&mut app, select("new_campaign"), AppState::Briefing);
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(select("start_dive"));
    run_until(&mut app, |w| w.contains_resource::<SectorTask>(), 10).expect("a task");
    let want = campaign_seed(Seed(SEED), 0);
    assert!(
        matches!(
            app.world().resource::<SectorTask>().request(),
            SectorRequest::Generated { campaign, index: 0, .. } if *campaign == want
        ),
        "{:?}",
        app.world().resource::<SectorTask>().request()
    );
    let started = std::time::Instant::now();
    while app.world().contains_resource::<SectorTask>() {
        assert!(started.elapsed().as_secs() < 120, "generation hangs");
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Dive,
        5,
    )
    .expect("dive");
    assert!(
        matches!(sector(&app).0, SectorSource::Generated { campaign, index: 0, .. } if campaign == want),
        "{:?}",
        sector(&app)
    );
    assert_eq!(status(&obs(&app)).dives, 1);
}

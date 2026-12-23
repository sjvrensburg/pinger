//! P6-01: the dive flow and the fail states, driven headlessly through
//! `UiCommand`s, `PilotCommand`s and tunables only.
//!
//! * every screen path (title, briefing, dive, extraction, debrief) through
//!   `Select` / `Advance` / `Back`, with the screen model in the observation;
//! * each fail state (hull, O2, CO2, battery; the Listener is in
//!   `ai_listener.rs`) with its death sequence, debrief cause line and
//!   observation;
//! * a whole title → dive → fail → debrief → title run is deterministic and
//!   replays bit for bit through the binary.
//!
//! The GPU screenshot of the briefing and a debrief is `#[ignore]`d
//! (`PINGER_GPU_TESTS=1`); `PINGER_FLOW_PNG_DIR=dir` keeps its images.

use std::process::Command;

use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::command::PendingCommands;
use pinger::flow::{DeathSequence, DeathStyle, ExtractionRequested, FlowTuning, GameText};
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::tuning::Tuned;
use pinger::{AppState, LaunchOptions, RuntimeMode};
use pinger_agent_protocol::{
    DebriefReport, DiveEndCause, DiveOutcome, GameEventKind, Observation, PilotCommand, PingRec,
    SettingRange, SettingValue, UiCommand,
};

const HZ: u64 = 60;

fn session(seed: u64, tunables: &[(&str, &str)]) -> AgentSession {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, seed);
    cfg.wave_threads = Some(1);
    cfg.salient = Vec::new();
    for (name, text) in tunables {
        cfg.tunables.insert((*name).into(), (*text).into());
    }
    AgentSession::new(cfg).expect("session")
}

fn ui(s: &mut AgentSession, cmd: UiCommand) -> Observation {
    s.act(cmd);
    s.step(2);
    s.observe()
}

fn select(s: &mut AgentSession, id: &str) -> Observation {
    ui(s, UiCommand::Select { id: id.into() })
}

fn to_title(s: &mut AgentSession) -> Observation {
    for _ in 0..10 {
        if s.observe().screen == "title" {
            break;
        }
        s.step(1);
    }
    let obs = s.observe();
    assert_eq!(obs.screen, "title");
    obs
}

fn ids(obs: &Observation) -> Vec<String> {
    obs.ui
        .as_ref()
        .expect("ui")
        .items
        .iter()
        .map(|i| i.id.clone())
        .collect()
}

/// Title → briefing → dive, through the menus.
fn brief_and_dive(s: &mut AgentSession) {
    to_title(s);
    assert_eq!(select(s, "new_dive").screen, "briefing");
    assert_eq!(select(s, "start_dive").screen, "dive");
}

// --- screens ----------------------------------------------------------------

#[test]
fn every_screen_is_data_and_navigable_by_ui_commands() {
    let mut s = session(3, &[]);
    let title = to_title(&mut s);
    let model = title.ui.clone().expect("the screen model is observed");
    assert_eq!(
        (model.id.as_str(), model.title.as_str()),
        ("title", "PINGER")
    );
    assert_eq!(
        ids(&title),
        [
            "new_campaign",
            "new_dive",
            "dive",
            "settings",
            "credits",
            "sandbox",
            "exit_to_desktop"
        ]
    );
    assert!(!model.back);
    let ring = &model.settings[0];
    assert_eq!(ring.key, "access.bearing_ring");
    assert_eq!(
        (&ring.value, &ring.range),
        (&SettingValue::Bool(false), &SettingRange::Toggle)
    );
    assert!(title.debrief.is_none() && title.dive_end.is_none());

    // Unknown ids and Back do nothing on the title.
    assert_eq!(select(&mut s, "no_such_item").screen, "title");
    assert_eq!(ui(&mut s, UiCommand::Back).screen, "title");

    // The briefing: the contract, from assets/text/briefing.ron.
    let b = select(&mut s, "new_dive");
    assert_eq!(b.screen, "briefing");
    let model = b.ui.clone().expect("ui");
    assert_eq!(model.id, "briefing");
    assert_eq!(model.title, GameText::default().briefing.title);
    assert!(
        model
            .body
            .iter()
            .any(|l| l.contains("RECOVER THE 3 RECORDERS")),
        "{:?}",
        model.body
    );
    assert!(model.body.iter().any(|l| l.contains("LIFT YOU")));
    assert_eq!(ids(&b), ["start_dive", "back"]);
    assert!(model.back);
    assert!(b.hud.is_none(), "no gauges before the dive");
    // A setting changes from any screen, and the model shows it.
    let set = ui(
        &mut s,
        UiCommand::SetSetting {
            key: "access.bearing_ring".into(),
            value: SettingValue::Bool(true),
        },
    );
    assert_eq!(
        set.ui.expect("ui").settings[0].value,
        SettingValue::Bool(true)
    );

    // Back, by command and by item. (Advance on the title takes its first
    // item, a campaign: `campaign.rs`.)
    assert_eq!(ui(&mut s, UiCommand::Back).screen, "title");
    assert_eq!(select(&mut s, "new_dive").screen, "briefing");
    assert_eq!(select(&mut s, "back").screen, "title");
    assert_eq!(select(&mut s, "new_dive").screen, "briefing");
    // The title's quick dive is not an item here.
    assert_eq!(select(&mut s, "dive").screen, "briefing");
    let d = ui(&mut s, UiCommand::Advance);
    assert_eq!(d.screen, "dive");
    let model = d.ui.expect("ui");
    assert_eq!((model.title.as_str(), model.items.len()), ("DIVE", 0));
    assert!(d.hud.is_some());
    let events: Vec<String> = s
        .events()
        .iter()
        .filter_map(|e| match &e.kind {
            GameEventKind::ScreenChanged { screen } => Some(screen.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        events,
        [
            "title", "briefing", "title", "briefing", "title", "briefing", "dive"
        ]
    );
}

#[test]
fn the_quick_dive_and_dive_flag_skip_the_briefing() {
    let mut s = session(3, &[]);
    to_title(&mut s);
    assert_eq!(select(&mut s, "dive").screen, "dive");

    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive: true,
        wave_threads: Some(1),
        ..Default::default()
    });
    run_until(
        &mut app,
        |w| *w.resource::<bevy::prelude::State<AppState>>().get() == AppState::Dive,
        10,
    )
    .expect("--dive goes straight to the dive");
}

/// From a dive that ends, the debrief's items lead back.
#[test]
fn the_debrief_leads_to_a_new_briefing_or_the_title() {
    // O2 for 2 s.
    let mut s = session(4, &[("resources", "(o2_use_pct_per_min: 3000.0)")]);
    brief_and_dive(&mut s);
    let debrief = run_to_debrief(&mut s);
    assert_eq!(ids(&debrief), ["title", "new_dive"]);
    assert!(debrief.ui.as_ref().expect("ui").back);
    // Unknown ids do nothing.
    assert_eq!(select(&mut s, "start_dive").screen, "debrief");
    let b = select(&mut s, "new_dive");
    assert_eq!(b.screen, "briefing");
    assert!(
        b.dive_end.is_none() && b.debrief.is_none(),
        "a new dive starts clean"
    );
    // Dive again: no saves, a fresh sub (full O2 until it runs out again).
    let d = select(&mut s, "start_dive");
    assert_eq!(d.screen, "dive");
    assert!(d.hud.expect("hud").o2_pct > 90.0);
    assert!(d.dive_end.is_none());
    run_to_debrief(&mut s);
    assert_eq!(ui(&mut s, UiCommand::Back).screen, "title");
    // And once more, leaving with Advance.
    brief_and_dive(&mut s);
    run_to_debrief(&mut s);
    assert_eq!(ui(&mut s, UiCommand::Advance).screen, "title");
}

/// Run until the dive ends, then through the death sequence to the debrief.
/// Checks the dive-over screen on the way; returns the debrief observation.
fn run_to_debrief(s: &mut AgentSession) -> Observation {
    let mut ended = None;
    for _ in 0..600 {
        s.step(10);
        let obs = s.observe();
        if obs.dive_end.is_some() {
            ended = Some(obs);
            break;
        }
    }
    let obs = ended.expect("the dive ends");
    let end = obs.dive_end.expect("dive_end");
    assert_eq!(obs.screen, "dive", "the death sequence plays in the dive");
    let model = obs.ui.expect("ui");
    assert_eq!(model.title, "DIVE OVER");
    assert_eq!(
        model.body,
        [GameText::default()
            .debrief
            .cause(end.cause)
            .headline
            .clone()]
    );
    let seq = *s
        .world()
        .get_resource::<DeathSequence>()
        .expect("the death sequence runs");
    assert_eq!((seq.cause, seq.started_tick), (end.cause, end.tick));
    assert_eq!(seq.style, DeathStyle::of(end.cause));
    let death_ticks = s.world().resource::<Tuned<FlowTuning>>().death_ticks();
    assert_eq!(seq.duration_ticks, death_ticks);
    // Through the sequence: still the dive until it has run.
    let until = end.tick + death_ticks;
    s.step(until.saturating_sub(s.tick()));
    assert_eq!(s.observe().screen, "dive", "the sequence runs its length");
    s.step(2);
    let debrief = s.observe();
    assert_eq!(debrief.screen, "debrief");
    assert_eq!(debrief.dive_end, Some(end), "the debrief still says why");
    debrief
}

// --- fail states ------------------------------------------------------------

/// A dive in `seed` with `resources` overrides and `pilot` held: it must end
/// with `cause`, and the debrief must say so.
fn fail_state(resources: &str, pilot: PilotCommand, cause: DiveEndCause) -> DebriefReport {
    let mut s = session(6, &[("resources", resources)]);
    brief_and_dive(&mut s);
    s.act(pilot);
    let debrief = run_to_debrief(&mut s);
    let end = debrief.dive_end.expect("dive_end");
    assert_eq!(end.cause, cause);
    let ended: Vec<_> = s
        .events()
        .iter()
        .filter(|e| matches!(e.kind, GameEventKind::DiveEnded { .. }))
        .collect();
    assert_eq!(ended.len(), 1, "one dive_ended event");
    assert_eq!(ended[0].kind, GameEventKind::DiveEnded { cause });
    assert_eq!(ended[0].tick, end.tick);

    let text = GameText::default();
    let model = debrief.ui.clone().expect("ui");
    assert_eq!(model.title, text.debrief.lost_title);
    assert_eq!(
        model.body[0],
        text.debrief.cause(cause).line,
        "the cause line"
    );
    let report = debrief.debrief.expect("the debrief's numbers are observed");
    assert_eq!(report.outcome, DiveOutcome::Lost);
    assert_eq!(report.cause, Some(cause));
    assert_eq!((report.recorders_recovered, report.recorders_total), (0, 3));
    assert!(
        model.body.iter().any(|l| l.starts_with("TIME")),
        "{:?}",
        model.body
    );
    assert!(
        model.body.iter().any(|l| l.contains("0 / 3")),
        "{:?}",
        model.body
    );
    assert!(debrief.hud.is_none() && debrief.fathometer.is_none());
    report
}

#[test]
fn oxygen_runs_out() {
    // 100 % at 600 %/min: 10 s.
    let r = fail_state(
        "(o2_use_pct_per_min: 600.0)",
        PilotCommand::default(),
        DiveEndCause::O2Exhausted,
    );
    assert!((9..=11).contains(&r.duration_s), "{r:?}");
    assert_eq!(r.hull_pct, 100.0);
}

#[test]
fn co2_blacks_the_pilot_out_with_the_scrubber_off() {
    // 0.5 % → 5 % at 60 %/min: 4.5 s, only with the scrubber off.
    let r = fail_state(
        "(co2_production_pct_per_min: 60.0)",
        PilotCommand {
            scrubber: false,
            ..Default::default()
        },
        DiveEndCause::Co2Blackout,
    );
    assert!((4..=5).contains(&r.duration_s), "{r:?}");
}

#[test]
fn the_scrubber_keeps_co2_from_killing() {
    let mut s = session(6, &[("resources", "(co2_production_pct_per_min: 1.5)")]);
    brief_and_dive(&mut s);
    s.step(30 * HZ);
    assert!(s.observe().dive_end.is_none(), "the scrubber keeps up");
}

#[test]
fn the_battery_dies() {
    // 1 Wh at ~680 W: about 5 s.
    let r = fail_state(
        "(battery_capacity_wh: 1.0)",
        PilotCommand::default(),
        DiveEndCause::BatteryDead,
    );
    assert!(r.duration_s <= 10, "{r:?}");
}

#[test]
fn the_hull_breaches_below_its_rating() {
    // Rated to 1500 m at 3040 m: ~51 %/s of stress.
    let r = fail_state(
        "(depth_rating_m: 1500.0, depth_stress_pct_per_s: 50.0)",
        PilotCommand::default(),
        DiveEndCause::HullBreached,
    );
    assert_eq!(r.hull_pct, 0.0);
    assert!(r.duration_s <= 3, "{r:?}");
}

#[test]
fn a_failure_set_to_none_never_kills() {
    let mut s = session(
        6,
        &[(
            "resources",
            "(o2_use_pct_per_min: 3000.0, oxygen_alarms: (warning: 30.0, critical: 15.0, failure: None, hysteresis: 2.0))",
        )],
    );
    brief_and_dive(&mut s);
    s.step(10 * HZ);
    let obs = s.observe();
    assert_eq!(obs.hud.expect("hud").o2_pct, 0.0);
    assert!(obs.dive_end.is_none(), "no failure level: no death");
}

// --- extraction (the P6-02 hook) --------------------------------------------

#[test]
fn an_extraction_goes_through_its_screen_to_the_debrief() {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        dive: true,
        wave_threads: Some(1),
        ..Default::default()
    });
    let in_state = |s: AppState| {
        move |w: &bevy::prelude::World| *w.resource::<bevy::prelude::State<AppState>>().get() == s
    };
    run_until(&mut app, in_state(AppState::Dive), 10).expect("dive");
    step_fixed(&mut app, 5 * HZ);
    app.world_mut()
        .insert_resource(ExtractionRequested { recorders: 2 });
    run_until(&mut app, in_state(AppState::Extraction), 3).expect("extraction");
    let obs = pinger::agent::observe::observation(
        app.world(),
        pinger_agent_protocol::Channel::Fair,
        &Default::default(),
    );
    assert_eq!(obs.screen, "extraction");
    let model = obs.ui.expect("ui");
    assert_eq!(model.title, GameText::default().debrief.extraction_title);
    assert_eq!(model.items[0].id, "continue");
    let report = obs.debrief.expect("debrief numbers");
    assert_eq!(report.outcome, DiveOutcome::Extracted);
    assert_eq!((report.cause, report.recorders_recovered), (None, 2));
    assert_eq!(report.duration_s, 5);
    assert!(obs.dive_end.is_none());
    // The extraction screen times out into the debrief.
    let t = app
        .world()
        .resource::<Tuned<FlowTuning>>()
        .extraction_ticks();
    let took = run_until(&mut app, in_state(AppState::Debrief), t + 3).expect("debrief");
    assert!(took >= t, "{took} < {t}");
    let obs = pinger::agent::observe::observation(
        app.world(),
        pinger_agent_protocol::Channel::Fair,
        &Default::default(),
    );
    let model = obs.ui.expect("ui");
    // 2 of 3 recorders: a partial extraction (P6-02).
    assert_eq!(model.title, GameText::default().debrief.partial_title);
    assert_eq!(model.body[0], GameText::default().debrief.partial_line);
    assert!(!obs.debrief.expect("debrief").success);
    assert!(
        model.body.iter().any(|l| l.contains("2 / 3")),
        "{:?}",
        model.body
    );

    // Skipping it with Advance; a dead sub cannot be extracted.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Select { id: "title".into() });
    run_until(&mut app, in_state(AppState::Title), 3).expect("title");
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Select { id: "dive".into() });
    run_until(&mut app, in_state(AppState::Dive), 3).expect("dive again");
    app.world_mut()
        .insert_resource(ExtractionRequested { recorders: 0 });
    run_until(&mut app, in_state(AppState::Extraction), 3).expect("extraction");
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Advance);
    run_until(&mut app, in_state(AppState::Debrief), 3).expect("skipped");
}

// --- determinism and replay -------------------------------------------------

/// Title → briefing → dive → CO2 blackout → debrief → title, by commands.
fn full_run(seed: u64) -> AgentSession {
    let mut s = session(seed, &[("resources", "(co2_production_pct_per_min: 40.0)")]);
    brief_and_dive(&mut s);
    s.act(PilotCommand {
        scrubber: false,
        throttle: 0.4,
        ..Default::default()
    });
    s.step(2 * HZ);
    s.act(PilotCommand {
        scrubber: false,
        yaw: 0.5,
        ..Default::default()
    });
    run_to_debrief(&mut s);
    assert_eq!(select(&mut s, "title").screen, "title");
    s.step(HZ);
    s
}

#[test]
fn a_whole_run_is_deterministic_and_replays() {
    let (a, b) = (full_run(8), full_run(8));
    assert_eq!(a.checkpoints(), b.checkpoints(), "same commands, same run");
    assert_eq!(a.checksum(), b.checksum());

    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("dive-flow");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("flow.pingrec");
    a.save_replay(&path).expect("save");
    let rec = PingRec::load(&path).expect("load");
    assert!(
        rec.header.tunables.contains_key("flow"),
        "flow.ron is recorded"
    );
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

// --- GPU --------------------------------------------------------------------

/// The briefing card, a death-sequence frame and the debrief card draw in
/// `headless-gpu`: dark cards with screen-colour text (the palette), and a dying scope.
/// `PINGER_FLOW_PNG_DIR=dir` keeps `briefing.png`, `death.png` and
/// `debrief.png` there.
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_briefing_and_debrief_screens_draw() {
    use bevy::prelude::*;
    use bevy::render::view::screenshot::{Screenshot, save_to_disk};
    use pinger::hud::MenuCard;
    use pinger::runtime::{OffscreenTarget, update_once};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::time::Duration;

    let built = catch_unwind(AssertUnwindSafe(|| {
        headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessGpu,
            seed: 2,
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
            eprintln!("gpu_briefing_and_debrief_screens_draw: no GPU adapter; skipped");
            return;
        }
    };
    pinger::tuning::apply_tunable_text(app.world_mut(), "resources", "(battery_capacity_wh: 1.5)")
        .expect("override");
    let dir = std::env::var_os("PINGER_FLOW_PNG_DIR").map_or_else(
        || std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("dive-flow-gpu"),
        std::path::PathBuf::from,
    );
    std::fs::create_dir_all(&dir).expect("png dir");
    let state = |app: &App| *app.world().resource::<State<AppState>>().get();
    let push = |app: &mut App, cmd: UiCommand| {
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(cmd);
    };
    let shoot = |app: &mut App, name: &str| -> image::RgbImage {
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        let target = app.world().resource::<OffscreenTarget>().image.clone();
        app.world_mut()
            .spawn(Screenshot::image(target))
            .observe(save_to_disk(path.clone()));
        for _ in 0..60 {
            update_once(app);
            if path.exists() {
                break;
            }
        }
        for _ in 0..50 {
            if image::open(&path).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        image::open(&path).expect("screenshot saved").to_rgb8()
    };
    // Screen-colour (teal phosphor, `Palette::screen`) text on the dark
    // glass (`Palette::screen_face`, deep navy: every channel under 60).
    let card_stats = |shot: &image::RgbImage| {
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
        (green, lit, (shot.width() * shot.height()) as usize)
    };
    // Nothing is cut off: the top and bottom edges are dark (Q314).
    let runs_off = |shot: &image::RgbImage| {
        let (w, h) = shot.dimensions();
        (0..4)
            .chain(h - 4..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .any(|(x, y)| shot.get_pixel(x, y).0.iter().any(|c| *c > 60))
    };
    let cards = |app: &mut App| {
        let w = app.world_mut();
        w.query_filtered::<Entity, With<MenuCard>>().iter(w).count()
    };

    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Title,
        10,
    )
    .expect("title");
    push(
        &mut app,
        UiCommand::Select {
            id: "new_dive".into(),
        },
    );
    for _ in 0..30 {
        update_once(&mut app);
    }
    assert_eq!(state(&app), AppState::Briefing);
    assert_eq!(cards(&mut app), 1, "the briefing card is up");
    let shot = shoot(&mut app, "briefing.png");
    let (green, lit, total) = card_stats(&shot);
    assert!(green > 2000, "screen-colour text: {green} px");
    assert!(lit < total / 5, "a dark card: {lit} of {total} px lit");
    assert!(!runs_off(&shot), "the card runs off the screen");

    push(
        &mut app,
        UiCommand::Select {
            id: "start_dive".into(),
        },
    );
    run_until(
        &mut app,
        |w| {
            w.contains_resource::<DeathSequence>()
                && w.resource::<DeathSequence>().progress() >= 0.4
        },
        60 * HZ,
    )
    .expect("the battery dies and the sequence runs");
    assert_eq!(cards(&mut app), 0, "no card over the dive");
    shoot(&mut app, "death.png");

    run_until(
        &mut app,
        |w| *w.resource::<State<AppState>>().get() == AppState::Debrief,
        10 * HZ,
    )
    .expect("debrief");
    for _ in 0..20 {
        update_once(&mut app);
    }
    assert_eq!(cards(&mut app), 1, "the debrief card is up");
    let shot = shoot(&mut app, "debrief.png");
    let (green, lit, total) = card_stats(&shot);
    assert!(green > 2000, "screen-colour text: {green} px");
    assert!(lit < total / 5, "a dark card: {lit} of {total} px lit");
    assert!(!runs_off(&shot), "the card runs off the screen");

    // A campaign's briefing is the fullest card (seven lines, one gap). It
    // comes up once its sector is generated.
    for (id, to) in [
        ("title", AppState::Title),
        ("new_campaign", AppState::Briefing),
    ] {
        push(&mut app, UiCommand::Select { id: id.into() });
        run_until(
            &mut app,
            |w| *w.resource::<State<AppState>>().get() == to,
            10,
        )
        .expect("the next screen");
    }
    let mut shot = shoot(&mut app, "briefing_campaign.png");
    for _ in 0..100 {
        if card_stats(&shot).0 > 2000 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        for _ in 0..5 {
            update_once(&mut app);
        }
        shot = shoot(&mut app, "briefing_campaign.png");
    }
    assert!(card_stats(&shot).0 > 2000, "the campaign briefing is up");
    assert!(!runs_off(&shot), "the card runs off the screen");
}

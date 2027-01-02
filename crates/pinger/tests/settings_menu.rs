//! P6-04: the pause menu, the settings, the controls (key rebinding) and the
//! credits, driven headlessly through `UiCommand`s like an agent would:
//!
//! * title → settings → every kind of setting → controls → credits → back;
//! * dive → pause (the clock is held) → settings → resume; abandon and quit
//!   from the pause menu;
//! * a dive with a pause in the middle has the ticks and checksums of the
//!   same dive without it, and its `.pingrec` replays through the binary;
//! * rebinding through `SetSetting`: conflicts refused, reset to defaults;
//! * photosensitivity: no setting raises flicker or any CRT effect;
//! * the settings file: `--settings FILE` and the save on change, in a
//!   temporary directory (never the user's).

use std::path::{Path, PathBuf};
use std::process::Command;

use bevy::prelude::*;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::command::RecordedCommands;
use pinger::crt::death::{death_tuning_at, look_for_player};
use pinger::crt::static_burst::burst_tuning;
use pinger::crt::tuning::CrtTuning;
use pinger::flow::{DeathLook, DeathStyle, MenuOverlay};
use pinger::perception::ThermoclineFxTuning;
use pinger::settings::store::{SettingsStore, save, save_on_change};
use pinger::settings::{KeyBindings, Settings, SettingsPlugin};
use pinger::testing::headless_app_with;
use pinger::{LaunchOptions, RuntimeMode};
use pinger_agent_protocol::{
    DiveOutcome, Observation, PilotCommand, PingKind, PingRec, SettingRange, SettingValue,
    UiCommand,
};

const HZ: u64 = 60;

fn session(seed: u64) -> AgentSession {
    let mut cfg = SessionConfig::new(SessionMode::HeadlessCpu, seed);
    cfg.wave_threads = Some(1);
    cfg.salient = Vec::new();
    AgentSession::new(cfg).expect("session")
}

/// Send `cmd` and let one update (and, if the clock runs, one tick) pass.
fn ui(s: &mut AgentSession, cmd: UiCommand) -> Observation {
    s.act(cmd);
    s.step(1);
    s.observe()
}

fn select(s: &mut AgentSession, id: &str) -> Observation {
    ui(s, UiCommand::Select { id: id.into() })
}

fn set(s: &mut AgentSession, key: &str, value: SettingValue) -> Observation {
    ui(
        s,
        UiCommand::SetSetting {
            key: key.into(),
            value,
        },
    )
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

fn setting(obs: &Observation, key: &str) -> SettingValue {
    obs.ui
        .as_ref()
        .expect("ui")
        .settings
        .iter()
        .find(|s| s.key == key)
        .unwrap_or_else(|| panic!("{key} not listed on {}", obs.screen))
        .value
        .clone()
}

fn to_title(s: &mut AgentSession) {
    for _ in 0..10 {
        if s.observe().screen == "title" {
            return;
        }
        s.step(1);
    }
    panic!("no title");
}

/// Title → briefing → dive (a screen change shows a tick after the select).
fn dive(s: &mut AgentSession) {
    to_title(s);
    select(s, "new_dive");
    s.step(1);
    assert_eq!(s.observe().screen, "briefing");
    select(s, "start_dive");
    s.step(1);
    assert_eq!(s.observe().screen, "dive");
}

fn body(obs: &Observation) -> String {
    obs.ui.as_ref().expect("ui").body.join("\n")
}

#[test]
fn exit_to_desktop_closes_the_game_from_the_title_only_and_is_not_recorded() {
    let mut s = session(1);
    to_title(&mut s);
    let t0 = s.tick();
    s.act(UiCommand::Select {
        id: "exit_to_desktop".into(),
    });
    s.step(5);
    assert!(s.exited().is_some_and(|e| e.is_success()));
    assert!(s.tick() <= t0 + 1, "no time passes afterwards");
    let log = format!("{:?}", s.recording().commands);
    assert!(
        !log.contains("exit_to_desktop"),
        "a replay must not close the viewer: {log}"
    );

    // Elsewhere the id means nothing.
    let mut s = session(1);
    to_title(&mut s);
    select(&mut s, "new_dive");
    s.step(1);
    assert_eq!(s.observe().screen, "briefing");
    select(&mut s, "exit_to_desktop");
    assert!(s.exited().is_none());
}

// --- the title's menus --------------------------------------------------------

#[test]
fn title_settings_controls_and_credits_are_navigable_and_take_no_ticks() {
    let mut s = session(1);
    to_title(&mut s);
    let title = s.observe();
    assert_eq!(
        ids(&title),
        ["new_campaign", "settings", "credits", "exit_to_desktop"]
    );
    let t0 = s.tick();

    // Title → settings: a menu, the clock held.
    let o = select(&mut s, "settings");
    assert_eq!(o.screen, "settings");
    assert_eq!(s.tick(), t0, "opening a menu takes no tick");
    assert_eq!(ids(&o), ["back", "controls", "credits", "reset_settings"]);
    let model = o.ui.as_ref().expect("ui");
    assert!(model.back);
    let keys: Vec<&str> = model.settings.iter().map(|x| x.key.as_str()).collect();
    for k in [
        "access.bearing_ring",
        "audio.master",
        "audio.hull",
        "audio.hydrophone",
        "audio.music",
        "video.fullscreen",
        "video.crt_effects",
        "video.flicker",
        "video.static",
    ] {
        assert!(keys.contains(&k), "{k} missing from {keys:?}");
    }
    s.step(30);
    assert_eq!(s.tick(), t0, "no tick runs while a menu is open");

    // Every kind of setting: a toggle, a [0, 1] number, a volume in dB.
    let o = set(&mut s, "access.bearing_ring", SettingValue::Bool(true));
    assert_eq!(setting(&o, "access.bearing_ring"), SettingValue::Bool(true));
    let o = set(&mut s, "video.flicker", SettingValue::Number(0.5));
    assert_eq!(setting(&o, "video.flicker"), SettingValue::Number(0.5));
    let o = set(&mut s, "audio.hull", SettingValue::Number(-12.0));
    assert_eq!(setting(&o, "audio.hull"), SettingValue::Number(-12.0));
    let o = set(&mut s, "video.static", SettingValue::Text("off".into()));
    assert_eq!(setting(&o, "video.static"), SettingValue::Number(0.0));
    // Above the shipped flicker is clamped to it (photosensitivity).
    let o = set(&mut s, "video.flicker", SettingValue::Number(3.0));
    assert_eq!(setting(&o, "video.flicker"), SettingValue::Number(1.0));
    // A refused value shows why and changes nothing.
    let o = set(&mut s, "audio.hull", SettingValue::Text("loud".into()));
    assert!(
        body(&o).contains("AUDIO.HULL CANNOT BE SET"),
        "{}",
        body(&o)
    );
    assert_eq!(setting(&o, "audio.hull"), SettingValue::Number(-12.0));
    assert_eq!(s.tick(), t0);

    // Settings → controls: the bindings, rebindable by command.
    let o = select(&mut s, "controls");
    assert_eq!(o.screen, "controls");
    assert_eq!(ids(&o), ["back", "reset_controls"]);
    let tick_key = setting(&o, "bind.ping_tick");
    assert_eq!(tick_key, SettingValue::Text("Digit1".into()));
    assert_eq!(
        o.ui.as_ref().expect("ui").settings[0].range,
        SettingRange::Key
    );
    let o = set(&mut s, "bind.ping_tick", SettingValue::Text("KeyI".into()));
    assert_eq!(
        setting(&o, "bind.ping_tick"),
        SettingValue::Text("KeyI".into())
    );
    // A conflict is refused, with the reason on the screen.
    let o = set(&mut s, "bind.ping_tick", SettingValue::Text("KeyQ".into()));
    assert!(
        body(&o).contains("Q IS ALREADY BOUND TO SILENT RUNNING"),
        "{}",
        body(&o)
    );
    assert_eq!(
        setting(&o, "bind.ping_tick"),
        SettingValue::Text("KeyI".into())
    );
    let o = set(&mut s, "bind.blow", SettingValue::Text("Escape".into()));
    assert!(body(&o).contains("RESERVED"), "{}", body(&o));
    // Reset puts every key back.
    let o = select(&mut s, "reset_controls");
    assert_eq!(setting(&o, "bind.ping_tick"), tick_key);
    assert_eq!(*s.world().resource::<KeyBindings>(), KeyBindings::default());
    // Back (by command) to the settings, then the credits.
    assert_eq!(ui(&mut s, UiCommand::Back).screen, "settings");
    let o = select(&mut s, "credits");
    assert_eq!(o.screen, "credits");
    let text = body(&o);
    for must in [
        "IRCAM",
        "triple_buffer",
        "MPL-2.0",
        "VT323",
        "MOSS-SoundEffect",
    ] {
        assert!(text.contains(must), "credits lack {must}: {text}");
    }
    // Advance is the first item: back.
    assert_eq!(ui(&mut s, UiCommand::Advance).screen, "settings");
    assert_eq!(s.tick(), t0, "the menus took no tick");

    // Back to the title: the clock runs, and the changes are latched with
    // the next tick, so the recording has them.
    let o = select(&mut s, "back");
    assert_eq!(o.screen, "title");
    assert_eq!(s.tick(), t0 + 1);
    let log = &s.world().resource::<RecordedCommands>().0;
    let latched = log.get(t0 + 1).expect("the first tick after the menu");
    let keys: Vec<String> = latched
        .ui
        .iter()
        .filter_map(|c| match c {
            UiCommand::SetSetting { key, .. } => Some(key.clone()),
            _ => None,
        })
        .collect();
    assert!(
        keys.contains(&"access.bearing_ring".to_string()),
        "{keys:?}"
    );
    assert!(keys.contains(&"audio.hull".to_string()), "{keys:?}");
    assert!(keys.contains(&"bind.ping_tick".to_string()), "{keys:?}");
    assert!(
        !latched
            .ui
            .iter()
            .any(|c| matches!(c, UiCommand::Select { .. })),
        "menu navigation is not recorded: {:?}",
        latched.ui
    );
    let settings = *s.world().resource::<Settings>();
    assert!(settings.bearing_ring && settings.crt_static == 0.0);
    assert_eq!(settings.audio.hull_db, -12.0);
    assert_eq!(settings.flicker, 1.0);

    // Title → credits directly; reset_settings from the settings.
    assert_eq!(select(&mut s, "credits").screen, "credits");
    assert_eq!(ui(&mut s, UiCommand::Back).screen, "title");
    assert_eq!(select(&mut s, "settings").screen, "settings");
    let o = select(&mut s, "reset_settings");
    assert_eq!(
        setting(&o, "access.bearing_ring"),
        SettingValue::Bool(false)
    );
    assert_eq!(*s.world().resource::<Settings>(), Settings::default());
    assert_eq!(ui(&mut s, UiCommand::Back).screen, "title");
}

// --- the pause menu -----------------------------------------------------------

#[test]
fn the_pause_menu_holds_the_dive_and_resumes_it() {
    let mut s = session(2);
    dive(&mut s);
    s.act(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    s.step(2 * HZ);
    let before = s.observe();
    let hud = before.hud.clone().expect("hud");
    assert!(hud.speed_mps > 0.0, "moving: {}", hud.speed_mps);
    let t0 = s.tick();

    let p = select(&mut s, "pause");
    assert_eq!(p.screen, "paused");
    assert_eq!(s.tick(), t0, "pausing takes no tick");
    assert_eq!(
        ids(&p),
        ["resume", "settings", "abandon_dive", "quit_to_title"]
    );
    assert!(p.ui.as_ref().expect("ui").back);
    // Nothing moves: steps, holds and pings run no ticks.
    assert!(s.step(5 * HZ).is_empty());
    let m = s
        .hold(
            PilotCommand {
                throttle: -1.0,
                ..Default::default()
            },
            2.0,
        )
        .expect("hold");
    assert_eq!(m.result.ticks, 0, "no time passes while paused");
    s.act(PilotCommand {
        throttle: 1.0,
        ..Default::default()
    });
    let held = s.observe();
    assert_eq!(s.tick(), t0);
    assert_eq!(held.hud.as_ref().map(|h| h.depth_m), Some(hud.depth_m));
    assert_eq!(held.screen, "paused");
    assert!(held.events.is_empty() || held.tick == t0);

    // Pause → settings → change one → back → resume.
    assert_eq!(select(&mut s, "settings").screen, "settings");
    let o = set(&mut s, "video.crt_effects", SettingValue::Number(0.4));
    assert_eq!(setting(&o, "video.crt_effects"), SettingValue::Number(0.4));
    assert_eq!(ui(&mut s, UiCommand::Back).screen, "paused");
    // A second pause request while paused is just an unknown item.
    assert_eq!(select(&mut s, "pause").screen, "paused");
    assert_eq!(s.tick(), t0);
    let r = select(&mut s, "resume");
    assert_eq!(r.screen, "dive");
    assert_eq!(s.tick(), t0 + 1, "the clock runs again");
    s.step(HZ);
    assert_eq!(s.tick(), t0 + 1 + HZ);

    // Back (Esc) resumes too; Advance is the first item (resume).
    assert_eq!(select(&mut s, "pause").screen, "paused");
    assert_eq!(ui(&mut s, UiCommand::Back).screen, "dive");
    assert_eq!(select(&mut s, "pause").screen, "paused");
    assert_eq!(ui(&mut s, UiCommand::Advance).screen, "dive");
    // The pause is nowhere in the recording.
    let log = &s.world().resource::<RecordedCommands>().0;
    assert!(
        !log.iter_ticks().any(|(_, c)| c
            .ui
            .iter()
            .any(|u| matches!(u, UiCommand::Select { id } if id == "pause"))),
        "the pause menu is not recorded"
    );
}

#[test]
fn abandon_and_quit_from_the_pause_menu() {
    let mut s = session(3);
    dive(&mut s);
    s.step(HZ);
    assert_eq!(select(&mut s, "pause").screen, "paused");
    let o = select(&mut s, "abandon_dive");
    s.step(1);
    let o = if o.screen == "debrief" {
        o
    } else {
        s.observe()
    };
    assert_eq!(o.screen, "debrief");
    let report = o.debrief.expect("debrief");
    assert_eq!(report.outcome, DiveOutcome::Abandoned);
    assert!(!report.success && report.cause.is_none());
    assert_eq!(
        o.ui.as_ref().expect("ui").title,
        pinger::flow::GameText::default().debrief.abandoned_title
    );
    // The abandon is a tick command: recorded.
    let log = &s.world().resource::<RecordedCommands>().0;
    assert!(log.iter_ticks().any(|(_, c)| {
        c.ui.iter()
            .any(|u| matches!(u, UiCommand::Select { id } if id == "abandon_dive"))
    }));

    // Quit to the title: no debrief.
    select(&mut s, "title");
    dive(&mut s);
    assert_eq!(select(&mut s, "pause").screen, "paused");
    select(&mut s, "quit_to_title");
    s.step(1);
    let o = s.observe();
    assert_eq!(o.screen, "title");
    assert!(o.debrief.is_none());
}

/// No pause once the dive has ended: the death sequence runs on.
#[test]
fn an_ended_dive_cannot_be_paused() {
    use pinger::command::PendingCommands;
    use pinger::testing::step_fixed;
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    });
    step_fixed(&mut app, 2);
    let push = |app: &mut App, id: &str| {
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::Select { id: id.into() });
    };
    push(&mut app, "dive");
    step_fixed(&mut app, 3);
    let tick = pinger::testing::sim_tick(&app);
    app.world_mut().insert_resource(pinger::vessel::DiveEnded {
        cause: pinger_agent_protocol::DiveEndCause::HullBreached,
        tick,
    });
    push(&mut app, "pause");
    assert_eq!(step_fixed(&mut app, 1), 1, "the tick ran");
    assert!(!app.world().resource::<MenuOverlay>().is_open());
}

#[test]
fn a_dive_with_a_pause_replays_bit_for_bit() {
    fn run(pause: bool) -> AgentSession {
        let mut s = session(11);
        dive(&mut s);
        s.act(PilotCommand {
            throttle: 0.6,
            yaw: 0.2,
            ..Default::default()
        });
        s.step(HZ);
        s.ping_and_listen(PingKind::Tick, None, 1.0).expect("ping");
        if pause {
            assert_eq!(select(&mut s, "pause").screen, "paused");
            s.step(3 * HZ);
            assert_eq!(select(&mut s, "settings").screen, "settings");
            set(&mut s, "video.static", SettingValue::Number(0.2));
            set(&mut s, "audio.master", SettingValue::Number(-9.0));
            ui(&mut s, UiCommand::Back);
            // Resume runs this update's tick, like the plain run's step(1).
            assert_eq!(select(&mut s, "resume").screen, "dive");
        } else {
            s.step(1);
        }
        s.act(PilotCommand {
            throttle: -0.3,
            ..Default::default()
        });
        s.step(2 * HZ);
        s
    }
    let (paused, plain) = (run(true), run(false));
    assert_eq!(paused.tick(), plain.tick(), "a pause takes no ticks");
    assert_eq!(paused.checkpoints(), plain.checkpoints());
    assert_eq!(paused.checksum(), plain.checksum());
    assert_eq!(paused.world().resource::<Settings>().crt_static, 0.2);

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("settings-menu");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("paused.pingrec");
    paused.save_replay(&path).expect("save");
    let rec = PingRec::load(&path).expect("load");
    assert!(rec.commands.iter_ticks().any(|(_, c)| {
        c.ui.iter()
            .any(|u| matches!(u, UiCommand::SetSetting { key, .. } if key == "video.static"))
    }));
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
        stdout.contains(&format!("checksum={}", paused.checksum())),
        "{stdout}"
    );
}

// --- photosensitivity -----------------------------------------------------------

/// Every setting at every end of its range: no CRT effect, flicker above
/// all, goes above the shipped look, in the plain picture, a thermocline
/// burst or the death sequence.
#[test]
fn no_setting_raises_flicker_or_any_effect() {
    let shipped = CrtTuning::default();
    let fx = ThermoclineFxTuning::default();
    let look = DeathLook::default();
    let mut values = Vec::new();
    for l in Settings::default().describe() {
        match l.range {
            SettingRange::Toggle => {
                values.push((l.key.clone(), SettingValue::Bool(true)));
                values.push((l.key.clone(), SettingValue::Bool(false)));
            }
            SettingRange::Number { min, max, .. } => {
                for v in [min, max, max * 10.0, -1e9, 1e9] {
                    values.push((l.key.clone(), SettingValue::Number(v)));
                }
            }
            other => panic!("{other:?}"),
        }
    }
    let mut s = Settings::default();
    let check = |s: &Settings| {
        let t = shipped.for_player(s.crt_effects, s.flicker);
        let effects = |t: &CrtTuning| {
            [
                t.curvature,
                t.scanline_intensity,
                t.vignette_intensity,
                t.glow_intensity,
                t.noise_intensity,
            ]
        };
        assert!(t.flicker_intensity <= shipped.flicker_intensity, "{s:?}");
        for (a, b) in effects(&t).iter().zip(effects(&shipped)) {
            assert!(*a <= b, "{s:?}: {a} > {b}");
        }
        for since in [0, 3, 6, 12, 30, 60] {
            let b = burst_tuning(&t, &fx.static_burst, s.crt_static, Some(since));
            assert!(b.flicker_intensity <= shipped.flicker_intensity);
            let full = burst_tuning(&shipped, &fx.static_burst, 1.0, Some(since));
            assert!(b.noise_intensity <= full.noise_intensity + 1e-6, "{s:?}");
        }
        let player_look = look_for_player(&look, &t, s.crt_static);
        assert!(player_look.static_noise <= look.static_noise);
        for style in [DeathStyle::Static, DeathStyle::Fade, DeathStyle::Collapse] {
            for p in [0.0, 0.25, 0.5, 1.0] {
                let d = death_tuning_at(&t, &player_look, style, p);
                assert!(d.flicker_intensity <= shipped.flicker_intensity);
                let full = death_tuning_at(&shipped, &look, style, p);
                assert!(d.noise_intensity <= full.noise_intensity + 1e-6, "{s:?}");
            }
        }
    };
    check(&s);
    for (key, value) in &values {
        s.apply(key, value);
        check(&s);
    }
    // The defaults are the shipped look; 0 turns them off.
    assert_eq!(shipped.for_player(1.0, 1.0), shipped);
    let off = shipped.for_player(0.0, 0.0);
    assert_eq!((off.flicker_intensity, off.curvature), (0.0, 0.0));
    assert_eq!(off.ppi_radius, shipped.ppi_radius, "the layout is kept");
    let calm = look_for_player(&look, &shipped, 0.0);
    assert_eq!(calm.static_noise, shipped.noise_intensity);
}

// --- the settings file -------------------------------------------------------------

fn tmp(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("settings-file")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

#[test]
fn settings_files_load_with_dash_dash_settings_and_save_on_change() {
    let dir = tmp("load");
    let path = dir.join("settings.ron");
    let mine = Settings {
        bearing_ring: true,
        flicker: 0.0,
        ..Settings::default()
    };
    let mut keys = KeyBindings::default();
    keys.set("ping_sweep", &[KeyCode::KeyK]).expect("free");
    save(&path, &mine, &keys).expect("write");

    // Headless with --settings: read (only), and queued for the first tick
    // so the recording shows them.
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        settings: Some(path.clone()),
        ..Default::default()
    });
    assert_eq!(*app.world().resource::<Settings>(), mine);
    assert_eq!(*app.world().resource::<KeyBindings>(), keys);
    assert!(app.world().get_resource::<SettingsStore>().is_none());
    pinger::testing::step_fixed(&mut app, 2);
    let log = &app.world().resource::<RecordedCommands>().0;
    let first = log.get(1).expect("tick 1");
    assert!(first.ui.iter().any(
        |c| matches!(c, UiCommand::SetSetting { key, value } if key == "access.bearing_ring" && *value == SettingValue::Bool(true))
    ));
    // Without --settings a headless run has the defaults, whatever is saved.
    let app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        user_settings: true,
        ..Default::default()
    });
    assert_eq!(*app.world().resource::<Settings>(), Settings::default());

    // Saving: a store rewrites the file when a setting changes (and not
    // before).
    let out = dir.join("saved.ron");
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<pinger::command::CurrentCommands>()
        .add_plugins(SettingsPlugin)
        .insert_resource(SettingsStore { path: out.clone() });
    app.update();
    assert!(!out.exists(), "nothing changed, nothing written");
    app.world_mut().resource_mut::<Settings>().bearing_ring = true;
    app.update();
    let (s, b, _) = pinger::settings::store::load(&out)
        .expect("read")
        .expect("written");
    assert!(s.bearing_ring);
    assert_eq!(b, KeyBindings::default());
    let _ = save_on_change;
    let _ = std::fs::remove_dir_all(&dir);
}

/// The menu overlay is a plain resource agents never touch directly; this
/// pins that a fresh app starts with no menu open (so headless runs tick).
#[test]
fn fresh_apps_start_with_the_clock_running() {
    let app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    });
    assert!(!app.world().resource::<MenuOverlay>().is_open());
}

// --- GPU ----------------------------------------------------------------------

/// The menus draw in `headless-gpu`: cards with screen-colour text, the
/// pause card translucent over the held scope. `PINGER_MENU_PNG_DIR=dir`
/// keeps `settings.png`, `controls.png`, `credits.png` and `paused.png`.
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_menus_draw() {
    use bevy::render::view::screenshot::{Screenshot, save_to_disk};
    use pinger::AppState;
    use pinger::command::PendingCommands;
    use pinger::hud::MenuCard;
    use pinger::runtime::{OffscreenTarget, update_once};
    use pinger::testing::run_until;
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
            eprintln!("gpu_menus_draw: no GPU adapter; skipped");
            return;
        }
    };
    let dir = std::env::var_os("PINGER_MENU_PNG_DIR").map_or_else(
        || Path::new(env!("CARGO_TARGET_TMPDIR")).join("settings-menu-gpu"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&dir).expect("png dir");
    let push = |app: &mut App, id: &str| {
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::Select { id: id.into() });
        for _ in 0..10 {
            update_once(app);
        }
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
    // Screen-colour (teal, `Palette::screen`) pixels.
    let green = |shot: &image::RgbImage| {
        shot.pixels()
            .filter(|p| {
                let [r, g, b] = p.0.map(u16::from);
                g > 60 && g > 2 * r && b > 2 * r
            })
            .count()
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
    for (open, name) in [
        ("settings", "settings.png"),
        ("controls", "controls.png"),
        ("back", ""),
        ("credits", "credits.png"),
        ("back", ""),
        ("back", ""),
    ] {
        push(&mut app, open);
        if name.is_empty() {
            continue;
        }
        assert_eq!(cards(&mut app), 1, "{name}: one card");
        let shot = shoot(&mut app, name);
        assert!(green(&shot) > 2000, "{name}: screen-colour text");
    }
    // Into a dive, ping, pause.
    assert!(!pinger::flow::clock_held(app.world()));
    push(&mut app, "dive");
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(pinger_agent_protocol::PilotAction::Ping {
            kind: PingKind::Sweep,
            aim_deg: None,
        });
    for _ in 0..90 {
        update_once(&mut app);
    }
    push(&mut app, "pause");
    assert!(pinger::flow::clock_held(app.world()));
    let shot = shoot(&mut app, "paused.png");
    assert!(green(&shot) > 1000, "the pause card's text");
}

/// Q357: the pause card with its map fits the desktop, a small window, and
/// phones and tablets held either way: the map has room, and every row and
/// the hint are on the screen. Frames go to the test tmp dir for eyeballing.
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_the_pause_map_fits_every_screen() {
    use bevy::ui::UiGlobalTransform;
    use pinger::command::PendingCommands;
    use pinger::hud::screens::MenuRow;
    use pinger::hud::{MapPanel, MenuCard};
    use pinger::perception::{LatestScreenshot, ScreenshotCapture};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    for (name, w, h, touch) in [
        ("desktop", 1920, 1080, false),
        ("small", 960, 540, false),
        ("phone-wide", 844, 390, true),
        ("phone-tall", 390, 844, true),
        ("tablet", 1024, 768, true),
    ] {
        let built = catch_unwind(AssertUnwindSafe(|| {
            headless_app_with(&LaunchOptions {
                mode: RuntimeMode::HeadlessGpu,
                seed: 2,
                dive: true,
                touch,
                screen_size: Some(UVec2::new(w, h)),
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
                eprintln!("gpu_the_pause_map_fits_every_screen: no GPU adapter; skipped");
                return;
            }
        };
        for _ in 0..30 {
            app.update();
        }
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::Select { id: "pause".into() });
        for _ in 0..8 {
            app.update();
        }
        app.world_mut().insert_resource(ScreenshotCapture::Once);
        for _ in 0..4 {
            app.update();
        }
        let shot = app
            .world()
            .resource::<LatestScreenshot>()
            .0
            .clone()
            .expect("a screenshot");
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("pause-map-{name}.png"));
        std::fs::write(&path, shot.to_png().expect("png")).expect("write");
        eprintln!("pause card: {}", path.display());

        let screen = Rect::new(0.0, 0.0, w as f32, h as f32).inflate(0.5);
        let world = app.world_mut();
        let rect = |node: &ComputedNode, at: &UiGlobalTransform| {
            Rect::from_center_size(at.translation, node.size())
        };
        let map = world
            .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<MapPanel>>()
            .single(world)
            .map(|(n, at)| rect(n, at))
            .expect("one map");
        assert!(
            map.width() > 0.4 * w as f32 && map.height() > 0.3 * h as f32,
            "{name}: the map is {map:?}"
        );
        let mut rows = world.query_filtered::<(&ComputedNode, &UiGlobalTransform), With<MenuRow>>();
        assert_eq!(rows.iter(world).count(), 4, "{name}");
        // The card's own children reach from the title to the hint.
        let card = world
            .query_filtered::<&Children, With<MenuCard>>()
            .single(world)
            .expect("one card")
            .to_vec();
        let mut nodes = world.query::<(&ComputedNode, &UiGlobalTransform)>();
        let all: Vec<Rect> = rows
            .iter(world)
            .chain(card.iter().filter_map(|e| nodes.get(world, *e).ok()))
            .map(|(n, at)| rect(n, at))
            .collect();
        for r in all {
            assert!(
                screen.contains(r.min) && screen.contains(r.max),
                "{name}: {r:?} is off the screen"
            );
        }
        for (n, at) in rows.iter(world) {
            assert!(rect(n, at).intersect(map).is_empty(), "{name}: on the map");
        }
    }
}

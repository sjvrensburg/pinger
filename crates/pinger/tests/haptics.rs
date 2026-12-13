//! P5-07: haptics. The planner itself (impacts, blows, the Listener pulse
//! from the heard level only, the settings) is unit-tested in
//! `pinger::haptics`; here:
//!
//! * the rumble system sends the planner's requests to every connected
//!   gamepad, nothing without one, and nothing with `haptics.enabled` off;
//! * the settings change through `UiCommand::SetSetting` like any other and
//!   are listed on the screens;
//! * headless runs (CPU, GPU-less agent sessions) never build haptics or audio.

use bevy::ecs::message::Messages;
use bevy::input::gamepad::{Gamepad, GamepadRumbleRequest};
use bevy::prelude::*;
use pinger::LaunchOptions;
use pinger::agent::{AgentSession, SessionConfig, SessionMode};
use pinger::audio::{CueVoices, PingerAudioPlugin};
use pinger::command::PendingCommands;
use pinger::haptics::{HapticsPlugin, HapticsState, HapticsTuning};
use pinger::perception::{ImpactFeel, ImpactObservation, ImpactSeverity, ImpactSide};
use pinger::runtime::RuntimeMode;
use pinger::settings::{HAPTICS_INTENSITY_KEY, HAPTICS_KEY, STATIC_KEY, Settings};
use pinger::sim::SimTick;
use pinger::testing::{headless_app_with, step_fixed};
use pinger::tuning::Tuned;
use pinger::vessel::impact::ImpactTuning;
use pinger_agent_protocol::{SettingValue, UiCommand};

/// Just the rumble system and what it reads, as the windowed game has them.
fn rumble_app(gamepads: usize) -> App {
    let mut app = App::new();
    app.add_message::<GamepadRumbleRequest>()
        .init_resource::<SimTick>()
        .init_resource::<Settings>()
        .init_resource::<ImpactObservation>()
        .insert_resource(Tuned(HapticsTuning::default()))
        .insert_resource(Tuned(ImpactTuning::default()))
        .add_plugins(HapticsPlugin);
    for _ in 0..gamepads {
        app.world_mut().spawn(Gamepad::default());
    }
    app.update();
    app
}

fn hit(app: &mut App, tick: u64) {
    app.world_mut()
        .resource_mut::<ImpactObservation>()
        .feel(ImpactFeel {
            tick,
            speed_mps: 2.0,
            severity: ImpactSeverity::Damaging,
            side: ImpactSide::Bow,
        });
}

fn requests(app: &mut App) -> Vec<GamepadRumbleRequest> {
    app.world_mut()
        .resource_mut::<Messages<GamepadRumbleRequest>>()
        .drain()
        .collect()
}

#[test]
fn an_impact_rumbles_every_connected_gamepad_once() {
    let mut app = rumble_app(2);
    requests(&mut app);
    hit(&mut app, 5);
    app.update();
    let sent = requests(&mut app);
    assert_eq!(sent.len(), 2, "one request per pad");
    let (strength, secs) = ImpactTuning::default().rumble(2.0).expect("felt");
    for r in &sent {
        let GamepadRumbleRequest::Add {
            intensity,
            duration,
            ..
        } = r
        else {
            panic!("an Add request");
        };
        assert_eq!(intensity.strong_motor, strength);
        assert!(intensity.weak_motor < strength);
        assert!((duration.as_secs_f32() - secs).abs() < 1e-6);
    }
    let pads: std::collections::BTreeSet<Entity> = sent.iter().map(|r| r.gamepad()).collect();
    assert_eq!(pads.len(), 2);
    // The same impact is not felt twice.
    app.update();
    assert!(requests(&mut app).is_empty());
}

#[test]
fn no_gamepad_no_requests() {
    let mut app = rumble_app(0);
    hit(&mut app, 5);
    app.update();
    assert!(requests(&mut app).is_empty());
    assert!(app.world().contains_resource::<HapticsState>());
}

#[test]
fn the_setting_switches_and_scales_the_rumble() {
    let mut app = rumble_app(1);
    app.world_mut()
        .resource_mut::<Settings>()
        .apply(HAPTICS_INTENSITY_KEY, &SettingValue::Number(0.5));
    hit(&mut app, 5);
    app.update();
    let sent = requests(&mut app);
    let (strength, _) = ImpactTuning::default().rumble(2.0).expect("felt");
    let GamepadRumbleRequest::Add { intensity, .. } = sent[0] else {
        panic!("an Add request");
    };
    assert!((intensity.strong_motor - 0.5 * strength).abs() < 1e-6);

    app.world_mut()
        .resource_mut::<Settings>()
        .apply(HAPTICS_KEY, &SettingValue::Bool(false));
    hit(&mut app, 9);
    app.update();
    assert!(requests(&mut app).is_empty(), "off is off");
}

#[test]
fn the_settings_change_by_command_and_are_listed() {
    let mut app = headless_app_with(&LaunchOptions {
        mode: RuntimeMode::HeadlessCpu,
        ..Default::default()
    });
    step_fixed(&mut app, 2);
    let s = *app.world().resource::<Settings>();
    assert!(s.haptics, "rumble on by default");
    assert_eq!((s.haptics_intensity, s.crt_static), (1.0, 1.0));
    {
        let mut p = app.world_mut().resource_mut::<PendingCommands>();
        p.push_ui(UiCommand::SetSetting {
            key: HAPTICS_KEY.into(),
            value: SettingValue::Text("off".into()),
        });
        p.push_ui(UiCommand::SetSetting {
            key: HAPTICS_INTENSITY_KEY.into(),
            value: SettingValue::Number(0.3),
        });
        p.push_ui(UiCommand::SetSetting {
            key: STATIC_KEY.into(),
            value: SettingValue::Number(0.0),
        });
    }
    step_fixed(&mut app, 1);
    let s = *app.world().resource::<Settings>();
    assert!(!s.haptics);
    assert_eq!((s.haptics_intensity, s.crt_static), (0.3, 0.0));
    let listed = pinger::perception::screen_model(app.world()).settings;
    let get = |k: &str| {
        listed
            .iter()
            .find(|l| l.key == k)
            .map(|l| l.value.clone())
            .unwrap_or_else(|| panic!("{k} listed"))
    };
    assert_eq!(get(HAPTICS_KEY), SettingValue::Bool(false));
    assert_eq!(get(HAPTICS_INTENSITY_KEY), SettingValue::Number(0.3));
    assert_eq!(get(STATIC_KEY), SettingValue::Number(0.0));
}

#[test]
fn headless_runs_never_build_haptics_or_audio() {
    {
        let mode = RuntimeMode::HeadlessCpu;
        let mut app = headless_app_with(&LaunchOptions {
            mode,
            dive: true,
            ..Default::default()
        });
        step_fixed(&mut app, 5);
        assert!(!app.is_plugin_added::<HapticsPlugin>(), "{mode:?}");
        assert!(!app.world().contains_resource::<HapticsState>(), "{mode:?}");
        assert!(!app.is_plugin_added::<PingerAudioPlugin>(), "{mode:?}");
        assert!(!app.world().contains_resource::<CueVoices>(), "{mode:?}");
        assert!(
            !app.world()
                .contains_resource::<Messages<GamepadRumbleRequest>>(),
            "{mode:?}: no gamepad stack"
        );
    }
    let session =
        AgentSession::new(SessionConfig::new(SessionMode::HeadlessCpu, 1)).expect("session");
    let w = session.world();
    assert!(!w.contains_resource::<HapticsState>(), "agent: no haptics");
    assert!(!w.contains_resource::<Messages<GamepadRumbleRequest>>());
    assert!(!w.contains_resource::<CueVoices>(), "agent: no audio");
}

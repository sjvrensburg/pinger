//! P2-08: human input → commands (`bevy_enhanced_input`). Keys, gamepad
//! buttons and sticks, and BEI `ActionMock`s on the dive actions must land in
//! `PendingCommands` as the documented `PilotCommand` (docs/controls.md).

use bevy::input::InputPlugin;
use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy_enhanced_input::prelude::*;
use pinger::AppState;
use pinger::command::PendingCommands;
use pinger::input::{Blow, HumanInputPlugin, PingSweep, Throttle};
use pinger::runtime::prepare_manual;
use pinger::vessel::DIVE_SELECT_ID;
use pinger_agent_protocol::{PilotAction, PingKind, TrimSetting, UiCommand};

/// Input, states, the command buffer and the human input plugin; no window.
fn app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, InputPlugin))
        .init_resource::<PendingCommands>()
        .init_state::<AppState>()
        .add_plugins(HumanInputPlugin);
    prepare_manual(&mut app);
    app
}

fn go(app: &mut App, state: AppState) {
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(state);
    app.update();
    app.update();
}

fn keys(app: &mut App) -> Mut<'_, ButtonInput<KeyCode>> {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>()
}

/// Press `key` for one frame, release it for one, and return the actions queued.
fn tap(app: &mut App, key: KeyCode) -> Vec<PilotAction> {
    keys(app).press(key);
    app.update();
    keys(app).release(key);
    app.update();
    take_actions(app)
}

fn take_actions(app: &mut App) -> Vec<PilotAction> {
    let mut pending = app.world_mut().resource_mut::<PendingCommands>();
    let actions = pending.queued_actions().to_vec();
    // Latching is the core plugin's job; here just start afresh.
    let levers = pending.levers().clone();
    *pending = PendingCommands::default();
    pending.set_pilot(levers);
    actions
}

fn levers(app: &App) -> pinger_agent_protocol::PilotCommand {
    app.world().resource::<PendingCommands>().levers().clone()
}

fn sweep() -> PilotAction {
    PilotAction::Ping {
        kind: PingKind::Sweep,
        aim_deg: None,
    }
}

fn queued_ui(app: &App) -> Vec<UiCommand> {
    app.world()
        .resource::<PendingCommands>()
        .queued_ui()
        .to_vec()
}

fn select(id: &str) -> UiCommand {
    UiCommand::Select { id: id.into() }
}

/// Press and release `key`; the UI commands it queued (the queue is then
/// cleared, as the latch would).
fn tap_ui(app: &mut App, key: KeyCode) -> Vec<UiCommand> {
    keys(app).press(key);
    app.update();
    keys(app).release(key);
    app.update();
    let ui = queued_ui(app);
    *app.world_mut().resource_mut::<PendingCommands>() = PendingCommands::default();
    ui
}

/// P6-01: the menu keys select the screen model's items.
#[test]
fn menu_keys_select_the_highlighted_item() {
    let mut app = app();
    go(&mut app, AppState::Title);
    keys(&mut app).press(KeyCode::Enter);
    app.update();
    // The title's first item: a new campaign's briefing (Q248).
    assert_eq!(queued_ui(&app), [select("new_campaign")]);
    // Held: no repeat.
    app.update();
    assert_eq!(queued_ui(&app).len(), 1);
    keys(&mut app).release(KeyCode::Enter);
    app.update();
    *app.world_mut().resource_mut::<PendingCommands>() = PendingCommands::default();

    // Down to the single dive, then the quick dive (the item `--dive`
    // selects); confirm each.
    assert!(tap_ui(&mut app, KeyCode::ArrowDown).is_empty());
    assert_eq!(tap_ui(&mut app, KeyCode::Enter), [select("new_dive")]);
    assert!(tap_ui(&mut app, KeyCode::ArrowDown).is_empty());
    assert_eq!(tap_ui(&mut app, KeyCode::Enter), [select(DIVE_SELECT_ID)]);
    // Up past the top wraps to the last item (exit to desktop).
    tap_ui(&mut app, KeyCode::ArrowUp);
    tap_ui(&mut app, KeyCode::ArrowUp);
    tap_ui(&mut app, KeyCode::ArrowUp);
    assert_eq!(
        tap_ui(&mut app, KeyCode::Enter),
        [select("exit_to_desktop")]
    );

    // On the briefing the highlight starts at the top again; Esc is Back.
    go(&mut app, AppState::Briefing);
    assert_eq!(tap_ui(&mut app, KeyCode::Enter), [select("start_dive")]);
    assert_eq!(tap_ui(&mut app, KeyCode::Escape), [UiCommand::Back]);
}

#[test]
fn keys_map_to_pilot_commands() {
    let mut app = app();
    go(&mut app, AppState::Dive);
    assert!(take_actions(&mut app).is_empty());

    let ping = |kind| PilotAction::Ping {
        kind,
        aim_deg: None,
    };
    assert_eq!(tap(&mut app, KeyCode::Digit1), [ping(PingKind::Tick)]);
    assert_eq!(tap(&mut app, KeyCode::Digit2), [sweep()]);
    // No third ping (Q258): `3` cycles the console's views (Q270), from the
    // console to the sonar; `5` brings up the BTR; `0` on the console does
    // nothing.
    let focus = |view| PilotAction::Focus { view };
    assert_eq!(
        tap(&mut app, KeyCode::Digit3),
        [focus(pinger_agent_protocol::ConsoleView::Sonar)]
    );
    assert_eq!(
        tap(&mut app, KeyCode::Digit5),
        [focus(pinger_agent_protocol::ConsoleView::Btr)]
    );
    assert!(tap(&mut app, KeyCode::Digit0).is_empty());
    assert_eq!(tap(&mut app, KeyCode::KeyT), [PilotAction::Retrim]);
    assert_eq!(tap(&mut app, KeyCode::KeyB), [PilotAction::Blow]);
    assert_eq!(tap(&mut app, KeyCode::KeyV), [PilotAction::Flood]);
    assert_eq!(tap(&mut app, KeyCode::KeyE), [PilotAction::Manipulator]);
    assert_eq!(tap(&mut app, KeyCode::KeyG), [PilotAction::Decoy]);

    // Trim lever: one notch per press, stopping at the ends.
    assert_eq!(levers(&app).trim, TrimSetting::Neutral);
    tap(&mut app, KeyCode::KeyF);
    assert_eq!(levers(&app).trim, TrimSetting::Negative);
    tap(&mut app, KeyCode::KeyF);
    assert_eq!(levers(&app).trim, TrimSetting::Negative);
    tap(&mut app, KeyCode::KeyR);
    tap(&mut app, KeyCode::KeyR);
    assert_eq!(levers(&app).trim, TrimSetting::Positive);
    // Retrim holds the depth: the lever goes back to neutral as well.
    assert_eq!(tap(&mut app, KeyCode::KeyT), [PilotAction::Retrim]);
    assert_eq!(levers(&app).trim, TrimSetting::Neutral);
    tap(&mut app, KeyCode::KeyR);
    assert_eq!(levers(&app).trim, TrimSetting::Positive);

    // Toggles flip held levers.
    let before = levers(&app);
    assert!(!before.silent_running && before.scrubber && before.heater && before.thrusters);
    for key in [KeyCode::KeyQ, KeyCode::KeyZ, KeyCode::KeyX, KeyCode::KeyC] {
        assert!(tap(&mut app, key).is_empty(), "{key:?} is a lever");
    }
    let after = levers(&app);
    assert!(after.silent_running && !after.scrubber && !after.heater && !after.thrusters);
    tap(&mut app, KeyCode::KeyQ);
    assert!(!levers(&app).silent_running);

    // Axes follow the keys while held and spring back.
    keys(&mut app).press(KeyCode::KeyW);
    keys(&mut app).press(KeyCode::KeyD);
    app.update();
    assert_eq!((levers(&app).throttle, levers(&app).yaw), (1.0, 1.0));
    keys(&mut app).release(KeyCode::KeyW);
    keys(&mut app).release(KeyCode::KeyD);
    keys(&mut app).press(KeyCode::ArrowDown);
    keys(&mut app).press(KeyCode::KeyA);
    app.update();
    assert_eq!((levers(&app).throttle, levers(&app).yaw), (-1.0, -1.0));
    keys(&mut app).release(KeyCode::ArrowDown);
    keys(&mut app).release(KeyCode::KeyA);
    app.update();
    assert_eq!((levers(&app).throttle, levers(&app).yaw), (0.0, 0.0));
    // A held ping key fires once.
    keys(&mut app).press(KeyCode::Digit2);
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(take_actions(&mut app), [sweep()]);
}

#[test]
fn gamepad_maps_to_pilot_commands() {
    let mut app = app();
    go(&mut app, AppState::Dive);
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    app.update();
    let press = |app: &mut App, b: GamepadButton, down: bool| {
        let mut e = app.world_mut().entity_mut(pad);
        let mut g = e.get_mut::<Gamepad>().expect("gamepad");
        // BEI reads a button's analog value; the digital state is what Bevy keeps.
        if down {
            g.digital_mut().press(b);
            g.analog_mut().set(b, 1.0);
        } else {
            g.digital_mut().release(b);
            g.analog_mut().set(b, 0.0);
        }
        app.update();
    };
    press(&mut app, GamepadButton::North, true);
    press(&mut app, GamepadButton::North, false);
    assert_eq!(take_actions(&mut app), [sweep()]);
    press(&mut app, GamepadButton::DPadDown, true);
    press(&mut app, GamepadButton::DPadDown, false);
    assert_eq!(levers(&app).trim, TrimSetting::Negative);

    // The left stick: Y is the throttle, X the yaw (past the dead zone).
    {
        let mut e = app.world_mut().entity_mut(pad);
        let mut g = e.get_mut::<Gamepad>().expect("gamepad");
        g.analog_mut().set(GamepadAxis::LeftStickY, 1.0);
        g.analog_mut().set(GamepadAxis::LeftStickX, -1.0);
    }
    app.update();
    let l = levers(&app);
    assert!(l.throttle > 0.9, "{}", l.throttle);
    assert!(l.yaw < -0.9, "{}", l.yaw);
}

/// The entity of action `A`.
fn action<A: InputAction>(app: &mut App) -> Entity {
    let mut q = app.world_mut().query_filtered::<Entity, With<Action<A>>>();
    q.single(app.world()).expect("one action")
}

#[test]
fn action_mocks_map_to_pilot_commands() {
    let mut app = app();
    go(&mut app, AppState::Dive);
    let (s, b, t) = (
        action::<PingSweep>(&mut app),
        action::<Blow>(&mut app),
        action::<Throttle>(&mut app),
    );
    app.world_mut()
        .entity_mut(s)
        .insert(ActionMock::once(TriggerState::Fired, true));
    app.world_mut()
        .entity_mut(b)
        .insert(ActionMock::once(TriggerState::Fired, true));
    app.world_mut()
        .entity_mut(t)
        .insert(ActionMock::once(TriggerState::Fired, 0.5f32));
    app.update();
    let mut got = take_actions(&mut app);
    got.sort_by_key(|a| format!("{a:?}"));
    assert_eq!(got, [PilotAction::Blow, sweep()]);
    assert_eq!(levers(&app).throttle, 0.5);
    app.update();
    assert_eq!(levers(&app).throttle, 0.0, "the mock lasted one update");
}

#[test]
fn dive_controls_exist_only_in_a_dive() {
    let mut app = app();
    go(&mut app, AppState::Title);
    let mut q = app
        .world_mut()
        .query_filtered::<Entity, With<Action<PingSweep>>>();
    assert_eq!(q.iter(app.world()).count(), 0);
    go(&mut app, AppState::Dive);
    assert_eq!(q.iter(app.world()).count(), 1);
    // Title keys do nothing in a dive, dive keys nothing on the title.
    keys(&mut app).press(KeyCode::Enter);
    app.update();
    keys(&mut app).release(KeyCode::Enter);
    assert!(
        app.world()
            .resource::<PendingCommands>()
            .queued_ui()
            .is_empty()
    );
    go(&mut app, AppState::Title);
    assert_eq!(q.iter(app.world()).count(), 0);
    assert!(tap(&mut app, KeyCode::Digit2).is_empty());
}

#[test]
fn a_felt_impact_rumbles_each_gamepad_once() {
    use bevy::input::gamepad::{GamepadRumbleIntensity, GamepadRumbleRequest};
    use pinger::perception::{ImpactFeel, ImpactObservation, ImpactSeverity, ImpactSide};
    use pinger::tuning::Tuned;
    use pinger::vessel::ImpactTuning;

    use pinger::haptics::{HapticsPlugin, HapticsTuning};

    #[derive(Resource, Default)]
    struct Rumbles(Vec<GamepadRumbleRequest>);
    // `app()` plus the haptics the windowed game adds beside the input (P5-07).
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, InputPlugin))
        .init_resource::<PendingCommands>()
        .init_state::<AppState>()
        .init_resource::<pinger::sim::SimTick>()
        .init_resource::<pinger::settings::Settings>()
        .init_resource::<ImpactObservation>()
        .insert_resource(Tuned(ImpactTuning::default()))
        .insert_resource(Tuned(HapticsTuning::default()))
        .init_resource::<Rumbles>()
        .add_plugins((HumanInputPlugin, HapticsPlugin))
        .add_systems(
            Last,
            |mut r: MessageReader<GamepadRumbleRequest>, mut out: ResMut<Rumbles>| {
                out.0.extend(r.read().cloned());
            },
        );
    prepare_manual(&mut app);
    go(&mut app, AppState::Dive);
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    app.update();
    assert!(app.world().resource::<Rumbles>().0.is_empty());

    app.world_mut()
        .resource_mut::<ImpactObservation>()
        .feel(ImpactFeel {
            tick: 10,
            speed_mps: 3.0,
            severity: ImpactSeverity::Damaging,
            side: ImpactSide::Bow,
        });
    app.update();
    app.update();
    let rumbles = &app.world().resource::<Rumbles>().0;
    let (strength, secs) = ImpactTuning::default().rumble(3.0).expect("felt");
    assert_eq!(rumbles.len(), 1, "once per impact");
    match rumbles[0] {
        GamepadRumbleRequest::Add {
            gamepad,
            intensity,
            duration,
        } => {
            assert_eq!(gamepad, pad);
            assert_eq!(
                intensity,
                // A damaging hit: the strong motor, a little of the weak one.
                GamepadRumbleIntensity {
                    strong_motor: strength,
                    weak_motor: strength * HapticsTuning::default().impact_weak_share,
                }
            );
            assert_eq!(duration, std::time::Duration::from_secs_f32(secs));
        }
        GamepadRumbleRequest::Stop { .. } => panic!("a stop request"),
    }
}

/// `app()` plus the menus (P6-04), as the windowed game has them.
fn app_with_menus() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, InputPlugin))
        .init_resource::<PendingCommands>()
        .init_state::<AppState>()
        .add_plugins((HumanInputPlugin, pinger::flow::MenuPlugin));
    prepare_manual(&mut app);
    app
}

fn top(app: &App) -> Option<pinger::flow::Menu> {
    app.world().resource::<pinger::flow::MenuOverlay>().top()
}

fn tap_n(app: &mut App, key: KeyCode, n: usize) {
    for _ in 0..n {
        tap(app, key);
    }
}

/// Q270: in a focus view Esc goes back to the console first, and only
/// pauses from the console.
#[test]
fn esc_in_a_focus_view_returns_to_the_console() {
    use pinger::flow::Menu;
    use pinger::perception::ConsoleFocus;
    use pinger_agent_protocol::ConsoleView;
    let mut app = app_with_menus();
    go(&mut app, AppState::Dive);
    app.insert_resource(ConsoleFocus(ConsoleView::Comms));
    assert_eq!(
        tap(&mut app, KeyCode::Escape),
        [PilotAction::Focus {
            view: ConsoleView::Console
        }]
    );
    assert_eq!(top(&app), None, "not paused");
    // `7` on the comms view toggles back to the console too.
    assert_eq!(
        tap(&mut app, KeyCode::Digit7),
        [PilotAction::Focus {
            view: ConsoleView::Console
        }]
    );
    app.insert_resource(ConsoleFocus(ConsoleView::Console));
    tap(&mut app, KeyCode::Escape);
    assert_eq!(top(&app), Some(Menu::Paused));
}

/// P6-04: Esc pauses; the menu keys drive the pause menu, the settings
/// rows and the key capture; the dive's keys rest while a menu is open and
/// follow a rebinding after it.
#[test]
fn esc_pauses_and_the_menu_keys_drive_the_menus() {
    use pinger::flow::Menu;
    use pinger::settings::{KeyBindings, Settings};
    let mut app = app_with_menus();
    go(&mut app, AppState::Dive);
    assert_eq!(top(&app), None);
    tap(&mut app, KeyCode::Escape);
    assert_eq!(top(&app), Some(Menu::Paused));
    assert!(
        queued_ui(&app).is_empty(),
        "the pause is the menu's, not a tick's"
    );
    // The pilot's keys rest while paused.
    assert!(tap(&mut app, KeyCode::Digit2).is_empty());
    keys(&mut app).press(KeyCode::KeyD);
    app.update();
    assert_eq!(levers(&app).yaw, 0.0);
    keys(&mut app).release(KeyCode::KeyD);
    app.update();
    // Enter on the first item resumes.
    tap(&mut app, KeyCode::Enter);
    assert_eq!(top(&app), None);
    assert!(queued_ui(&app).is_empty(), "{:?}", queued_ui(&app));
    app.update();
    assert_eq!(tap(&mut app, KeyCode::Digit2), [sweep()]);

    // Pause → down to SETTINGS → Enter; Esc (Back) resumes from the pause.
    tap(&mut app, KeyCode::Escape);
    assert_eq!(top(&app), Some(Menu::Paused), "paused again");
    // A new menu context reads its keys from the frame after it is set up
    // (a human takes longer than that anyway).
    app.update();
    tap(&mut app, KeyCode::ArrowDown);
    tap(&mut app, KeyCode::Enter);
    assert_eq!(top(&app), Some(Menu::Settings));
    // Rows: 4 items, then the settings: bearing ring, master volume, ...
    tap_n(&mut app, KeyCode::ArrowDown, 4);
    tap(&mut app, KeyCode::Enter);
    assert!(app.world().resource::<Settings>().bearing_ring, "toggled");
    tap(&mut app, KeyCode::ArrowDown);
    tap(&mut app, KeyCode::ArrowLeft);
    tap(&mut app, KeyCode::ArrowLeft);
    assert_eq!(app.world().resource::<Settings>().audio.master_db, -6.0);
    tap(&mut app, KeyCode::ArrowRight);
    assert_eq!(app.world().resource::<Settings>().audio.master_db, -3.0);

    // Controls: Enter on PING TICK (row 2 + 4) captures the next key.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(select("controls"));
    app.update();
    assert_eq!(top(&app), Some(Menu::Controls));
    tap_n(&mut app, KeyCode::ArrowDown, 6);
    tap(&mut app, KeyCode::Enter);
    assert_eq!(
        app.world()
            .resource::<pinger::flow::menu::RebindCapture>()
            .0,
        Some("ping_tick")
    );
    // Arrows do not move the highlight while capturing; the key binds.
    tap(&mut app, KeyCode::KeyI);
    assert_eq!(
        app.world().resource::<KeyBindings>().keys("ping_tick"),
        [KeyCode::KeyI]
    );
    // A key bound elsewhere is refused, with the reason on the menu.
    tap(&mut app, KeyCode::Enter);
    tap(&mut app, KeyCode::KeyQ);
    assert_eq!(
        app.world().resource::<KeyBindings>().keys("ping_tick"),
        [KeyCode::KeyI]
    );
    let status = app
        .world()
        .resource::<pinger::flow::MenuOverlay>()
        .status
        .clone();
    assert!(
        status
            .as_deref()
            .is_some_and(|s| s.contains("ALREADY BOUND")),
        "{status:?}"
    );
    // Esc while capturing cancels the capture only.
    tap(&mut app, KeyCode::Enter);
    tap(&mut app, KeyCode::Escape);
    assert_eq!(top(&app), Some(Menu::Controls));
    // Back out of the controls, the settings and the pause.
    tap_n(&mut app, KeyCode::Escape, 3);
    assert_eq!(top(&app), None);
    app.update();
    // The dive's keys follow the new binding.
    let tick = PilotAction::Ping {
        kind: PingKind::Tick,
        aim_deg: None,
    };
    assert_eq!(tap(&mut app, KeyCode::KeyI), [tick]);
    assert!(tap(&mut app, KeyCode::Digit1).is_empty());
}

/// P6-04: `input.invert_throttle` inverts the stick, not the keys.
#[test]
fn inverted_sticks_follow_the_setting() {
    let mut app = app_with_menus();
    go(&mut app, AppState::Dive);
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    app.update();
    app.world_mut()
        .resource_mut::<pinger::settings::Settings>()
        .invert_throttle = true;
    app.update();
    app.update();
    {
        let mut e = app.world_mut().entity_mut(pad);
        let mut g = e.get_mut::<Gamepad>().expect("gamepad");
        g.analog_mut().set(GamepadAxis::LeftStickY, 1.0);
    }
    app.update();
    assert!(levers(&app).throttle < -0.9, "{}", levers(&app).throttle);
    {
        let mut e = app.world_mut().entity_mut(pad);
        let mut g = e.get_mut::<Gamepad>().expect("gamepad");
        g.analog_mut().set(GamepadAxis::LeftStickY, 0.0);
    }
    keys(&mut app).press(KeyCode::KeyW);
    app.update();
    assert_eq!(levers(&app).throttle, 1.0, "keys are not inverted");
}

/// Q324: LEFT/RIGHT held on the briefing turn the map. That is how the
/// picture is seen, not a command: nothing is queued for the rules.
#[test]
fn left_and_right_turn_the_briefings_map() {
    use pinger::hud::MapView;
    use pinger::perception::BriefingMap;
    use pinger::recorders::RecorderTuning;
    use pinger::trench::SectorLayout;
    use pinger::vessel::DiveTuning;
    let mut app = app();
    app.init_resource::<MapView>();
    go(&mut app, AppState::Briefing);
    let hold = |app: &mut App, key: KeyCode| {
        keys(app).press(key);
        for _ in 0..4 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        keys(app).release(key);
        app.update();
        app.world().resource::<MapView>().yaw
    };
    assert_eq!(hold(&mut app, KeyCode::ArrowRight), 0.0, "no map yet");
    app.insert_resource(BriefingMap::new(
        &SectorLayout::test(),
        &DiveTuning::default(),
        &RecorderTuning::default(),
        &Default::default(),
    ));
    let right = hold(&mut app, KeyCode::ArrowRight);
    assert!(right > 0.005 && right < 3.0, "{right}");
    assert!(app.world().resource::<MapView>().by_hand);
    let left = hold(&mut app, KeyCode::KeyA);
    assert!(left < right || left > 3.0, "{left}, back from {right}");
    assert!(queued_ui(&app).is_empty());
}

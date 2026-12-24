//! Q332: fingers → commands. Touch messages on a window of a phone's or a
//! tablet's size must land in `PendingCommands` as the commands of the keys
//! (docs/controls.md), and taps on the menus' rows choose them.

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::touch::{TouchInput, TouchPhase};
use bevy::input::{ButtonState, InputPlugin};
use bevy::math::{Affine2, Rect};
use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::{PrimaryWindow, WindowResolution};
use pinger::AppState;
use pinger::command::PendingCommands;
use pinger::console::{ConsoleScreen, Instrument};
use pinger::flow::{Menu, MenuOverlay};
use pinger::hud::screens::MenuRow;
use pinger::hud::{MapPanel, MapView};
use pinger::input::HumanInputPlugin;
use pinger::perception::{ConsoleFocus, HudState};
use pinger::recorders::HudCargo;
use pinger::runtime::prepare_manual;
use pinger::settings::Settings;
use pinger::touch::{Button, TouchControls, TouchLayout};
use pinger_agent_protocol::{
    ConsoleView, PilotAction, PilotCommand, PingKind, SettingValue, TrimSetting, UiCommand,
};

const PHONE: Vec2 = Vec2::new(844.0, 334.0);
const TABLET: Vec2 = Vec2::new(1024.0, 690.0);

/// The human input and the menus on a window of `size`, in `state`.
fn app(size: Vec2, state: AppState) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, InputPlugin))
        .init_resource::<PendingCommands>()
        .init_state::<AppState>()
        .add_plugins((HumanInputPlugin, pinger::flow::MenuPlugin));
    // Three physical pixels to a logical one, as a phone has.
    let physical = (size * 3.0).as_uvec2();
    app.world_mut().spawn((
        Window {
            resolution: WindowResolution::new(physical.x, physical.y)
                .with_scale_factor_override(3.0),
            ..default()
        },
        PrimaryWindow,
    ));
    prepare_manual(&mut app);
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(state);
    app.update();
    app.update();
    app
}

fn send(app: &mut App, id: u64, phase: TouchPhase, position: Vec2) {
    let window = app
        .world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world())
        .expect("a window");
    app.world_mut().write_message(TouchInput {
        phase,
        position,
        window,
        force: None,
        id,
    });
}

fn finger(app: &mut App, id: u64, phase: TouchPhase, at: Vec2) {
    send(app, id, phase, at);
    app.update();
}

fn tap(app: &mut App, at: Vec2) {
    finger(app, 1, TouchPhase::Started, at);
    finger(app, 1, TouchPhase::Ended, at);
}

/// Where `button` is on the glass now.
fn place(app: &App, size: Vec2, button: Button) -> Vec2 {
    let more = app.world().resource::<TouchControls>().more;
    TouchLayout::new(size, more)
        .rect_of(button)
        .unwrap_or_else(|| panic!("{button:?} is on show"))
        .center()
}

/// The commands queued since the last call (the levers stay, as after a tick).
fn take(app: &mut App) -> (Vec<PilotAction>, Vec<UiCommand>) {
    let mut pending = app.world_mut().resource_mut::<PendingCommands>();
    let out = (
        pending.queued_actions().to_vec(),
        pending.queued_ui().to_vec(),
    );
    let levers = pending.levers().clone();
    *pending = PendingCommands::default();
    pending.set_pilot(levers);
    out
}

fn press(app: &mut App, size: Vec2, button: Button) -> Vec<PilotAction> {
    let at = place(app, size, button);
    tap(app, at);
    take(app).0
}

fn levers(app: &App) -> PilotCommand {
    app.world().resource::<PendingCommands>().levers().clone()
}

fn ping(kind: PingKind) -> PilotAction {
    PilotAction::Ping {
        kind,
        aim_deg: None,
    }
}

#[test]
fn every_button_gives_the_command_of_its_key() {
    for size in [PHONE, TABLET, Vec2::new(390.0, 664.0)] {
        let mut app = app(size, AppState::Dive);
        app.insert_resource(TouchControls::shown());
        let phone = size != TABLET;
        assert_eq!(press(&mut app, size, Button::Ping), [ping(PingKind::Tick)]);
        assert_eq!(
            press(&mut app, size, Button::Sweep),
            [ping(PingKind::Sweep)]
        );
        assert_eq!(
            press(&mut app, size, Button::Range),
            [PilotAction::ScopeRange]
        );
        assert_eq!(
            press(&mut app, size, Button::Arm),
            [PilotAction::Manipulator]
        );
        // Trim: one notch a tap; HOLD goes back to neutral and holds.
        assert!(press(&mut app, size, Button::Sink).is_empty());
        assert_eq!(levers(&app).trim, TrimSetting::Negative);
        press(&mut app, size, Button::Rise);
        press(&mut app, size, Button::Rise);
        assert_eq!(levers(&app).trim, TrimSetting::Positive);
        assert_eq!(press(&mut app, size, Button::Hold), [PilotAction::Retrim]);
        assert_eq!(levers(&app).trim, TrimSetting::Neutral);
        assert!(press(&mut app, size, Button::Quiet).is_empty());
        assert!(levers(&app).silent_running);
        // The rest is behind MORE on a phone.
        if phone {
            assert!(press(&mut app, size, Button::More).is_empty());
        }
        for (button, action) in [
            (Button::Air, PilotAction::CallAir),
            (Button::Decoy, PilotAction::Decoy),
            (Button::Blow, PilotAction::Blow),
            (Button::Flood, PilotAction::Flood),
        ] {
            assert_eq!(press(&mut app, size, button), [action], "{button:?}");
        }
        for button in [Button::Scrub, Button::Thrust] {
            assert!(press(&mut app, size, button).is_empty());
        }
        let l = levers(&app);
        assert!(!l.scrubber && !l.thrusters);
        let at = place(&app, size, Button::Ring);
        tap(&mut app, at);
        assert!(matches!(
            take(&mut app).1.as_slice(),
            [UiCommand::SetSetting { key, value: SettingValue::Bool(true) }]
                if key == "access.bearing_ring"
        ));
        if phone {
            press(&mut app, size, Button::More);
            let btr = Button::View(ConsoleView::Btr);
            let view = ConsoleView::Btr;
            assert_eq!(press(&mut app, size, btr), [PilotAction::Focus { view }]);
        }
        // The pause menu is the last: then nothing on the glass works.
        let ping_at = place(&app, size, Button::Ping);
        let at = place(&app, size, Button::Menu);
        tap(&mut app, at);
        assert_eq!(
            app.world().resource::<MenuOverlay>().top(),
            Some(Menu::Paused)
        );
        take(&mut app);
        tap(&mut app, ping_at);
        assert!(take(&mut app).0.is_empty(), "paused");
    }
}

#[test]
fn the_stick_steers_while_another_finger_pings() {
    let mut app = app(PHONE, AppState::Dive);
    app.insert_resource(TouchControls::shown());
    let stick = TouchLayout::new(PHONE, false).stick;
    let r = 0.5 * stick.width();
    finger(&mut app, 7, TouchPhase::Started, stick.center());
    assert_eq!((levers(&app).throttle, levers(&app).yaw), (0.0, 0.0));
    let ahead = stick.center() - Vec2::Y * r;
    finger(&mut app, 7, TouchPhase::Moved, ahead);
    assert_eq!((levers(&app).throttle, levers(&app).yaw), (1.0, 0.0));
    // A second finger pings; the sub goes on ahead.
    let at = place(&app, PHONE, Button::Ping);
    tap(&mut app, at);
    assert_eq!(take(&mut app).0, [ping(PingKind::Tick)]);
    assert_eq!(levers(&app).throttle, 1.0);
    // The thumb slides off the stick, over a button: still steering.
    finger(
        &mut app,
        7,
        TouchPhase::Moved,
        stick.center() + Vec2::X * 3.0 * r,
    );
    assert_eq!((levers(&app).throttle, levers(&app).yaw), (0.0, 1.0));
    // Once the bow is round, it drives there.
    app.insert_resource(HudState {
        heading_deg: 90,
        ..default()
    });
    app.update();
    assert_eq!((levers(&app).throttle, levers(&app).yaw), (1.0, 0.0));
    assert!(take(&mut app).0.is_empty());
    // Let go: the levers spring back.
    finger(&mut app, 7, TouchPhase::Ended, stick.center() + Vec2::X * r);
    assert_eq!((levers(&app).throttle, levers(&app).yaw), (0.0, 0.0));
    // A finger the system takes away lets go too.
    app.insert_resource(HudState::default());
    finger(&mut app, 8, TouchPhase::Started, ahead);
    assert_eq!(levers(&app).throttle, 1.0);
    finger(&mut app, 8, TouchPhase::Canceled, ahead);
    assert_eq!(levers(&app).throttle, 0.0);
}

/// Below 60 frames a second a whole tap falls into one frame.
#[test]
fn a_tap_within_one_frame_counts_once() {
    let mut app = app(PHONE, AppState::Dive);
    app.insert_resource(TouchControls::shown());
    let at = place(&app, PHONE, Button::Sweep);
    send(&mut app, 3, TouchPhase::Started, at);
    send(&mut app, 3, TouchPhase::Ended, at);
    app.update();
    app.update();
    assert_eq!(take(&mut app).0, [ping(PingKind::Sweep)]);
    assert!(app.world().resource::<TouchControls>().held.is_empty());
}

#[test]
fn a_tap_on_an_instrument_brings_it_up_and_a_second_one_goes_back() {
    let mut app = app(PHONE, AppState::Dive);
    app.insert_resource(TouchControls::shown());
    let fly = ConsoleScreen::new(PHONE, ConsoleView::Console, true, 3.0, 0.0);
    app.insert_resource(fly);
    let depth = fly.target.slot(Instrument::Fathometer).panel.center();
    tap(&mut app, depth);
    let view = ConsoleView::Fathometer;
    assert_eq!(take(&mut app).0, [PilotAction::Focus { view }]);
    app.insert_resource(ConsoleFocus(view));
    let up = fly.target.with_view(view);
    tap(&mut app, up.slot(Instrument::Fathometer).panel.center());
    let view = ConsoleView::Console;
    assert_eq!(take(&mut app).0, [PilotAction::Focus { view }]);
}

#[test]
fn the_glass_or_the_keys_whichever_was_used_last() {
    let mut app = app(PHONE, AppState::Dive);
    let on = |app: &App| app.world().resource::<TouchControls>().on;
    assert!(!on(&app));
    finger(&mut app, 1, TouchPhase::Started, PHONE * 0.5);
    assert!(on(&app));
    finger(&mut app, 1, TouchPhase::Ended, PHONE * 0.5);
    let window = app
        .world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world())
        .expect("a window");
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::KeyW,
        logical_key: Key::Character("w".into()),
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window,
    });
    app.update();
    assert!(!on(&app));
    assert_eq!(levers(&app).throttle, 1.0);
}

/// A recorder in reach asks for the arm, which is on the first page.
#[test]
fn the_first_page_comes_back_when_the_arm_is_asked_for() {
    let mut app = app(PHONE, AppState::Dive);
    app.insert_resource(TouchControls {
        more: true,
        ..TouchControls::shown()
    });
    app.insert_resource(HudState::default());
    app.update();
    assert!(app.world().resource::<TouchControls>().more);
    let reach = HudState {
        cargo: Some(HudCargo {
            in_reach: true,
            ..default()
        }),
        ..default()
    };
    app.insert_resource(reach);
    app.update();
    assert!(!app.world().resource::<TouchControls>().more);
    // The player may look at the second page again meanwhile.
    press(&mut app, PHONE, Button::More);
    app.update();
    assert!(app.world().resource::<TouchControls>().more);
}

/// A laid-out UI node at `r` (logical pixels).
fn node(r: Rect) -> (ComputedNode, UiGlobalTransform) {
    let node = ComputedNode {
        size: r.size() * 3.0,
        ..ComputedNode::DEFAULT
    };
    let at = Affine2::from_translation(r.center() * 3.0);
    (node, UiGlobalTransform::from(at))
}

#[test]
fn a_tap_on_a_menu_row_chooses_it() {
    let mut app = app(PHONE, AppState::Title);
    let row = |i: usize| Rect::new(100.0, 50.0 + 50.0 * i as f32, 300.0, 94.0 + 50.0 * i as f32);
    for i in 0..3 {
        app.world_mut().spawn((MenuRow(i), node(row(i))));
    }
    let select = |id: &str| UiCommand::Select { id: id.into() };
    tap(&mut app, row(0).center());
    assert_eq!(take(&mut app).1, [select("new_campaign")]);
    // Begun on one row and ended on another, or taken away: nothing.
    finger(&mut app, 2, TouchPhase::Started, row(0).center());
    finger(&mut app, 2, TouchPhase::Moved, row(2).center());
    finger(&mut app, 2, TouchPhase::Ended, row(2).center());
    finger(&mut app, 3, TouchPhase::Started, row(0).center());
    finger(&mut app, 3, TouchPhase::Canceled, row(0).center());
    tap(&mut app, Vec2::new(500.0, 20.0));
    assert!(take(&mut app).1.is_empty());
}

#[test]
fn a_tap_on_a_setting_steps_it_the_way_of_its_half() {
    let mut app = app(PHONE, AppState::Dive);
    for id in ["pause", "settings"] {
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::Select { id: id.into() });
        app.update();
    }
    assert_eq!(
        app.world().resource::<MenuOverlay>().top(),
        Some(Menu::Settings)
    );
    // Four items, then the bearing ring, full screen and the master volume.
    let (ring, volume) = (
        Rect::new(20.0, 20.0, 220.0, 60.0),
        Rect::new(20.0, 70.0, 220.0, 110.0),
    );
    app.world_mut().spawn((MenuRow(4), node(ring)));
    app.world_mut().spawn((MenuRow(6), node(volume)));
    let settings = |app: &App| *app.world().resource::<Settings>();
    tap(&mut app, Vec2::new(30.0, 40.0));
    assert!(settings(&app).bearing_ring, "a toggle flips on either half");
    tap(&mut app, Vec2::new(30.0, 90.0));
    tap(&mut app, Vec2::new(30.0, 90.0));
    assert_eq!(settings(&app).audio.master_db, -6.0);
    tap(&mut app, Vec2::new(200.0, 90.0));
    assert_eq!(settings(&app).audio.master_db, -3.0);
}

#[test]
fn a_finger_turns_the_briefing_map() {
    let mut app = app(PHONE, AppState::Briefing);
    app.init_resource::<MapView>();
    let map = Rect::new(400.0, 40.0, 800.0, 260.0);
    app.world_mut().spawn((MapPanel, node(map)));
    let yaw = |app: &App| app.world().resource::<MapView>().yaw;
    let before = yaw(&app);
    finger(&mut app, 1, TouchPhase::Started, Vec2::new(500.0, 100.0));
    finger(&mut app, 1, TouchPhase::Moved, Vec2::new(600.0, 120.0));
    let turned = yaw(&app) - before;
    assert!(
        (turned - std::f32::consts::FRAC_PI_4).abs() < 1e-3,
        "a quarter of its width is an eighth of a turn: {turned}"
    );
    finger(&mut app, 1, TouchPhase::Ended, Vec2::new(600.0, 120.0));
    assert_eq!(yaw(&app) - before, turned);
    assert!(take(&mut app).1.is_empty(), "and is no command");
}

/// `PINGER_GPU_TESTS=1`: the scope's lettering is on the scope in the very
/// frame the console comes up and in every frame after a change of view (it
/// was placed on the scope of the frame before), and the controls stand
/// where the layout puts them.
#[test]
#[ignore = "needs a GPU (PINGER_GPU_TESTS=1)"]
fn gpu_the_lettering_never_lags_behind_the_scope() {
    use pinger::scope_marks::ScopeMark;
    use pinger::touch::draw::TouchNode;
    let mut app = pinger::runtime::build_app(&pinger::cli::LaunchOptions {
        mode: pinger::RuntimeMode::HeadlessGpu,
        // The console is drawn for a player: in a window, or over a replay.
        replay: Some("none.pingrec".into()),
        touch: true,
        dive: true,
        screen_size: Some(PHONE.as_uvec2()),
        ..default()
    });
    prepare_manual(&mut app);
    let mut seen = 0;
    for i in 0..400 {
        if i > 100 && i % 40 == 0 {
            let view = ConsoleView::ALL[(i / 40) % ConsoleView::ALL.len()];
            app.world_mut()
                .resource_mut::<PendingCommands>()
                .push_action(PilotAction::Focus { view });
        }
        app.update();
        let Some(console) = app.world().get_resource::<ConsoleScreen>().copied() else {
            continue;
        };
        let screen = console.layout.slot(Instrument::Sonar).screen.inflate(12.0);
        let mut marks = app.world_mut().query::<(&ScopeMark, &Node)>();
        for (mark, node) in marks.iter(app.world()) {
            let (ScopeMark::Bearing(_), Display::Flex, Val::Px(x), Val::Px(y)) =
                (mark, node.display, node.left, node.top)
            else {
                continue;
            };
            seen += 1;
            assert!(
                screen.contains(Vec2::new(x, y)),
                "update {i}, {:?}: {mark:?} at {x}, {y} is off {screen:?}",
                console.target.view
            );
        }
    }
    assert!(seen > 1000, "the lettering was drawn: {seen}");
    let layout = TouchLayout::new(PHONE, false);
    let mut nodes = app.world_mut().query::<(&TouchNode, &Node)>();
    let drawn: Vec<_> = nodes.iter(app.world()).collect();
    assert_eq!(drawn.len(), layout.buttons.len() + 2);
    for (node, at) in drawn {
        if let TouchNode::Button(b) = node {
            let r = layout.rect_of(*b).expect("on show");
            assert_eq!((at.left, at.top), (Val::Px(r.min.x), Val::Px(r.min.y)));
        }
    }
}

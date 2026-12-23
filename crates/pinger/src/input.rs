//! Human input (P2-08, ADR 0008 R1): keyboard and gamepad →
//! [`PendingCommands`], through `bevy_enhanced_input` (BEI) 0.27. This is the
//! **only** file that maps BEI actions to commands; the rules read
//! [`CurrentCommands`](crate::command::CurrentCommands) and never this.
//!
//! Added only where a human can press keys ([`human_input_available`]: the
//! windowed runtime with Bevy's input and window plugins). Headless runs and
//! agents never build it.
//!
//! # Contexts
//! * [`MenuControls`] (on the title, briefing, extraction and debrief
//!   screens, P6-01, and over a dive while the pause menu is open, P6-04):
//!   [`MenuUp`] / [`MenuDown`] move the highlight ([`MenuCursor`]) over the
//!   screen's items (and on the settings and controls menus over its
//!   settings), [`MenuConfirm`] pushes `UiCommand::Select { id }` of the
//!   highlighted item (on the title the first is `new_dive`), or flips a
//!   highlighted toggle, steps a number, or starts capturing a key
//!   ([`RebindCapture`]); [`MenuLeft`] / [`MenuRight`] step the highlighted
//!   setting down / up (`SetSetting`); [`MenuBack`] pushes `UiCommand::Back`.
//!   The rows come from the screen model ([`screen_model`]). (`F5` for the
//!   sandbox stays in `sandbox/input.rs`.)
//! * [`DiveControls`] (in a dive): the pilot's levers and actions below,
//!   plus [`PauseGame`] (`Esc`, gamepad Start: `Select("pause")`). Inactive
//!   while a menu is open over the dive.
//!
//! Each context entity is spawned on entering its state and despawned (with
//! its actions and bindings) on leaving it; the dive's is rebuilt when the
//! [`KeyBindings`] or the stick inversion change. Menu actions and the pause
//! need their keys released first (`require_reset`), so the key that opens
//! a menu does not also act in it.
//!
//! # Rebinding (P6-04)
//! On the controls menu, confirming an action's row starts a capture: the
//! next key pressed (after every key is released) becomes the action's
//! first key, its other keys stay, and the input layer pushes
//! `SetSetting { key: "bind.<action>", value }`; `Esc` cancels. A key bound
//! elsewhere is refused by the settings (the reason shows on the screen).
//! This is the only place that reads the keyboard directly, and it only
//! makes a command.
//!
//! # Dive mapping
//! Defaults ([`KeyBindings`]; rebindable, P6-04), also in `docs/controls.md`:
//!
//! | Action | Keyboard | Gamepad | Command |
//! |---|---|---|---|
//! | [`Throttle`] (axis) | `W` / `S`, `↑` / `↓` | left stick Y | `throttle` lever, while held |
//! | [`Yaw`] (axis) | `D` / `A`, `→` / `←` | left stick X | `yaw` lever, while held (positive = starboard) |
//! | [`PingTick`] | `1` | West (X) | `PilotAction::Ping { kind: tick }` |
//! | [`PingSweep`] | `2` | North (Y) | `PilotAction::Ping { kind: sweep }` |
//! | [`TrimUp`] | `R` | D-pad up | `trim` lever one step toward positive (rise) |
//! | [`TrimDown`] | `F` | D-pad down | `trim` lever one step toward negative (sink) |
//! | [`Retrim`] | `T` | right stick click | hold this depth: `trim` lever to neutral, and `PilotAction::Retrim` |
//! | [`Blow`] | `B` | left bumper | `PilotAction::Blow` |
//! | [`Flood`] | `V` | right bumper | `PilotAction::Flood` |
//! | [`SilentRunning`] | `Q` | left stick click | toggles the `silent_running` lever |
//! | [`ToggleScrubber`] | `Z` | D-pad left | toggles the `scrubber` lever |
//! | [`ToggleHeater`] | `X` | D-pad right | toggles the `heater` lever |
//! | [`ToggleThrusters`] | `C` | Select | toggles the `thrusters` lever |
//! | [`Manipulator`] | `E` | South (A) | `PilotAction::Manipulator` |
//! | [`CallAir`] | `O` | none | `PilotAction::CallAir` (the bottle of air, Q326) |
//! | [`ThrowDecoy`] | `G` | right trigger | `PilotAction::Decoy` (a clatter charge, P3-07) |
//! | [`ScopeRangeSwitch`] | `Tab` | left trigger | `PilotAction::ScopeRange` (the scope's range switch, Q256) |
//! | [`ToggleBearingRing`] | `H` | none | `UiCommand::SetSetting { key: "access.bearing_ring" }`, flipped (P5-06) |
//! | [`FocusCycle`] | `3` | East (B) | `PilotAction::Focus`: the next view (console, sonar, BTR, fathometer, comms, systems) (Q270) |
//! | [`FocusSonar`] … [`FocusSystems`] | `4` sonar, `5` BTR, `6` fathometer, `7` comms, `8` systems | none | `PilotAction::Focus` on that instrument; again: back to the console |
//! | [`FocusConsole`] | `0` | none | `PilotAction::Focus { view: console }` |
//! | left click | (mouse) | none | on the console: focus the instrument clicked; in a focus view: the tile clicked, or the console from its title plate or the CONSOLE tile |
//! | [`PauseGame`] | `Esc` (fixed) | Start | in a focus view `Focus { view: console }`; on the console `UiCommand::Select { id: "pause" }` (P6-04) |
//!
//! The axes are spring-loaded: the lever follows the key or stick every
//! frame and returns to 0 on release. `input.invert_throttle` /
//! `input.invert_yaw` invert the sticks (not the keys). Buttons act once per press
//! (`Start<A>`). Toggles flip the lever held in [`PendingCommands`].
//!
//! # Output
//! Gamepad rumble is [`crate::haptics`] (P5-07), added beside this plugin.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_enhanced_input::prelude::*;
use pinger_agent_protocol::{
    ConsoleView, PilotAction, PilotCommand, PingKind, SettingRange, SettingValue, TrimSetting,
    UiCommand, UiSetting,
};

use crate::command::PendingCommands;
use crate::console::{ConsoleLayout, ConsoleScreen};
use crate::flow::menu::{MenuOverlay, MenuSystems, PAUSE_ID, RebindCapture};
use crate::hud::MapView;
use crate::perception::ConsoleFocus;
use crate::perception::console::focus_after;
use crate::perception::screen::edits_settings;
use crate::perception::{BriefingMap, BriefingMapTuning, MenuCursor, screen_model};
use crate::runtime::RuntimeMode;
use crate::settings::bindings::{BIND_PREFIX, key_name};
use crate::settings::{BEARING_RING_KEY, KeyBindings, Settings};
use crate::state::AppState;
use crate::tuning::Tuned;

/// Whether this app has a human at a keyboard: the windowed runtime with
/// Bevy's input and window plugins (tests build windowed-mode cores on
/// `MinimalPlugins`, without them), and not a replay
/// ([`ReplayRun`](crate::runtime::ReplayRun): the replay viewer's keys are
/// its own and never reach the commands).
pub fn human_input_available(app: &App) -> bool {
    app.world().get_resource::<RuntimeMode>() == Some(&RuntimeMode::Windowed)
        && !app.world().contains_resource::<crate::runtime::ReplayRun>()
        && app.is_plugin_added::<bevy::input::InputPlugin>()
        && app.is_plugin_added::<bevy::window::WindowPlugin>()
}

/// The menu screens' input context (title, briefing, extraction, debrief).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct MenuControls;

/// The screens with menu controls.
pub const MENU_STATES: [AppState; 4] = [
    AppState::Title,
    AppState::Briefing,
    AppState::Extraction,
    AppState::Debrief,
];

/// The dive's input context (the pilot's seat).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct DiveControls;

/// Menus: highlight the previous item.
#[derive(InputAction)]
#[action_output(bool)]
pub struct MenuUp;

/// Menus: highlight the next item.
#[derive(InputAction)]
#[action_output(bool)]
pub struct MenuDown;

/// Menus: select the highlighted item.
#[derive(InputAction)]
#[action_output(bool)]
pub struct MenuConfirm;

/// Menus: go back.
#[derive(InputAction)]
#[action_output(bool)]
pub struct MenuBack;

/// Menus: step the highlighted setting down.
#[derive(InputAction)]
#[action_output(bool)]
pub struct MenuLeft;

/// Menus: step the highlighted setting up.
#[derive(InputAction)]
#[action_output(bool)]
pub struct MenuRight;

/// Dive: open the pause menu (P6-04).
#[derive(InputAction)]
#[action_output(bool)]
pub struct PauseGame;

/// The menu context spawned over a dive while a menu is open (P6-04).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct OverlayControls;

/// Dive: throttle, `[-1, 1]`, positive ahead.
#[derive(InputAction)]
#[action_output(f32)]
pub struct Throttle;

/// Dive: yaw, `[-1, 1]`, positive clockwise (starboard).
#[derive(InputAction)]
#[action_output(f32)]
pub struct Yaw;

/// Dive: fire a Tick.
#[derive(InputAction)]
#[action_output(bool)]
pub struct PingTick;

/// Dive: fire a Sweep (straight ahead).
#[derive(InputAction)]
#[action_output(bool)]
pub struct PingSweep;

/// Dive: trim lever one step toward positive (rise).
#[derive(InputAction)]
#[action_output(bool)]
pub struct TrimUp;

/// Dive: trim lever one step toward negative (sink).
#[derive(InputAction)]
#[action_output(bool)]
pub struct TrimDown;

/// Dive: re-calibrate the trim at the current depth.
#[derive(InputAction)]
#[action_output(bool)]
pub struct Retrim;

/// Dive: blow ballast.
#[derive(InputAction)]
#[action_output(bool)]
pub struct Blow;

/// Dive: flood ballast.
#[derive(InputAction)]
#[action_output(bool)]
pub struct Flood;

/// Dive: silent running on/off.
#[derive(InputAction)]
#[action_output(bool)]
pub struct SilentRunning;

/// Dive: CO2 scrubber on/off.
#[derive(InputAction)]
#[action_output(bool)]
pub struct ToggleScrubber;

/// Dive: heater on/off.
#[derive(InputAction)]
#[action_output(bool)]
pub struct ToggleHeater;

/// Dive: thrusters on/off.
#[derive(InputAction)]
#[action_output(bool)]
pub struct ToggleThrusters;

/// Dive: use the manipulator arm.
#[derive(InputAction)]
#[action_output(bool)]
pub struct Manipulator;

/// Dive: call for the bottle of air (Q326).
#[derive(InputAction)]
#[action_output(bool)]
pub struct CallAir;

/// Dive: throw a clatter charge (P3-07).
#[derive(InputAction)]
#[action_output(bool)]
pub struct ThrowDecoy;

/// Dive: the scope's range switch (Q256).
#[derive(InputAction)]
#[action_output(bool)]
pub struct ScopeRangeSwitch;

/// Dive: the accessibility bearing ring on/off (P5-06).
#[derive(InputAction)]
#[action_output(bool)]
pub struct ToggleBearingRing;

/// Dive: the next console view (Q270).
#[derive(InputAction)]
#[action_output(bool)]
pub struct FocusCycle;

/// Dive: the sonar large (again: the console).
#[derive(InputAction)]
#[action_output(bool)]
pub struct FocusSonar;

/// Dive: the BTR large (again: the console).
#[derive(InputAction)]
#[action_output(bool)]
pub struct FocusBtr;

/// Dive: the fathometer large (again: the console).
#[derive(InputAction)]
#[action_output(bool)]
pub struct FocusFathometer;

/// Dive: comms large (again: the console).
#[derive(InputAction)]
#[action_output(bool)]
pub struct FocusComms;

/// Dive: life support large (again: the console).
#[derive(InputAction)]
#[action_output(bool)]
pub struct FocusSystems;

/// Dive: back to the whole console.
#[derive(InputAction)]
#[action_output(bool)]
pub struct FocusConsole;

/// Keyboard and gamepad → [`PendingCommands`]. Added by
/// [`PingerCorePlugin`](crate::PingerCorePlugin) when
/// [`human_input_available`]; needs `InputPlugin`, `StatesPlugin`, the
/// [`AppState`] state and [`PendingCommands`].
pub struct HumanInputPlugin;

impl Plugin for HumanInputPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<EnhancedInputPlugin>() {
            app.add_plugins(EnhancedInputPlugin);
        }
        app.init_resource::<Settings>()
            .init_resource::<KeyBindings>()
            .init_resource::<MenuOverlay>()
            .init_resource::<RebindCapture>()
            .add_input_context::<MenuControls>()
            .add_input_context::<DiveControls>()
            .configure_sets(
                PreUpdate,
                MenuSystems::Layer.after(EnhancedInputSystems::Trigger),
            )
            .add_systems(OnEnter(AppState::Dive), spawn_dive_controls)
            .add_systems(
                PreUpdate,
                (
                    capture_key
                        .after(EnhancedInputSystems::Trigger)
                        .before(MenuSystems::Layer),
                    dive_axes
                        .after(EnhancedInputSystems::Apply)
                        .run_if(in_state(AppState::Dive))
                        .run_if(no_menu),
                ),
            )
            .add_systems(
                Update,
                (
                    rebuild_dive_controls.run_if(in_state(AppState::Dive)),
                    overlay_controls,
                )
                    .chain(),
            )
            .add_observer(|_: On<Start<MenuConfirm>>, mut commands: Commands| {
                commands.queue(confirm_menu);
            })
            .add_observer(|_: On<Start<MenuUp>>, mut commands: Commands| {
                commands.queue(|world: &mut World| step_menu(world, -1));
            })
            .add_observer(|_: On<Start<MenuDown>>, mut commands: Commands| {
                commands.queue(|world: &mut World| step_menu(world, 1));
            })
            .add_observer(|_: On<Start<MenuLeft>>, mut commands: Commands| {
                commands.queue(|world: &mut World| step_setting(world, -1));
            })
            .add_observer(|_: On<Start<MenuRight>>, mut commands: Commands| {
                commands.queue(|world: &mut World| step_setting(world, 1));
            })
            .add_observer(|_: On<Fire<MenuLeft>>, mut commands: Commands| {
                commands.queue(|world: &mut World| turn_map(world, -1.0));
            })
            .add_observer(|_: On<Fire<MenuRight>>, mut commands: Commands| {
                commands.queue(|world: &mut World| turn_map(world, 1.0));
            })
            .add_observer(
                |_: On<Start<MenuBack>>,
                 capture: Res<RebindCapture>,
                 mut pending: ResMut<PendingCommands>| {
                    // Esc while capturing a key cancels the capture only.
                    if capture.0.is_none() {
                        pending.push_ui(UiCommand::Back);
                    }
                },
            )
            .add_observer(
                |_: On<Start<PauseGame>>,
                 focus: Option<Res<ConsoleFocus>>,
                 mut pending: ResMut<PendingCommands>| {
                    // In a focus view Esc goes back to the console first.
                    if view_now(focus.as_deref(), &pending) != ConsoleView::Console {
                        push(
                            &mut pending,
                            PilotAction::Focus {
                                view: ConsoleView::Console,
                            },
                        );
                    } else {
                        pending.push_ui(UiCommand::Select {
                            id: PAUSE_ID.into(),
                        });
                    }
                },
            )
            .add_systems(
                Update,
                click_console
                    .run_if(in_state(AppState::Dive))
                    .run_if(no_menu),
            );
        focus_on::<FocusCycle>(app, |now| now.next());
        focus_on::<FocusSonar>(app, |now| toggled(now, ConsoleView::Sonar));
        focus_on::<FocusBtr>(app, |now| toggled(now, ConsoleView::Btr));
        focus_on::<FocusFathometer>(app, |now| toggled(now, ConsoleView::Fathometer));
        focus_on::<FocusComms>(app, |now| toggled(now, ConsoleView::Comms));
        focus_on::<FocusSystems>(app, |now| toggled(now, ConsoleView::Systems));
        focus_on::<FocusConsole>(app, |_| ConsoleView::Console);
        for state in MENU_STATES {
            app.add_systems(OnEnter(state), move |mut commands: Commands| {
                spawn_menu_controls(&mut commands, state);
            });
        }
        on_press::<PingTick>(app, |p| push(p, ping(PingKind::Tick)));
        on_press::<PingSweep>(app, |p| push(p, ping(PingKind::Sweep)));
        // `T` means "hold this depth": the lever back to neutral, and neutral
        // re-calibrated here. `Retrim` alone leaves the lever where it is, so
        // with trim up or down the sub went on rising or sinking (lead's first
        // dive, 2026-12-19). Agents set the lever and send `Retrim` themselves.
        on_press::<Retrim>(app, |p| {
            lever(p, |l| l.trim = TrimSetting::Neutral);
            push(p, PilotAction::Retrim);
        });
        on_press::<Blow>(app, |p| push(p, PilotAction::Blow));
        on_press::<Flood>(app, |p| push(p, PilotAction::Flood));
        on_press::<Manipulator>(app, |p| push(p, PilotAction::Manipulator));
        on_press::<CallAir>(app, |p| push(p, PilotAction::CallAir));
        on_press::<ThrowDecoy>(app, |p| push(p, PilotAction::Decoy));
        on_press::<ScopeRangeSwitch>(app, |p| push(p, PilotAction::ScopeRange));
        on_press::<TrimUp>(app, |p| lever(p, |l| l.trim = trim_up(l.trim)));
        on_press::<TrimDown>(app, |p| lever(p, |l| l.trim = trim_down(l.trim)));
        on_press::<SilentRunning>(app, |p| {
            lever(p, |l| l.silent_running = !l.silent_running);
        });
        on_press::<ToggleScrubber>(app, |p| lever(p, |l| l.scrubber = !l.scrubber));
        on_press::<ToggleHeater>(app, |p| lever(p, |l| l.heater = !l.heater));
        on_press::<ToggleThrusters>(app, |p| lever(p, |l| l.thrusters = !l.thrusters));
        app.add_observer(
            |_: On<Start<ToggleBearingRing>>,
             settings: Res<Settings>,
             mut pending: ResMut<PendingCommands>| {
                toggle_setting(&mut pending, &settings, BEARING_RING_KEY);
            },
        );

        #[cfg(feature = "dev")]
        app.add_systems(
            PreUpdate,
            egui_blocks_keyboard.before(EnhancedInputSystems::Update),
        );
    }
}

/// While an egui panel has keyboard focus (dev builds), keys do not fly the sub.
#[cfg(feature = "dev")]
fn egui_blocks_keyboard(
    egui: Option<Res<bevy_egui::input::EguiWantsInput>>,
    mut sources: ResMut<ActionSources>,
) {
    let wants = egui.is_some_and(|e| e.wants_any_keyboard_input());
    if sources.keyboard == wants {
        sources.keyboard = !wants;
    }
}

/// Run `f` on [`PendingCommands`] once per press of `A`.
fn on_press<A: InputAction>(app: &mut App, f: fn(&mut PendingCommands)) {
    app.add_observer(
        move |_: On<Start<A>>, mut pending: ResMut<PendingCommands>| {
            f(&mut pending);
        },
    );
}

/// The console view after what is already queued for the next tick.
fn view_now(focus: Option<&ConsoleFocus>, pending: &PendingCommands) -> ConsoleView {
    focus_after(
        focus.map_or(ConsoleView::Console, |f| f.0),
        pending.queued_actions(),
    )
}

/// `view` from `now`, or the console when it is already up.
pub fn toggled(now: ConsoleView, view: ConsoleView) -> ConsoleView {
    if now == view {
        ConsoleView::Console
    } else {
        view
    }
}

/// Push `PilotAction::Focus` on the view `f` picks from the one in force,
/// once per press of `A` (nothing when it would not change).
fn focus_on<A: InputAction>(app: &mut App, f: fn(ConsoleView) -> ConsoleView) {
    app.add_observer(
        move |_: On<Start<A>>,
              focus: Option<Res<ConsoleFocus>>,
              mut pending: ResMut<PendingCommands>| {
            let now = view_now(focus.as_deref(), &pending);
            let view = f(now);
            if view != now {
                push(&mut pending, PilotAction::Focus { view });
            }
        },
    );
}

/// `Update` (dive, no menu): a left click on the console asks for the view
/// it hits (`ConsoleLayout::hit`).
fn click_console(
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    screen: Option<Res<ConsoleScreen>>,
    focus: Option<Res<ConsoleFocus>>,
    mut pending: ResMut<PendingCommands>,
) {
    let (Some(buttons), Some(screen)) = (buttons, screen) else {
        return;
    };
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let Some(at) = windows.single().ok().and_then(Window::cursor_position) else {
        return;
    };
    let now = view_now(focus.as_deref(), &pending);
    let layout = if now == screen.target.view {
        screen.target
    } else {
        ConsoleLayout::new(screen.target.viewport, now)
    };
    if let Some(view) = layout.hit(at) {
        push(&mut pending, PilotAction::Focus { view });
    }
}

fn ping(kind: PingKind) -> PilotAction {
    PilotAction::Ping {
        kind,
        aim_deg: None,
    }
}

fn push(pending: &mut PendingCommands, action: PilotAction) {
    pending.push_action(action);
}

/// Queue flipping on/off setting `key`: the opposite of its value after
/// whatever is already queued for the next tick (two presses in one frame
/// cancel out).
pub fn toggle_setting(pending: &mut PendingCommands, settings: &Settings, key: &str) {
    let mut now = *settings;
    for cmd in pending.queued_ui() {
        if let UiCommand::SetSetting { key: k, value } = cmd
            && k == key
        {
            now.apply(k, value);
        }
    }
    let Some(on) = now.get_bool(key) else {
        return;
    };
    pending.push_ui(UiCommand::SetSetting {
        key: key.into(),
        value: SettingValue::Bool(!on),
    });
}

/// Change the held levers.
fn lever(pending: &mut PendingCommands, f: impl FnOnce(&mut PilotCommand)) {
    let mut levers = pending.levers().clone();
    f(&mut levers);
    pending.set_pilot(levers);
}

/// One notch toward positive trim (rise).
pub fn trim_up(t: TrimSetting) -> TrimSetting {
    match t {
        TrimSetting::Negative => TrimSetting::Neutral,
        TrimSetting::Neutral | TrimSetting::Positive => TrimSetting::Positive,
    }
}

/// One notch toward negative trim (sink).
pub fn trim_down(t: TrimSetting) -> TrimSetting {
    match t {
        TrimSetting::Positive => TrimSetting::Neutral,
        TrimSetting::Neutral | TrimSetting::Negative => TrimSetting::Negative,
    }
}

/// `PreUpdate` (dive, after BEI): the throttle and yaw levers follow the
/// axes, so they apply to this frame's fixed ticks.
fn dive_axes(
    throttle: Query<&Action<Throttle>>,
    yaw: Query<&Action<Yaw>>,
    mut pending: ResMut<PendingCommands>,
) {
    let (Ok(throttle), Ok(yaw)) = (throttle.single(), yaw.single()) else {
        return;
    };
    let t = (**throttle).clamp(-1.0, 1.0);
    let y = (**yaw).clamp(-1.0, 1.0);
    let levers = pending.levers();
    if levers.throttle != t || levers.yaw != y {
        lever(&mut pending, |l| {
            l.throttle = t;
            l.yaw = y;
        });
    }
}

/// No menu is open over the game.
fn no_menu(overlay: Option<Res<MenuOverlay>>) -> bool {
    overlay.is_none_or(|o| !o.is_open())
}

/// Menu and pause actions wait for their keys to be released first.
fn needs_reset() -> ActionSettings {
    ActionSettings {
        require_reset: true,
        ..default()
    }
}

/// `OnEnter` a menu screen: its menu context.
fn spawn_menu_controls(commands: &mut Commands, state: AppState) {
    let ctx = commands
        .spawn((
            Name::new("menu controls"),
            MenuControls,
            DespawnOnExit(state),
        ))
        .id();
    menu_bindings(commands, ctx);
}

/// The menu actions of context `ctx`.
fn menu_bindings(commands: &mut Commands, ctx: Entity) {
    use GamepadButton as G;
    use KeyCode as K;
    let s = Some(needs_reset());
    button::<MenuControls, MenuUp>(commands, ctx, &[K::ArrowUp, K::KeyW], &[G::DPadUp], s);
    button::<MenuControls, MenuDown>(commands, ctx, &[K::ArrowDown, K::KeyS], &[G::DPadDown], s);
    button::<MenuControls, MenuLeft>(commands, ctx, &[K::ArrowLeft, K::KeyA], &[G::DPadLeft], s);
    button::<MenuControls, MenuRight>(commands, ctx, &[K::ArrowRight, K::KeyD], &[G::DPadRight], s);
    button::<MenuControls, MenuConfirm>(
        commands,
        ctx,
        &[K::Enter, K::NumpadEnter, K::Space],
        &[G::Start, G::South],
        s,
    );
    button::<MenuControls, MenuBack>(commands, ctx, &[K::Escape, K::Backspace], &[G::East], s);
}

/// `Update`: while a menu is open over a dive, a menu context of its own
/// and the pilot's context inactive; back to flying when it closes.
fn overlay_controls(
    mut commands: Commands,
    overlay: Option<Res<MenuOverlay>>,
    state: Res<State<AppState>>,
    overlays: Query<Entity, With<OverlayControls>>,
    dive: Query<(Entity, &ContextActivity<DiveControls>)>,
) {
    let open = overlay.is_some_and(|o| o.is_open()) && *state.get() == AppState::Dive;
    match (open, overlays.iter().next()) {
        (true, None) => {
            let ctx = commands
                .spawn((
                    Name::new("menu controls (over the dive)"),
                    MenuControls,
                    OverlayControls,
                    DespawnOnExit(AppState::Dive),
                ))
                .id();
            menu_bindings(&mut commands, ctx);
        }
        (false, Some(_)) => {
            for e in &overlays {
                commands.entity(e).despawn();
            }
        }
        _ => {}
    }
    for (e, active) in &dive {
        if **active == open {
            commands
                .entity(e)
                .insert(ContextActivity::<DiveControls>::new(!open));
        }
    }
}

/// Select the highlighted item of the screen on show (its model, never a
/// copy of its own); on a setting row (the settings and controls menus)
/// flip a toggle, step a number up (wrapping) or capture a key.
fn confirm_menu(world: &mut World) {
    if capturing(world) {
        return;
    }
    let screen = screen_model(world);
    let index = world
        .get_resource::<MenuCursor>()
        .map_or(0, |c| c.index_on(&screen));
    if let Some(item) = screen.items.get(index) {
        let id = item.id.clone();
        world
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::Select { id });
        return;
    }
    let Some(setting) = edits_settings(&screen)
        .then(|| screen.settings.get(index - screen.items.len()))
        .flatten()
    else {
        return;
    };
    if let (SettingRange::Key, Some(id)) = (&setting.range, setting.key.strip_prefix(BIND_PREFIX)) {
        let action = crate::settings::BIND_ACTIONS
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.id);
        world.resource_mut::<RebindCapture>().0 = action;
        return;
    }
    if let Some(value) = stepped(setting, 1, true) {
        world
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::SetSetting {
                key: setting.key.clone(),
                value,
            });
    }
}

/// A key is being captured.
fn capturing(world: &World) -> bool {
    world
        .get_resource::<RebindCapture>()
        .is_some_and(|c| c.0.is_some())
}

/// `setting` one step in direction `dir` (a toggle flips); `wrap` wraps a
/// number at its ends. `None` when nothing changes.
pub fn stepped(setting: &UiSetting, dir: i32, wrap: bool) -> Option<SettingValue> {
    match (&setting.range, &setting.value) {
        (SettingRange::Toggle, SettingValue::Bool(on)) => Some(SettingValue::Bool(!on)),
        (SettingRange::Number { min, max, step }, SettingValue::Number(v)) => {
            let step = if *step > 0.0 {
                *step
            } else {
                (max - min) / 10.0
            };
            let raw = v + f64::from(dir) * step;
            // Snap to the step grid (a value set by an agent may be between).
            let snapped = min + ((raw - min) / step).round() * step;
            let next = if wrap && raw > max + 1e-9 {
                *min
            } else if wrap && raw < min - 1e-9 {
                *max
            } else {
                snapped.clamp(*min, *max)
            };
            let next = (next * 1000.0).round() / 1000.0;
            (next != *v).then_some(SettingValue::Number(next))
        }
        (SettingRange::Choice { options }, SettingValue::Text(t)) if !options.is_empty() => {
            let i = options.iter().position(|o| o == t).unwrap_or(0) as i64;
            let n = options.len() as i64;
            let j = (i + i64::from(dir)).rem_euclid(n) as usize;
            Some(SettingValue::Text(options[j].clone()))
        }
        _ => None,
    }
}

/// Step the highlighted setting row by `dir` (left / right).
fn step_setting(world: &mut World, dir: i32) {
    if capturing(world) {
        return;
    }
    let screen = screen_model(world);
    if !edits_settings(&screen) {
        return;
    }
    let index = world
        .get_resource::<MenuCursor>()
        .map_or(0, |c| c.index_on(&screen));
    let Some(setting) = index
        .checked_sub(screen.items.len())
        .and_then(|i| screen.settings.get(i))
    else {
        return;
    };
    if let Some(value) = stepped(setting, dir, false) {
        world
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::SetSetting {
                key: setting.key.clone(),
                value,
            });
    }
}

/// Turn the briefing's map for one frame of the key held (Q324). It only
/// changes how the picture is seen, so it is no command.
fn turn_map(world: &mut World, dir: f32) {
    if !world.contains_resource::<BriefingMap>()
        || world
            .get_resource::<MenuOverlay>()
            .is_some_and(MenuOverlay::is_open)
    {
        return;
    }
    let dt = world.resource::<Time<Real>>().delta_secs();
    let speed = world
        .get_resource::<Tuned<BriefingMapTuning>>()
        .map(|t| t.0)
        .unwrap_or_default()
        .hand_deg_per_s
        .to_radians();
    if let Some(mut view) = world.get_resource_mut::<MapView>() {
        view.turn(dir * speed * dt);
    }
}

/// Move the highlight by `delta` rows on the screen on show.
fn step_menu(world: &mut World, delta: i32) {
    if capturing(world) {
        return;
    }
    let screen = screen_model(world);
    world
        .get_resource_or_init::<MenuCursor>()
        .step(&screen, delta);
}

/// `PreUpdate`, before the menus: the controls menu's key capture. Waits
/// until no key is held, then the next key pressed becomes the action's
/// first key (`SetSetting`); `Esc` cancels. Leaving the controls menu
/// cancels too.
fn capture_key(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    overlay: Option<Res<MenuOverlay>>,
    bindings: Option<Res<KeyBindings>>,
    mut capture: ResMut<RebindCapture>,
    mut pending: ResMut<PendingCommands>,
    mut armed: Local<Option<&'static str>>,
) {
    let Some(action) = capture.0 else {
        *armed = None;
        return;
    };
    let on_controls = overlay
        .as_deref()
        .and_then(MenuOverlay::top)
        .is_some_and(|m| m == crate::flow::Menu::Controls);
    let (Some(keys), true) = (keys, on_controls) else {
        capture.0 = None;
        return;
    };
    if *armed != Some(action) {
        if keys.get_pressed().next().is_none() {
            *armed = Some(action);
        }
        return;
    }
    // Armed with nothing held: the first key held now is the new key.
    let Some(key) = keys.get_pressed().next().copied() else {
        return;
    };
    capture.0 = None;
    *armed = None;
    if key == KeyCode::Escape {
        return;
    }
    let Some(name) = key_name(key) else {
        return;
    };
    let mut names = vec![name];
    if let Some(b) = bindings {
        names.extend(
            b.keys(action)
                .iter()
                .skip(1)
                .filter(|k| **k != key)
                .filter_map(|k| key_name(*k)),
        );
    }
    pending.push_ui(UiCommand::SetSetting {
        key: format!("{BIND_PREFIX}{action}"),
        value: SettingValue::Text(names.join(" ")),
    });
}

/// `OnEnter(Dive)`: the pilot's context with the player's bindings.
fn spawn_dive_controls(
    mut commands: Commands,
    bindings: Option<Res<KeyBindings>>,
    settings: Option<Res<Settings>>,
    overlay: Option<Res<MenuOverlay>>,
) {
    let bindings = bindings.map(|b| b.clone()).unwrap_or_default();
    let settings = settings.map(|s| *s).unwrap_or_default();
    let active = overlay.is_none_or(|o| !o.is_open());
    dive_context(&mut commands, &bindings, &settings, active);
}

/// `Update` (dive): rebuild the pilot's context when the bindings or the
/// stick inversion changed.
fn rebuild_dive_controls(
    mut commands: Commands,
    bindings: Res<KeyBindings>,
    settings: Res<Settings>,
    overlay: Option<Res<MenuOverlay>>,
    contexts: Query<Entity, With<DiveControls>>,
    mut built: Local<Option<(KeyBindings, bool, bool)>>,
) {
    let now = (
        bindings.clone(),
        settings.invert_throttle,
        settings.invert_yaw,
    );
    if built.as_ref() == Some(&now) {
        return;
    }
    let first = built.is_none();
    *built = Some(now);
    if first && !contexts.is_empty() {
        // `OnEnter(Dive)` just built it from these.
        return;
    }
    for e in &contexts {
        commands.entity(e).despawn();
    }
    let active = overlay.is_none_or(|o| !o.is_open());
    dive_context(&mut commands, &bindings, &settings, active);
}

/// Spawn the pilot's context (see the [module docs](self)).
fn dive_context(commands: &mut Commands, b: &KeyBindings, settings: &Settings, active: bool) {
    let ctx = commands
        .spawn((
            Name::new("dive controls"),
            DiveControls,
            ContextActivity::<DiveControls>::new(active),
            DespawnOnExit(AppState::Dive),
        ))
        .id();
    let c = commands;
    axis::<Throttle>(
        c,
        ctx,
        b.keys("throttle_ahead"),
        b.keys("throttle_astern"),
        GamepadAxis::LeftStickY,
        settings.invert_throttle,
    );
    axis::<Yaw>(
        c,
        ctx,
        b.keys("yaw_starboard"),
        b.keys("yaw_port"),
        GamepadAxis::LeftStickX,
        settings.invert_yaw,
    );
    use GamepadButton as G;
    let k = |id: &str| b.keys(id);
    button::<DiveControls, PingTick>(c, ctx, k("ping_tick"), &[G::West], None);
    button::<DiveControls, PingSweep>(c, ctx, k("ping_sweep"), &[G::North], None);
    button::<DiveControls, TrimUp>(c, ctx, k("trim_up"), &[G::DPadUp], None);
    button::<DiveControls, TrimDown>(c, ctx, k("trim_down"), &[G::DPadDown], None);
    button::<DiveControls, Retrim>(c, ctx, k("retrim"), &[G::RightThumb], None);
    button::<DiveControls, Blow>(c, ctx, k("blow"), &[G::LeftTrigger], None);
    button::<DiveControls, Flood>(c, ctx, k("flood"), &[G::RightTrigger], None);
    button::<DiveControls, SilentRunning>(c, ctx, k("silent_running"), &[G::LeftThumb], None);
    button::<DiveControls, ToggleScrubber>(c, ctx, k("scrubber"), &[G::DPadLeft], None);
    button::<DiveControls, ToggleHeater>(c, ctx, k("heater"), &[G::DPadRight], None);
    button::<DiveControls, ToggleThrusters>(c, ctx, k("thrusters"), &[G::Select], None);
    button::<DiveControls, Manipulator>(c, ctx, k("manipulator"), &[G::South], None);
    button::<DiveControls, CallAir>(c, ctx, k("call_air"), &[], None);
    button::<DiveControls, ThrowDecoy>(c, ctx, k("decoy"), &[G::RightTrigger2], None);
    button::<DiveControls, ScopeRangeSwitch>(c, ctx, k("scope_range"), &[G::LeftTrigger2], None);
    button::<DiveControls, ToggleBearingRing>(c, ctx, k("bearing_ring"), &[], None);
    button::<DiveControls, FocusCycle>(c, ctx, k("focus_cycle"), &[G::East], None);
    button::<DiveControls, FocusSonar>(c, ctx, k("focus_sonar"), &[], None);
    button::<DiveControls, FocusBtr>(c, ctx, k("focus_btr"), &[], None);
    button::<DiveControls, FocusFathometer>(c, ctx, k("focus_fathometer"), &[], None);
    button::<DiveControls, FocusComms>(c, ctx, k("focus_comms"), &[], None);
    button::<DiveControls, FocusSystems>(c, ctx, k("focus_systems"), &[], None);
    button::<DiveControls, FocusConsole>(c, ctx, k("focus_console"), &[], None);
    button::<DiveControls, PauseGame>(c, ctx, &[KeyCode::Escape], &[G::Start], Some(needs_reset()));
}

/// A button action `A` in context `C` bound to `keys` and `buttons`.
fn button<C: Component, A: InputAction>(
    commands: &mut Commands,
    ctx: Entity,
    keys: &[KeyCode],
    buttons: &[GamepadButton],
    settings: Option<ActionSettings>,
) {
    let mut action = commands.spawn((Action::<A>::new(), ActionOf::<C>::new(ctx)));
    if let Some(s) = settings {
        action.insert(s);
    }
    let action = action.id();
    for &key in keys {
        commands.spawn((Binding::from(key), BindingOf(action)));
    }
    for &button in buttons {
        commands.spawn((Binding::from(button), BindingOf(action)));
    }
}

/// A 1D axis action `A` in the dive context: `positive` keys give +1,
/// `negative` keys −1, plus a gamepad axis with a dead zone (`invert`:
/// negated).
fn axis<A: InputAction>(
    commands: &mut Commands,
    ctx: Entity,
    positive: &[KeyCode],
    negative: &[KeyCode],
    stick: GamepadAxis,
    invert: bool,
) {
    let action = commands
        .spawn((Action::<A>::new(), ActionOf::<DiveControls>::new(ctx)))
        .id();
    for &key in positive {
        commands.spawn((Binding::from(key), BindingOf(action)));
    }
    for &key in negative {
        commands.spawn((Binding::from(key), Negate::all(), BindingOf(action)));
    }
    let mut stick = commands.spawn((Binding::from(stick), DeadZone::default(), BindingOf(action)));
    if invert {
        stick.insert(Negate::all());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_a_setting_flips_what_is_queued() {
        let mut pending = PendingCommands::default();
        let off = Settings::default();
        toggle_setting(&mut pending, &off, BEARING_RING_KEY);
        assert_eq!(
            pending.queued_ui(),
            [UiCommand::SetSetting {
                key: BEARING_RING_KEY.into(),
                value: SettingValue::Bool(true)
            }]
        );
        // A second press before the tick latches flips it back.
        toggle_setting(&mut pending, &off, BEARING_RING_KEY);
        assert_eq!(
            pending.queued_ui()[1],
            UiCommand::SetSetting {
                key: BEARING_RING_KEY.into(),
                value: SettingValue::Bool(false)
            }
        );
        // Unknown keys queue nothing.
        toggle_setting(&mut pending, &off, "audio.master");
        assert_eq!(pending.queued_ui().len(), 2);
    }

    #[test]
    fn trim_notches_stop_at_the_ends() {
        use TrimSetting::*;
        assert_eq!(trim_up(Negative), Neutral);
        assert_eq!(trim_up(Neutral), Positive);
        assert_eq!(trim_up(Positive), Positive);
        assert_eq!(trim_down(Positive), Neutral);
        assert_eq!(trim_down(Neutral), Negative);
        assert_eq!(trim_down(Negative), Negative);
    }
}

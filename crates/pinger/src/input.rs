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
//!   screens, P6-01): [`MenuUp`] / [`MenuDown`] move the highlight
//!   ([`MenuCursor`]) over the screen's items, [`MenuConfirm`] pushes
//!   `UiCommand::Select { id }` of the highlighted item (on the title the
//!   first is `new_dive`), [`MenuBack`] pushes `UiCommand::Back`. The items
//!   come from the screen model ([`screen_model`]). (`F5` for the sandbox
//!   stays in `sandbox/input.rs`.)
//! * [`DiveControls`] (in a dive): the pilot's levers and actions below.
//!
//! Each context entity is spawned on entering its state and despawned (with
//! its actions and bindings) on leaving it.
//!
//! # Dive mapping
//! Defaults, also in `docs/controls.md`:
//!
//! | Action | Keyboard | Gamepad | Command |
//! |---|---|---|---|
//! | [`Throttle`] (axis) | `W` / `S`, `↑` / `↓` | left stick Y | `throttle` lever, while held |
//! | [`Yaw`] (axis) | `D` / `A`, `→` / `←` | left stick X | `yaw` lever, while held (positive = starboard) |
//! | [`PingTick`] | `1` | West (X) | `PilotAction::Ping { kind: tick }` |
//! | [`PingSweep`] | `2` | North (Y) | `PilotAction::Ping { kind: sweep }` |
//! | [`PingPulse`] | `3` | East (B) | `PilotAction::Ping { kind: pulse }` |
//! | [`TrimUp`] | `R` | D-pad up | `trim` lever one step toward positive (rise) |
//! | [`TrimDown`] | `F` | D-pad down | `trim` lever one step toward negative (sink) |
//! | [`Retrim`] | `T` | right stick click | `PilotAction::Retrim` |
//! | [`Blow`] | `B` | left bumper | `PilotAction::Blow` |
//! | [`Flood`] | `V` | right bumper | `PilotAction::Flood` |
//! | [`SilentRunning`] | `Q` | left stick click | toggles the `silent_running` lever |
//! | [`ToggleScrubber`] | `Z` | D-pad left | toggles the `scrubber` lever |
//! | [`ToggleHeater`] | `X` | D-pad right | toggles the `heater` lever |
//! | [`ToggleThrusters`] | `C` | Select | toggles the `thrusters` lever |
//! | [`Manipulator`] | `E` | South (A) | `PilotAction::Manipulator` |
//! | [`ThrowDecoy`] | `G` | right trigger | `PilotAction::Decoy` (a clatter charge, P3-07) |
//! | [`ToggleBearingRing`] | `H` | none | `UiCommand::SetSetting { key: "access.bearing_ring" }`, flipped (P5-06) |
//!
//! The axes are spring-loaded: the lever follows the key or stick every
//! frame and returns to 0 on release. Buttons act once per press
//! (`Start<A>`). Toggles flip the lever held in [`PendingCommands`].
//!
//! # Output
//! [`rumble_on_impact`] (P2-13 stub, P5-07): a hull impact rumbles the
//! gamepads, drawn from the fair [`ImpactObservation`].

use std::time::Duration;

use bevy::ecs::message::Messages;
use bevy::input::gamepad::{Gamepad, GamepadRumbleIntensity, GamepadRumbleRequest};
use bevy::prelude::*;
use bevy_enhanced_input::prelude::*;
use pinger_agent_protocol::{
    PilotAction, PilotCommand, PingKind, SettingValue, TrimSetting, UiCommand,
};

use crate::command::PendingCommands;
use crate::perception::ImpactObservation;
use crate::perception::{MenuCursor, screen_model};
use crate::runtime::RuntimeMode;
use crate::settings::{BEARING_RING_KEY, Settings};
use crate::state::AppState;
use crate::tuning::Tuned;
use crate::vessel::impact::{ImpactSeen, ImpactTuning};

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

/// Dive: fire a Pulse.
#[derive(InputAction)]
#[action_output(bool)]
pub struct PingPulse;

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

/// Dive: throw a clatter charge (P3-07).
#[derive(InputAction)]
#[action_output(bool)]
pub struct ThrowDecoy;

/// Dive: the accessibility bearing ring on/off (P5-06).
#[derive(InputAction)]
#[action_output(bool)]
pub struct ToggleBearingRing;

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
        app.add_input_context::<MenuControls>()
            .add_input_context::<DiveControls>()
            .add_systems(OnEnter(AppState::Dive), spawn_dive_controls)
            .add_systems(
                Update,
                rumble_on_impact
                    .run_if(resource_exists::<ImpactObservation>)
                    .run_if(resource_exists::<Tuned<ImpactTuning>>)
                    .run_if(resource_exists::<Messages<GamepadRumbleRequest>>),
            )
            .add_systems(
                PreUpdate,
                dive_axes
                    .after(EnhancedInputSystems::Apply)
                    .run_if(in_state(AppState::Dive)),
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
            .add_observer(
                |_: On<Start<MenuBack>>, mut pending: ResMut<PendingCommands>| {
                    pending.push_ui(UiCommand::Back);
                },
            );
        for state in MENU_STATES {
            app.add_systems(OnEnter(state), move |mut commands: Commands| {
                spawn_menu_controls(&mut commands, state);
            });
        }
        on_press::<PingTick>(app, |p| push(p, ping(PingKind::Tick)));
        on_press::<PingSweep>(app, |p| push(p, ping(PingKind::Sweep)));
        on_press::<PingPulse>(app, |p| push(p, ping(PingKind::Pulse)));
        on_press::<Retrim>(app, |p| push(p, PilotAction::Retrim));
        on_press::<Blow>(app, |p| push(p, PilotAction::Blow));
        on_press::<Flood>(app, |p| push(p, PilotAction::Flood));
        on_press::<Manipulator>(app, |p| push(p, PilotAction::Manipulator));
        on_press::<ThrowDecoy>(app, |p| push(p, PilotAction::Decoy));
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
/// `Update` (windowed, with human input): rumble every connected gamepad
/// once per new impact in the [`ImpactObservation`], scaled by its speed
/// ([`ImpactTuning::rumble`]).
///
/// TODO(P5-07): this is the stub of the haptics pass: one flat rumble on both
/// motors. P5-07 shapes it (strong motor for rams, weak for scrapes, a
/// setting to turn it off) and adds rumble for other events.
pub fn rumble_on_impact(
    mut seen: Local<ImpactSeen>,
    obs: Res<ImpactObservation>,
    tuning: Res<Tuned<ImpactTuning>>,
    gamepads: Query<Entity, With<Gamepad>>,
    mut requests: MessageWriter<GamepadRumbleRequest>,
) {
    let Some(feel) = seen.take_new(&obs) else {
        return;
    };
    let Some((strength, secs)) = tuning.rumble(feel.speed_mps) else {
        return;
    };
    for gamepad in &gamepads {
        requests.write(GamepadRumbleRequest::Add {
            gamepad,
            intensity: GamepadRumbleIntensity {
                strong_motor: strength,
                weak_motor: strength,
            },
            duration: Duration::from_secs_f32(secs),
        });
    }
}

fn on_press<A: InputAction>(app: &mut App, f: fn(&mut PendingCommands)) {
    app.add_observer(
        move |_: On<Start<A>>, mut pending: ResMut<PendingCommands>| {
            f(&mut pending);
        },
    );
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

/// `OnEnter` a menu screen: its menu context.
fn spawn_menu_controls(commands: &mut Commands, state: AppState) {
    let ctx = commands
        .spawn((
            Name::new("menu controls"),
            MenuControls,
            DespawnOnExit(state),
        ))
        .id();
    use GamepadButton as G;
    use KeyCode as K;
    button::<MenuControls, MenuUp>(commands, ctx, &[K::ArrowUp, K::KeyW], &[G::DPadUp]);
    button::<MenuControls, MenuDown>(commands, ctx, &[K::ArrowDown, K::KeyS], &[G::DPadDown]);
    button::<MenuControls, MenuConfirm>(
        commands,
        ctx,
        &[K::Enter, K::NumpadEnter, K::Space],
        &[G::Start, G::South],
    );
    button::<MenuControls, MenuBack>(commands, ctx, &[K::Escape, K::Backspace], &[G::East]);
}

/// Select the highlighted item of the screen on show (its model, never a
/// copy of its own).
fn confirm_menu(world: &mut World) {
    let screen = screen_model(world);
    let index = world
        .get_resource::<MenuCursor>()
        .map_or(0, |c| c.index_on(&screen));
    if let Some(item) = screen.items.get(index) {
        let id = item.id.clone();
        world
            .resource_mut::<PendingCommands>()
            .push_ui(UiCommand::Select { id });
    }
}

/// Move the highlight by `delta` items on the screen on show.
fn step_menu(world: &mut World, delta: i32) {
    let screen = screen_model(world);
    world
        .get_resource_or_init::<MenuCursor>()
        .step(&screen, delta);
}

/// `OnEnter(Dive)`: the pilot's context with the default bindings.
fn spawn_dive_controls(mut commands: Commands) {
    let ctx = commands
        .spawn((
            Name::new("dive controls"),
            DiveControls,
            DespawnOnExit(AppState::Dive),
        ))
        .id();
    let c = &mut commands;
    axis::<Throttle>(
        c,
        ctx,
        &[KeyCode::KeyW, KeyCode::ArrowUp],
        &[KeyCode::KeyS, KeyCode::ArrowDown],
        GamepadAxis::LeftStickY,
    );
    axis::<Yaw>(
        c,
        ctx,
        &[KeyCode::KeyD, KeyCode::ArrowRight],
        &[KeyCode::KeyA, KeyCode::ArrowLeft],
        GamepadAxis::LeftStickX,
    );
    use GamepadButton as G;
    use KeyCode as K;
    button::<DiveControls, PingTick>(c, ctx, &[K::Digit1], &[G::West]);
    button::<DiveControls, PingSweep>(c, ctx, &[K::Digit2], &[G::North]);
    button::<DiveControls, PingPulse>(c, ctx, &[K::Digit3], &[G::East]);
    button::<DiveControls, TrimUp>(c, ctx, &[K::KeyR], &[G::DPadUp]);
    button::<DiveControls, TrimDown>(c, ctx, &[K::KeyF], &[G::DPadDown]);
    button::<DiveControls, Retrim>(c, ctx, &[K::KeyT], &[G::RightThumb]);
    button::<DiveControls, Blow>(c, ctx, &[K::KeyB], &[G::LeftTrigger]);
    button::<DiveControls, Flood>(c, ctx, &[K::KeyV], &[G::RightTrigger]);
    button::<DiveControls, SilentRunning>(c, ctx, &[K::KeyQ], &[G::LeftThumb]);
    button::<DiveControls, ToggleScrubber>(c, ctx, &[K::KeyZ], &[G::DPadLeft]);
    button::<DiveControls, ToggleHeater>(c, ctx, &[K::KeyX], &[G::DPadRight]);
    button::<DiveControls, ToggleThrusters>(c, ctx, &[K::KeyC], &[G::Select]);
    button::<DiveControls, Manipulator>(c, ctx, &[K::KeyE], &[G::South]);
    button::<DiveControls, ThrowDecoy>(c, ctx, &[K::KeyG], &[G::RightTrigger2]);
    button::<DiveControls, ToggleBearingRing>(c, ctx, &[K::KeyH], &[]);
}

/// A button action `A` in context `C` bound to `keys` and `buttons`.
fn button<C: Component, A: InputAction>(
    commands: &mut Commands,
    ctx: Entity,
    keys: &[KeyCode],
    buttons: &[GamepadButton],
) {
    let action = commands
        .spawn((Action::<A>::new(), ActionOf::<C>::new(ctx)))
        .id();
    for &key in keys {
        commands.spawn((Binding::from(key), BindingOf(action)));
    }
    for &button in buttons {
        commands.spawn((Binding::from(button), BindingOf(action)));
    }
}

/// A 1D axis action `A` in the dive context: `positive` keys give +1,
/// `negative` keys −1, plus a gamepad axis with a dead zone.
fn axis<A: InputAction>(
    commands: &mut Commands,
    ctx: Entity,
    positive: &[KeyCode],
    negative: &[KeyCode],
    stick: GamepadAxis,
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
    commands.spawn((Binding::from(stick), DeadZone::default(), BindingOf(action)));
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

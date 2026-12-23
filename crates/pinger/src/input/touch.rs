//! Fingers (and in menus the mouse) → [`PendingCommands`] (Q332): the
//! commands of the keys, from the controls [`TouchLayout`] puts on the glass.
//!
//! * In a dive ([`fly`]): the stick sets the throttle and yaw levers for as
//!   long as its finger is down (`dive_axes` reads it), each button acts once
//!   when a finger lands on it, and a tap on an instrument is the click of
//!   `click_console`. Several fingers work at once. While the controls are
//!   shown the mouse counts as one more finger, so they can be tried on a
//!   desktop (`--touch`).
//! * In menus ([`tap_menu`]): a tap or click on a row selects it when it ends
//!   on the row it began on; on a number the left half steps down, the right
//!   half up. A finger drawn across the briefing's map turns it.

use std::f32::consts::PI;

use bevy::ecs::system::SystemState;
use bevy::input::touch::{TouchInput, TouchPhase};
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use pinger_agent_protocol::{PilotAction, PingKind, SettingRange, UiCommand};

use super::{
    capturing, confirm_menu, lever, ping, push, step_setting, toggle_setting, toggled, trim_down,
    trim_up, view_now,
};
use crate::command::PendingCommands;
use crate::console::ConsoleScreen;
use crate::flow::menu::{MenuOverlay, PAUSE_ID};
use crate::hud::screens::MenuRow;
use crate::hud::{MapPanel, MapView, prompt_wants_arm};
use crate::perception::{ConsoleFocus, HudState, MenuCursor, screen_model};
use crate::settings::{BEARING_RING_KEY, Settings};
use crate::state::AppState;
use crate::touch::{Button, TouchControls, TouchLayout};

/// The mouse among the fingers.
const MOUSE: u64 = u64::MAX;

/// What a finger is doing this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// It landed this frame (and may have left again).
    Down,
    /// It is on the glass.
    Held,
    /// It left this frame.
    Up,
    /// The system took it away: it means nothing.
    Lost,
}

/// A finger on the glass, or the mouse with its left button down.
#[derive(Debug, Clone, Copy)]
struct Finger {
    id: u64,
    at: Vec2,
    phase: Phase,
}

/// `PreUpdate`: whichever was used last decides, the glass or the keyboard.
pub(super) fn touch_or_keys(
    mut touches: MessageReader<TouchInput>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut controls: ResMut<TouchControls>,
) {
    let touched = touches.read().any(|t| t.phase == TouchPhase::Started);
    let typed = keys.is_some_and(|k| k.get_just_pressed().next().is_some());
    if touched && !controls.on {
        controls.on = true;
    } else if typed && !touched && controls.on {
        *controls = TouchControls::default();
    }
}

/// This frame's fingers, and the mouse if `mouse`. A finger that came and
/// went in one frame is listed twice, `Down` before `Up`.
#[allow(clippy::type_complexity)]
fn fingers(world: &mut World, mouse: bool) -> Vec<Finger> {
    let mut state: SystemState<(
        Option<Res<Touches>>,
        Option<Res<ButtonInput<MouseButton>>>,
        Query<&Window, With<PrimaryWindow>>,
    )> = SystemState::new(world);
    let Ok((touches, buttons, windows)) = state.get(world) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(t) = touches {
        let finger = |phase| {
            move |f: &bevy::input::touch::Touch| Finger {
                id: f.id(),
                at: f.position(),
                phase,
            }
        };
        out.extend(t.iter_just_pressed().map(finger(Phase::Down)));
        out.extend(
            t.iter()
                .filter(|f| !t.just_pressed(f.id()))
                .map(finger(Phase::Held)),
        );
        out.extend(t.iter_just_released().map(finger(Phase::Up)));
        out.extend(t.iter_just_canceled().map(finger(Phase::Lost)));
    }
    if let (true, Some(b), Some(at)) = (
        mouse,
        buttons,
        windows.single().ok().and_then(Window::cursor_position),
    ) {
        let left = MouseButton::Left;
        let mut add = |phase| {
            out.push(Finger {
                id: MOUSE,
                at,
                phase,
            });
        };
        if b.just_pressed(left) {
            add(Phase::Down);
        } else if b.pressed(left) {
            add(Phase::Held);
        }
        if b.just_released(left) {
            add(Phase::Up);
        }
    }
    out
}

fn window(world: &mut World) -> Option<(Vec2, f32)> {
    let mut windows = world.query_filtered::<&Window, With<PrimaryWindow>>();
    let w = windows.single(world).ok()?;
    Some((w.size(), w.scale_factor()))
}

/// `PreUpdate` (dive, no menu), before the levers: the controls.
pub(super) fn fly(world: &mut World) {
    if !world.resource::<TouchControls>().on {
        return;
    }
    let Some((size, _)) = window(world) else {
        return;
    };
    for f in fingers(world, true) {
        let more = world.resource::<TouchControls>().more;
        let layout = TouchLayout::new(size, more);
        let mut controls = world.resource_mut::<TouchControls>();
        match f.phase {
            Phase::Down => {
                if layout.on_stick(f.at) {
                    if controls.stick.is_none() {
                        controls.stick = Some((f.id, layout.stick_value(f.at)));
                    }
                } else if let Some(b) = layout.button_at(f.at) {
                    controls.held.push((f.id, b));
                    press(world, b);
                } else {
                    tap_console(world, f.at);
                }
            }
            Phase::Held => {
                if let Some((id, _)) = controls.stick
                    && id == f.id
                {
                    let to = Some((id, layout.stick_value(f.at)));
                    if controls.stick != to {
                        controls.stick = to;
                    }
                }
            }
            Phase::Up | Phase::Lost => {
                if controls.stick.is_some_and(|(id, _)| id == f.id) {
                    controls.stick = None;
                }
                controls.held.retain(|(id, _)| *id != f.id);
            }
        }
    }
}

/// `PreUpdate`: outside a dive, or with a menu over it, nothing is held.
pub(super) fn let_go(
    state: Res<State<AppState>>,
    overlay: Option<Res<MenuOverlay>>,
    mut controls: ResMut<TouchControls>,
) {
    if *state.get() != AppState::Dive || overlay.is_some_and(|o| o.is_open()) {
        controls.bypass_change_detection().release();
    }
}

/// `Update` (dive): the first page comes back when the arm is asked for.
pub(super) fn show_arm(
    hud: Option<Res<HudState>>,
    mut controls: ResMut<TouchControls>,
    mut asked: Local<bool>,
) {
    let now = hud.and_then(|h| h.cargo).is_some_and(prompt_wants_arm);
    if now && !*asked && controls.more {
        controls.more = false;
    }
    *asked = now;
}

/// A tap on the console at `px`: the view it asks for.
fn tap_console(world: &mut World, px: Vec2) {
    let Some(screen) = world.get_resource::<ConsoleScreen>().copied() else {
        return;
    };
    let now = view_now(
        world.get_resource::<ConsoleFocus>(),
        world.resource::<PendingCommands>(),
    );
    if let Some(view) = screen.target.with_view(now).hit(px) {
        push(
            &mut world.resource_mut::<PendingCommands>(),
            PilotAction::Focus { view },
        );
    }
}

/// `button` was tapped: the commands of its key (`docs/controls.md`).
fn press(world: &mut World, button: Button) {
    if button == Button::More {
        let mut controls = world.resource_mut::<TouchControls>();
        controls.more = !controls.more;
        return;
    }
    if button == Button::Ring {
        let settings = world.get_resource::<Settings>().copied();
        toggle_setting(
            &mut world.resource_mut::<PendingCommands>(),
            &settings.unwrap_or_default(),
            BEARING_RING_KEY,
        );
        return;
    }
    let now = view_now(
        world.get_resource::<ConsoleFocus>(),
        world.resource::<PendingCommands>(),
    );
    let p = &mut *world.resource_mut::<PendingCommands>();
    match button {
        Button::Ping => push(p, ping(PingKind::Tick)),
        Button::Sweep => push(p, ping(PingKind::Sweep)),
        Button::Rise => lever(p, |l| l.trim = trim_up(l.trim)),
        Button::Sink => lever(p, |l| l.trim = trim_down(l.trim)),
        Button::Hold => super::hold_depth(p),
        Button::Range => push(p, PilotAction::ScopeRange),
        Button::Quiet => lever(p, |l| l.silent_running = !l.silent_running),
        Button::Arm => push(p, PilotAction::Manipulator),
        Button::Air => push(p, PilotAction::CallAir),
        Button::Decoy => push(p, PilotAction::Decoy),
        Button::Flood => push(p, PilotAction::Flood),
        Button::Blow => push(p, PilotAction::Blow),
        Button::Scrub => lever(p, |l| l.scrubber = !l.scrubber),
        Button::Heat => lever(p, |l| l.heater = !l.heater),
        Button::Thrust => lever(p, |l| l.thrusters = !l.thrusters),
        Button::Menu => p.push_ui(UiCommand::Select {
            id: PAUSE_ID.into(),
        }),
        Button::View(v) => {
            let view = toggled(now, v);
            if view != now {
                push(p, PilotAction::Focus { view });
            }
        }
        Button::More | Button::Ring => {}
    }
}

/// What a finger on a menu began on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Grip {
    /// A row of the list (`MenuCursor`'s count).
    Row(usize),
    /// The briefing's map, last at this `x`.
    Map(f32),
}

/// The fingers on a menu.
#[derive(Resource, Debug, Default)]
pub(super) struct MenuGrips(Vec<(u64, Grip)>);

/// `PreUpdate`, before the menus: taps and clicks on the menu's rows.
pub(super) fn tap_menu(world: &mut World) {
    let fingers = fingers(world, true);
    if fingers.is_empty() {
        return;
    }
    let Some((_, scale)) = window(world) else {
        return;
    };
    for f in fingers {
        let px = f.at * scale;
        match f.phase {
            Phase::Down => {
                let grip = match row_at(world, px) {
                    Some((row, _)) => Some(Grip::Row(row)),
                    None => map_width_at(world, px).map(|_| Grip::Map(px.x)),
                };
                if let Some(grip) = grip {
                    world.resource_mut::<MenuGrips>().0.push((f.id, grip));
                }
            }
            Phase::Held => {
                let grips = &mut world.resource_mut::<MenuGrips>().0;
                let Some((_, Grip::Map(last))) = grips.iter_mut().find(|(id, _)| *id == f.id)
                else {
                    continue;
                };
                let dx = px.x - std::mem::replace(last, px.x);
                turn_by(world, dx);
            }
            Phase::Up | Phase::Lost => {
                let grips = &mut world.resource_mut::<MenuGrips>().0;
                let Some(i) = grips.iter().position(|(id, _)| *id == f.id) else {
                    continue;
                };
                let (_, grip) = grips.remove(i);
                if let (Grip::Row(row), Phase::Up, Some((over, right))) =
                    (grip, f.phase, row_at(world, px))
                    && row == over
                {
                    choose(world, row, right);
                }
            }
        }
    }
}

/// The menu row at physical pixel `px`, and whether that is in its right half.
fn row_at(world: &mut World, px: Vec2) -> Option<(usize, bool)> {
    let mut rows = world.query::<(&MenuRow, &ComputedNode, &UiGlobalTransform)>();
    rows.iter(world)
        .find(|(_, node, at)| node.contains_point(**at, px))
        .map(|(row, _, at)| (row.0, px.x >= at.translation.x))
}

/// The width of the briefing's map, if `px` is on it.
fn map_width_at(world: &mut World, px: Vec2) -> Option<f32> {
    let mut panels = world.query_filtered::<(&ComputedNode, &UiGlobalTransform), With<MapPanel>>();
    panels
        .iter(world)
        .find(|(node, at)| node.contains_point(**at, px))
        .map(|(node, _)| node.size().x)
}

/// Turn the briefing's map as far as a finger moved: half round for a stroke
/// across it.
fn turn_by(world: &mut World, dx: f32) {
    let mut panels = world.query_filtered::<&ComputedNode, With<MapPanel>>();
    let width = panels.iter(world).next().map_or(0.0, |n| n.size().x);
    if dx != 0.0
        && width > 0.0
        && let Some(mut view) = world.get_resource_mut::<MapView>()
    {
        view.turn(PI * dx / width);
    }
}

/// Row `row` was tapped, in its right half or its left.
fn choose(world: &mut World, row: usize, right: bool) {
    if capturing(world) {
        return;
    }
    let screen = screen_model(world);
    let mut cursor = world.get_resource_or_init::<MenuCursor>();
    cursor.screen.clone_from(&screen.id);
    cursor.index = row;
    let number = row
        .checked_sub(screen.items.len())
        .and_then(|i| screen.settings.get(i))
        .is_some_and(|s| matches!(s.range, SettingRange::Number { .. }));
    if number {
        step_setting(world, if right { 1 } else { -1 });
    } else {
        confirm_menu(world);
    }
}

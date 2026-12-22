//! Menus over the game (P6-04): the pause menu, the settings, the controls
//! (key rebinding) and the credits.
//!
//! # The clock is held while a menu is open (open question Q150)
//! A menu is a [`MenuOverlay`] over the screen of the [`AppState`] below it
//! (the dive, or the title). While one is open **no fixed tick runs**: the
//! fixed main loop is skipped ([`clock_runs`]), so the tick counter, the
//! wave, the creatures and every timer stand still, and nothing that
//! happens in a menu can change the simulation. The simulation's time is
//! [`SimTick`](crate::sim::SimTick), and a pause takes none of it.
//!
//! Menu commands are handled **before the tick** ([`menu_layer`],
//! `PreUpdate`), straight from [`PendingCommands`], and are not latched or
//! recorded: they take no ticks. So a run with a pause in the middle has the
//! same ticks, commands and checksums as the run without it, and its
//! `.pingrec` replays as is. What a menu changes that matters later is
//! re-issued as tick commands when the last menu closes (in the order it
//! happened), so it is latched on the next tick and recorded like any
//! command:
//! * every `SetSetting` that was applied in a menu (settings apply at once
//!   in a menu, so the player sees and hears them; [`crate::settings`]);
//! * `Select("abandon_dive")` and `Select("quit_to_title")` from the pause
//!   menu, which the dive's rules carry out on that tick
//!   ([`crate::flow`]).
//!
//! Headless runners and agent sessions see it: while a menu is open an
//! update runs no tick ([`crate::runtime::HeadlessRunner::step`] returns
//! early, `step` and the macros of an agent session return with fewer ticks
//! than asked), and the observation's `screen` is the menu's id.
//!
//! # Screens and commands
//! | Menu | Opened by | Items | `Back` |
//! |---|---|---|---|
//! | `paused` | `Select("pause")` in a dive that has not ended (Esc, gamepad Start) | `resume`, `settings`, `abandon_dive`, `quit_to_title` | resumes |
//! | `settings` | `Select("settings")` on the title or the pause menu | `back`, `controls`, `credits`, `reset_settings` | back |
//! | `controls` | `Select("controls")` on the settings | `back`, `reset_controls` | back |
//! | `credits` | `Select("credits")` on the title or the settings | `back` | back |
//!
//! The title's `exit_to_desktop` is handled here too: it closes the game
//! before the tick, so it is never latched or recorded, and a replay cannot
//! close the viewer. An agent's session ends with it (`exited`).
//!
//! `Advance` selects the first item. `SetSetting` works on every menu
//! (the `settings` screen lists [`Settings`](crate::settings::Settings), the
//! `controls` screen the [`KeyBindings`] with the `Key` range); a refused
//! one (an unknown key, a binding conflict) changes nothing and the reason
//! shows in the screen's body ([`MenuOverlay::status`]). Replays never open
//! a menu.

use bevy::app::{RunFixedMainLoop, RunFixedMainLoopSystems};
use bevy::prelude::*;
use pinger_agent_protocol::UiCommand;

use crate::command::{CommandSource, PendingCommands};
use crate::settings::{KeyBindings, Settings, apply_one};
use crate::state::AppState;
use crate::vessel::DiveEnded;

/// Dive: open the pause menu.
pub const PAUSE_ID: &str = "pause";
/// Pause menu: back to the dive.
pub const RESUME_ID: &str = "resume";
/// Title, pause menu: the settings.
pub const SETTINGS_ID: &str = "settings";
/// Settings: the key bindings.
pub const CONTROLS_ID: &str = "controls";
/// Title, settings: the credits and third-party notices.
pub const CREDITS_ID: &str = "credits";
/// Title: close the game.
pub const EXIT_ID: &str = "exit_to_desktop";
/// Pause menu: end the dive and go to the debrief (outcome `abandoned`).
pub const ABANDON_ID: &str = "abandon_dive";
/// Pause menu: end the dive and go to the title (no debrief).
pub const QUIT_ID: &str = "quit_to_title";
/// Settings: every setting back to its default.
pub const RESET_SETTINGS_ID: &str = "reset_settings";
/// Controls: every key back to its default.
pub const RESET_CONTROLS_ID: &str = "reset_controls";
/// The debrief after the campaign's last sector (Q321): play the *Tern*'s
/// last recorder.
pub const PLAY_RECORDER_ID: &str = "play_recorder";
/// Settings, controls, credits: close this menu.
pub const MENU_BACK_ID: &str = "back";

/// One menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Menu {
    /// The pause menu (in a dive).
    Paused,
    /// The settings.
    Settings,
    /// The key bindings.
    Controls,
    /// The credits and third-party notices.
    Credits,
    /// The *Tern*'s last recorder playing, with its transcript (Q321).
    Recorder,
}

impl Menu {
    /// Its screen id (`Observation.screen`).
    pub fn id(self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::Settings => "settings",
            Self::Controls => "controls",
            Self::Credits => "credits",
            Self::Recorder => "recorder",
        }
    }
}

/// The menus open over the game, innermost last. See the
/// [module docs](self).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct MenuOverlay {
    stack: Vec<Menu>,
    /// Why the last `SetSetting` in a menu was refused (shown in the body),
    /// until the next one succeeds or the menu changes.
    pub status: Option<String>,
    /// Commands to latch when the last menu closes.
    deferred: Vec<UiCommand>,
}

impl MenuOverlay {
    /// The menu on top, if any is open.
    pub fn top(&self) -> Option<Menu> {
        self.stack.last().copied()
    }

    /// A menu is open (the clock is held).
    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    /// The menus open, outermost first.
    pub fn stack(&self) -> &[Menu] {
        &self.stack
    }

    fn push(&mut self, menu: Menu) {
        self.stack.push(menu);
        self.status = None;
    }

    fn pop(&mut self) {
        self.stack.pop();
        self.status = None;
    }

    fn close_all(&mut self) {
        self.stack.clear();
        self.status = None;
    }
}

/// The dive action whose new key the human is pressing (the controls
/// screen's capture, `input.rs`). Presentation only: agents set bindings
/// with `SetSetting` and never capture.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RebindCapture(pub Option<&'static str>);

/// Whether a menu holds the clock in `world`.
pub fn clock_held(world: &World) -> bool {
    world
        .get_resource::<MenuOverlay>()
        .is_some_and(MenuOverlay::is_open)
}

/// Run condition of the fixed main loop: no menu is open.
pub fn clock_runs(overlay: Option<Res<MenuOverlay>>) -> bool {
    overlay.is_none_or(|o| !o.is_open())
}

/// The menu systems.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum MenuSystems {
    /// [`menu_layer`] (`PreUpdate`, after the human input layer).
    Layer,
}

/// The menus. Part of [`FlowPlugin`](super::FlowPlugin).
pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MenuOverlay>()
            .init_resource::<RebindCapture>()
            .configure_sets(
                RunFixedMainLoop,
                RunFixedMainLoopSystems::FixedMainLoop.run_if(clock_runs),
            )
            .add_systems(PreUpdate, menu_layer.in_set(MenuSystems::Layer));
    }
}

/// `PreUpdate`: open, run and close the menus from this frame's pending UI
/// commands (see the [module docs](self)). Commands for the game below
/// stay pending, in order, for the next tick.
pub fn menu_layer(world: &mut World) {
    if world.get_resource::<CommandSource>() == Some(&CommandSource::Replay) {
        return;
    }
    let Some(state) = world.get_resource::<State<AppState>>().map(|s| *s.get()) else {
        return;
    };
    let was_open = clock_held(world);
    let top_before = world.resource::<MenuOverlay>().top();
    let cmds = match world.get_resource_mut::<PendingCommands>() {
        Some(mut p) if !p.queued_ui().is_empty() => p.take_ui(),
        _ => return,
    };
    let mut out = Vec::with_capacity(cmds.len());
    for cmd in cmds {
        if clock_held(world) {
            handle(world, cmd);
            if !clock_held(world) {
                let mut overlay = world.resource_mut::<MenuOverlay>();
                out.append(&mut overlay.deferred);
            }
        } else if state == AppState::Title
            && matches!(&cmd, UiCommand::Select { id } if id == EXIT_ID)
        {
            info!("exit to desktop");
            world.write_message(AppExit::Success);
        } else if let Some(menu) = opens(world, state, &cmd) {
            debug!("menu: open {}", menu.id());
            world.resource_mut::<MenuOverlay>().push(menu);
        } else {
            out.push(cmd);
        }
    }
    if was_open && !clock_held(world) {
        debug!("menu: closed; the clock runs");
    }
    // A menu that opens (or is returned to) starts with the human
    // highlight on its first row.
    let top_now = world.resource::<MenuOverlay>().top();
    if top_now != top_before
        && let Some(mut cursor) = world.get_resource_mut::<crate::perception::MenuCursor>()
    {
        *cursor = crate::perception::MenuCursor::default();
    }
    if let Some(mut p) = world.get_resource_mut::<PendingCommands>() {
        for cmd in out {
            p.push_ui(cmd);
        }
    }
}

/// The menu `cmd` opens on `state` with no menu open.
fn opens(world: &World, state: AppState, cmd: &UiCommand) -> Option<Menu> {
    // The debrief after the last sector (Q321): its first item, the Tern's
    // last recorder, is what `Advance` takes too.
    let complete = || {
        state == AppState::Debrief
            && crate::perception::screen::campaign_status(world)
                .is_some_and(|c| c.complete && c.active)
    };
    if matches!(cmd, UiCommand::Advance) && complete() {
        return Some(Menu::Recorder);
    }
    let UiCommand::Select { id } = cmd else {
        return None;
    };
    match (state, id.as_str()) {
        (AppState::Dive, PAUSE_ID) if !world.contains_resource::<DiveEnded>() => Some(Menu::Paused),
        (AppState::Title, SETTINGS_ID) => Some(Menu::Settings),
        (AppState::Title, CREDITS_ID) => Some(Menu::Credits),
        (AppState::Debrief, PLAY_RECORDER_ID) if complete() => Some(Menu::Recorder),
        _ => None,
    }
}

/// One command on the open menu.
fn handle(world: &mut World, cmd: UiCommand) {
    let Some(menu) = world.resource::<MenuOverlay>().top() else {
        return;
    };
    let selected: Option<String> = match &cmd {
        UiCommand::Select { id } => Some(id.clone()),
        UiCommand::Advance => Some(first_item(menu).into()),
        UiCommand::Back => {
            if menu == Menu::Paused {
                Some(RESUME_ID.into())
            } else {
                Some(MENU_BACK_ID.into())
            }
        }
        UiCommand::SetSetting { key, value } => {
            set(world, key, value, cmd.clone());
            None
        }
        UiCommand::Sandbox { .. } | UiCommand::LoadCampaign { .. } => None,
    };
    let Some(id) = selected else {
        return;
    };
    if menu == Menu::Controls {
        world.resource_mut::<RebindCapture>().0 = None;
    }
    let mut overlay = world.resource_mut::<MenuOverlay>();
    match (menu, id.as_str()) {
        (Menu::Paused, RESUME_ID) => overlay.close_all(),
        (Menu::Paused, ABANDON_ID | QUIT_ID) => {
            overlay.deferred.push(UiCommand::Select { id });
            overlay.close_all();
        }
        (Menu::Paused, SETTINGS_ID) => overlay.push(Menu::Settings),
        (Menu::Settings, CONTROLS_ID) => overlay.push(Menu::Controls),
        (Menu::Settings, CREDITS_ID) => overlay.push(Menu::Credits),
        (Menu::Settings | Menu::Controls | Menu::Credits | Menu::Recorder, MENU_BACK_ID) => {
            overlay.pop();
        }
        (Menu::Settings, RESET_SETTINGS_ID) => reset_settings(world),
        (Menu::Controls, RESET_CONTROLS_ID) => reset_controls(world),
        _ => debug!("menu {}: no item {id:?}", menu.id()),
    }
}

/// The first item of `menu` (what `Advance` selects).
fn first_item(menu: Menu) -> &'static str {
    match menu {
        Menu::Paused => RESUME_ID,
        Menu::Settings | Menu::Controls | Menu::Credits | Menu::Recorder => MENU_BACK_ID,
    }
}

/// Apply a `SetSetting` now; keep it for the log, or show why not.
fn set(world: &mut World, key: &str, value: &pinger_agent_protocol::SettingValue, cmd: UiCommand) {
    let result = world.resource_scope(|world, mut settings: Mut<Settings>| {
        let mut bindings = world.resource_mut::<KeyBindings>();
        apply_one(&mut settings, &mut bindings, key, value)
    });
    let mut overlay = world.resource_mut::<MenuOverlay>();
    match result {
        Ok(()) => {
            overlay.status = None;
            overlay.deferred.push(cmd);
        }
        Err(err) => {
            debug!("menu: {key} = {value:?} refused: {err}");
            overlay.status = Some(err.to_string());
        }
    }
}

/// Every setting back to its default (recorded as `SetSetting`s).
fn reset_settings(world: &mut World) {
    let old = *world.resource::<Settings>();
    let defaults = Settings::default();
    let cmds: Vec<UiCommand> = old
        .describe()
        .into_iter()
        .zip(defaults.describe())
        .filter(|(o, d)| o.value != d.value)
        .map(|(_, d)| UiCommand::SetSetting {
            key: d.key,
            value: d.value,
        })
        .collect();
    if old != defaults {
        *world.resource_mut::<Settings>() = defaults;
    }
    let mut overlay = world.resource_mut::<MenuOverlay>();
    overlay.status = None;
    overlay.deferred.extend(cmds);
}

/// Every key back to its default (recorded as `SetSetting`s).
fn reset_controls(world: &mut World) {
    let old = world.resource::<KeyBindings>().clone();
    let defaults = KeyBindings::default();
    let cmds: Vec<UiCommand> = old
        .describe()
        .into_iter()
        .zip(defaults.describe())
        .filter(|(o, d)| o.value != d.value)
        .map(|(_, d)| UiCommand::SetSetting {
            key: d.key,
            value: d.value,
        })
        .collect();
    if old != defaults {
        *world.resource_mut::<KeyBindings>() = defaults;
    }
    let mut overlay = world.resource_mut::<MenuOverlay>();
    overlay.status = None;
    // Replayed one by one these could conflict midway (a swap): the log
    // gets them only for the record; the bindings never reach the rules.
    overlay.deferred.extend(cmds);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_have_ids_and_first_items() {
        assert_eq!(Menu::Paused.id(), "paused");
        assert_eq!(first_item(Menu::Paused), RESUME_ID);
        assert_eq!(first_item(Menu::Credits), MENU_BACK_ID);
        let mut o = MenuOverlay::default();
        assert!(!o.is_open() && o.top().is_none());
        o.push(Menu::Paused);
        o.push(Menu::Settings);
        o.status = Some("x".into());
        assert_eq!(o.top(), Some(Menu::Settings));
        o.pop();
        assert_eq!((o.top(), o.status.clone()), (Some(Menu::Paused), None));
        o.close_all();
        assert!(!o.is_open());
    }
}

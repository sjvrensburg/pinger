//! The command stream (P0-09, ADR 0008 R1): the **only** input to the game rules.
//!
//! ```text
//!  Human (BEI, P2-08) ─┐
//!  Agent session      ─┼─► PendingCommands ─┐
//!                      │                    ├─ latch (FixedPreUpdate, once per tick) ─► CurrentCommands ─► rules (FixedUpdate)
//!  Replay (P0-10) ─────┴─► ReplayFeed ──────┘                                       └─► RecordedCommands (RLE log)
//! ```
//!
//! Rules read [`CurrentCommands`] and nothing else: never `ButtonInput`,
//! `Gamepad`, mouse or BEI action state (a test greps for this). Lever
//! positions persist in [`PendingCommands`] until changed; actions and UI
//! commands are consumed by the tick that latches them.

use bevy::prelude::*;
use pinger_agent_protocol::{CommandLog, PilotAction, PilotCommand, TickCommands, UiCommand};

use crate::runtime::RuntimeMode;
use crate::sim::SimTick;

/// Who fills the command stream.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandSource {
    /// Keyboard and mouse through `input.rs` (P2-08). Default in windowed mode.
    Human,
    /// An agent session or bot (P2-14). Default in headless modes.
    Agent,
    /// A recorded [`CommandLog`] in [`ReplayFeed`] (P0-10).
    Replay,
}

/// Commands waiting for the next fixed tick. Human input and agents write here.
#[derive(Resource, Debug, Clone, Default)]
pub struct PendingCommands {
    levers: PilotCommand,
    actions: Vec<PilotAction>,
    ui: Vec<UiCommand>,
}

impl PendingCommands {
    /// Set the lever positions (kept until changed) and queue `cmd.actions`
    /// for the next tick.
    pub fn set_pilot(&mut self, cmd: PilotCommand) {
        self.levers = cmd.held();
        self.actions.extend(cmd.actions);
    }

    /// Queue a one-shot action for the next tick.
    pub fn push_action(&mut self, action: PilotAction) {
        self.actions.push(action);
    }

    /// Queue a UI command for the next tick.
    pub fn push_ui(&mut self, cmd: UiCommand) {
        self.ui.push(cmd);
    }

    /// Take the UI commands queued for the next tick (the menus handle
    /// theirs before the tick and queue the rest back, [`crate::flow::menu`]).
    pub fn take_ui(&mut self) -> Vec<UiCommand> {
        std::mem::take(&mut self.ui)
    }

    /// Current lever positions.
    pub fn levers(&self) -> &PilotCommand {
        &self.levers
    }

    /// One-shot actions queued for the next tick, in issue order.
    pub fn queued_actions(&self) -> &[PilotAction] {
        &self.actions
    }

    /// UI commands queued for the next tick, in issue order.
    pub fn queued_ui(&self) -> &[UiCommand] {
        &self.ui
    }

    /// The next tick's commands; clears the queued actions and UI commands.
    fn take_tick(&mut self) -> TickCommands {
        TickCommands {
            pilot: PilotCommand {
                actions: std::mem::take(&mut self.actions),
                ..self.levers.clone()
            },
            ui: std::mem::take(&mut self.ui),
        }
    }
}

/// This tick's commands. Written once per fixed tick before the rules run.
#[derive(Resource, Debug, Clone, Default, PartialEq, Deref)]
pub struct CurrentCommands(pub TickCommands);

/// Every latched tick, run-length encoded. Becomes the body of a `.pingrec`.
#[derive(Resource, Debug, Clone, Default, Deref)]
pub struct RecordedCommands(pub CommandLog);

/// The log a [`CommandSource::Replay`] run plays back.
#[derive(Resource, Debug, Clone, Default)]
pub struct ReplayFeed {
    /// The recorded commands.
    pub log: CommandLog,
}

impl ReplayFeed {
    /// The feed has no commands for `tick` or later.
    pub fn finished_at(&self, tick: u64) -> bool {
        tick >= self.log.next_tick()
    }
}

/// Command latching. Everything that reads [`CurrentCommands`] runs after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum CommandSystems {
    /// Pending/replay → [`CurrentCommands`] + [`RecordedCommands`].
    Latch,
}

/// Registers the command stream. Part of [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct CommandPlugin;

impl Plugin for CommandPlugin {
    fn build(&self, app: &mut App) {
        let source = match app.world().get_resource::<RuntimeMode>() {
            Some(RuntimeMode::Windowed) => CommandSource::Human,
            _ => CommandSource::Agent,
        };
        if !app.world().contains_resource::<CommandSource>() {
            app.insert_resource(source);
        }
        app.init_resource::<PendingCommands>()
            .init_resource::<CurrentCommands>()
            .init_resource::<RecordedCommands>()
            .add_systems(FixedPreUpdate, latch.in_set(CommandSystems::Latch));
    }
}

fn latch(
    tick: Res<SimTick>,
    source: Res<CommandSource>,
    mut pending: ResMut<PendingCommands>,
    replay: Option<Res<ReplayFeed>>,
    mut current: ResMut<CurrentCommands>,
    mut record: ResMut<RecordedCommands>,
) {
    let commands = match *source {
        CommandSource::Human | CommandSource::Agent => pending.take_tick(),
        CommandSource::Replay => match replay.as_deref().and_then(|r| r.log.get(tick.0)) {
            Some(c) => c.clone(),
            None => {
                // Past the end (or no feed): neutral levers, no actions.
                TickCommands::default()
            }
        },
    };
    let commands = TickCommands {
        pilot: commands.pilot.sanitized(),
        ui: commands.ui,
    };
    let log = &mut record.0;
    if log.is_empty() {
        log.first_tick = tick.0;
    }
    debug_assert_eq!(log.next_tick(), tick.0, "command log must be contiguous");
    log.push(&commands);
    current.0 = commands;
}

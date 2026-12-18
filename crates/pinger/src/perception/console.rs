//! Which view of the cockpit console is up (Q270): the whole console, or one
//! instrument large ([`ConsoleFocus`]).
//!
//! A presentation choice the player makes with `PilotAction::Focus` (a key,
//! the gamepad's cycle or a click on an instrument). It is a command, not
//! hidden presentation state (ADR 0008): latched, recorded and replayed, so
//! a replay or an exported video shows what the player was looking at, and
//! offline analysis can count which instrument players watch. It changes nothing
//! in the water or the sub. The fair observation says which view is up
//! (`HudFrame.view`); every other observed value is there in every view.

use bevy::prelude::*;
use pinger_agent_protocol::{ConsoleView, PilotAction};

use crate::command::CurrentCommands;
use crate::determinism::StateHash;

/// The view up on the console. Starts every dive on the whole console.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConsoleFocus(pub ConsoleView);

/// The view after this tick's `Focus` actions: the last one wins.
pub fn focus_after(now: ConsoleView, actions: &[PilotAction]) -> ConsoleView {
    actions
        .iter()
        .filter_map(|a| match a {
            PilotAction::Focus { view } => Some(*view),
            _ => None,
        })
        .next_back()
        .unwrap_or(now)
}

/// `FixedUpdate` ([`PerceptionSystems::Range`](super::PerceptionSystems::Range)):
/// this tick's `Focus` actions.
pub(super) fn switch_focus(cmds: Res<CurrentCommands>, mut focus: ResMut<ConsoleFocus>) {
    let next = ConsoleFocus(focus_after(focus.0, &cmds.pilot.actions));
    focus.set_if_neq(next);
}

/// `OnEnter(Dive)`: the whole console.
pub(super) fn reset_focus(mut focus: ResMut<ConsoleFocus>) {
    focus.set_if_neq(ConsoleFocus::default());
}

/// `FixedLast`: the view, when it is off the console (so runs that never
/// change it keep their checksums).
pub(super) fn hash_focus(focus: Res<ConsoleFocus>, mut hash: ResMut<StateHash>) {
    if focus.0 != ConsoleView::Console {
        let index = ConsoleView::ALL
            .iter()
            .position(|v| *v == focus.0)
            .unwrap_or(0) as u64;
        hash.add("console_focus", |h| {
            h.write_u64(index);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_focus_of_a_tick_wins_and_other_actions_do_nothing() {
        let focus = |view| PilotAction::Focus { view };
        assert_eq!(
            focus_after(ConsoleView::Console, &[PilotAction::ScopeRange]),
            ConsoleView::Console
        );
        assert_eq!(
            focus_after(
                ConsoleView::Console,
                &[
                    focus(ConsoleView::Btr),
                    PilotAction::Blow,
                    focus(ConsoleView::Comms)
                ]
            ),
            ConsoleView::Comms
        );
        assert_eq!(
            focus_after(ConsoleView::Sonar, &[focus(ConsoleView::Console)]),
            ConsoleView::Console
        );
    }
}

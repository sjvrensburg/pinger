//! The command log: every tick's [`TickCommands`], run-length encoded (ADR 0008 R7).
//!
//! Held levers make long runs of identical ticks, so a dive of tens of
//! thousands of ticks compresses to a few hundred runs. The log is the body of
//! a `.pingrec` replay (P0-11).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::TickCommands;

/// `ticks` consecutive ticks that all had the same commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CommandRun {
    /// Length of the run, ≥ 1.
    pub ticks: u64,
    /// The commands of every tick in the run.
    pub commands: TickCommands,
}

/// Commands for a contiguous range of ticks starting at `first_tick`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct CommandLog {
    /// Tick of the first entry (ticks are 1-based in the game).
    pub first_tick: u64,
    /// The runs, in tick order.
    pub runs: Vec<CommandRun>,
}

impl CommandLog {
    /// An empty log whose first entry will be for `first_tick`.
    pub fn starting_at(first_tick: u64) -> Self {
        Self {
            first_tick,
            runs: Vec::new(),
        }
    }

    /// Number of ticks recorded.
    pub fn len(&self) -> u64 {
        self.runs.iter().map(|r| r.ticks).sum()
    }

    /// No ticks recorded.
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// The tick the next [`push`](Self::push) records.
    pub fn next_tick(&self) -> u64 {
        self.first_tick + self.len()
    }

    /// Record the next tick's commands.
    pub fn push(&mut self, commands: &TickCommands) {
        match self.runs.last_mut() {
            Some(last) if last.commands == *commands => last.ticks += 1,
            _ => self.runs.push(CommandRun {
                ticks: 1,
                commands: commands.clone(),
            }),
        }
    }

    /// Commands recorded for `tick`, if it is in range.
    pub fn get(&self, tick: u64) -> Option<&TickCommands> {
        let mut offset = tick.checked_sub(self.first_tick)?;
        for run in &self.runs {
            if offset < run.ticks {
                return Some(&run.commands);
            }
            offset -= run.ticks;
        }
        None
    }

    /// Every tick in order, as `(tick, commands)`.
    pub fn iter_ticks(&self) -> impl Iterator<Item = (u64, &TickCommands)> {
        self.runs
            .iter()
            .flat_map(|run| std::iter::repeat_n(&run.commands, run.ticks as usize))
            .zip(self.first_tick..)
            .map(|(c, t)| (t, c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{PilotAction, PilotCommand, PingKind, UiCommand};
    use proptest::prelude::*;

    fn arb_tick() -> impl Strategy<Value = TickCommands> {
        // Few distinct values so runs actually form.
        (0u8..3, 0u8..2, any::<bool>(), any::<bool>()).prop_map(|(t, y, ping, ui)| TickCommands {
            pilot: PilotCommand {
                throttle: f32::from(t) * 0.5,
                yaw: f32::from(y) - 0.5,
                actions: if ping {
                    vec![PilotAction::Ping {
                        kind: PingKind::Tick,
                        aim_deg: None,
                    }]
                } else {
                    vec![]
                },
                ..Default::default()
            },
            ui: if ui { vec![UiCommand::Advance] } else { vec![] },
        })
    }

    proptest! {
        #[test]
        fn rle_round_trip(ticks in prop::collection::vec(arb_tick(), 0..200), first in 0u64..1000) {
            let mut log = CommandLog::starting_at(first);
            for t in &ticks {
                log.push(t);
            }
            prop_assert_eq!(log.len(), ticks.len() as u64);
            prop_assert_eq!(log.next_tick(), first + ticks.len() as u64);
            let decoded: Vec<_> = log.iter_ticks().map(|(_, c)| c.clone()).collect();
            prop_assert_eq!(&decoded, &ticks);
            for (i, t) in ticks.iter().enumerate() {
                prop_assert_eq!(log.get(first + i as u64), Some(t));
            }
            prop_assert_eq!(log.get(first + ticks.len() as u64), None);
            // No two neighbouring runs are equal (maximal compression).
            for w in log.runs.windows(2) {
                prop_assert_ne!(&w[0].commands, &w[1].commands);
            }
            let json = serde_json::to_string(&log).expect("serialize");
            let back: CommandLog = serde_json::from_str(&json).expect("parse");
            prop_assert_eq!(back, log);
        }
    }

    #[test]
    fn held_levers_compress() {
        let mut log = CommandLog::starting_at(1);
        let hold = TickCommands {
            pilot: PilotCommand {
                throttle: 0.75,
                ..Default::default()
            },
            ui: vec![],
        };
        for _ in 0..10_000 {
            log.push(&hold);
        }
        assert_eq!(log.runs.len(), 1);
        assert_eq!(log.get(1), Some(&hold));
        assert_eq!(log.get(10_000), Some(&hold));
        assert_eq!(log.get(0), None);
    }
}

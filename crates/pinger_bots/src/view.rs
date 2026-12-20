//! Which instrument a bot looks at (Q298).
//!
//! A bot needs no view: the observation carries every instrument. But a
//! bot's replay is also what people watch, and a replay shows what the
//! pilot watched (`PilotAction::Focus`, recorded). The bots used to leave
//! the whole console up for the whole dive, so their videos showed the
//! sonar as one small screen among five. A [`ViewDirector`] brings the
//! sonar up large, as a player flying the dive does:
//!
//! * the whole console for the first [`ViewConfig::open_s`] seconds of a
//!   dive (Moss's comms check, the gauges at their start);
//! * then [`ViewConfig::view`] (the sonar) until the dive ends.
//!
//! It adds the action to a command the policy was sending anyway
//! ([`ViewDirector::direct`]), and only when the view on the HUD is not the
//! one wanted, so it costs no request and sends nothing twice. The focus is
//! presentation only: it changes nothing in the water or the sub, makes no
//! sound and does not disturb the manipulator arm. It reads the fair
//! observation only (`screen`, `time_s`, `hud.view`).

use pinger_agent_protocol::{
    ConsoleView, MacroAction, Observation, PilotAction, PilotCommand, Request,
};

/// What a bot looks at. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewConfig {
    /// The whole console for this long at the start of a dive, seconds.
    pub open_s: f64,
    /// The view after that.
    pub view: ConsoleView,
}

impl Default for ViewConfig {
    fn default() -> Self {
        Self {
            open_s: 6.0,
            view: ConsoleView::Sonar,
        }
    }
}

/// Chooses the view of a bot's dives. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ViewDirector {
    cfg: ViewConfig,
    /// When the dive in progress was first seen, game seconds.
    dive_since_s: Option<f64>,
}

impl ViewDirector {
    /// A director with `cfg`.
    pub fn new(cfg: ViewConfig) -> Self {
        Self {
            cfg,
            dive_since_s: None,
        }
    }

    /// The view wanted for `obs` (`None` outside a dive).
    pub fn wanted(&mut self, obs: &Observation) -> Option<ConsoleView> {
        if obs.screen != "dive" || obs.hud.is_none() {
            self.dive_since_s = None;
            return None;
        }
        let since = *self.dive_since_s.get_or_insert(obs.time_s);
        Some(if obs.time_s - since < self.cfg.open_s {
            ConsoleView::Console
        } else {
            self.cfg.view
        })
    }

    /// Add the change of view, if one is due, to the first command in
    /// `requests` that carries the levers. Returns whether it did.
    pub fn direct(&mut self, obs: &Observation, requests: &mut [Request]) -> bool {
        let Some(want) = self.wanted(obs) else {
            return false;
        };
        if obs.hud.as_ref().is_none_or(|h| h.view == want) {
            return false;
        }
        let Some(pilot) = requests.iter_mut().find_map(levers) else {
            return false;
        };
        if pilot
            .actions
            .iter()
            .any(|a| matches!(a, PilotAction::Focus { .. }))
        {
            // The policy chose a view itself.
            return false;
        }
        pilot.actions.push(PilotAction::Focus { view: want });
        true
    }
}

/// The levers `req` sets, if it sets any.
fn levers(req: &mut Request) -> Option<&mut PilotCommand> {
    match req {
        Request::Act {
            pilot: Some(pilot), ..
        }
        | Request::Macro {
            action: MacroAction::Hold { pilot, .. },
        } => Some(pilot),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::HudFrame;

    fn dive(t: f64, view: ConsoleView) -> Observation {
        Observation {
            screen: "dive".into(),
            time_s: t,
            hud: Some(HudFrame {
                view,
                ..HudFrame::default()
            }),
            ..Observation::default()
        }
    }

    fn act() -> Vec<Request> {
        vec![
            Request::Step { ticks: 1 },
            Request::Act {
                pilot: Some(PilotCommand::default()),
                ui: Vec::new(),
            },
            Request::Step { ticks: 30 },
        ]
    }

    fn focus(requests: &[Request]) -> Vec<ConsoleView> {
        requests
            .iter()
            .flat_map(|r| match r {
                Request::Act { pilot: Some(p), .. }
                | Request::Macro {
                    action: MacroAction::Hold { pilot: p, .. },
                } => p.actions.clone(),
                _ => Vec::new(),
            })
            .filter_map(|a| match a {
                PilotAction::Focus { view } => Some(view),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_console_opens_the_dive_and_then_the_sonar_comes_up_once() {
        let mut d = ViewDirector::default();
        // The dive starts at 100 s of game time on the whole console.
        let mut r = act();
        assert!(!d.direct(&dive(100.0, ConsoleView::Console), &mut r));
        assert!(focus(&r).is_empty());
        let mut r = act();
        assert!(!d.direct(&dive(105.9, ConsoleView::Console), &mut r));
        // Six seconds in: the sonar, on the command that carries the levers.
        let mut r = act();
        assert!(d.direct(&dive(106.0, ConsoleView::Console), &mut r));
        assert_eq!(focus(&r), [ConsoleView::Sonar]);
        assert!(
            matches!(r[0], Request::Step { ticks: 1 }),
            "the rest is untouched"
        );
        // Once it is up, nothing more is sent.
        let mut r = act();
        assert!(!d.direct(&dive(107.0, ConsoleView::Sonar), &mut r));
        assert!(focus(&r).is_empty());
        // Something else took the view away: back to the sonar.
        let mut r = act();
        assert!(d.direct(&dive(300.0, ConsoleView::Btr), &mut r));
        assert_eq!(focus(&r), [ConsoleView::Sonar]);
    }

    #[test]
    fn it_waits_for_a_command_with_levers_and_respects_a_choice_of_the_policy() {
        let mut d = ViewDirector::default();
        d.wanted(&dive(0.0, ConsoleView::Console));
        // No levers in the batch: nothing to add it to, try again later.
        let mut steps = vec![Request::Step { ticks: 30 }, Request::Observe];
        assert!(!d.direct(&dive(10.0, ConsoleView::Console), &mut steps));
        // A hold macro carries levers.
        let mut hold = vec![Request::Macro {
            action: MacroAction::Hold {
                pilot: PilotCommand::default(),
                seconds: 2.0,
            },
        }];
        assert!(d.direct(&dive(11.0, ConsoleView::Console), &mut hold));
        assert_eq!(focus(&hold), [ConsoleView::Sonar]);
        // A policy that focuses something itself keeps its choice.
        let mut own = vec![Request::Act {
            pilot: Some(PilotCommand {
                actions: vec![PilotAction::Focus {
                    view: ConsoleView::Btr,
                }],
                ..PilotCommand::default()
            }),
            ui: Vec::new(),
        }];
        assert!(!d.direct(&dive(12.0, ConsoleView::Console), &mut own));
        assert_eq!(focus(&own), [ConsoleView::Btr]);
    }

    #[test]
    fn each_dive_opens_on_the_console_again() {
        let mut d = ViewDirector::default();
        d.wanted(&dive(0.0, ConsoleView::Console));
        assert_eq!(
            d.wanted(&dive(50.0, ConsoleView::Sonar)),
            Some(ConsoleView::Sonar)
        );
        let debrief = Observation {
            screen: "debrief".into(),
            time_s: 60.0,
            ..Observation::default()
        };
        assert_eq!(d.wanted(&debrief), None);
        assert_eq!(
            d.wanted(&dive(70.0, ConsoleView::Console)),
            Some(ConsoleView::Console),
            "a new dive: the console first"
        );
        assert_eq!(
            d.wanted(&dive(76.0, ConsoleView::Console)),
            Some(ConsoleView::Sonar)
        );
    }
}

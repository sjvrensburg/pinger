//! The screen model (P6-01, ADR 0008 R3): whatever is on screen, as a
//! [`UiScreen`] (title, body text, selectable items with stable ids, the
//! settings with their ranges). The menu renderer (`hud::screens`), the
//! human menu keys (`input`) and the agent observation (`Observation.ui`)
//! all read [`screen_model`]; none of them computes screen content itself.
//!
//! | Screen | Title | Body | Items | `Back` |
//! |---|---|---|---|---|
//! | `title` | `PINGER` | none | `new_dive`, `dive` (quick dive), `sandbox` | no |
//! | `briefing` | `briefing.ron` `title` | the contract for the sector | `start_dive`, `back` | to the title |
//! | `dive` | `DIVE` (`DIVE OVER` once ended) | the cause's headline once ended | none | no |
//! | `extraction` | `debrief.ron` `extraction_title` | its line | `continue` | no |
//! | `debrief` | lost / extracted / partial title | the cause line, then time, hull, recorders | `title`, `new_dive` | to the title |
//!
//! Every screen but `boot` lists the [`Settings`] (they apply anywhere).
//! The model holds only what the screen shows: no hidden state.

use bevy::prelude::*;
use pinger_agent_protocol::{DiveOutcome, UiItem, UiScreen};

use crate::agent::observe::screen_id;
use crate::flow::{
    BACK_ID, CONTINUE_ID, DiveReport, FlowTuning, GameText, NEW_DIVE_ID, START_DIVE_ID, TITLE_ID,
};
use crate::settings::Settings;
use crate::state::AppState;
use crate::trench::SectorChoice;
use crate::tuning::Tuned;
use crate::vessel::{DIVE_SELECT_ID, DiveEnded, DiveTuning};

/// The title screen's headline.
pub const TITLE_TEXT: &str = "PINGER";
/// The title's item that starts a dive without the briefing.
pub const QUICK_DIVE_LABEL: &str = "QUICK DIVE (NO BRIEFING)";

/// The current screen model, refreshed every frame (`Update`) for the
/// renderer. Observations build theirs on demand with [`screen_model`].
#[derive(Resource, Debug, Clone, PartialEq, Default, Deref)]
pub struct ScreenModel(pub UiScreen);

/// The human menu cursor: which item of which screen is highlighted. Only
/// the human input layer moves it and only the renderer draws it; the rules
/// never read it (they read the `Select` it produces).
#[derive(Resource, Debug, Clone, PartialEq, Eq, Default)]
pub struct MenuCursor {
    /// The screen id it belongs to (a new screen starts at its first item).
    pub screen: String,
    /// The highlighted item's index.
    pub index: usize,
}

impl MenuCursor {
    /// The highlighted index on `screen` (0 on a screen it has not seen).
    pub fn index_on(&self, screen: &UiScreen) -> usize {
        if self.screen == screen.id {
            self.index.min(screen.items.len().saturating_sub(1))
        } else {
            0
        }
    }

    /// Move by `delta` items on `screen`, wrapping.
    pub fn step(&mut self, screen: &UiScreen, delta: i32) {
        let n = screen.items.len();
        if n == 0 {
            return;
        }
        let i = self.index_on(screen) as i64 + i64::from(delta);
        self.index = i.rem_euclid(n as i64) as usize;
        self.screen.clone_from(&screen.id);
    }
}

/// The screen as the player sees it now. Reads the world only; any missing
/// part (a bare test app) leaves its text empty.
pub fn screen_model(world: &World) -> UiScreen {
    let state = world
        .get_resource::<State<AppState>>()
        .map_or(AppState::Boot, |s| *s.get());
    let fallback;
    let text = match world.get_resource::<GameText>() {
        Some(t) => t,
        None => {
            fallback = GameText::default();
            &fallback
        }
    };
    let flow = world
        .get_resource::<Tuned<FlowTuning>>()
        .map(|t| t.0)
        .unwrap_or_default();
    let mut screen = UiScreen {
        id: screen_id(state).into(),
        settings: world
            .get_resource::<Settings>()
            .map(Settings::describe)
            .unwrap_or_default(),
        ..default()
    };
    match state {
        AppState::Boot => {
            screen.title = TITLE_TEXT.into();
            screen.settings.clear();
        }
        AppState::Title => {
            screen.title = TITLE_TEXT.into();
            screen.items = vec![
                UiItem::new(NEW_DIVE_ID, "NEW DIVE"),
                UiItem::new(DIVE_SELECT_ID, QUICK_DIVE_LABEL),
                UiItem::new("sandbox", "SANDBOX (DEVELOPER)"),
            ];
        }
        AppState::Briefing => {
            let sector = world
                .get_resource::<Tuned<DiveTuning>>()
                .and_then(|d| match d.sector {
                    SectorChoice::Test => None,
                    SectorChoice::Generated { index, .. } => Some(index),
                });
            screen.title.clone_from(&text.briefing.title);
            screen.body = text.briefing.body(sector, flow.recorders_contract);
            screen.items = vec![
                UiItem::new(START_DIVE_ID, "BEGIN DESCENT"),
                UiItem::new(BACK_ID, "BACK"),
            ];
            screen.back = true;
        }
        AppState::Dive => match world.get_resource::<DiveEnded>() {
            Some(end) => {
                screen.title = "DIVE OVER".into();
                screen.body = vec![text.debrief.cause(end.cause).headline.clone()];
            }
            None => screen.title = "DIVE".into(),
        },
        AppState::Extraction => {
            screen.title.clone_from(&text.debrief.extraction_title);
            screen.body = vec![text.debrief.extraction_line.clone()];
            screen.items = vec![UiItem::new(CONTINUE_ID, "CONTINUE")];
        }
        AppState::Debrief => {
            let report = world.get_resource::<DiveReport>().map(|r| r.0);
            let (title, line) = match report {
                Some(r) if r.outcome == DiveOutcome::Extracted && r.success => (
                    text.debrief.extracted_title.clone(),
                    text.debrief.extracted_line.clone(),
                ),
                Some(r) if r.outcome == DiveOutcome::Extracted => (
                    text.debrief.partial_title.clone(),
                    text.debrief.partial_line.clone(),
                ),
                Some(r) => (
                    text.debrief.lost_title.clone(),
                    r.cause
                        .map(|c| text.debrief.cause(c).line.clone())
                        .unwrap_or_default(),
                ),
                None => (text.debrief.lost_title.clone(), String::new()),
            };
            screen.title = title;
            screen.body = vec![line, String::new()];
            if let Some(r) = report {
                screen.body.extend([
                    format!(
                        "TIME       {:02}:{:02}",
                        r.duration_s / 60,
                        r.duration_s % 60
                    ),
                    format!("HULL       {:.0} %", r.hull_pct),
                    format!(
                        "RECORDERS  {} / {}",
                        r.recorders_recovered, r.recorders_total
                    ),
                ]);
            }
            screen.items = vec![
                UiItem::new(TITLE_ID, "RETURN TO TITLE"),
                UiItem::new(NEW_DIVE_ID, "NEW DIVE"),
            ];
            screen.back = true;
        }
        AppState::Sandbox => screen.title = "SANDBOX".into(),
        AppState::Surface => screen.title = "SURFACE".into(),
    }
    screen
}

/// `Update`: refresh [`ScreenModel`] (for the renderer and the menu keys).
pub fn refresh_screen_model(world: &mut World) {
    let model = screen_model(world);
    if world.get_resource::<ScreenModel>().map(|m| &m.0) != Some(&model) {
        world.insert_resource(ScreenModel(model));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(items: &[&str]) -> UiScreen {
        UiScreen {
            id: "x".into(),
            items: items.iter().map(|i| UiItem::new(*i, *i)).collect(),
            ..default()
        }
    }

    #[test]
    fn the_cursor_wraps_and_resets_on_a_new_screen() {
        let s = screen(&["a", "b", "c"]);
        let mut c = MenuCursor::default();
        assert_eq!(c.index_on(&s), 0);
        c.step(&s, -1);
        assert_eq!(c.index_on(&s), 2);
        c.step(&s, 2);
        assert_eq!(c.index_on(&s), 1);
        let other = UiScreen {
            id: "y".into(),
            ..s.clone()
        };
        assert_eq!(c.index_on(&other), 0, "a new screen starts at the top");
        c.step(&screen(&[]), 1);
        assert_eq!(c.index_on(&s), 1, "no items: no move");
    }
}

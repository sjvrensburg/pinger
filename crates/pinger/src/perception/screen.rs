//! The screen model (P6-01, ADR 0008 R3): whatever is on screen, as a
//! [`UiScreen`] (title, body text, selectable items with stable ids, the
//! settings with their ranges). The menu renderer (`hud::screens`), the
//! human menu keys (`input`) and the agent observation (`Observation.ui`)
//! all read [`screen_model`]; none of them computes screen content itself.
//!
//! | Screen | Title | Body | Items | `Back` |
//! |---|---|---|---|---|
//! | `title` | `PINGER` | none | `continue_campaign` (only with a campaign in progress), `new_campaign`, `new_dive` (a single dive), `dive` (quick dive), `settings`, `credits`, `sandbox`, `exit_to_desktop` (the last two not in a browser) | no |
//! | `briefing` | `briefing.ron` `title` | the contract for the sector (a campaign's: its sector of how many, dives, subs lost) | `start_dive`, `back` | to the title |
//! | `dive` | `DIVE` (`DIVE OVER` once ended) | the cause's headline once ended | none | no |
//! | `extraction` | `debrief.ron` `extraction_title` | its line | `continue` | no |
//! | `debrief` | lost / extracted / partial / abandoned title | the cause line, then time, hull, recorders | `title`, `new_dive` | to the title |
//! | `debrief` (campaign, Q248) | the same; `campaign_complete_title` after the last sector | ... then where the campaign stands | `new_dive` (`NEXT SECTOR` / `DIVE AGAIN`), `title`; `play_recorder` and `title` when complete | to the title |
//!
//! A menu open over the game ([`crate::flow::menu`], P6-04) is the screen
//! instead:
//!
//! | Screen | Title | Body | Items | Settings |
//! |---|---|---|---|---|
//! | `paused` | `PAUSED` | the clock is held | `resume`, `settings`, `abandon_dive`, `quit_to_title` | the [`Settings`] |
//! | `settings` | `SETTINGS` | why the last change was refused, if it was | `back`, `controls`, `credits`, `reset_settings` | the [`Settings`] |
//! | `controls` | `CONTROLS` | the capture prompt or refusal | `back`, `reset_controls` | the [`KeyBindings`] (`Key` range) |
//! | `credits` | `credits.ron` `title` | `credits.ron` `lines` | `back` | the [`Settings`] |
//! | `recorder` (Q321, from the debrief after the last sector) | `debrief.ron` `ending_title` | `ending_lines`, the take's transcript, while it plays | `back` | the [`Settings`] |
//!
//! Every screen but `boot` and `controls` lists the [`Settings`] (they
//! apply anywhere); [`edits_settings`] says where the human cursor walks
//! them too.
//! The model holds only what the screen shows: no hidden state.

use bevy::prelude::*;
use pinger_agent_protocol::{CampaignStatus, DiveOutcome, UiItem, UiScreen};

use crate::agent::observe::screen_id;
use crate::campaign::{CONTINUE_CAMPAIGN_ID, Campaign, NEW_CAMPAIGN_ID};
use crate::flow::menu::{
    ABANDON_ID, CONTROLS_ID, CREDITS_ID, EXIT_ID, MENU_BACK_ID, Menu, MenuOverlay,
    PLAY_RECORDER_ID, QUIT_ID, RESET_CONTROLS_ID, RESET_SETTINGS_ID, RESUME_ID, RebindCapture,
    SETTINGS_ID,
};
use crate::flow::text::fill_campaign;
use crate::flow::{
    BACK_ID, CONTINUE_ID, DiveReport, FlowTuning, GameText, NEW_DIVE_ID, START_DIVE_ID, TITLE_ID,
};
use crate::settings::bindings::BIND_ACTIONS;
use crate::settings::{KeyBindings, Settings};
use crate::state::AppState;
use crate::trench::SectorChoice;
use crate::tuning::Tuned;
use crate::vessel::{DIVE_SELECT_ID, DiveEnded, DiveTuning};

/// The title screen's headline.
pub const TITLE_TEXT: &str = "PINGER";
/// The title's item that starts a dive without the briefing.
pub const QUICK_DIVE_LABEL: &str = "QUICK DIVE (NO BRIEFING)";
/// The title's item for one dive outside a campaign (`dive.ron` `sector`).
pub const SINGLE_DIVE_LABEL: &str = "SINGLE DIVE";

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

/// Whether the human cursor walks `screen`'s settings after its items
/// (the `settings` and `controls` menus, P6-04): row `items.len() + i` is
/// setting `i`.
pub fn edits_settings(screen: &UiScreen) -> bool {
    matches!(screen.id.as_str(), "settings" | "controls")
}

/// The rows the human cursor walks on `screen`: its items, then (where
/// [`edits_settings`]) its settings.
pub fn cursor_rows(screen: &UiScreen) -> usize {
    screen.items.len()
        + if edits_settings(screen) {
            screen.settings.len()
        } else {
            0
        }
}

impl MenuCursor {
    /// The highlighted row on `screen` (0 on a screen it has not seen).
    pub fn index_on(&self, screen: &UiScreen) -> usize {
        if self.screen == screen.id {
            self.index.min(cursor_rows(screen).saturating_sub(1))
        } else {
            0
        }
    }

    /// Move by `delta` rows on `screen`, wrapping.
    pub fn step(&mut self, screen: &UiScreen, delta: i32) {
        let n = cursor_rows(screen);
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
    if let Some(menu) = world
        .get_resource::<MenuOverlay>()
        .and_then(MenuOverlay::top)
    {
        return menu_screen(world, menu, text);
    }
    let campaign = campaign_status(world);
    let in_campaign = campaign.filter(|c| c.active);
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
            if let Some(c) = campaign.filter(|c| c.sector < flow.open_sectors() && !c.over) {
                screen.items.push(UiItem::new(
                    CONTINUE_CAMPAIGN_ID,
                    fill_campaign("CONTINUE CAMPAIGN (SECTOR {number} OF {sectors})", &c),
                ));
            }
            if flow.demo() {
                screen
                    .items
                    .push(UiItem::new(NEW_CAMPAIGN_ID, "THE FIRST DIVE"));
            } else {
                screen.items.extend([
                    UiItem::new(NEW_CAMPAIGN_ID, "NEW CAMPAIGN"),
                    UiItem::new(NEW_DIVE_ID, SINGLE_DIVE_LABEL),
                    UiItem::new(DIVE_SELECT_ID, QUICK_DIVE_LABEL),
                ]);
            }
            screen.items.extend([
                UiItem::new(SETTINGS_ID, "SETTINGS"),
                UiItem::new(CREDITS_ID, "CREDITS"),
            ]);
            // A web page has no desktop to exit to (Q329).
            if !cfg!(target_arch = "wasm32") {
                screen.items.push(UiItem::new(EXIT_ID, "EXIT TO DESKTOP"));
            }
        }
        AppState::Briefing => {
            let sector = world
                .get_resource::<Tuned<DiveTuning>>()
                .and_then(|d| match d.sector {
                    SectorChoice::Test => None,
                    SectorChoice::Generated { index, .. } => Some(index),
                });
            screen.title.clone_from(&text.briefing.title);
            screen.body = match in_campaign {
                Some(c) => text.briefing.campaign_body(&c, flow.recorders_contract),
                None => text.briefing.body(sector, flow.recorders_contract),
            };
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
                Some(r) if r.outcome == DiveOutcome::Abandoned => (
                    text.debrief.abandoned_title.clone(),
                    text.debrief.abandoned_line.clone(),
                ),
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
            // A campaign's debrief (Q248): where it stands, and the way on
            // first.
            if let Some(c) = in_campaign {
                let cleared = report.is_some_and(|r| r.success);
                let demo_over = flow.demo() && c.sector >= flow.open_sectors();
                let line = if c.complete {
                    screen
                        .title
                        .clone_from(&text.debrief.campaign_complete_title);
                    &text.debrief.campaign_complete_line
                } else if c.over {
                    &text.debrief.campaign_over_line
                } else if cleared {
                    &text.debrief.campaign_cleared_line
                } else {
                    &text.debrief.campaign_stands_line
                };
                screen.body.push(String::new());
                if demo_over {
                    screen.body.extend(text.debrief.demo_over_lines.clone());
                } else {
                    screen.body.push(fill_campaign(line, &c));
                }
                screen.items = if demo_over {
                    vec![UiItem::new(TITLE_ID, "RETURN TO TITLE")]
                } else if c.complete {
                    // The story's end (Q321): the Tern's last recorder.
                    vec![
                        UiItem::new(PLAY_RECORDER_ID, "PLAY THE TERN'S LAST RECORDER"),
                        UiItem::new(TITLE_ID, "RETURN TO TITLE"),
                    ]
                } else if c.over {
                    vec![
                        UiItem::new(NEW_CAMPAIGN_ID, "NEW CAMPAIGN"),
                        UiItem::new(TITLE_ID, "RETURN TO TITLE"),
                    ]
                } else {
                    vec![
                        UiItem::new(
                            NEW_DIVE_ID,
                            if cleared { "NEXT SECTOR" } else { "DIVE AGAIN" },
                        ),
                        UiItem::new(TITLE_ID, "RETURN TO TITLE"),
                    ]
                };
            }
            screen.back = true;
        }
        AppState::Sandbox => screen.title = "SANDBOX".into(),
        AppState::Surface => screen.title = "SURFACE".into(),
    }
    screen
}

/// Where the campaign stands (Q248), if there is one: what the title, the
/// briefing and the debrief print, and `Observation.campaign`.
pub fn campaign_status(world: &World) -> Option<CampaignStatus> {
    let sectors = world.get_resource::<Tuned<FlowTuning>>().map_or_else(
        || FlowTuning::default().campaign_sectors,
        |t| t.campaign_sectors,
    );
    world
        .get_resource::<Campaign>()
        .and_then(|c| c.status(sectors))
}

/// The screen of a menu over the game (P6-04; see the [module docs](self)).
fn menu_screen(world: &World, menu: Menu, text: &GameText) -> UiScreen {
    let settings = world
        .get_resource::<Settings>()
        .map(Settings::describe)
        .unwrap_or_default();
    let status = world
        .get_resource::<MenuOverlay>()
        .and_then(|o| o.status.clone());
    let mut screen = UiScreen {
        id: menu.id().into(),
        back: true,
        settings,
        ..default()
    };
    match menu {
        Menu::Paused => {
            screen.title = "PAUSED".into();
            screen.body = vec!["THE DIVE IS HELD. NOTHING MOVES UNTIL YOU RESUME.".into()];
            // Giving up a campaign's dive ends the campaign (Q326): one item
            // that says so, no second way out beside it.
            let ends = campaign_status(world).is_some_and(|c| c.active)
                && world
                    .get_resource::<Tuned<FlowTuning>>()
                    .is_some_and(|f| f.loss_ends_campaign);
            screen.items = vec![
                UiItem::new(RESUME_ID, "RESUME"),
                UiItem::new(SETTINGS_ID, "SETTINGS"),
            ];
            if ends {
                screen
                    .items
                    .push(UiItem::new(ABANDON_ID, "GIVE UP (ENDS THE CAMPAIGN)"));
            } else {
                screen.items.extend([
                    UiItem::new(ABANDON_ID, "ABANDON DIVE"),
                    UiItem::new(QUIT_ID, "QUIT TO TITLE"),
                ]);
            }
        }
        Menu::Settings => {
            screen.title = "SETTINGS".into();
            screen.body = status.into_iter().collect();
            screen.items = vec![
                UiItem::new(MENU_BACK_ID, "BACK"),
                UiItem::new(CONTROLS_ID, "CONTROLS"),
                UiItem::new(CREDITS_ID, "CREDITS"),
                UiItem::new(RESET_SETTINGS_ID, "RESTORE DEFAULTS"),
            ];
        }
        Menu::Controls => {
            screen.title = "CONTROLS".into();
            let capture = world
                .get_resource::<RebindCapture>()
                .and_then(|c| c.0)
                .and_then(|id| BIND_ACTIONS.iter().find(|a| a.id == id));
            screen.body = vec![
                match (capture, status) {
                    (Some(a), _) => format!("PRESS THE NEW KEY FOR {}. ESC CANCELS.", a.label),
                    (None, Some(s)) => s,
                    (None, None) => "CHOOSE AN ACTION, THEN PRESS ITS NEW KEY.".into(),
                },
                "ESC ALWAYS PAUSES.".into(),
            ];
            screen.items = vec![
                UiItem::new(MENU_BACK_ID, "BACK"),
                UiItem::new(RESET_CONTROLS_ID, "RESTORE DEFAULT KEYS"),
            ];
            screen.settings = world
                .get_resource::<KeyBindings>()
                .map(KeyBindings::describe)
                .unwrap_or_default();
        }
        Menu::Credits => {
            screen.title.clone_from(&text.credits.title);
            screen.body.clone_from(&text.credits.lines);
            screen.items = vec![UiItem::new(MENU_BACK_ID, "BACK")];
        }
        Menu::Recorder => {
            screen.title.clone_from(&text.debrief.ending_title);
            screen.body.clone_from(&text.debrief.ending_lines);
            screen.items = vec![UiItem::new(MENU_BACK_ID, "BACK")];
        }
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

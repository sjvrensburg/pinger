//! The screen model (P6-01, ADR 0008 R3): every screen of the game as data.
//!
//! The game builds one [`UiScreen`] for whatever is on screen (the title, the
//! briefing, the dive, the extraction, the debrief), and the renderer only
//! draws it. An agent reads the same model in `Observation.ui` and drives it
//! with `UiCommand`s:
//!
//! * `Select { id }` activates the item with that id ([`UiItem::id`]);
//!   unknown ids do nothing;
//! * `Advance` activates the screen's first item (continue);
//! * `Back` leaves the screen where [`UiScreen::back`] says it can;
//! * `SetSetting { key, value }` changes one of [`UiScreen::settings`].
//!
//! The pause, settings, controls and credits screens (P6-04) are menus
//! over the game: while one is open the fixed clock is held (no tick runs),
//! and their commands take no ticks and are not recorded.
//!
//! Ids are stable: agents may rely on them across builds.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::SettingValue;
use crate::observation::DiveEndCause;

/// One screen, as the player sees it. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct UiScreen {
    /// Screen id, the same as `Observation.screen`: `title`, `briefing`,
    /// `dive`, `extraction`, `debrief`, `sandbox`, `boot`; and the menus
    /// over them (P6-04): `paused`, `settings`, `controls`, `credits`, `recorder`.
    pub id: String,
    /// Its headline as shown (`PINGER`, `BRIEFING`, `DIVE LOST`, ...).
    pub title: String,
    /// Body text, one entry per line as shown (empty strings are blank
    /// lines).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<String>,
    /// What can be selected, in display order. `Advance` selects the first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<UiItem>,
    /// Settings that can be changed here (`SetSetting`), with their ranges.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<UiSetting>,
    /// `UiCommand::Back` does something on this screen.
    pub back: bool,
}

impl UiScreen {
    /// The item with id `id`, if the screen has one.
    pub fn item(&self, id: &str) -> Option<&UiItem> {
        self.items.iter().find(|i| i.id == id)
    }
}

/// A selectable item of a screen.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct UiItem {
    /// Stable id for `UiCommand::Select`, e.g. `start_dive`.
    pub id: String,
    /// Label as shown, e.g. `BEGIN DESCENT`.
    pub label: String,
}

impl UiItem {
    /// An item.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// What values a setting takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SettingRange {
    /// On or off (`true` / `false`).
    Toggle,
    /// A number in `[min, max]`, in steps of `step` (0: continuous).
    Number {
        /// Smallest value.
        min: f64,
        /// Largest value.
        max: f64,
        /// Step between values; 0 for continuous.
        #[serde(default)]
        step: f64,
    },
    /// One of `options` (as text).
    Choice {
        /// The allowed values.
        options: Vec<String>,
    },
    /// Keyboard keys, as text: one or more key names separated by spaces
    /// (`KeyW`, `ArrowUp`, `Digit1`, ...; the list is in
    /// `docs/controls.md`). A key binding of the controls screen (P6-04).
    Key,
}

/// A setting a screen offers, with its current value and range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiSetting {
    /// Key for `UiCommand::SetSetting`, e.g. `access.bearing_ring`.
    pub key: String,
    /// Label as shown.
    pub label: String,
    /// The value in force.
    pub value: SettingValue,
    /// The values it takes.
    pub range: SettingRange,
}

/// How a dive ended, for the debrief.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiveOutcome {
    /// The sub was lost (`cause` says why).
    #[default]
    Lost,
    /// The sub was recovered at the extraction buoy.
    Extracted,
    /// The pilot abandoned the dive from the pause menu (P6-04).
    Abandoned,
}

/// The debrief's numbers (P6-01): what the debrief screen shows, as data.
/// Present on the `extraction` and `debrief` screens.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct DebriefReport {
    /// Lost or extracted.
    pub outcome: DiveOutcome,
    /// Why it was lost (absent when extracted).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<DiveEndCause>,
    /// Game seconds from the start of the descent to the end, whole seconds.
    pub duration_s: u32,
    /// Hull integrity at the end, whole percent.
    pub hull_pct: f32,
    /// Recorders the arm recovered this dive (aboard at the end, whether
    /// the sub was extracted or lost with them; P6-02).
    pub recorders_recovered: u32,
    /// Recorders the contract asks for.
    pub recorders_total: u32,
    /// The contract is fulfilled: extracted with every recorder it asks for
    /// (P6-02). An extraction with fewer is a partial haul.
    pub success: bool,
}

/// A campaign in progress (Q248): a run of generated sectors, each dived
/// until its contract is fulfilled. What a save file holds and what
/// `UiCommand::LoadCampaign` restores. The `seed` decides the sectors, so
/// this type is never part of a fair observation ([`CampaignStatus`] is).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CampaignRun {
    /// The campaign seed: sector `i` is generated from it and `i`.
    pub seed: u64,
    /// The sector the next dive is in: the number of sectors cleared.
    pub sector: u32,
    /// Dives started.
    pub dives: u32,
    /// Subs lost.
    pub lost: u32,
    /// Recorders brought up, over all dives.
    pub recorders: u32,
    /// The campaign's one spare bottle of air has been called (Q326).
    pub bottle_used: bool,
    /// The sub was lost or the dive given up, and that ended it (Q326).
    pub over: bool,
}

/// What a campaign save holds (Q248).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CampaignSave {
    /// Campaigns begun so far: numbers the next new campaign's seed, so it
    /// differs from the ones before.
    pub begun: u32,
    /// The campaign in progress (or the finished one), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<CampaignRun>,
}

/// Where the campaign stands, as the briefing and the debrief show it
/// (Q248). Present in an observation while a campaign exists. Fair: it
/// holds only what those screens print.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CampaignStatus {
    /// The current briefing, dive or debrief belongs to the campaign
    /// (`false`: a single dive, or the title with a campaign to continue).
    pub active: bool,
    /// The sector the next dive is in, counted from 0: the number of
    /// sectors cleared.
    pub sector: u32,
    /// Sectors in the campaign.
    pub sectors: u32,
    /// Dives started.
    pub dives: u32,
    /// Subs lost.
    pub lost: u32,
    /// Recorders brought up, over all dives.
    pub recorders: u32,
    /// Every sector is cleared.
    pub complete: bool,
    /// The one spare bottle of air has been called (Q326).
    pub bottle_used: bool,
    /// The campaign was lost with its sub (Q326): there is no next dive.
    pub over: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_round_trip_and_take_defaults() {
        let s = UiScreen {
            id: "briefing".into(),
            title: "BRIEFING".into(),
            body: vec!["RECOVER THE 3 RECORDERS.".into(), String::new()],
            items: vec![UiItem::new("start_dive", "BEGIN DESCENT")],
            settings: vec![UiSetting {
                key: "access.bearing_ring".into(),
                label: "BEARING RING".into(),
                value: SettingValue::Bool(false),
                range: SettingRange::Toggle,
            }],
            back: true,
        };
        let text = serde_json::to_string(&s).expect("encode");
        assert!(text.contains(r#""range":{"kind":"toggle"}"#), "{text}");
        let back: UiScreen = serde_json::from_str(&text).expect("decode");
        assert_eq!(back, s);
        assert_eq!(
            s.item("start_dive").map(|i| i.label.as_str()),
            Some("BEGIN DESCENT")
        );
        let sparse: UiScreen =
            serde_json::from_str(r#"{"id":"title","future":1}"#).expect("sparse");
        assert!(sparse.items.is_empty() && !sparse.back);
        let range: SettingRange =
            serde_json::from_str(r#"{"kind":"number","min":0,"max":1}"#).expect("range");
        assert_eq!(
            range,
            SettingRange::Number {
                min: 0.0,
                max: 1.0,
                step: 0.0
            }
        );
    }

    #[test]
    fn debrief_reports_round_trip() {
        let r = DebriefReport {
            outcome: DiveOutcome::Lost,
            cause: Some(DiveEndCause::Co2Blackout),
            duration_s: 252,
            hull_pct: 80.0,
            recorders_recovered: 0,
            recorders_total: 3,
            success: false,
        };
        let text = serde_json::to_string(&r).expect("encode");
        assert!(text.contains(r#""cause":"co2_blackout""#), "{text}");
        assert_eq!(
            serde_json::from_str::<DebriefReport>(&text).expect("decode"),
            r
        );
    }

    #[test]
    fn campaign_saves_round_trip_and_take_defaults() {
        let save = CampaignSave {
            begun: 2,
            run: Some(CampaignRun {
                seed: u64::MAX,
                sector: 1,
                dives: 4,
                lost: 2,
                recorders: 5,
                bottle_used: true,
                over: true,
            }),
        };
        let text = serde_json::to_string(&save).expect("encode");
        assert!(text.contains("18446744073709551615"), "{text}");
        assert_eq!(
            serde_json::from_str::<CampaignSave>(&text).expect("decode"),
            save
        );
        let none: CampaignSave = serde_json::from_str(r#"{"begun":1}"#).expect("sparse");
        assert_eq!((none.begun, none.run), (1, None));
        assert_eq!(
            serde_json::to_string(&none).expect("encode"),
            r#"{"begun":1}"#
        );
        let status: CampaignStatus =
            serde_json::from_str(r#"{"sector":1,"sectors":3,"later":0}"#).expect("status");
        assert!(!status.complete && status.sector == 1 && status.sectors == 3);
    }
}

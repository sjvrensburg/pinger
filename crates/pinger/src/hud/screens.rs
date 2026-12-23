//! The menu screens (P6-01): the title, the briefing, the extraction and
//! the debrief, drawn from the [`ScreenModel`] and nothing else (ADR 0008
//! R3). A black CRT card like the loading screen: the headline in scope
//! green, the body dimmer, the items with the [`MenuCursor`]'s highlighted,
//! and a key hint at the bottom. VT323 throughout.
//!
//! The menus over the game (P6-04: pause, settings, controls, credits) are
//! cards too; over a dive the card is translucent, so the held scope shows
//! through. The settings and controls menus list their settings as rows
//! under the items (`LABEL ..... VALUE`), walked by the same cursor.
//!
//! The briefing has two columns: the contract and the items on the left, the
//! map of the sector on the right ([`super::briefing_map`], Q324). Its sizes
//! follow the screen's height, so it looks the same at every size.
//!
//! The dive draws no card: its screen is the scope and the HUD, and its
//! death sequence plays on the CRT composite ([`crate::crt::death`]).

use bevy::prelude::*;
use bevy::text::FontSize;
use pinger_agent_protocol::{SettingRange, SettingValue, UiScreen, UiSetting};

use super::HUD_FONT;
use super::briefing_map::{MapPanel, MapView, draw_map};
use crate::palette;
use crate::perception::screen::edits_settings;
use crate::perception::{MenuCursor, ScreenModel};
use crate::settings::bindings::key_label;

/// The key hint under the items.
pub const HINT_TEXT: &str = "UP/DOWN CHOOSE    ENTER SELECT    ESC BACK";

/// The key hint on the settings and controls menus.
pub const SETTINGS_HINT_TEXT: &str =
    "UP/DOWN CHOOSE    LEFT/RIGHT CHANGE    ENTER SELECT    ESC BACK";

/// The key hint on the briefing.
pub const BRIEFING_HINT_TEXT: &str =
    "UP/DOWN CHOOSE    LEFT/RIGHT TURN THE MAP    ENTER SELECT    ESC BACK";

/// Screen ids that get a card.
const CARD_SCREENS: [&str; 8] = [
    "title",
    "briefing",
    "extraction",
    "debrief",
    "paused",
    "settings",
    "controls",
    "credits",
];

/// Draws the menu screens. Part of
/// [`PingerPresentationPlugin`](crate::PingerPresentationPlugin); needs
/// `bevy_ui`.
pub struct MenuScreenPlugin;

impl Plugin for MenuScreenPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<bevy::ui::UiPlugin>() {
            return;
        }
        app.init_resource::<MapView>().add_systems(
            Update,
            (draw_menu, draw_map)
                .chain()
                .after(crate::perception::screen::refresh_screen_model),
        );
    }
}

/// The card's root node.
#[derive(Component, Debug)]
pub struct MenuCard;

/// What the drawn card shows (redrawn only when it changes).
#[derive(Debug, Clone, PartialEq, Default)]
struct Drawn {
    screen: UiScreen,
    cursor: usize,
}

/// Whether `screen` gets a card.
pub fn has_card(screen: &UiScreen) -> bool {
    CARD_SCREENS.contains(&screen.id.as_str())
}

/// The lines of the item list, the highlighted one marked.
pub fn item_lines(screen: &UiScreen, cursor: usize) -> Vec<(String, bool)> {
    screen
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let on = i == cursor;
            let mark = if on { "> " } else { "  " };
            (format!("{mark}{}", item.label), on)
        })
        .collect()
}

/// The setting rows of `screen` (where the cursor walks them), the
/// highlighted one marked: `> LABEL ....... VALUE`.
pub fn setting_lines(screen: &UiScreen, cursor: usize) -> Vec<(String, bool)> {
    if !edits_settings(screen) {
        return Vec::new();
    }
    let first = screen.items.len();
    screen
        .settings
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let on = first + i == cursor;
            let mark = if on { "> " } else { "  " };
            let value = setting_value_text(s);
            let dots = 30usize.saturating_sub(s.label.len() + value.len()).max(2);
            (
                format!("{mark}{} {} {value}", s.label, ".".repeat(dots)),
                on,
            )
        })
        .collect()
}

/// A setting's value as shown: ON / OFF, a percentage for `[0, 1]`
/// numbers, dB for volumes (MUTE at the bottom), key labels for bindings.
pub fn setting_value_text(s: &UiSetting) -> String {
    match (&s.value, &s.range) {
        (SettingValue::Bool(on), _) => if *on { "ON" } else { "OFF" }.into(),
        (SettingValue::Number(v), SettingRange::Number { min, max, .. })
            if *min == 0.0 && *max == 1.0 =>
        {
            format!("{:.0} %", v * 100.0)
        }
        (SettingValue::Number(v), SettingRange::Number { min, .. })
            if s.key.starts_with("audio.") =>
        {
            if v <= min {
                "MUTE".into()
            } else {
                format!("{v:+.0} DB")
            }
        }
        (SettingValue::Number(v), _) => format!("{v}"),
        (SettingValue::Text(t), SettingRange::Key) => t
            .split_whitespace()
            .map(key_label)
            .collect::<Vec<_>>()
            .join(" / "),
        (SettingValue::Text(t), _) => t.to_ascii_uppercase(),
    }
}

/// `Update`: (re)build the card when the model or the highlight changes.
#[allow(clippy::too_many_arguments)]
fn draw_menu(
    mut commands: Commands,
    assets: Res<AssetServer>,
    tuned_palette: Option<Res<crate::tuning::Tuned<palette::Palette>>>,
    model: Res<ScreenModel>,
    cursor: Res<MenuCursor>,
    cards: Query<Entity, With<MenuCard>>,
    mut drawn: Local<Option<Drawn>>,
) {
    let screen = &model.0;
    let want = has_card(screen).then(|| Drawn {
        screen: screen.clone(),
        cursor: cursor.index_on(screen),
    });
    if *drawn == want && (want.is_none() || !cards.is_empty()) {
        return;
    }
    for e in &cards {
        commands.entity(e).despawn();
    }
    *drawn = want.clone();
    let Some(want) = want else {
        return;
    };
    let pal = palette::in_force(tuned_palette.as_deref());
    let font: Handle<Font> = assets.load(HUD_FONT);
    // The long screens are packed tighter, to fit a 540-line screen.
    let dense = matches!(want.screen.id.as_str(), "settings" | "controls" | "credits");
    // The briefing's sizes are those of a 540-line screen, and grow with it.
    let briefing = want.screen.id == "briefing";
    let text = |size: f32| TextFont {
        font: font.clone().into(),
        font_size: if briefing {
            FontSize::Vh(size / 5.4)
        } else {
            FontSize::Px(size)
        },
        ..default()
    };
    let root = commands
        .spawn((
            Name::new(format!("menu card {}", want.screen.id)),
            MenuCard,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: px(if dense || briefing { 3 } else { 10 }),
                ..default()
            },
            // Over a held dive the scope shows through.
            BackgroundColor(if want.screen.id == "paused" {
                pal.screen_face.color().with_alpha(0.85)
            } else {
                pal.screen_face.color()
            }),
            // Under the loading screen (100), which covers a briefing whose
            // sector is still being generated.
            GlobalZIndex(90),
        ))
        .id();
    commands.spawn((
        Text::new(want.screen.title.clone()),
        text(if want.screen.id == "title" {
            96.0
        } else if dense || briefing {
            40.0
        } else {
            52.0
        }),
        TextColor(pal.screen.color()),
        TextShadow {
            offset: Vec2::ZERO,
            color: pal.screen_dim.color().with_alpha(0.8),
        },
        Node {
            margin: UiRect::bottom(px(if dense || briefing { 6 } else { 18 })),
            ..default()
        },
        ChildOf(root),
    ));
    let column = if briefing {
        let row = commands
            .spawn((
                Node {
                    width: percent(96),
                    height: percent(72),
                    column_gap: percent(1),
                    ..default()
                },
                ChildOf(root),
            ))
            .id();
        let column = commands
            .spawn((
                Node {
                    width: percent(40),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::Center,
                    row_gap: vh(0.9),
                    ..default()
                },
                ChildOf(row),
            ))
            .id();
        commands.spawn((
            MapPanel,
            Node {
                width: percent(59),
                height: percent(100),
                ..default()
            },
            ChildOf(row),
        ));
        column
    } else {
        root
    };
    let line = |commands: &mut Commands, s: String, size: f32, color: Color| {
        commands.spawn((Text::new(s), text(size), TextColor(color), ChildOf(column)));
    };
    // The long screens (credits, settings, controls) get smaller text.
    let (body_px, item_px, row_px) = match want.screen.id.as_str() {
        "briefing" => (18.0, 24.0, 0.0),
        "credits" => (16.0, 24.0, 0.0),
        "settings" => (20.0, 22.0, 19.0),
        "controls" => (20.0, 22.0, 18.0),
        _ => (28.0, 32.0, 0.0),
    };
    for l in &want.screen.body {
        // An empty line is a gap of under half a line, so that a full card
        // (title, seven lines, items, hint) fits a 540-line screen (Q314).
        let (s, size) = if l.is_empty() {
            (" ".to_string(), if dense { body_px } else { 0.4 * body_px })
        } else {
            (l.clone(), body_px)
        };
        line(&mut commands, s, size, pal.screen_dim.color());
    }
    commands.spawn((
        Node {
            height: px(if dense || briefing { 6 } else { 24 }),
            ..default()
        },
        ChildOf(column),
    ));
    let colour = |on: bool| {
        if on {
            pal.contact.color()
        } else {
            pal.screen_dim.color()
        }
    };
    for (s, on) in item_lines(&want.screen, want.cursor) {
        line(&mut commands, s, item_px, colour(on));
    }
    let rows = setting_lines(&want.screen, want.cursor);
    if !rows.is_empty() {
        // Long lists (the key bindings) in two columns, filled down first.
        let columns = if rows.len() > 12 { 2 } else { 1 };
        let per_column = rows.len().div_ceil(columns);
        let grid = commands
            .spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: px(28),
                    margin: UiRect::top(px(6)),
                    ..default()
                },
                ChildOf(root),
            ))
            .id();
        for chunk in rows.chunks(per_column) {
            let col = commands
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: px(2),
                        ..default()
                    },
                    ChildOf(grid),
                ))
                .id();
            for (s, on) in chunk {
                commands.spawn((
                    Text::new(s.clone()),
                    text(row_px),
                    TextColor(colour(*on)),
                    ChildOf(col),
                ));
            }
        }
    }
    commands.spawn((
        Text::new(if edits_settings(&want.screen) {
            SETTINGS_HINT_TEXT
        } else if briefing {
            BRIEFING_HINT_TEXT
        } else {
            HINT_TEXT
        }),
        text(20.0),
        TextColor(pal.screen_dim.color()),
        Node {
            margin: UiRect::top(px(if dense { 8 } else { 14 })),
            ..default()
        },
        ChildOf(root),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::UiItem;

    #[test]
    fn items_mark_the_highlight_and_only_menus_get_cards() {
        let s = UiScreen {
            id: "briefing".into(),
            items: vec![
                UiItem::new("start_dive", "BEGIN"),
                UiItem::new("back", "BACK"),
            ],
            ..default()
        };
        assert_eq!(
            item_lines(&s, 1),
            [("  BEGIN".to_string(), false), ("> BACK".to_string(), true)]
        );
        assert!(has_card(&s));
        let dive = UiScreen {
            id: "dive".into(),
            ..default()
        };
        assert!(!has_card(&dive));
    }

    #[test]
    fn setting_rows_show_their_values_on_the_settings_menus_only() {
        use crate::settings::{KeyBindings, Settings};
        let settings = Settings::default().describe();
        let mut s = UiScreen {
            id: "settings".into(),
            items: vec![UiItem::new("back", "BACK")],
            settings: settings.clone(),
            ..default()
        };
        let rows = setting_lines(&s, 2);
        assert_eq!(rows.len(), settings.len());
        assert!(
            rows[1].1 && rows[1].0.starts_with("> MASTER VOLUME"),
            "{rows:?}"
        );
        assert!(rows[1].0.ends_with("+0 DB"), "{rows:?}");
        assert!(rows[0].0.ends_with("OFF"));
        assert!(rows[4].0.ends_with("100 %"), "{rows:?}");
        let mute = UiSetting {
            value: SettingValue::Number(-60.0),
            ..settings[1].clone()
        };
        assert_eq!(setting_value_text(&mute), "MUTE");
        let keys = KeyBindings::default().describe();
        assert_eq!(setting_value_text(&keys[0]), "W / UP");
        s.id = "title".into();
        assert!(setting_lines(&s, 0).is_empty());
        assert!(has_card(&UiScreen {
            id: "paused".into(),
            ..default()
        }));
    }
}

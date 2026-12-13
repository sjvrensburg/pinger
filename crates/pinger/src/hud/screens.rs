//! The menu screens (P6-01): the title, the briefing, the extraction and
//! the debrief, drawn from the [`ScreenModel`] and nothing else (ADR 0008
//! R3). A black CRT card like the loading screen: the headline in scope
//! green, the body dimmer, the items with the [`MenuCursor`]'s highlighted,
//! and a key hint at the bottom. VT323 throughout.
//!
//! The dive draws no card: its screen is the scope and the HUD, and its
//! death sequence plays on the CRT composite ([`crate::crt::death`]).

use bevy::prelude::*;
use bevy::text::FontSize;
use pinger_agent_protocol::UiScreen;

use super::HUD_FONT;
use crate::palette;
use crate::perception::{MenuCursor, ScreenModel};

/// The key hint under the items.
pub const HINT_TEXT: &str = "UP/DOWN CHOOSE    ENTER SELECT    ESC BACK";

/// Screen ids that get a card.
const CARD_SCREENS: [&str; 4] = ["title", "briefing", "extraction", "debrief"];

/// Draws the menu screens. Part of
/// [`PingerPresentationPlugin`](crate::PingerPresentationPlugin); needs
/// `bevy_ui`.
pub struct MenuScreenPlugin;

impl Plugin for MenuScreenPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<bevy::ui::UiPlugin>() {
            return;
        }
        app.add_systems(
            Update,
            draw_menu.after(crate::perception::screen::refresh_screen_model),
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

/// `Update`: (re)build the card when the model or the highlight changes.
fn draw_menu(
    mut commands: Commands,
    assets: Res<AssetServer>,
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
    let font: Handle<Font> = assets.load(HUD_FONT);
    let text = |size: f32| TextFont {
        font: font.clone().into(),
        font_size: FontSize::Px(size),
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
                row_gap: px(10),
                ..default()
            },
            BackgroundColor(Color::BLACK),
            // Under the loading screen (100), which covers a briefing whose
            // sector is still being generated.
            GlobalZIndex(90),
        ))
        .id();
    let line = |commands: &mut Commands, s: String, size: f32, color: Color| {
        commands.spawn((Text::new(s), text(size), TextColor(color), ChildOf(root)));
    };
    commands.spawn((
        Text::new(want.screen.title.clone()),
        text(if want.screen.id == "title" {
            96.0
        } else {
            52.0
        }),
        TextColor(palette::PHOSPHOR),
        TextShadow {
            offset: Vec2::ZERO,
            color: palette::PHOSPHOR_DIM.with_alpha(0.8),
        },
        Node {
            margin: UiRect::bottom(px(18)),
            ..default()
        },
        ChildOf(root),
    ));
    for l in &want.screen.body {
        // An empty line still takes its height.
        let s = if l.is_empty() {
            " ".to_string()
        } else {
            l.clone()
        };
        line(&mut commands, s, 28.0, palette::PHOSPHOR_DIM);
    }
    commands.spawn((
        Node {
            height: px(24),
            ..default()
        },
        ChildOf(root),
    ));
    for (s, on) in item_lines(&want.screen, want.cursor) {
        let color = if on {
            palette::PHOSPHOR
        } else {
            palette::PHOSPHOR_DIM
        };
        line(&mut commands, s, 32.0, color);
    }
    commands.spawn((
        Text::new(HINT_TEXT),
        text(20.0),
        TextColor(palette::PHOSPHOR_DIM),
        Node {
            margin: UiRect::top(px(36)),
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
}

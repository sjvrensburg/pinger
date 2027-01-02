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
//! The briefing and the pause menu have two columns: the text and the items on
//! the left, the map of the sector on the right ([`super::briefing_map`],
//! Q324, Q357). Their sizes follow the screen's height, so they look the same at every size.
//!
//! With the touch controls on show (Q332) the card is another one: buttons and
//! rows large enough for a finger, laid out for a phone or a tablet. On both
//! cards every row is a [`MenuRow`] that a tap or a click chooses.
//!
//! The dive draws no card: its screen is the scope and the HUD, and its
//! death sequence plays on the CRT composite ([`crate::crt::death`]).

use bevy::prelude::*;
use bevy::text::FontSize;
use pinger_agent_protocol::{SettingRange, SettingValue, UiScreen, UiSetting};

use super::HUD_FONT;
use super::briefing_map::{MapPanel, MapView, draw_map};
use crate::console::layout::GLYPH_EM;
use crate::palette;
use crate::perception::screen::edits_settings;
use crate::perception::{MenuCursor, ScreenModel};
use crate::settings::bindings::key_label;
use crate::touch::{Form, TouchControls};

/// The key hint under the items.
pub const HINT_TEXT: &str = "UP/DOWN CHOOSE    ENTER SELECT    ESC BACK";

/// The key hint on the settings and controls menus.
pub const SETTINGS_HINT_TEXT: &str =
    "UP/DOWN CHOOSE    LEFT/RIGHT CHANGE    ENTER SELECT    ESC BACK";

/// The key hint beside the map.
pub const MAP_HINT_TEXT: &str =
    "UP/DOWN CHOOSE    LEFT/RIGHT TURN THE MAP    ENTER SELECT    ESC BACK";

/// Screen ids that get a card.
const CARD_SCREENS: [&str; 9] = [
    "title",
    "briefing",
    "extraction",
    "debrief",
    "paused",
    "settings",
    "controls",
    "credits",
    "recorder",
];

/// The smallest screen the menus are laid out for at full size.
const DESIGN_SIZE: Vec2 = Vec2::new(960.0, 540.0);

/// The hint on the settings, for fingers.
pub const TOUCH_SETTINGS_HINT_TEXT: &str = "TAP THE LEFT OR RIGHT HALF OF A ROW TO CHANGE IT";

/// The hint with the map, for fingers.
pub const TOUCH_MAP_HINT_TEXT: &str = "DRAG THE MAP TO TURN IT";

/// The controls menu for fingers: what is on the glass, in place of the keys.
pub const TOUCH_HELP: [&str; 7] = [
    "STICK: POINT WHERE TO GO ON THE SCOPE. FURTHER IS FASTER.",
    "PING: SHORT, ALL ROUND. SWEEP: LONG, STRAIGHT AHEAD.",
    "RISE, SINK: CHANGE DEPTH. HOLD: STAY AT THIS DEPTH.",
    "QUIET: SILENT RUNNING. RANGE: THE SCOPE'S TWO SCALES.",
    "ARM: TAKE A RECORDER IN REACH, THEN KEEP STILL.",
    "MORE: AIR, DECOY, BALLAST, SCRUBBER, THRUSTERS.",
    "TAP AN INSTRUMENT TO SEE IT LARGE, AND AGAIN TO GO BACK.",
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

/// A row of the card that a click or a tap chooses (`input::touch`): its
/// place in the [`MenuCursor`]'s count, the items and then the settings.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuRow(pub usize);

/// What the drawn card shows (redrawn only when it changes).
#[derive(Debug, Clone, PartialEq, Default)]
struct Drawn {
    screen: UiScreen,
    cursor: usize,
    touch: bool,
    size: UVec2,
}

/// Whether the card of screen `id` shows the map of the sector.
fn shows_map(id: &str) -> bool {
    matches!(id, "briefing" | "paused")
}

/// The map's panel in the layout `node`. Over a held dive it gets a frame: the
/// scope shows through the card and ends there.
fn map_panel(id: &str, node: Node, pal: &palette::Palette) -> impl Bundle {
    let frame = if id == "paused" { px(1) } else { px(0) };
    (
        MapPanel,
        Node {
            border: UiRect::all(frame),
            ..node
        },
        BorderColor::all(pal.screen_dim.color().with_alpha(0.5)),
    )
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

/// `Update`: (re)build the card when the model, the highlight or the screen
/// changes.
#[allow(clippy::too_many_arguments)]
fn draw_menu(
    mut commands: Commands,
    assets: Res<AssetServer>,
    tuned_palette: Option<Res<crate::tuning::Tuned<palette::Palette>>>,
    model: Res<ScreenModel>,
    cursor: Res<MenuCursor>,
    controls: Option<Res<TouchControls>>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    cards: Query<Entity, With<MenuCard>>,
    mut drawn: Local<Option<Drawn>>,
) {
    let screen = &model.0;
    let touch = controls.is_some_and(|c| c.on);
    let size = ui_cameras
        .iter()
        .find_map(Camera::logical_target_size)
        .unwrap_or(DESIGN_SIZE);
    let want = has_card(screen).then(|| Drawn {
        screen: screen.clone(),
        // A finger goes to its row: there is no highlight to move.
        cursor: if touch { 0 } else { cursor.index_on(screen) },
        touch,
        size: size.round().as_uvec2(),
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
    if touch {
        touch_card(&mut commands, &want.screen, size, &font, &pal);
    } else {
        key_card(&mut commands, &want, size, &font, &pal);
    }
}

/// The card's root: a column in the middle of the screen.
fn card_root(
    commands: &mut Commands,
    screen: &UiScreen,
    gap: f32,
    pal: &palette::Palette,
) -> Entity {
    commands
        .spawn((
            Name::new(format!("menu card {}", screen.id)),
            MenuCard,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: px(gap),
                ..default()
            },
            // Over a held dive the scope shows through.
            BackgroundColor(if screen.id == "paused" {
                pal.screen_face.color().with_alpha(0.85)
            } else {
                pal.screen_face.color()
            }),
            // Under the loading screen (100), which covers a briefing whose
            // sector is still being generated.
            GlobalZIndex(90),
        ))
        .id()
}

/// The card for keys and mouse: the highlighted row is marked, a hint names
/// the keys. Its sizes are those of [`DESIGN_SIZE`] or larger; on a smaller
/// screen everything shrinks with it.
fn key_card(
    commands: &mut Commands,
    want: &Drawn,
    size: Vec2,
    font: &Handle<Font>,
    pal: &palette::Palette,
) {
    let k = (size / DESIGN_SIZE).min_element().min(1.0);
    // The long screens are packed tighter, to fit a 540-line screen.
    let dense = matches!(
        want.screen.id.as_str(),
        "settings" | "controls" | "credits" | "recorder"
    );
    // With the map the sizes are those of a 540-line screen, and grow with it.
    let with_map = shows_map(&want.screen.id);
    let text = |size: f32| TextFont {
        font: font.clone().into(),
        font_size: if with_map {
            FontSize::Vh(size / 5.4)
        } else {
            FontSize::Px(size * k)
        },
        ..default()
    };
    let gap = if dense || with_map { 3.0 } else { 10.0 };
    let root = card_root(commands, &want.screen, gap * k, pal);
    commands.spawn((
        Text::new(want.screen.title.clone()),
        text(if want.screen.id == "title" {
            96.0
        } else if dense || with_map {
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
            margin: UiRect::bottom(px(k * if dense || with_map { 6.0 } else { 18.0 })),
            ..default()
        },
        ChildOf(root),
    ));
    let column = if with_map {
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
        let node = Node {
            width: percent(59),
            height: percent(100),
            ..default()
        };
        commands.spawn((map_panel(&want.screen.id, node, pal), ChildOf(row)));
        column
    } else {
        root
    };
    let line = |commands: &mut Commands, s: String, size: f32, color: Color| {
        commands
            .spawn((Text::new(s), text(size), TextColor(color), ChildOf(column)))
            .id()
    };
    // The long screens (credits, settings, controls) get smaller text.
    let (body_px, item_px, row_px) = match want.screen.id.as_str() {
        "briefing" | "paused" => (18.0, 24.0, 0.0),
        "credits" => (16.0, 24.0, 0.0),
        "recorder" => (24.0, 28.0, 0.0),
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
        line(commands, s, size, pal.screen_dim.color());
    }
    commands.spawn((
        Node {
            height: px(k * if dense || with_map { 6.0 } else { 24.0 }),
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
    for (i, (s, on)) in item_lines(&want.screen, want.cursor)
        .into_iter()
        .enumerate()
    {
        let row = line(commands, s, item_px, colour(on));
        commands.entity(row).insert(MenuRow(i));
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
                    column_gap: px(28.0 * k),
                    margin: UiRect::top(px(6)),
                    ..default()
                },
                ChildOf(root),
            ))
            .id();
        let mut index = want.screen.items.len();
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
                    MenuRow(index),
                    ChildOf(col),
                ));
                index += 1;
            }
        }
    }
    commands.spawn((
        Text::new(if edits_settings(&want.screen) {
            SETTINGS_HINT_TEXT
        } else if with_map {
            MAP_HINT_TEXT
        } else {
            HINT_TEXT
        }),
        text(20.0),
        TextColor(pal.screen_dim.color()),
        Node {
            margin: UiRect::top(px(k * if dense { 8.0 } else { 14.0 })),
            ..default()
        },
        ChildOf(root),
    ));
}

/// The height of `lines` in text of `px`, wrapped at `width`, with the gaps
/// of a card's column.
fn lines_height(lines: &[String], width: f32, px: f32) -> f32 {
    // Wrapped at words a row is seldom full: count a tenth less.
    let columns = (0.9 * width / (GLYPH_EM * px)).floor().max(1.0);
    let rows: f32 = lines
        .iter()
        .map(|l| (l.chars().count() as f32 / columns).ceil().max(0.4))
        .sum();
    1.2 * px * rows + 4.0 * lines.len() as f32
}

/// The largest text size from `most` down to `least` at which `lines` fit
/// `room`.
fn fitting_px(lines: &[String], room: Vec2, most: f32, least: f32) -> f32 {
    let mut px = most;
    while px > least && lines_height(lines, room.x, px) > room.y {
        px -= 0.5;
    }
    px
}

/// The room a card with one row of buttons has for its text between them and
/// a title of `title_px`, in units of `k`.
fn text_room(size: Vec2, k: f32, title_px: f32) -> Vec2 {
    let button = (44.0 * k).max(44.0);
    let taken = (1.2 * title_px + 17.0) * k + button;
    Vec2::new(0.94 * size.x, size.y - taken) / k
}

/// The scale of [`touch_card`]'s texts and buttons.
fn card_scale(size: Vec2) -> f32 {
    match Form::of(size) {
        Form::Tablet => (size / Vec2::new(700.0, 400.0)).min_element().min(1.7),
        phone => phone.scale(size),
    }
}

/// The card for fingers (Q332): the items as buttons, the settings as rows
/// with their value between `<` and `>`, everything as large as the screen
/// allows. On a phone held upright the map stands over the text.
fn touch_card(
    commands: &mut Commands,
    screen: &UiScreen,
    size: Vec2,
    font: &Handle<Font>,
    pal: &palette::Palette,
) {
    let form = Form::of(size);
    let tall = form == Form::PhoneTall;
    let k = card_scale(size);
    let id = screen.id.as_str();
    let text = |s: String, px: f32, colour: Color| {
        (
            Text::new(s),
            TextFont {
                font: font.clone().into(),
                font_size: FontSize::Px((px * k).round()),
                ..default()
            },
            TextColor(colour),
        )
    };
    let root = card_root(commands, screen, 6.0 * k, pal);
    let (title_px, body_px) = match id {
        "title" => (64.0, 18.0),
        // Beside the map the text gets what the title and buttons leave.
        "briefing" if !tall => {
            let room = Vec2::new(0.46 * size.x, size.y - 105.0 * k) / k;
            (28.0, fitting_px(&screen.body, room, 14.0, 11.0))
        }
        "briefing" => (28.0, 14.0),
        "paused" => (28.0, 17.0),
        "credits" => {
            let room = text_room(size, k, 28.0);
            (28.0, fitting_px(&screen.body, room, 14.0, 9.0))
        }
        "recorder" => {
            let room = text_room(size, k, 28.0);
            (28.0, fitting_px(&screen.body, room, 17.0, 11.0))
        }
        "settings" | "controls" => (28.0, 17.0),
        _ => (40.0, 19.0),
    };
    commands.spawn((
        text(screen.title.clone(), title_px, pal.screen.color()),
        TextShadow {
            offset: Vec2::ZERO,
            color: pal.screen_dim.color().with_alpha(0.8),
        },
        ChildOf(root),
    ));
    // The body, and the map beside it or over it.
    let column = if shows_map(id) {
        let area = commands
            .spawn((
                Node {
                    width: percent(96),
                    // What the title and the buttons leave.
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    min_height: px(0),
                    flex_direction: if tall {
                        FlexDirection::Column
                    } else {
                        FlexDirection::Row
                    },
                    column_gap: px(8.0 * k),
                    row_gap: px(6.0 * k),
                    align_items: AlignItems::Stretch,
                    ..default()
                },
                ChildOf(root),
            ))
            .id();
        let node = Node {
            flex_grow: 1.0,
            flex_basis: percent(if tall { 40 } else { 50 }),
            ..default()
        };
        let map = map_panel(id, node, pal);
        let words = Node {
            flex_basis: percent(if tall { 0 } else { 48 }),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            row_gap: px(4.0 * k),
            ..default()
        };
        if tall {
            commands.spawn((map, ChildOf(area)));
            commands.spawn((words, ChildOf(area))).id()
        } else {
            let words = commands.spawn((words, ChildOf(area))).id();
            commands.spawn((map, ChildOf(area)));
            words
        }
    } else {
        commands
            .spawn((
                Node {
                    max_width: percent(94),
                    flex_direction: FlexDirection::Column,
                    align_items: if id == "recorder" {
                        AlignItems::Start
                    } else {
                        AlignItems::Center
                    },
                    row_gap: px(3.0 * k),
                    ..default()
                },
                ChildOf(root),
            ))
            .id()
    };
    let controls = id == "controls";
    let body: Vec<String> = if controls {
        TOUCH_HELP.iter().map(|s| (*s).to_owned()).collect()
    } else {
        screen.body.clone()
    };
    for l in body {
        let (s, px) = if l.is_empty() {
            (" ".to_owned(), 0.4 * body_px)
        } else {
            (l, body_px)
        };
        commands.spawn((text(s, px, pal.screen_dim.color()), ChildOf(column)));
    }
    // The settings, two columns on a phone's low screen.
    if edits_settings(screen) && !controls {
        let grid = commands
            .spawn((
                Node {
                    width: percent(94),
                    flex_wrap: FlexWrap::Wrap,
                    justify_content: JustifyContent::Center,
                    column_gap: px(8.0 * k),
                    row_gap: px(5.0 * k),
                    ..default()
                },
                ChildOf(root),
            ))
            .id();
        for (i, s) in screen.settings.iter().enumerate() {
            let value = setting_value_text(s);
            let value = match s.range {
                SettingRange::Number { .. } => format!("<  {value}  >"),
                _ => value,
            };
            let row = commands
                .spawn((
                    MenuRow(screen.items.len() + i),
                    Node {
                        width: percent(if tall { 100 } else { 48 }),
                        min_height: px((40.0 * k).max(40.0)),
                        padding: UiRect::horizontal(px(8.0 * k)),
                        border: UiRect::all(px(1)),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BorderColor::all(pal.screen_dim.color().with_alpha(0.5)),
                    ChildOf(grid),
                ))
                .id();
            commands.spawn((
                text(s.label.to_owned(), 17.0, pal.screen_dim.color()),
                ChildOf(row),
            ));
            commands.spawn((text(value, 17.0, pal.screen.color()), ChildOf(row)));
        }
    }
    let buttons = commands
        .spawn((
            Node {
                width: percent(96),
                flex_shrink: 0.0,
                margin: UiRect::top(px(4.0 * k)),
                flex_wrap: FlexWrap::Wrap,
                justify_content: JustifyContent::Center,
                column_gap: px(8.0 * k),
                row_gap: px(8.0 * k),
                ..default()
            },
            ChildOf(root),
        ))
        .id();
    // There are no keys to restore on the glass.
    let items = if controls { 1 } else { screen.items.len() };
    for (i, item) in screen.items.iter().take(items).enumerate() {
        let button = commands
            .spawn((
                MenuRow(i),
                Node {
                    min_height: px((44.0 * k).max(44.0)),
                    min_width: px(110.0 * k),
                    padding: UiRect::horizontal(px(14.0 * k)),
                    border: UiRect::all(px(1.5)),
                    border_radius: BorderRadius::all(px(4)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BorderColor::all(pal.screen_dim.color()),
                BackgroundColor(pal.screen_face.color()),
                ChildOf(buttons),
            ))
            .id();
        commands.spawn((
            text(item.label.clone(), 22.0, pal.screen.color()),
            ChildOf(button),
        ));
    }
    // On a phone's side the map's hint stands beside the buttons.
    let (hint, parent) = match id {
        _ if shows_map(id) && form == Form::PhoneWide => (Some(TOUCH_MAP_HINT_TEXT), buttons),
        _ if shows_map(id) => (Some(TOUCH_MAP_HINT_TEXT), root),
        "settings" => (Some(TOUCH_SETTINGS_HINT_TEXT), root),
        _ => (None, root),
    };
    if let Some(hint) = hint {
        commands.spawn((
            text(hint.to_owned(), 14.0, pal.screen_dim.color()),
            Node {
                margin: UiRect::bottom(px(4.0 * k)),
                align_self: AlignSelf::Center,
                ..default()
            },
            ChildOf(parent),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::UiItem;

    /// Q332: on a phone on its side the credits pushed BACK off the screen.
    #[test]
    fn the_long_texts_leave_room_for_their_buttons_on_every_screen() {
        let text = crate::flow::GameText::default();
        for (w, h, form) in crate::touch::layout::tests::SCREENS {
            let size = Vec2::new(w, h);
            let k = card_scale(size);
            let room = text_room(size, k, 28.0);
            for (what, lines, most, least) in [
                ("credits", &text.credits.lines, 14.0, 9.0),
                ("recorder", &text.debrief.ending_lines, 17.0, 11.0),
            ] {
                let px = fitting_px(lines, room, most, least);
                let height = lines_height(lines, room.x, px);
                assert!(
                    height <= room.y,
                    "{what} on {size} ({form:?}): {height} of {} at {px}",
                    room.y
                );
            }
        }
    }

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
        // Q332: the Tern's last recorder had no card, so its words never showed.
        assert!(has_card(&UiScreen {
            id: "recorder".into(),
            ..default()
        }));
        let dive = UiScreen {
            id: "dive".into(),
            ..default()
        };
        assert!(!has_card(&dive));
    }

    #[test]
    fn the_briefing_shrinks_to_what_a_low_phone_leaves() {
        let lines = vec!["X".repeat(90); 8];
        let px = |w: f32, h: f32| fitting_px(&lines, Vec2::new(w, h), 14.0, 11.0);
        assert_eq!(px(600.0, 400.0), 14.0);
        let low = px(310.0, 215.0);
        assert!((11.0..14.0).contains(&low), "{low}");
        assert_eq!(px(100.0, 50.0), 11.0, "never smaller");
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
        let rows = setting_lines(&s, 3);
        assert_eq!(rows.len(), settings.len());
        assert!(
            rows[2].1 && rows[2].0.starts_with("> MASTER VOLUME"),
            "{rows:?}"
        );
        assert!(rows[2].0.ends_with("+0 DB"), "{rows:?}");
        assert!(rows[0].0.ends_with("OFF"));
        assert!(rows[6].0.ends_with("100 %"), "{rows:?}");
        let mute = UiSetting {
            value: SettingValue::Number(-60.0),
            ..settings[2].clone()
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

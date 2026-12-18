//! The console's readouts as plain data ([`Draw`]): boxes (lamps, bars,
//! frames) and texts at rects computed by pure functions
//! ([`super::readouts`]), drawn each frame by a pool of `bevy_ui` nodes
//! ([`apply_draws`]). The geometry is tested without rendering; the pool
//! only copies it onto nodes, touching a node only when it changed.

use bevy::prelude::*;
use bevy::text::{FontSize, LineHeight};

use super::layout::GLYPH_EM;
use crate::state::AppState;

/// How a text sits in its rect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// From the left edge.
    Left,
    /// Centred.
    Centre,
    /// Against the right edge.
    Right,
}

/// One thing to draw, in target pixels (logical, `y` down).
#[derive(Debug, Clone, PartialEq)]
pub enum Draw {
    /// A filled box: a lamp (round), a bar, a frame.
    Box {
        /// Where.
        rect: Rect,
        /// Fill.
        fill: Color,
        /// Border width and colour.
        border: Option<(f32, Color)>,
        /// Round (a lamp) rather than square.
        round: bool,
    },
    /// A line of text (or several, wrapped at the rect's width).
    Text {
        /// Where: the text is clipped to it.
        rect: Rect,
        /// What.
        text: String,
        /// Font size, pixels.
        px: f32,
        /// Colour.
        color: Color,
        /// Placement in the rect.
        align: Align,
        /// Wrap at the rect's width (else one line, clipped).
        wrap: bool,
    },
}

impl Draw {
    /// A one-line text.
    pub fn text(rect: Rect, text: impl Into<String>, px: f32, color: Color, align: Align) -> Self {
        Draw::Text {
            rect,
            text: text.into(),
            px,
            color,
            align,
            wrap: false,
        }
    }

    /// A plain box.
    pub fn fill(rect: Rect, fill: Color) -> Self {
        Draw::Box {
            rect,
            fill,
            border: None,
            round: false,
        }
    }

    /// Its rect.
    pub fn rect(&self) -> Rect {
        match self {
            Draw::Box { rect, .. } | Draw::Text { rect, .. } => *rect,
        }
    }
}

/// A pooled box node.
#[derive(Component, Debug, Clone, Copy)]
pub struct PoolBox(pub usize);

/// A pooled text node.
#[derive(Component, Debug, Clone, Copy)]
pub struct PoolText(pub usize);

/// This frame's draws, filled by the readout systems, drawn by
/// [`apply_draws`].
#[derive(Resource, Debug, Default)]
pub struct Draws(pub Vec<Draw>);

/// The console's text font.
#[derive(Resource, Debug, Clone)]
pub struct ConsoleFont(pub Handle<Font>);

fn px(v: f32) -> Val {
    Val::Px(v)
}

/// `PostUpdate` (in a dive, before UI layout): copy [`Draws`] onto the
/// pools, growing them as needed (a new node shows from the next frame)
/// and hiding what is left over.
#[allow(clippy::type_complexity)]
pub fn apply_draws(
    mut commands: Commands,
    mut draws: ResMut<Draws>,
    font: Res<ConsoleFont>,
    mut boxes: Query<
        (&PoolBox, &mut Node, &mut BackgroundColor, &mut BorderColor),
        Without<PoolText>,
    >,
    mut texts: Query<
        (
            &PoolText,
            &mut Node,
            &mut Text,
            &mut TextFont,
            &mut TextColor,
            &mut TextLayout,
            &mut LineHeight,
        ),
        Without<PoolBox>,
    >,
) {
    let list = std::mem::take(&mut draws.0);
    let (mut want_boxes, mut want_texts) = (Vec::new(), Vec::new());
    for d in &list {
        match d {
            Draw::Box { .. } => want_boxes.push(d),
            Draw::Text { .. } => want_texts.push(d),
        }
    }
    let mut seen_boxes = 0;
    for (slot, mut node, mut bg, mut bc) in &mut boxes {
        seen_boxes = seen_boxes.max(slot.0 + 1);
        let Some(Draw::Box {
            rect,
            fill,
            border,
            round,
        }) = want_boxes.get(slot.0)
        else {
            if node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        };
        let (bw, bcol) = border.unwrap_or((0.0, Color::NONE));
        let radius = if *round {
            BorderRadius::MAX
        } else {
            BorderRadius::all(px(1.0))
        };
        let want = Node {
            display: Display::Flex,
            position_type: PositionType::Absolute,
            left: px(rect.min.x),
            top: px(rect.min.y),
            width: px(rect.width()),
            height: px(rect.height()),
            border: UiRect::all(px(bw)),
            border_radius: radius,
            ..default()
        };
        if *node != want {
            *node = want;
        }
        if bg.0 != *fill {
            bg.0 = *fill;
        }
        let b = BorderColor::all(bcol);
        if *bc != b {
            *bc = b;
        }
    }
    for i in seen_boxes..want_boxes.len() {
        commands.spawn((
            Name::new("console box"),
            PoolBox(i),
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
            GlobalZIndex(5),
            DespawnOnExit(AppState::Dive),
        ));
    }
    let mut seen_texts = 0;
    for (slot, mut node, mut text, mut tf, mut tc, mut layout, mut lh) in &mut texts {
        seen_texts = seen_texts.max(slot.0 + 1);
        let Some(Draw::Text {
            rect,
            text: s,
            px: size,
            color,
            align,
            wrap,
        }) = want_texts.get(slot.0)
        else {
            if node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        };
        // One line is placed by hand (the font is monospace): `bevy_text`
        // justifies inside its own text box, not the node's.
        let (x0, x1) = if *wrap {
            (rect.min.x, rect.max.x)
        } else {
            let w = (s.chars().count() as f32 * GLYPH_EM * size).min(rect.width());
            let x = match align {
                Align::Left => rect.min.x,
                Align::Centre => rect.center().x - 0.5 * w,
                Align::Right => rect.max.x - w,
            }
            .round();
            (x, x + w.ceil() + 1.0)
        };
        let want = Node {
            display: Display::Flex,
            position_type: PositionType::Absolute,
            left: px(x0),
            top: px(rect.min.y),
            width: px(x1 - x0),
            height: px(rect.height()),
            overflow: Overflow::clip(),
            ..default()
        };
        if *node != want {
            *node = want;
        }
        if text.0 != *s {
            text.0.clone_from(s);
        }
        let fs = FontSize::Px(*size);
        if tf.font_size != fs {
            tf.font_size = fs;
        }
        if tc.0 != *color {
            tc.0 = *color;
        }
        let want_layout = TextLayout::new(
            Justify::Left,
            if *wrap {
                LineBreak::WordBoundary
            } else {
                LineBreak::NoWrap
            },
        );
        if layout.justify != want_layout.justify || layout.linebreak != want_layout.linebreak {
            *layout = want_layout;
        }
        let want_lh = LineHeight::Px((size * 1.05).round());
        if *lh != want_lh {
            *lh = want_lh;
        }
    }
    for i in seen_texts..want_texts.len() {
        commands.spawn((
            Name::new("console text"),
            PoolText(i),
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                ..default()
            },
            Text::default(),
            TextFont {
                font: font.0.clone().into(),
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(Color::NONE),
            TextLayout::no_wrap(),
            LineHeight::Px(12.0),
            GlobalZIndex(6),
            DespawnOnExit(AppState::Dive),
        ));
    }
    draws.0 = list;
    draws.0.clear();
}

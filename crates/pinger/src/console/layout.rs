//! Where everything on the cockpit console sits (Q270): pure geometry,
//! tested without rendering.
//!
//! [`ConsoleLayout::new`] takes the target's size (logical pixels in game)
//! and the [`ConsoleView`] and returns the rect of every panel, title plate,
//! screen and readout area, the annunciator strip and the focus view's
//! tiles. Every renderer draws into the rect it is given; nothing else
//! decides where an instrument goes.
//!
//! # The console view (what a dive opens on)
//! ```text
//! +-----------------------------------------------------------------+
//! | annunciator: RECORD n/3, the arm / dock prompt | warning lamps  |
//! +------------------------------+----------------------------------+
//! | COMMS - COMMAND SHIP         | TRIM / CO2 / LIFE SUPPORT        |
//! | [portrait] [lamps, calls]    | [trim, pumps, gauges, switches]  |
//! +------------------+-----------+-----------+----------------------+
//! | BTR DISPLAY      | SONAR                 | FATHOMETER           |
//! | [waterfall]      | [scope]  [readouts]   | [strip] [readouts]   |
//! +------------------+-----------------------+----------------------+
//! ```
//!
//! # A focus view
//! The focused instrument fills the left [`FOCUS_SHARE`] of the width,
//! laid out for that size, not stretched: the scope square at the left
//! with its readouts and a key filling the rest; the BTR's record and the
//! fathometer's strip (at most [`FATHOMETER_ASPECT`]`.2` wide for its
//! height) with a [`KEY_COLS`] key beside them; larger text, axis
//! lettering as large as the readouts, finer ticks. The other four and a
//! CONSOLE tile are live tiles in a column on the right; each instrument
//! fills its tile in a simplified form ([`Slot::tile`]: the scope, the
//! portrait or the strip with a few readouts beside it, the record or the
//! six gauges across the tile). The annunciator stays where it is, so the
//! cargo line and every warning are visible in every view.
//!
//! # Plots and gutters
//! The BTR's and the fathometer's screens keep gutters for their axes
//! ([`btr_gutters`], [`fathometer_gutters`]); the record or strip itself
//! is drawn in [`Slot::plot`], the labels and ticks around it
//! (`console::axes`).
//!
//! # Clicks ([`ConsoleLayout::hit`])
//! On the console, a click on an instrument's panel focuses it. In a focus
//! view, a click on a tile switches to it, and a click on the focused
//! instrument's title plate or the CONSOLE tile goes back to the console.
//!
//! # Touch screens ([`ConsoleLayout::of`], Q332)
//! A tablet shows this console over a strip of controls
//! ([`crate::touch`]); a phone has an arrangement of its own
//! (`console::phone`).
//!
//! # Sizes
//! Everything scales with the target's height (the font with a floor of
//! [`MIN_FONT_PX`]); widths follow the aspect ratio, so 16:9, 16:10 and
//! 21:9 all fit without overlaps. No text is smaller than
//! [`text_floor_px`] (14 px at 1080p, 11 px at 720p; tested for every
//! drawn text). Rects never overlap and never leave the target (tested).
//! Below [`MIN_SIZE`] the margins shrink and text is clipped to its rect,
//! never drawn over another.

use bevy::math::{Rect, Vec2};
use pinger_agent_protocol::ConsoleView;

use crate::touch::{Form, TouchLayout};

/// Share of the body's width the focused instrument takes in a focus view.
pub const FOCUS_SHARE: f32 = 0.80;
/// Panel text height as a share of the target's height.
pub const FONT_SHARE: f32 = 0.0195;
/// The smallest panel text, pixels (VT323 stays legible at 1280 × 720).
pub const MIN_FONT_PX: f32 = 13.0;
/// The smallest text on a tile, pixels.
pub const MIN_TILE_FONT_PX: f32 = 11.0;
/// Below this target size the layout degrades (thin margins, clipped text).
pub const MIN_SIZE: Vec2 = Vec2::new(960.0, 540.0);
/// Advance of one VT323 glyph as a share of the font size.
pub const GLYPH_EM: f32 = 0.4;
/// Share of the body's height the top row (comms, systems) takes.
pub const TOP_SHARE: f32 = 0.30;
/// Share of the body's width the comms panel takes in the top row.
pub const COMMS_SHARE: f32 = 0.42;
/// The BTR display's width on the console, shares of the bottom row: at
/// least, and at most (the rest goes to the fathometer).
pub const BTR_SHARE: (f32, f32) = (0.2, 0.28);
/// Columns of the sonar's readouts beside the scope.
pub const SONAR_ASIDE_COLS: f32 = 18.0;
/// Columns of the fathometer's readouts beside the strip.
pub const FATHOMETER_ASIDE_COLS: f32 = 14.0;
/// Columns of the key beside a focused BTR or fathometer.
pub const KEY_COLS: f32 = 20.0;
/// Columns the comms panel keeps beside the portrait for the calls.
pub const COMMS_ASIDE_COLS: f32 = 26.0;
/// The portrait's aspect (width / height).
pub const PORTRAIT_ASPECT: f32 = 4.0 / 3.0;
/// The fathometer's screen on the console, width / height (with its
/// axes); the narrowest it is squeezed to when the row runs short; and
/// the widest it grows to in a focus view.
pub const FATHOMETER_ASPECT: (f32, f32, f32) = (0.62, 0.42, 1.15);
/// What the sonar's panel leaves free above and below it on a desktop's
/// console, share of the height: it stands back between the two sides
/// (Q336, `console::wrap`).
pub const RECESS_SHARE: f32 = 0.033;
/// Axis lettering as a share of the panel's text height.
pub const LABEL_SHARE: f32 = 0.85;

/// The smallest text drawn anywhere on the console for a target `h`
/// pixels high: 14 px at 1080 lines, 11 px at 720 and below.
pub fn text_floor_px(h: f32) -> f32 {
    (0.013 * h).round().max(11.0)
}

/// One instrument of the console.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Instrument {
    /// COMMS - COMMAND SHIP: Moss's slow-scan picture and calls.
    Comms,
    /// TRIM / CO2 / LIFE SUPPORT.
    Systems,
    /// The passive bearing-time record.
    Btr,
    /// The sonar scope and its readouts.
    Sonar,
    /// The fathometer strip and its readouts.
    Fathometer,
}

impl Instrument {
    /// Every instrument, in console order (top row, then bottom row).
    pub const ALL: [Instrument; 5] = [
        Instrument::Comms,
        Instrument::Systems,
        Instrument::Btr,
        Instrument::Sonar,
        Instrument::Fathometer,
    ];

    /// The view that focuses it.
    pub fn view(self) -> ConsoleView {
        match self {
            Instrument::Comms => ConsoleView::Comms,
            Instrument::Systems => ConsoleView::Systems,
            Instrument::Btr => ConsoleView::Btr,
            Instrument::Sonar => ConsoleView::Sonar,
            Instrument::Fathometer => ConsoleView::Fathometer,
        }
    }

    /// The instrument `view` focuses (`None` for the whole console).
    pub fn of(view: ConsoleView) -> Option<Self> {
        Self::ALL.into_iter().find(|i| i.view() == view)
    }

    /// The engraved title.
    pub fn title(self) -> &'static str {
        match self {
            Instrument::Comms => "COMMS - COMMAND SHIP",
            Instrument::Systems => "TRIM / CO2 / LIFE SUPPORT",
            Instrument::Btr => "BTR DISPLAY",
            Instrument::Sonar => "SONAR",
            Instrument::Fathometer => "FATHOMETER",
        }
    }

    /// The short title of its tile.
    pub fn tile_title(self) -> &'static str {
        match self {
            Instrument::Comms => "COMMS",
            Instrument::Systems => "LIFE SUPPORT",
            Instrument::Btr => "BTR",
            Instrument::Sonar => "SONAR",
            Instrument::Fathometer => "FATHOMETER",
        }
    }

    pub(super) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|i| *i == self)
            .expect("every instrument is in ALL")
    }
}

/// Where one instrument is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    /// Which instrument.
    pub instrument: Instrument,
    /// The raised panel it sits on.
    pub panel: Rect,
    /// Its engraved title plate.
    pub title: Rect,
    /// The glass it draws on: the scope, the waterfall, the strip, the
    /// portrait, the systems display.
    pub screen: Rect,
    /// Where the instrument's own picture goes inside `screen`: the BTR's
    /// record and the fathometer's strip leave gutters for their axes
    /// ([`btr_gutters`], [`fathometer_gutters`]); the rest fill `screen`.
    pub plot: Rect,
    /// A second area beside the screen for readouts, lamps, the call text
    /// or a key (`None` for the systems display and a BTR on the console).
    pub aside: Option<Rect>,
    /// Text height on this panel, pixels.
    pub font_px: f32,
    /// Axis lettering and small labels, pixels (never under the floor).
    pub label_px: f32,
    /// The smallest text drawn on it ([`text_floor_px`]).
    pub floor_px: f32,
    /// Drawn small as a tile (a focus view's column).
    pub tile: bool,
}

impl Slot {
    /// A slot of no size: the view has no room for `instrument` (a phone,
    /// `console::phone`).
    pub(super) fn hidden(instrument: Instrument, m: PanelMetrics) -> Self {
        let none = Rect::default();
        Self {
            instrument,
            panel: none,
            title: none,
            screen: none,
            plot: none,
            aside: None,
            font_px: m.font,
            label_px: m.label,
            floor_px: m.floor,
            tile: false,
        }
    }

    /// Whether the view has no room for it: nothing is drawn.
    pub fn is_hidden(&self) -> bool {
        self.panel.is_empty()
    }
}

/// Every rect of the console for one target size and view. See the
/// [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConsoleLayout {
    /// The target's size.
    pub viewport: Vec2,
    /// The view laid out.
    pub view: ConsoleView,
    /// The arrangement of a touch screen (Q332; `None`: keys and mouse).
    pub form: Option<Form>,
    /// The annunciator strip across the top: the cargo line and the
    /// warning lamps, in every view.
    pub annunciator: Rect,
    /// Text height in the annunciator, pixels.
    pub annunciator_font_px: f32,
    /// Title plate text height on full-size panels, pixels.
    pub title_px: f32,
    /// The smallest text drawn ([`text_floor_px`]).
    pub text_floor_px: f32,
    /// One slot per instrument, in [`Instrument::ALL`] order.
    pub slots: [Slot; 5],
    /// In a focus view, the CONSOLE tile (its panel and title plate).
    pub console_tile: Option<(Rect, Rect)>,
}

/// What a click on the console asks for.
pub type Click = ConsoleView;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x, y, x + w.max(0.0), y + h.max(0.0))
}

/// Shrink `r` by `d` on every side (never past its centre).
fn inset(r: Rect, d: f32) -> Rect {
    let d = d.min(0.5 * r.width()).min(0.5 * r.height()).max(0.0);
    Rect::new(r.min.x + d, r.min.y + d, r.max.x - d, r.max.y - d)
}

/// Round every edge to whole pixels (crisp lines, no shimmer).
pub(super) fn snap(r: Rect) -> Rect {
    Rect::new(
        r.min.x.round(),
        r.min.y.round(),
        r.max.x.round(),
        r.max.y.round(),
    )
}

/// `r` less `[left, top, right, bottom]` (never inside out).
fn shrink(r: Rect, g: [f32; 4]) -> Rect {
    let x0 = (r.min.x + g[0]).min(r.max.x);
    let y0 = (r.min.y + g[1]).min(r.max.y);
    Rect::new(x0, y0, (r.max.x - g[2]).max(x0), (r.max.y - g[3]).max(y0))
}

/// `screen` less `gutters`, or the whole screen when that would leave
/// too little picture (a target below the minimum size: no axes then).
fn plot_in(screen: Rect, gutters: [f32; 4]) -> Rect {
    let plot = shrink(screen, gutters);
    if plot.width() < 0.4 * screen.width() || plot.height() < 0.4 * screen.height() {
        screen
    } else {
        plot
    }
}

/// The gutters `[left, top, right, bottom]` round the BTR's record for
/// lettering `label` px high: time labels on the left (`NOW`, `20 S`, …,
/// the axis name above them), room for the own-heading mark on top,
/// half a bearing number on the right, the bearing numbers and the axis
/// name below.
pub fn btr_gutters(label: f32) -> [f32; 4] {
    let l = label;
    [
        (5.0 * GLYPH_EM * l + 1.2 * l).round(),
        (1.9 * l).round(),
        (1.5 * GLYPH_EM * l + 0.5 * l).round(),
        (3.1 * l).round(),
    ]
}

/// Height of the BTR's own-heading mark above its record, pixels.
pub fn btr_head_px(label: f32) -> f32 {
    (0.75 * label).round().max(4.0)
}

/// The gutters `[left, top, right, bottom]` round the fathometer's strip
/// for lettering `label` px high: depths on the left, the three parts'
/// names on top, the marked depths (`RATED`, `LEG`, `LAYER`) on the
/// right, the time and range axes below.
pub fn fathometer_gutters(label: f32) -> [f32; 4] {
    let l = label;
    [
        (4.0 * GLYPH_EM * l + 1.1 * l).round(),
        (1.6 * l).round(),
        (5.0 * GLYPH_EM * l + 1.0 * l).round(),
        (2.1 * l).round(),
    ]
}

/// The geometry shared by every panel at one font size.
#[derive(Debug, Clone, Copy)]
pub(super) struct PanelMetrics {
    pub(super) font: f32,
    title_font: f32,
    label: f32,
    floor: f32,
    pad: f32,
    plate_h: f32,
    /// No title plates (a phone has no room for them, Q332).
    bare: bool,
}

impl PanelMetrics {
    fn new(font: f32, floor: f32) -> Self {
        let title_font = (font * 1.1).round();
        Self {
            font,
            title_font,
            label: (LABEL_SHARE * font).round().max(floor),
            floor,
            pad: (font * 0.6).round().max(3.0),
            plate_h: (title_font * 1.45).round(),
            bare: false,
        }
    }

    /// Without title plates and with thin margins.
    pub(super) fn bare(font: f32, floor: f32) -> Self {
        Self {
            pad: (0.28 * font).round().max(3.0),
            plate_h: 0.0,
            bare: true,
            ..Self::new(font, floor)
        }
    }

    /// The width of `n` columns of panel text plus its padding.
    pub(super) fn cols(&self, n: f32) -> f32 {
        n * GLYPH_EM * self.font + 2.0 * self.pad
    }

    /// The title plate centred at the top of `panel`, sized to `title`.
    fn plate(&self, panel: Rect, title: &str) -> Rect {
        if self.bare {
            return Rect::default();
        }
        let text_w = title.chars().count() as f32 * GLYPH_EM * self.title_font;
        let w = (text_w + 2.0 * self.title_font).min(panel.width() - 2.0 * self.pad);
        let x = panel.center().x - 0.5 * w;
        snap(rect(x, panel.min.y + self.pad, w, self.plate_h))
    }

    /// The area under the title plate.
    pub(super) fn content(&self, panel: Rect) -> Rect {
        if self.bare {
            return inset(panel, 1.5 * self.pad);
        }
        let top = panel.min.y + 2.0 * self.pad + self.plate_h;
        Rect::new(
            panel.min.x + 1.5 * self.pad,
            top.min(panel.max.y),
            panel.max.x - 1.5 * self.pad,
            (panel.max.y - 1.5 * self.pad).max(top.min(panel.max.y)),
        )
    }

    /// The gap between a screen and the glass beside it (two bezels).
    pub(super) fn gap(&self) -> f32 {
        (1.7 * self.pad).round()
    }
}

/// A screen on the left of `content` `w` wide (full height), and the rest
/// of the width as an aside (`None` when under `min_aside` wide).
fn split_left(content: Rect, w: f32, gap: f32, min_aside: f32) -> (Rect, Option<Rect>) {
    let w = w.clamp(0.0, content.width());
    let screen = rect(content.min.x, content.min.y, w, content.height());
    let x = screen.max.x + gap;
    let aside = (content.max.x - x >= min_aside)
        .then(|| Rect::new(x, content.min.y, content.max.x, content.max.y));
    (screen, aside)
}

/// Lay out `instrument` full size on `panel`: on the console, or focused
/// (`focus`: the screens use the room, and the BTR and fathometer get a
/// key beside them).
pub(super) fn full_slot(instrument: Instrument, panel: Rect, m: PanelMetrics, focus: bool) -> Slot {
    let title = m.plate(panel, instrument.title());
    let content = m.content(panel);
    let gap = m.gap();
    let (screen, aside, plot) = match instrument {
        // The square scope as large as the panel allows, at the left; the
        // readouts fill the rest of the width.
        Instrument::Sonar => {
            let aside_w = m.cols(SONAR_ASIDE_COLS).min(0.4 * content.width());
            let side = content
                .height()
                .min(content.width() - aside_w - gap)
                .max(0.0);
            let y0 = content.center().y - 0.5 * side;
            let screen = rect(content.min.x, y0, side, side);
            let aside = Rect::new(
                screen.max.x + gap,
                content.min.y,
                content.max.x,
                content.max.y,
            );
            (screen, Some(aside), screen)
        }
        Instrument::Fathometer => {
            let cols = if focus {
                KEY_COLS
            } else {
                FATHOMETER_ASIDE_COLS
            };
            let aside_min = m.cols(cols).min(0.5 * content.width());
            let mut w = content.width() - aside_min - gap;
            if focus {
                w = w.min(content.height() * FATHOMETER_ASPECT.2);
            }
            let (screen, aside) = split_left(content, w, gap, 0.0);
            let plot = plot_in(screen, fathometer_gutters(m.label));
            (screen, aside, plot)
        }
        Instrument::Comms => {
            let aside_min = m.cols(COMMS_ASIDE_COLS).min(0.6 * content.width());
            let h = content
                .height()
                .min((content.width() - aside_min - gap) / PORTRAIT_ASPECT)
                .max(0.0);
            let w = h * PORTRAIT_ASPECT;
            let y0 = content.center().y - 0.5 * h;
            let screen = rect(content.min.x, y0, w, h);
            let aside = Rect::new(
                content.min.x + w + gap,
                content.min.y,
                content.max.x,
                content.max.y,
            );
            (screen, Some(aside), screen)
        }
        Instrument::Btr => {
            let (screen, aside) = if focus {
                let key = m.cols(KEY_COLS).min(0.35 * content.width());
                split_left(content, content.width() - key - gap, gap, 0.0)
            } else {
                (content, None)
            };
            (screen, aside, plot_in(screen, btr_gutters(m.label)))
        }
        Instrument::Systems => (content, None, content),
    };
    Slot {
        instrument,
        panel: snap(panel),
        title,
        screen: snap(screen),
        plot: snap(plot),
        aside: aside.map(snap),
        font_px: m.font,
        label_px: m.label,
        floor_px: m.floor,
        tile: false,
    }
}

/// Lay out `instrument` as a tile on `panel`: a small title and the
/// instrument filling the tile, in a form that reads at that size (the
/// scope, portrait and strip with a few readouts beside them; the record
/// and the six gauges across the whole tile).
pub(super) fn tile_slot(instrument: Instrument, panel: Rect, m: PanelMetrics) -> Slot {
    let title = m.plate(panel, instrument.tile_title());
    let content = m.content(panel);
    let gap = m.gap();
    let min_aside = m.cols(7.0);
    let h = content.height();
    let (screen, aside) = match instrument {
        Instrument::Sonar => split_left(content, h.min(0.6 * content.width()), gap, min_aside),
        Instrument::Comms => split_left(
            content,
            (h * PORTRAIT_ASPECT).min(0.55 * content.width()),
            gap,
            min_aside,
        ),
        Instrument::Fathometer => split_left(
            content,
            (h * FATHOMETER_ASPECT.1).min(0.4 * content.width()),
            gap,
            min_aside,
        ),
        Instrument::Btr | Instrument::Systems => (content, None),
    };
    // A screen too narrow for its aside takes the whole tile.
    let (screen, aside) = match aside {
        Some(a) => (screen, Some(a)),
        None => (content, None),
    };
    Slot {
        instrument,
        panel: snap(panel),
        title,
        screen: snap(screen),
        plot: snap(screen),
        aside: aside.map(snap),
        font_px: m.font,
        label_px: m.label,
        floor_px: m.floor,
        tile: true,
    }
}

impl ConsoleLayout {
    /// The console on a screen of `viewport` pixels showing `view`: the whole
    /// screen ([`Self::new`]), or with `touch` what the touch controls leave
    /// of it (Q332): the same console in less height on a tablet, an
    /// arrangement of its own on a phone (`console::phone`).
    pub fn of(viewport: Vec2, view: ConsoleView, touch: bool) -> Self {
        if !touch {
            return Self::new(viewport, view);
        }
        let controls = TouchLayout::new(viewport, false);
        match controls.form {
            Form::Tablet => Self {
                viewport,
                form: Some(Form::Tablet),
                ..Self::build(controls.main.max, view, 0.0)
            },
            Form::PhoneWide | Form::PhoneTall => super::phone::layout(&controls, view),
        }
    }

    /// The same screen showing `view`.
    pub fn with_view(&self, view: ConsoleView) -> Self {
        Self::of(self.viewport, view, self.form.is_some())
    }

    /// Whether this is a phone's arrangement.
    pub fn is_phone(&self) -> bool {
        self.form.is_some_and(|f| f != Form::Tablet)
    }

    /// Whether this is what folds round the pilot ([`super::wrap`], Q336):
    /// the console view on a screen without touch controls.
    pub fn folds(&self) -> bool {
        self.form.is_none() && self.view == ConsoleView::Console
    }

    /// The console for a `viewport`-sized target showing `view`.
    pub fn new(viewport: Vec2, view: ConsoleView) -> Self {
        Self::build(viewport, view, RECESS_SHARE)
    }

    /// [`Self::new`], with the sonar's panel set back by `recess` of the
    /// height.
    fn build(viewport: Vec2, view: ConsoleView, recess: f32) -> Self {
        let size = viewport.max(Vec2::splat(64.0));
        let (w, h) = (size.x, size.y);
        let small = w < MIN_SIZE.x || h < MIN_SIZE.y;
        let margin = if small {
            (0.006 * h).round().max(2.0)
        } else {
            (0.010 * h).round()
        };
        let gap = margin;
        let floor = text_floor_px(h);
        let font = (FONT_SHARE * h).max(MIN_FONT_PX).max(floor).round();
        let panel = PanelMetrics::new(font, floor);

        let annunciator_font_px = font;
        let ann_h = (annunciator_font_px * 1.8).round();
        let annunciator = snap(rect(margin, margin, w - 2.0 * margin, ann_h));
        let body = Rect::new(margin, annunciator.max.y + gap, w - margin, h - margin);

        let console_slots = Self::console_slots(body, gap, panel, (recess * h).round());
        let (slots, console_tile) = match Instrument::of(view) {
            None => (console_slots, None),
            Some(focused) => {
                let left_w = ((body.width() - gap) * FOCUS_SHARE).round();
                let main = Rect::new(body.min.x, body.min.y, body.min.x + left_w, body.max.y);
                let column = Rect::new(main.max.x + gap, body.min.y, body.max.x, body.max.y);
                // The focus view's own text is larger, with the panel.
                // Its axis lettering is as large as its readouts, not
                // the console's smaller labels (`LABEL_SHARE`).
                let mut big = PanelMetrics::new(font.max((0.022 * h).round()), floor);
                big.label = big.font;
                let tile_font = (font * 0.72).max(MIN_TILE_FONT_PX).max(floor).round();
                let tile = PanelMetrics::new(tile_font, floor);
                let n = Instrument::ALL.len() as f32; // four tiles + CONSOLE
                let tile_h = ((column.height() - (n - 1.0) * gap) / n).floor();
                let mut slots = console_slots;
                let mut row = 0.0;
                for i in Instrument::ALL {
                    let k = i.index();
                    if i == focused {
                        slots[k] = full_slot(i, main, big, true);
                    } else {
                        let p = rect(
                            column.min.x,
                            column.min.y + row * (tile_h + gap),
                            column.width(),
                            tile_h,
                        );
                        slots[k] = tile_slot(i, p, tile);
                        row += 1.0;
                    }
                }
                let p = snap(rect(
                    column.min.x,
                    column.min.y + row * (tile_h + gap),
                    column.width(),
                    tile_h,
                ));
                (slots, Some((p, tile.plate(p, "CONSOLE"))))
            }
        };
        Self {
            viewport,
            view,
            form: None,
            annunciator,
            annunciator_font_px,
            title_px: panel.title_font,
            text_floor_px: floor,
            slots,
            console_tile,
        }
    }

    /// The five panels of the console view inside `body`.
    fn console_slots(body: Rect, gap: f32, m: PanelMetrics, recess: f32) -> [Slot; 5] {
        let top_h = ((body.height() - gap) * TOP_SHARE).round();
        let top = Rect::new(body.min.x, body.min.y, body.max.x, body.min.y + top_h);
        let bottom = Rect::new(body.min.x, top.max.y + gap, body.max.x, body.max.y);
        let comms_w = ((top.width() - gap) * COMMS_SHARE).round();
        let comms = rect(top.min.x, top.min.y, comms_w, top.height());
        let systems = Rect::new(comms.max.x + gap, top.min.y, top.max.x, top.max.y);

        // The sonar takes what its square scope (as tall as the row
        // allows) and readouts need, at most half the row; the fathometer
        // a strip with its axes and readouts; the BTR what is left, within
        // `BTR_SHARE` of the row (squeezing the strip, then the scope, to
        // keep its least; giving its excess to the strip).
        let row_w = bottom.width() - 2.0 * gap;
        let content_h = bottom.height() - 3.5 * m.pad - m.plate_h;
        let frame = 3.0 * m.pad + m.gap();
        let scope_h = content_h - 2.0 * recess;
        let mut sonar_w = (scope_h + m.cols(SONAR_ASIDE_COLS) + frame).min(0.5 * row_w);
        let fath = |aspect: f32| content_h * aspect + m.cols(FATHOMETER_ASIDE_COLS) + frame;
        let fath_w = fath(FATHOMETER_ASPECT.0);
        let (btr_min, btr_max) = (BTR_SHARE.0 * row_w, BTR_SHARE.1 * row_w);
        let mut btr_w = row_w - sonar_w - fath_w;
        if btr_w < btr_min {
            let short = btr_min - btr_w;
            let from_fath = short.min((fath_w - fath(FATHOMETER_ASPECT.1)).max(0.0));
            sonar_w -= short - from_fath;
            btr_w = btr_min;
        }
        // The fathometer takes the rest of the row.
        let btr_w = btr_w.min(btr_max);
        let btr = rect(bottom.min.x, bottom.min.y, btr_w.round(), bottom.height());
        let sonar = rect(
            btr.max.x + gap,
            bottom.min.y + recess,
            sonar_w.round(),
            bottom.height() - 2.0 * recess,
        );
        let fath = Rect::new(sonar.max.x + gap, bottom.min.y, bottom.max.x, bottom.max.y);
        [
            full_slot(Instrument::Comms, comms, m, false),
            full_slot(Instrument::Systems, systems, m, false),
            full_slot(Instrument::Btr, btr, m, false),
            full_slot(Instrument::Sonar, sonar, m, false),
            full_slot(Instrument::Fathometer, fath, m, false),
        ]
    }

    /// The slot of `instrument`.
    pub fn slot(&self, instrument: Instrument) -> &Slot {
        &self.slots[instrument.index()]
    }

    /// The focused instrument (`None` on the console).
    pub fn focused(&self) -> Option<Instrument> {
        Instrument::of(self.view)
    }

    /// What a click at `px` asks for (see the [module docs](self#clicks)):
    /// the view to bring up, or `None` when the click is not on anything
    /// that switches views (or would not change the view).
    pub fn hit(&self, px: Vec2) -> Option<Click> {
        let wanted = match self.focused() {
            None => self
                .slots
                .iter()
                .find(|s| s.panel.contains(px))
                .map(|s| s.instrument.view()),
            Some(focused) => {
                let slot = self.slot(focused);
                // A phone's panels have no title: the whole panel goes back.
                let back = slot.title.contains(px)
                    || (self.is_phone() && slot.panel.contains(px))
                    || self.console_tile.is_some_and(|(p, _)| p.contains(px));
                if back {
                    Some(ConsoleView::Console)
                } else {
                    self.slots
                        .iter()
                        .find(|s| s.tile && s.panel.contains(px))
                        .map(|s| s.instrument.view())
                }
            }
        };
        wanted.filter(|v| *v != self.view)
    }

    /// In a focus view, the CONSOLE tile's map area (the console in
    /// miniature) and the caption row under it.
    pub fn console_tile_parts(&self) -> Option<(Rect, Rect)> {
        let (panel, title) = self.console_tile?;
        let font = self
            .slots
            .iter()
            .find(|s| s.tile)
            .map_or(MIN_TILE_FONT_PX, |s| s.font_px);
        let pad = (0.6 * font).round();
        let cap_h = (1.9 * font).round();
        let caption = Rect::new(
            panel.min.x + pad,
            (panel.max.y - pad - cap_h).max(title.max.y),
            panel.max.x - pad,
            (panel.max.y - pad).max(title.max.y),
        );
        let area = Rect::new(
            panel.min.x + font,
            title.max.y + 0.5 * font,
            panel.max.x - font,
            (caption.min.y - 0.3 * font).max(title.max.y + 0.5 * font),
        );
        Some((area, caption))
    }

    /// Every rect drawn, labelled, for tests and debugging: panels, title
    /// plates, screens, plots, readout areas, the annunciator and the
    /// CONSOLE tile.
    pub fn all_rects(&self) -> Vec<(String, Rect)> {
        let mut out = vec![("annunciator".to_string(), self.annunciator)];
        for s in &self.slots {
            let name = s.instrument.tile_title();
            out.push((format!("{name} panel"), s.panel));
            out.push((format!("{name} title"), s.title));
            out.push((format!("{name} screen"), s.screen));
            out.push((format!("{name} plot"), s.plot));
            if let Some(a) = s.aside {
                out.push((format!("{name} aside"), a));
            }
        }
        if let Some((p, t)) = self.console_tile {
            out.push(("CONSOLE panel".to_string(), p));
            out.push(("CONSOLE title".to_string(), t));
        }
        out
    }

    /// The layout `t` of the way from `a` to `b` (an eased change of view):
    /// every rect moves; the view, fonts and tiles are `b`'s.
    pub fn lerp(a: &Self, b: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        // A phone's views share too little to move from one to the next.
        if t >= 1.0 || a.viewport != b.viewport || a.form != b.form || b.is_phone() {
            return *b;
        }
        let mix = |p: Rect, q: Rect| Rect::from_corners(p.min.lerp(q.min, t), p.max.lerp(q.max, t));
        let mut out = *b;
        out.annunciator = mix(a.annunciator, b.annunciator);
        for (o, (p, q)) in out.slots.iter_mut().zip(a.slots.iter().zip(&b.slots)) {
            o.panel = mix(p.panel, q.panel);
            o.title = mix(p.title, q.title);
            o.screen = mix(p.screen, q.screen);
            o.plot = mix(p.plot, q.plot);
            o.aside = match (p.aside, q.aside) {
                (Some(x), Some(y)) => Some(mix(x, y)),
                _ => q.aside,
            };
        }
        out
    }
}

/// An ease in and out over `[0, 1]`.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The inset of a screen's bezel, pixels, for a slot's text size (the
/// backdrop draws it around every screen, outside the screen's rect).
pub fn bezel_px(font_px: f32) -> f32 {
    (font_px * 0.45).round().max(2.0)
}

/// `r` shrunk by `d` on every side; for renderers that pad inside a rect.
pub fn padded(r: Rect, d: f32) -> Rect {
    inset(r, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 16:9 at two sizes, 16:10, 21:9, and a small 4:3 window.
    const SIZES: [(f32, f32); 7] = [
        (1920.0, 1080.0),
        (1280.0, 720.0),
        (1920.0, 1200.0),
        (1280.0, 800.0),
        (2560.0, 1080.0),
        (3440.0, 1440.0),
        (1024.0, 768.0),
    ];

    fn overlaps(a: Rect, b: Rect) -> bool {
        a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
    }

    fn inside(outer: Rect, inner: Rect) -> bool {
        inner.min.x >= outer.min.x - 0.01
            && inner.min.y >= outer.min.y - 0.01
            && inner.max.x <= outer.max.x + 0.01
            && inner.max.y <= outer.max.y + 0.01
    }

    fn check(l: &ConsoleLayout) {
        let (w, h) = (l.viewport.x, l.viewport.y);
        let screen = Rect::new(0.0, 0.0, w, h);
        let label = format!("{w}x{h} {:?}", l.view);
        for (name, r) in l.all_rects() {
            assert!(
                r.width() > 0.0 && r.height() > 0.0,
                "{label}: {name} empty {r:?}"
            );
            assert!(inside(screen, r), "{label}: {name} {r:?} off the screen");
        }
        // Panels (and the annunciator) never overlap one another.
        let mut panels: Vec<(String, Rect)> = l
            .slots
            .iter()
            .map(|s| (s.instrument.tile_title().to_string(), s.panel))
            .collect();
        panels.push(("annunciator".into(), l.annunciator));
        if let Some((p, _)) = l.console_tile {
            panels.push(("CONSOLE".into(), p));
        }
        for (i, (a, ra)) in panels.iter().enumerate() {
            for (b, rb) in &panels[i + 1..] {
                assert!(!overlaps(*ra, *rb), "{label}: {a} overlaps {b}");
            }
        }
        // Inside each panel: title, screen and readouts apart, all inside it.
        for s in &l.slots {
            let name = s.instrument.tile_title();
            assert!(
                inside(s.panel, s.title),
                "{label}: {name} title off its panel"
            );
            assert!(
                inside(s.panel, s.screen),
                "{label}: {name} screen off its panel"
            );
            assert!(
                !overlaps(s.title, s.screen),
                "{label}: {name} title over its screen"
            );
            if let Some(a) = s.aside {
                assert!(inside(s.panel, a), "{label}: {name} readouts off its panel");
                assert!(
                    !overlaps(a, s.screen),
                    "{label}: {name} readouts over its screen"
                );
                assert!(
                    !overlaps(a, s.title),
                    "{label}: {name} readouts over its title"
                );
            }
            // The bezel drawn round the screen stays on the panel.
            let bezel = bezel_px(s.font_px);
            let framed = Rect::new(
                s.screen.min.x - bezel,
                s.screen.min.y - bezel,
                s.screen.max.x + bezel,
                s.screen.max.y + bezel,
            );
            assert!(
                inside(s.panel, framed),
                "{label}: {name} bezel off its panel"
            );
            assert!(
                !overlaps(framed, s.title),
                "{label}: {name} bezel over its title"
            );
            // The title's text fits its plate (or the panel is a tile at
            // its smallest, where it is clipped).
            let title = if s.tile {
                s.instrument.tile_title()
            } else {
                s.instrument.title()
            };
            let text_w = title.chars().count() as f32 * GLYPH_EM * s.font_px * 1.1;
            if !s.tile {
                assert!(
                    text_w <= s.title.width(),
                    "{label}: {name} title text too wide"
                );
            }
            assert!(
                s.font_px >= MIN_TILE_FONT_PX,
                "{label}: {name} text too small"
            );
            // The picture sits inside its glass; the lettering is never
            // under the floor.
            assert!(
                inside(s.screen, s.plot),
                "{label}: {name} plot off its screen"
            );
            assert!(
                s.label_px >= l.text_floor_px && s.font_px >= l.text_floor_px,
                "{label}: {name} lettering under the floor"
            );
        }
    }

    #[test]
    fn no_overlaps_and_nothing_off_screen_in_every_view_at_every_aspect() {
        for (w, h) in SIZES {
            for view in ConsoleView::ALL {
                check(&ConsoleLayout::new(Vec2::new(w, h), view));
            }
        }
    }

    #[test]
    fn the_console_view_has_the_mockup_arrangement() {
        for (w, h) in SIZES {
            let l = ConsoleLayout::new(Vec2::new(w, h), ConsoleView::Console);
            let r = |i| l.slot(i).panel;
            // Comms left of systems on top; BTR, sonar, fathometer below.
            assert!(r(Instrument::Comms).max.x <= r(Instrument::Systems).min.x);
            assert!(r(Instrument::Comms).max.y <= r(Instrument::Btr).min.y);
            assert!(r(Instrument::Btr).max.x <= r(Instrument::Sonar).min.x);
            assert!(r(Instrument::Sonar).max.x <= r(Instrument::Fathometer).min.x);
            assert!(l.annunciator.max.y <= r(Instrument::Comms).min.y);
            // The scope is square and the largest screen on the console.
            let scope = l.slot(Instrument::Sonar).screen;
            assert!(
                (scope.width() - scope.height()).abs() <= 1.0,
                "{w}x{h}: {scope:?}"
            );
            // 4:3 is below the supported aspects: the width runs short.
            let share = if w / h < 1.5 { 0.38 } else { 0.4 };
            assert!(
                scope.height() > share * h,
                "{w}x{h}: scope {scope:?} too small"
            );
            // Narrower than the sonar, but never squeezed out.
            let btr = l.slot(Instrument::Btr);
            assert!(
                btr.panel.width() > 0.19 * w && btr.screen.height() > 0.4 * h,
                "{w}x{h}: btr {:?}",
                btr.panel
            );
            assert!(l.console_tile.is_none());
            assert!(l.slots.iter().all(|s| !s.tile));
        }
    }

    #[test]
    fn a_focus_view_puts_the_instrument_large_and_the_others_in_a_column() {
        for (w, h) in SIZES {
            for focused in Instrument::ALL {
                let l = ConsoleLayout::new(Vec2::new(w, h), focused.view());
                let big = l.slot(focused);
                assert!(!big.tile);
                assert!(big.panel.width() >= 0.75 * w, "{w}x{h} {focused:?}");
                let tiles: Vec<&Slot> = l.slots.iter().filter(|s| s.tile).collect();
                assert_eq!(tiles.len(), 4);
                let (console, _) = l.console_tile.expect("a CONSOLE tile");
                for t in &tiles {
                    assert!(
                        t.panel.min.x >= big.panel.max.x,
                        "{w}x{h}: tiles on the right"
                    );
                    assert!((t.panel.width() - console.width()).abs() < 0.5);
                    // Each instrument fills its tile: its screen and the
                    // readouts beside it span the tile.
                    let used = t.screen.width() + t.aside.map_or(0.0, |a| a.width());
                    assert!(
                        used > 0.8 * t.panel.width(),
                        "{w}x{h} {:?}: {used} of {}",
                        t.instrument,
                        t.panel.width()
                    );
                }
                // The focused screen is larger than on the console.
                let c = ConsoleLayout::new(Vec2::new(w, h), ConsoleView::Console);
                let area = |r: Rect| r.width() * r.height();
                assert!(area(big.screen) > 1.5 * area(c.slot(focused).screen));
                // The annunciator stays put.
                assert_eq!(l.annunciator, c.annunciator);
            }
        }
    }

    #[test]
    fn the_btr_gives_way_to_the_sonar_and_the_axes_keep_their_gutters() {
        for (w, h) in SIZES {
            let l = ConsoleLayout::new(Vec2::new(w, h), ConsoleView::Console);
            let btr = l.slot(Instrument::Btr);
            let sonar = l.slot(Instrument::Sonar);
            assert!(btr.panel.width() < sonar.panel.width(), "{w}x{h}");
            assert!(btr.panel.width() <= BTR_SHARE.1 * w, "{w}x{h}");
            // The record and the strip leave room round them for their
            // axes, and still fill most of their glass.
            for s in [btr, l.slot(Instrument::Fathometer)] {
                let area = |r: Rect| r.width() * r.height();
                assert!(s.plot.min.x > s.screen.min.x && s.plot.max.y < s.screen.max.y);
                assert!(
                    area(s.plot) > 0.5 * area(s.screen),
                    "{w}x{h} {:?}",
                    s.instrument
                );
            }
        }
        // 14 px at 1080 lines, 11 at 720.
        assert_eq!(text_floor_px(1080.0), 14.0);
        assert_eq!(text_floor_px(720.0), 11.0);
    }

    #[test]
    fn a_focused_sonar_leaves_no_dead_margin() {
        for (w, h) in SIZES {
            let l = ConsoleLayout::new(Vec2::new(w, h), ConsoleView::Sonar);
            let s = l.slot(Instrument::Sonar);
            let aside = s.aside.expect("readouts");
            let content_w = aside.max.x - s.screen.min.x;
            // The scope starts at the panel's left and the readouts run to
            // its right: nothing but the gap between them.
            assert!(s.screen.min.x - s.panel.min.x < 0.05 * s.panel.width());
            assert!(s.panel.max.x - aside.max.x < 0.05 * s.panel.width());
            assert!(s.screen.width() + aside.width() > 0.9 * content_w);
        }
    }

    #[test]
    fn clicks_go_to_the_instrument_or_tile_under_them() {
        let size = Vec2::new(1920.0, 1080.0);
        let console = ConsoleLayout::new(size, ConsoleView::Console);
        for i in Instrument::ALL {
            let s = console.slot(i);
            assert_eq!(console.hit(s.screen.center()), Some(i.view()), "{i:?}");
            assert_eq!(console.hit(s.title.center()), Some(i.view()));
        }
        assert_eq!(console.hit(console.annunciator.center()), None);
        assert_eq!(console.hit(Vec2::new(1.0, 1.0)), None, "the margin");

        for focused in Instrument::ALL {
            let l = ConsoleLayout::new(size, focused.view());
            let big = l.slot(focused);
            // Clicking the big screen does nothing; its title goes back.
            assert_eq!(l.hit(big.screen.center()), None);
            assert_eq!(l.hit(big.title.center()), Some(ConsoleView::Console));
            let (tile, _) = l.console_tile.expect("console tile");
            assert_eq!(l.hit(tile.center()), Some(ConsoleView::Console));
            for t in l.slots.iter().filter(|s| s.tile) {
                assert_eq!(l.hit(t.screen.center()), Some(t.instrument.view()));
                assert_eq!(l.hit(t.title.center()), Some(t.instrument.view()));
            }
        }
    }

    #[test]
    fn text_stays_legible_at_720p_and_scales_with_height() {
        let small = ConsoleLayout::new(Vec2::new(1280.0, 720.0), ConsoleView::Console);
        let big = ConsoleLayout::new(Vec2::new(1920.0, 1080.0), ConsoleView::Console);
        assert!(small.slots[0].font_px >= MIN_FONT_PX);
        assert!(big.slots[0].font_px > small.slots[0].font_px);
        let tiles = ConsoleLayout::new(Vec2::new(1280.0, 720.0), ConsoleView::Sonar);
        assert!(tiles.slots.iter().all(|s| s.font_px >= MIN_TILE_FONT_PX));
        // Below the minimum size: still laid out, nothing overlapping.
        for (w, h) in [(800.0, 450.0), (640.0, 480.0), (480.0, 270.0)] {
            for view in ConsoleView::ALL {
                check(&ConsoleLayout::new(Vec2::new(w, h), view));
            }
        }
    }

    #[test]
    fn a_change_of_view_moves_every_rect_smoothly() {
        let size = Vec2::new(1920.0, 1080.0);
        let a = ConsoleLayout::new(size, ConsoleView::Console);
        let b = ConsoleLayout::new(size, ConsoleView::Sonar);
        assert_eq!(ConsoleLayout::lerp(&a, &b, 1.0), b);
        let mid = ConsoleLayout::lerp(&a, &b, 0.5);
        let s = |l: &ConsoleLayout| l.slot(Instrument::Sonar).screen;
        assert!(s(&mid).width() > s(&a).width() && s(&mid).width() < s(&b).width());
        assert_eq!(mid.view, ConsoleView::Sonar);
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!((ease(0.5) - 0.5).abs() < 1e-6);
    }
}

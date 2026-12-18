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
//! The focused instrument fills the left [`FOCUS_SHARE`] of the width; the
//! other four and a CONSOLE tile are live tiles in a column on the right,
//! each screen keeping its console aspect. The annunciator stays where it
//! is, so the cargo line and every warning are visible in every view.
//!
//! # Clicks ([`ConsoleLayout::hit`])
//! On the console, a click on an instrument's panel focuses it. In a focus
//! view, a click on a tile switches to it, and a click on the focused
//! instrument's title plate or the CONSOLE tile goes back to the console.
//!
//! # Sizes
//! Everything scales with the target's height (the font with a floor of
//! [`MIN_FONT_PX`], so text stays legible at 1280 × 720); widths follow the
//! aspect ratio, so 16:9, 16:10 and 21:9 all fit without overlaps. Rects
//! never overlap and never leave the target (tested). Below
//! [`MIN_SIZE`] the margins shrink and text is clipped to its rect, never
//! drawn over another.

use bevy::math::{Rect, Vec2};
use pinger_agent_protocol::ConsoleView;

/// Share of the body's width the focused instrument takes in a focus view.
pub const FOCUS_SHARE: f32 = 0.80;
/// Panel text height as a share of the target's height.
pub const FONT_SHARE: f32 = 0.0195;
/// The smallest panel text, pixels (VT323 stays legible at 1280 × 720).
pub const MIN_FONT_PX: f32 = 13.0;
/// The smallest text on a tile, pixels.
pub const MIN_TILE_FONT_PX: f32 = 10.0;
/// Below this target size the layout degrades (thin margins, clipped text).
pub const MIN_SIZE: Vec2 = Vec2::new(960.0, 540.0);
/// Advance of one VT323 glyph as a share of the font size.
pub const GLYPH_EM: f32 = 0.4;
/// Share of the body's height the top row (comms, systems) takes.
pub const TOP_SHARE: f32 = 0.34;
/// Share of the body's width the comms panel takes in the top row.
pub const COMMS_SHARE: f32 = 0.42;
/// Columns of the sonar's readouts beside the scope.
pub const SONAR_ASIDE_COLS: f32 = 15.0;
/// Columns of the fathometer's readouts beside the strip.
pub const FATHOMETER_ASIDE_COLS: f32 = 14.0;
/// Columns the comms panel keeps beside the portrait for the calls.
pub const COMMS_ASIDE_COLS: f32 = 26.0;
/// The portrait's aspect (width / height).
pub const PORTRAIT_ASPECT: f32 = 4.0 / 3.0;
/// The fathometer strip's console aspect (width / height).
pub const FATHOMETER_ASPECT: f32 = 0.5;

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

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|i| *i == self)
            .expect("every instrument is in ALL")
    }

    /// Width / height of its screen on the console, which its tile keeps.
    /// `None`: it takes whatever its panel leaves (comms text, systems).
    fn screen_aspect(self) -> Option<f32> {
        match self {
            Instrument::Sonar => Some(1.0),
            Instrument::Comms => Some(PORTRAIT_ASPECT),
            Instrument::Fathometer => Some(FATHOMETER_ASPECT),
            Instrument::Btr | Instrument::Systems => None,
        }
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
    /// A second area beside the screen for readouts, lamps and the call
    /// text (sonar, fathometer, comms); `None` on a tile and for the BTR
    /// and systems.
    pub aside: Option<Rect>,
    /// Text height on this panel, pixels.
    pub font_px: f32,
    /// Drawn small as a tile (a focus view's column).
    pub tile: bool,
}

/// Every rect of the console for one target size and view. See the
/// [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConsoleLayout {
    /// The target's size.
    pub viewport: Vec2,
    /// The view laid out.
    pub view: ConsoleView,
    /// The annunciator strip across the top: the cargo line and the
    /// warning lamps, in every view.
    pub annunciator: Rect,
    /// Text height in the annunciator, pixels.
    pub annunciator_font_px: f32,
    /// Title plate text height on full-size panels, pixels.
    pub title_px: f32,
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

/// The largest rect of aspect `aspect` centred in `r`.
fn fit(r: Rect, aspect: f32) -> Rect {
    let (w, h) = (r.width(), r.height());
    let (fw, fh) = if w > h * aspect {
        (h * aspect, h)
    } else {
        (w, w / aspect)
    };
    let c = r.center();
    Rect::new(
        c.x - 0.5 * fw,
        c.y - 0.5 * fh,
        c.x + 0.5 * fw,
        c.y + 0.5 * fh,
    )
}

/// Round every edge to whole pixels (crisp lines, no shimmer).
fn snap(r: Rect) -> Rect {
    Rect::new(
        r.min.x.round(),
        r.min.y.round(),
        r.max.x.round(),
        r.max.y.round(),
    )
}

/// The geometry shared by every panel at one font size.
#[derive(Debug, Clone, Copy)]
struct PanelMetrics {
    font: f32,
    title_font: f32,
    pad: f32,
    plate_h: f32,
}

impl PanelMetrics {
    fn new(font: f32) -> Self {
        let title_font = (font * 1.1).round();
        Self {
            font,
            title_font,
            pad: (font * 0.6).round().max(3.0),
            plate_h: (title_font * 1.45).round(),
        }
    }

    /// The title plate centred at the top of `panel`, sized to `title`.
    fn plate(&self, panel: Rect, title: &str) -> Rect {
        let text_w = title.chars().count() as f32 * GLYPH_EM * self.title_font;
        let w = (text_w + 2.0 * self.title_font).min(panel.width() - 2.0 * self.pad);
        let x = panel.center().x - 0.5 * w;
        snap(rect(x, panel.min.y + self.pad, w, self.plate_h))
    }

    /// The area under the title plate.
    fn content(&self, panel: Rect) -> Rect {
        let top = panel.min.y + 2.0 * self.pad + self.plate_h;
        Rect::new(
            panel.min.x + 1.5 * self.pad,
            top.min(panel.max.y),
            panel.max.x - 1.5 * self.pad,
            (panel.max.y - 1.5 * self.pad).max(top.min(panel.max.y)),
        )
    }
}

/// Lay out `instrument` full size on `panel` (console or focus).
fn full_slot(instrument: Instrument, panel: Rect, m: PanelMetrics) -> Slot {
    let title = m.plate(panel, instrument.title());
    let content = m.content(panel);
    // Room for two bezels between a screen and its readouts.
    let gap = (1.7 * m.pad).round();
    let cols = |n: f32| n * GLYPH_EM * m.font + 2.0 * m.pad;
    let (screen, aside) = match instrument {
        Instrument::Sonar => {
            let aside_w = cols(SONAR_ASIDE_COLS).min(0.4 * content.width());
            let side = content
                .height()
                .min(content.width() - aside_w - gap)
                .max(0.0);
            // The scope and its readouts as one group, centred.
            let group_w = side + gap + aside_w;
            let x0 = content.center().x - 0.5 * group_w;
            let y0 = content.center().y - 0.5 * side;
            (
                rect(x0, y0, side, side),
                Some(rect(
                    x0 + side + gap,
                    content.min.y,
                    aside_w,
                    content.height(),
                )),
            )
        }
        Instrument::Fathometer => {
            let aside_w = cols(FATHOMETER_ASIDE_COLS).min(0.5 * content.width());
            let strip_w = (content.width() - aside_w - gap).max(0.0);
            (
                rect(content.min.x, content.min.y, strip_w, content.height()),
                Some(rect(
                    content.max.x - aside_w,
                    content.min.y,
                    aside_w,
                    content.height(),
                )),
            )
        }
        Instrument::Comms => {
            let aside_min = cols(COMMS_ASIDE_COLS).min(0.6 * content.width());
            let h = content
                .height()
                .min((content.width() - aside_min - gap) / PORTRAIT_ASPECT)
                .max(0.0);
            let w = h * PORTRAIT_ASPECT;
            let y0 = content.center().y - 0.5 * h;
            (
                rect(content.min.x, y0, w, h),
                Some(Rect::new(
                    content.min.x + w + gap,
                    content.min.y,
                    content.max.x,
                    content.max.y,
                )),
            )
        }
        Instrument::Btr | Instrument::Systems => (content, None),
    };
    Slot {
        instrument,
        panel: snap(panel),
        title,
        screen: snap(screen),
        aside: aside.map(snap),
        font_px: m.font,
        tile: false,
    }
}

/// Lay out `instrument` as a tile on `panel`: a small title, the screen
/// only, at its console aspect.
fn tile_slot(instrument: Instrument, panel: Rect, m: PanelMetrics, console: &Slot) -> Slot {
    let title = m.plate(panel, instrument.tile_title());
    let content = m.content(panel);
    let aspect = instrument
        .screen_aspect()
        .unwrap_or(console.screen.width() / console.screen.height().max(1.0));
    Slot {
        instrument,
        panel: snap(panel),
        title,
        screen: snap(fit(content, aspect)),
        aside: None,
        font_px: m.font,
        tile: true,
    }
}

impl ConsoleLayout {
    /// The console for a `viewport`-sized target showing `view`.
    pub fn new(viewport: Vec2, view: ConsoleView) -> Self {
        let size = viewport.max(Vec2::splat(64.0));
        let (w, h) = (size.x, size.y);
        let small = w < MIN_SIZE.x || h < MIN_SIZE.y;
        let margin = if small {
            (0.006 * h).round().max(2.0)
        } else {
            (0.010 * h).round()
        };
        let gap = margin;
        let font = (FONT_SHARE * h).max(MIN_FONT_PX).round();
        let panel = PanelMetrics::new(font);

        let annunciator_font_px = font;
        let ann_h = (annunciator_font_px * 1.8).round();
        let annunciator = snap(rect(margin, margin, w - 2.0 * margin, ann_h));
        let body = Rect::new(margin, annunciator.max.y + gap, w - margin, h - margin);

        let console_slots = Self::console_slots(body, gap, panel);
        let (slots, console_tile) = match Instrument::of(view) {
            None => (console_slots, None),
            Some(focused) => {
                let left_w = ((body.width() - gap) * FOCUS_SHARE).round();
                let main = Rect::new(body.min.x, body.min.y, body.min.x + left_w, body.max.y);
                let column = Rect::new(main.max.x + gap, body.min.y, body.max.x, body.max.y);
                // The focus view's own text is larger, with the panel.
                let big = PanelMetrics::new(font.max((0.022 * h).round()));
                let tile_font = (font * 0.72).max(MIN_TILE_FONT_PX).round();
                let tile = PanelMetrics::new(tile_font);
                let n = Instrument::ALL.len() as f32; // four tiles + CONSOLE
                let tile_h = ((column.height() - (n - 1.0) * gap) / n).floor();
                let mut slots = console_slots;
                let mut row = 0.0;
                for i in Instrument::ALL {
                    let k = i.index();
                    if i == focused {
                        slots[k] = full_slot(i, main, big);
                    } else {
                        let p = rect(
                            column.min.x,
                            column.min.y + row * (tile_h + gap),
                            column.width(),
                            tile_h,
                        );
                        slots[k] = tile_slot(i, p, tile, &console_slots[k]);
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
            annunciator,
            annunciator_font_px,
            title_px: panel.title_font,
            slots,
            console_tile,
        }
    }

    /// The five panels of the console view inside `body`.
    fn console_slots(body: Rect, gap: f32, m: PanelMetrics) -> [Slot; 5] {
        let top_h = ((body.height() - gap) * TOP_SHARE).round();
        let top = Rect::new(body.min.x, body.min.y, body.max.x, body.min.y + top_h);
        let bottom = Rect::new(body.min.x, top.max.y + gap, body.max.x, body.max.y);
        let comms_w = ((top.width() - gap) * COMMS_SHARE).round();
        let comms = rect(top.min.x, top.min.y, comms_w, top.height());
        let systems = Rect::new(comms.max.x + gap, top.min.y, top.max.x, top.max.y);

        // The sonar takes what its square scope and readouts need (the
        // scope as tall as the row allows, at most 45 % of the width), the
        // fathometer a strip, and the BTR the rest.
        let content_h = bottom.height() - 3.5 * m.pad - m.plate_h;
        let cols = |n: f32| n * GLYPH_EM * m.font + 2.0 * m.pad;
        let sonar_aside = cols(SONAR_ASIDE_COLS);
        let sonar_w = (content_h + sonar_aside + 4.7 * m.pad)
            .min(0.45 * bottom.width())
            .round();
        let rest = bottom.width() - sonar_w - 2.0 * gap;
        let fath_aside = cols(FATHOMETER_ASIDE_COLS);
        let fath_w = (content_h * FATHOMETER_ASPECT + fath_aside + 4.7 * m.pad)
            .min(0.45 * rest)
            .round();
        let btr_w = rest - fath_w;
        let btr = rect(bottom.min.x, bottom.min.y, btr_w, bottom.height());
        let sonar = rect(btr.max.x + gap, bottom.min.y, sonar_w, bottom.height());
        let fath = Rect::new(sonar.max.x + gap, bottom.min.y, bottom.max.x, bottom.max.y);
        [
            full_slot(Instrument::Comms, comms, m),
            full_slot(Instrument::Systems, systems, m),
            full_slot(Instrument::Btr, btr, m),
            full_slot(Instrument::Sonar, sonar, m),
            full_slot(Instrument::Fathometer, fath, m),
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
                let back = self.slot(focused).title.contains(px)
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

    /// Every rect drawn, labelled, for tests and debugging: panels, title
    /// plates, screens, readout areas, the annunciator and the CONSOLE tile.
    pub fn all_rects(&self) -> Vec<(String, Rect)> {
        let mut out = vec![("annunciator".to_string(), self.annunciator)];
        for s in &self.slots {
            let name = s.instrument.tile_title();
            out.push((format!("{name} panel"), s.panel));
            out.push((format!("{name} title"), s.title));
            out.push((format!("{name} screen"), s.screen));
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
        if t >= 1.0 || a.viewport != b.viewport {
            return *b;
        }
        let mix = |p: Rect, q: Rect| Rect::from_corners(p.min.lerp(q.min, t), p.max.lerp(q.max, t));
        let mut out = *b;
        out.annunciator = mix(a.annunciator, b.annunciator);
        for (o, (p, q)) in out.slots.iter_mut().zip(a.slots.iter().zip(&b.slots)) {
            o.panel = mix(p.panel, q.panel);
            o.title = mix(p.title, q.title);
            o.screen = mix(p.screen, q.screen);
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
            let btr = l.slot(Instrument::Btr).screen;
            assert!(
                btr.width() > 0.18 * w && btr.height() > 0.4 * h,
                "{w}x{h}: btr {btr:?}"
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
                    // Each tile's screen keeps the console screen's aspect.
                    let c = ConsoleLayout::new(Vec2::new(w, h), ConsoleView::Console);
                    let a = c.slot(t.instrument).screen;
                    let want = match t.instrument.screen_aspect() {
                        Some(x) => x,
                        None => a.width() / a.height(),
                    };
                    let got = t.screen.width() / t.screen.height();
                    assert!(
                        (got - want).abs() / want < 0.05,
                        "{w}x{h} {:?}",
                        t.instrument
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

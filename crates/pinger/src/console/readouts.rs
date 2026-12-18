//! What the console's panels say (Q270): pure functions from the HUD's
//! state (and the comms, fathometer and gauge summaries the plugin reads)
//! to [`Draw`]s at the [`ConsoleLayout`]'s rects. Rendering only; tested
//! without a renderer.
//!
//! * Title plates: the engraved titles.
//! * The annunciator ([`annunciator`]): the cargo line and the arm / dock
//!   prompt on the left, every lit alarm in words in the middle, the
//!   warning lamp bank on the right. In every view.
//! * Sonar ([`sonar`]): heading, speed, throttle, the propeller, the range
//!   switch lamps, the capacitor's segments, the ready lamps, the decoys.
//! * Fathometer ([`fathometer`]): the depth large, the rating, the water
//!   above and below, Moss's leg depth, the layers.
//! * Comms ([`comms`]): the RX and SIGNAL lamps, the speaker, the call and
//!   the fix's age (or the no-link text).
//! * Systems ([`systems`]): trim lamps, pumps, switch lamps, and a bar per
//!   gauge with its alarm marks and the exact value.
//!
//! The texts and tones are the HUD's own (`hud::panel_lines`), so the
//! console shows what the HUD showed, in the palette's colours.

use bevy::color::Alpha;
use bevy::math::{Rect, Vec2};
use bevy::prelude::Color;

use super::draw::{Align, Draw};
use super::layout::{ConsoleLayout, GLYPH_EM, Instrument, Slot};
use crate::hud::{HudLine, HudPanel, Tone, panel_lines};
use crate::palette::Palette;
use crate::perception::HudState;
use crate::perception::hud::{HudTrim, PumpActivity, SwitchLamp, WarningKind};
use crate::perception::impact::ImpactSeverity;

/// Line height as a multiple of the font size.
pub const LINE: f32 = 1.3;
/// The systems display's rows are at most this many font sizes apart.
pub const MAX_ROW: f32 = 2.6;

/// The palette's colours as the readouts use them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colours {
    /// Lit text on glass.
    pub screen: Color,
    /// Dim text on glass.
    pub dim: Color,
    /// Highlights.
    pub contact: Color,
    /// Cautions.
    pub caution: Color,
    /// Danger.
    pub danger: Color,
    /// OK lamps.
    pub ok: Color,
    /// An unlit lamp.
    pub lamp_off: Color,
    /// Engraved labels.
    pub label: Color,
    /// Text on a lit lamp.
    pub ink: Color,
    /// Empty bar track on glass.
    pub track: Color,
}

impl Colours {
    /// The readouts' colours from `p`.
    pub fn new(p: &Palette) -> Self {
        Self {
            screen: p.screen.color(),
            dim: p.screen_dim.color(),
            contact: p.contact.color(),
            caution: p.caution.color(),
            danger: p.danger.color(),
            ok: p.ok.color(),
            lamp_off: p.lamp_off.color(),
            label: p.label.color(),
            ink: p.console_shadow.color(),
            track: p.screen_dim.color().with_alpha(0.22),
        }
    }

    /// The colour of a HUD tone on glass.
    pub fn tone(&self, tone: Tone) -> Color {
        match tone {
            Tone::Normal => self.screen,
            Tone::Dim => self.dim,
            Tone::Warning => self.caution,
            Tone::Danger => self.danger,
        }
    }

    /// The fill of a lamp lit in `tone` (`Dim`: unlit).
    fn lamp(&self, tone: Tone) -> Color {
        match tone {
            Tone::Normal => self.ok,
            Tone::Dim => self.lamp_off,
            Tone::Warning => self.caution,
            Tone::Danger => self.danger,
        }
    }
}

/// The comms panel's state, as the plugin reads it from the guidance.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CommsReadout {
    /// Who speaks.
    pub speaker: String,
    /// The last call; `None` before the first fix.
    pub call: Option<String>,
    /// The fix's age, or the no-link text.
    pub fix: String,
    /// The link is up.
    pub link: bool,
    /// The call came in within `call_bright_s`.
    pub fresh: bool,
    /// The fix is older than `stale_s`.
    pub stale: bool,
    /// The picture's signal quality, `0..=1` (the slow-scan receiver).
    pub signal: f32,
}

/// The fathometer's readouts, as the plugin reads them.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FathometerReadout {
    /// Water above the hull, metres (`None`: no rock in range).
    pub above_m: Option<f32>,
    /// Water below the keel, metres.
    pub below_m: Option<f32>,
    /// The ceiling warning is on.
    pub ceiling_warning: bool,
    /// The floor warning is on.
    pub floor_warning: bool,
    /// The depth of Moss's leg (link up only).
    pub leg_m: Option<f32>,
    /// A thermocline above, at this depth.
    pub layer_above_m: Option<f32>,
    /// A thermocline below, at this depth.
    pub layer_below_m: Option<f32>,
}

/// One gauge of the systems panel.
#[derive(Debug, Clone, PartialEq)]
pub struct Gauge {
    /// Engraved label.
    pub label: &'static str,
    /// The exact value, as the HUD prints it.
    pub value: String,
    /// The bar's fill, `0..=1`.
    pub fill: f32,
    /// How it is lit.
    pub tone: Tone,
    /// Alarm marks on the bar: where (`0..=1`) and which level.
    pub marks: Vec<(f32, Tone)>,
}

/// Everything the panels show this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ConsoleData<'a> {
    /// The cockpit gauges.
    pub hud: &'a HudState,
    /// The comms panel.
    pub comms: CommsReadout,
    /// The fathometer's readouts.
    pub fathometer: FathometerReadout,
    /// The systems panel's bars.
    pub gauges: Vec<Gauge>,
    /// The scope's two ranges, metres: far, close.
    pub ranges_m: [u16; 2],
}

fn cols(n: f32, font: f32) -> f32 {
    n * GLYPH_EM * font
}

fn line_h(font: f32) -> f32 {
    (font * LINE).round()
}

/// A one-line text of size `px` centred vertically in `r`.
fn text_in(r: Rect, text: impl Into<String>, px: f32, color: Color, align: Align) -> Draw {
    let h = (px * 1.05).round();
    let y = (r.center().y - 0.5 * h).round();
    Draw::text(
        Rect::new(r.min.x, y, r.max.x, y + h),
        text,
        px,
        color,
        align,
    )
}

/// Row `i` (from 0) of height `lh` from the top of `r`.
fn row(r: Rect, i: f32, lh: f32) -> Rect {
    let y = r.min.y + i * lh;
    Rect::new(r.min.x, y, r.max.x, y + lh)
}

/// A lamp: a pill with `text` inside, lit in `tone` (`Dim`: unlit).
fn lamp(r: Rect, text: &str, font: f32, tone: Tone, c: &Colours) -> [Draw; 2] {
    let lit = tone != Tone::Dim;
    [
        Draw::Box {
            rect: r,
            fill: c.lamp(tone),
            border: Some(((0.08 * font).max(1.0), c.ink)),
            round: true,
        },
        text_in(
            r,
            text,
            (0.8 * font).round(),
            if lit { c.ink } else { c.label.with_alpha(0.55) },
            Align::Centre,
        ),
    ]
}

/// A label and a value on one row, as the HUD prints them.
fn hud_row(r: Rect, line: &HudLine, font: f32, c: &Colours) -> Vec<Draw> {
    if line.label.is_empty() && line.value.is_empty() {
        return Vec::new();
    }
    let split = r.min.x + cols(line.label.chars().count() as f32, font);
    vec![
        text_in(
            Rect::new(r.min.x, r.min.y, split.min(r.max.x), r.max.y),
            line.label.trim_end(),
            font,
            c.dim,
            Align::Left,
        ),
        text_in(
            Rect::new(split.min(r.max.x), r.min.y, r.max.x, r.max.y),
            line.value.clone(),
            font,
            c.tone(line.tone),
            Align::Left,
        ),
    ]
}

/// The glass of a slot's readout area (the backdrop draws it, the readouts
/// write on it): the sonar's and the fathometer's whole aside; the comms
/// aside under its row of lamps. `None` for the others.
pub fn readout_glass(instrument: Instrument, aside: Rect, font: f32) -> Option<Rect> {
    match instrument {
        Instrument::Sonar | Instrument::Fathometer => Some(aside),
        Instrument::Comms => {
            let top = aside.min.y + comms_lamp_row(font) + (0.5 * font).round();
            (top < aside.max.y).then(|| Rect::new(aside.min.x, top, aside.max.x, aside.max.y))
        }
        Instrument::Btr | Instrument::Systems => None,
    }
}

/// Height of the comms panel's lamp row.
fn comms_lamp_row(font: f32) -> f32 {
    (1.4 * font).round()
}

/// The engraved titles of every panel (and the CONSOLE tile).
pub fn titles(layout: &ConsoleLayout, c: &Colours) -> Vec<Draw> {
    let mut out: Vec<Draw> = layout
        .slots
        .iter()
        .map(|s| {
            let title = if s.tile {
                s.instrument.tile_title()
            } else {
                s.instrument.title()
            };
            text_in(
                s.title,
                title,
                (s.font_px * 1.1).round(),
                c.label,
                Align::Centre,
            )
        })
        .collect();
    if let Some((_, plate)) = layout.console_tile {
        let font = layout
            .slots
            .iter()
            .find(|s| s.tile)
            .map_or(10.0, |s| s.font_px);
        out.push(text_in(
            plate,
            "CONSOLE",
            (font * 1.1).round(),
            c.label,
            Align::Centre,
        ));
    }
    out
}

/// The lamps of the annunciator, right to left: what each says and how it
/// is lit for `hud`.
pub fn warning_lamps(hud: &HudState) -> Vec<(&'static str, Tone)> {
    let tone = |kind| Tone::of(hud.warning(kind));
    let impact = match hud.impact {
        Some(i) if i.severity == ImpactSeverity::Damaging => Tone::Danger,
        Some(_) => Tone::Warning,
        None => Tone::Dim,
    };
    let lit = |t: Tone| if t == Tone::Normal { Tone::Dim } else { t };
    vec![
        ("BATT", lit(tone(WarningKind::Battery))),
        ("O2", lit(tone(WarningKind::Oxygen))),
        ("CO2", lit(tone(WarningKind::Co2))),
        ("HULL", lit(tone(WarningKind::Hull))),
        ("COLD", lit(tone(WarningKind::Temperature))),
        ("DEPTH", lit(tone(WarningKind::OverDepth))),
        ("IMPACT", impact),
    ]
}

/// The annunciator strip: cargo and prompt, the alarms in words, the lamps.
pub fn annunciator(rect: Rect, font: f32, hud: &HudState, c: &Colours) -> Vec<Draw> {
    let mut out = Vec::new();
    let pad = (0.6 * font).round();
    let inner = Rect::new(rect.min.x + pad, rect.min.y, rect.max.x - pad, rect.max.y);
    // The lamps, from the right.
    let lamp_h = (rect.height() * 0.62).round();
    let gap = (0.4 * font).round();
    let mut x = inner.max.x;
    for (text, tone) in warning_lamps(hud).into_iter().rev() {
        let w = cols(text.len() as f32 + 2.5, font).round();
        let y = (rect.center().y - 0.5 * lamp_h).round();
        let r = Rect::new(x - w, y, x, y + lamp_h);
        out.extend(lamp(r, text, font, tone, c));
        x -= w + gap;
    }
    let lamps_left = x;
    // The cargo line and the prompt, from the left.
    let trim = panel_lines(HudPanel::Trim, hud);
    let mut left = inner.min.x;
    for line in trim.iter().skip(2) {
        let text = format!("{}{}", line.label, line.value);
        if text.trim().is_empty() {
            continue;
        }
        let w = cols(text.chars().count() as f32 + 3.0, font);
        let r = Rect::new(left, rect.min.y, (left + w).min(lamps_left), rect.max.y);
        out.extend(hud_row(r, line, font, c));
        left += w;
    }
    // The alarms in words, between.
    let alerts: Vec<HudLine> = panel_lines(HudPanel::Alerts, hud)
        .into_iter()
        .filter(|l| !l.value.is_empty())
        .collect();
    let worst = alerts.iter().map(|l| l.tone).max_by_key(|t| match t {
        Tone::Danger => 3,
        Tone::Warning => 2,
        Tone::Normal => 1,
        Tone::Dim => 0,
    });
    if let Some(worst) = worst {
        let words = alerts
            .iter()
            .map(|l| l.value.trim_start_matches("! "))
            .collect::<Vec<_>>()
            .join("  ");
        let r = Rect::new(left + gap, rect.min.y, lamps_left - gap, rect.max.y);
        if r.width() > font {
            out.push(text_in(r, words, font, c.tone(worst), Align::Centre));
        }
    }
    out
}

/// The sonar's readouts in its aside (nothing on a tile).
pub fn sonar(slot: &Slot, data: &ConsoleData, c: &Colours) -> Vec<Draw> {
    let Some(aside) = slot.aside else {
        return Vec::new();
    };
    let f = slot.font_px;
    let lh = line_h(f);
    let pad = (0.6 * f).round();
    let r = Rect::new(
        aside.min.x + pad,
        aside.min.y + pad,
        aside.max.x - pad,
        aside.max.y - pad,
    );
    let hud = data.hud;
    let nav = panel_lines(HudPanel::Nav, hud);
    let mut out = Vec::new();
    // HDG, SPD, THROT, PROP.
    for (i, line) in nav.iter().skip(2).enumerate() {
        out.extend(hud_row(row(r, i as f32, lh), line, f, c));
    }
    // The range switch: two lamps, the one in use lit.
    let label_w = cols(7.0, f);
    let lamp_h = (0.95 * f).round();
    let lamp_row = |i: f32| {
        let rr = row(r, i, lh);
        let y = (rr.center().y - 0.5 * lamp_h).round();
        (rr, y)
    };
    let (rr, y) = lamp_row(5.0);
    out.push(text_in(rr, "RANGE", f, c.dim, Align::Left));
    let close = hud
        .scope_range_m
        .is_some_and(|m| m == data.ranges_m[1] && m != data.ranges_m[0]);
    let lamp_w = cols(4.5, f).round();
    for (k, m) in data.ranges_m.iter().enumerate() {
        let x = rr.min.x + label_w + k as f32 * (lamp_w + 0.3 * f);
        let on = (k == 1) == close;
        let lr = Rect::new(x, y, (x + lamp_w).min(r.max.x), y + lamp_h);
        out.push(Draw::Box {
            rect: lr,
            fill: if on { c.screen } else { c.track },
            border: None,
            round: false,
        });
        out.push(text_in(
            lr,
            m.to_string(),
            (0.85 * f).round(),
            if on { c.ink } else { c.dim },
            Align::Centre,
        ));
    }
    // The capacitor: its segments, lagging and quantised (P2-17).
    if let Some(g) = hud.sonar {
        let (rr, y) = lamp_row(6.0);
        out.push(text_in(rr, "SONAR", f, c.dim, Align::Left));
        let n = f32::from(g.segments.max(1));
        let span = (r.max.x - rr.min.x - label_w).max(0.0);
        let seg_gap = (0.15 * f).round().max(1.0);
        let seg_w = ((span - (n - 1.0) * seg_gap) / n).floor().max(1.0);
        for k in 0..g.segments {
            let x = rr.min.x + label_w + f32::from(k) * (seg_w + seg_gap);
            out.push(Draw::fill(
                Rect::new(x, y, x + seg_w, y + lamp_h),
                if k < g.lit { c.screen } else { c.track },
            ));
        }
        // Ready lamps, one per ping kind.
        let (rr, y) = lamp_row(7.0);
        out.push(text_in(rr, "READY", f, c.dim, Align::Left));
        for (k, (text, on)) in [("T", g.ready.tick), ("S", g.ready.sweep)]
            .into_iter()
            .enumerate()
        {
            let x = rr.min.x + label_w + k as f32 * (lamp_w + 0.3 * f);
            let lr = Rect::new(x, y, (x + lamp_w).min(r.max.x), y + lamp_h);
            out.extend(lamp(
                lr,
                text,
                f,
                if on { Tone::Normal } else { Tone::Dim },
                c,
            ));
        }
    }
    let systems = panel_lines(HudPanel::Systems, hud);
    if let Some(decoys) = systems.get(4) {
        out.extend(hud_row(row(r, 8.0, lh), decoys, f, c));
    }
    out.retain(|d| d.rect().max.y <= aside.max.y + 0.5);
    out
}

/// The fathometer's readouts in its aside (nothing on a tile).
pub fn fathometer(slot: &Slot, data: &ConsoleData, c: &Colours) -> Vec<Draw> {
    let Some(aside) = slot.aside else {
        return Vec::new();
    };
    let f = slot.font_px;
    let lh = line_h(f);
    let pad = (0.6 * f).round();
    let r = Rect::new(
        aside.min.x + pad,
        aside.min.y + pad,
        aside.max.x - pad,
        aside.max.y - pad,
    );
    let hud = data.hud;
    let fa = &data.fathometer;
    let nav = panel_lines(HudPanel::Nav, hud);
    let depth_tone = nav.first().map_or(Tone::Normal, |l| l.tone);
    let mut out = vec![text_in(row(r, 0.0, lh), "DEPTH  m", f, c.dim, Align::Left)];
    let big = (2.0 * f).round();
    let big_row = Rect::new(r.min.x, r.min.y + lh, r.max.x, r.min.y + lh + line_h(big));
    out.push(text_in(
        big_row,
        format!("{:.1}", hud.depth_m),
        big,
        c.tone(depth_tone),
        Align::Left,
    ));
    let base = (big_row.max.y - r.min.y) / lh + 0.3;
    let line = |label: &str, value: String, tone: Tone| HudLine {
        label: format!("{label:<6}"),
        value,
        tone,
    };
    let warn = |on: bool| if on { Tone::Warning } else { Tone::Normal };
    let rows = [
        line("RATED", format!("{:.0} m", hud.depth_rating_m), Tone::Dim),
        line(
            "ABOVE",
            or_dash(crate::fathometer::clearance_label(fa.above_m)),
            warn(fa.ceiling_warning),
        ),
        line(
            "BELOW",
            or_dash(crate::fathometer::clearance_label(fa.below_m)),
            warn(fa.floor_warning),
        ),
        match fa.leg_m {
            Some(d) => line("LEG", format!("{d:.0} m"), Tone::Normal),
            None => line("LEG", "---".into(), Tone::Dim),
        },
        layer_line("LYR UP", fa.layer_above_m, hud.depth_m),
        layer_line("LYR DN", fa.layer_below_m, hud.depth_m),
    ];
    for (i, l) in rows.iter().enumerate() {
        out.extend(hud_row(row(r, base + i as f32, lh), l, f, c));
    }
    out.retain(|d| d.rect().max.y <= aside.max.y + 0.5);
    out
}

fn or_dash(s: String) -> String {
    if s.is_empty() { "---".into() } else { s }
}

fn layer_line(label: &str, layer_m: Option<f32>, depth_m: f32) -> HudLine {
    match layer_m {
        Some(d) => HudLine {
            label: format!("{label:<7}"),
            value: format!("{:.0} m", (d - depth_m).abs()),
            tone: Tone::Warning,
        },
        None => HudLine::blank(),
    }
}

/// The comms panel's lamps and text (nothing on a tile).
pub fn comms(slot: &Slot, data: &ConsoleData, c: &Colours) -> Vec<Draw> {
    let Some(aside) = slot.aside else {
        return Vec::new();
    };
    let f = slot.font_px;
    let cm = &data.comms;
    let mut out = Vec::new();
    // The lamps, engraved labels beside them.
    let row_h = comms_lamp_row(f);
    let lamp_d = (0.9 * f).round();
    let y = (aside.min.y + 0.5 * (row_h - lamp_d)).round();
    let rx = if cm.link && cm.fresh {
        Tone::Normal
    } else {
        Tone::Dim
    };
    let signal = match (cm.link, cm.signal) {
        (false, _) => Tone::Danger,
        (true, s) if s < 0.8 => Tone::Warning,
        _ => Tone::Normal,
    };
    let mut x = aside.min.x;
    for (text, tone) in [("RX", rx), ("SIGNAL", signal)] {
        out.push(Draw::Box {
            rect: Rect::new(x, y, x + lamp_d, y + lamp_d),
            fill: c.lamp(tone),
            border: Some(((0.1 * f).max(1.0), c.ink)),
            round: true,
        });
        let w = cols(text.len() as f32 + 1.0, f);
        out.push(text_in(
            Rect::new(
                x + lamp_d + 0.4 * f,
                aside.min.y,
                x + lamp_d + 0.4 * f + w,
                aside.min.y + row_h,
            ),
            text,
            f,
            c.label,
            Align::Left,
        ));
        x += lamp_d + 0.4 * f + w + f;
    }
    let Some(glass) = readout_glass(Instrument::Comms, aside, f) else {
        return out;
    };
    let pad = (0.6 * f).round();
    let r = Rect::new(
        glass.min.x + pad,
        glass.min.y + pad,
        glass.max.x - pad,
        glass.max.y - pad,
    );
    let lh = line_h(f);
    out.push(text_in(
        row(r, 0.0, lh),
        cm.speaker.clone(),
        f,
        c.dim,
        Align::Left,
    ));
    if let Some(call) = &cm.call {
        let tone = if cm.fresh { c.contact } else { c.screen };
        let body = Rect::new(
            r.min.x,
            r.min.y + 1.2 * lh,
            r.max.x,
            (r.max.y - 1.2 * lh).max(r.min.y + 1.2 * lh),
        );
        out.push(Draw::Text {
            rect: body,
            text: call.clone(),
            px: f,
            color: tone,
            align: Align::Left,
            wrap: true,
        });
        let fix_tone = if !cm.link {
            c.caution
        } else if cm.stale {
            c.dim
        } else {
            c.screen
        };
        out.push(text_in(
            Rect::new(r.min.x, r.max.y - lh, r.max.x, r.max.y),
            cm.fix.clone(),
            f,
            fix_tone,
            Align::Left,
        ));
    }
    out
}

/// The systems display: trim, pumps and switch lamps on the left (when
/// there is room), a bar per gauge on the right. On a tile too, smaller.
pub fn systems(slot: &Slot, data: &ConsoleData, c: &Colours, focused: bool) -> Vec<Draw> {
    let s = slot.screen;
    let rows = data.gauges.len().max(6) as f32;
    let pad0 = (0.6 * slot.font_px).round();
    let room = (s.height() - 2.0 * pad0).max(1.0);
    // The font that fits the rows in the screen's height (larger when the
    // panel is focused and has the room), and rows at most `MAX_ROW` lines
    // apart, the block centred.
    let f = (slot.font_px * if focused { 1.4 } else { 1.0 })
        .min((room / (rows * LINE)).floor())
        .max(6.0)
        .round();
    let lh = (room / rows)
        .min(MAX_ROW * f)
        .floor()
        .max(line_h(f).min(room));
    let top = (s.min.y + pad0 + 0.5 * (room - rows * lh)).round();
    let pad = (0.6 * f).round();
    let r = Rect::new(s.min.x + pad, top, s.max.x - pad, top + rows * lh);
    let hud = data.hud;
    let mut out = Vec::new();
    let left_w = cols(20.0, f);
    let gauges_x = if r.width() >= cols(50.0, f) {
        out.extend(systems_left(
            Rect::new(r.min.x, r.min.y, r.min.x + left_w, r.max.y),
            hud,
            f,
            lh,
            c,
        ));
        r.min.x + left_w + 1.5 * f
    } else {
        r.min.x
    };
    let label_w = cols(6.0, f);
    let value_w = cols(9.0, f);
    let bar_h = (0.55 * f).round().max(2.0);
    for (i, g) in data.gauges.iter().enumerate() {
        let rr = row(Rect::new(gauges_x, r.min.y, r.max.x, r.max.y), i as f32, lh);
        out.push(text_in(
            Rect::new(rr.min.x, rr.min.y, rr.min.x + label_w, rr.max.y),
            g.label,
            f,
            c.dim,
            Align::Left,
        ));
        let bar_x0 = rr.min.x + label_w;
        let bar_x1 = (rr.max.x - value_w - 0.5 * f).max(bar_x0);
        let y = (rr.center().y - 0.5 * bar_h).round();
        let track = Rect::new(bar_x0, y, bar_x1, y + bar_h);
        out.push(Draw::fill(track, c.track));
        let fill = g.fill.clamp(0.0, 1.0);
        if fill > 0.0 {
            out.push(Draw::fill(
                Rect::new(bar_x0, y, bar_x0 + fill * track.width(), y + bar_h),
                c.tone(g.tone),
            ));
        }
        let mark_w = (0.12 * f).round().max(1.0);
        for (at, tone) in &g.marks {
            let x = (bar_x0 + at.clamp(0.0, 1.0) * track.width() - 0.5 * mark_w).round();
            out.push(Draw::fill(
                Rect::new(x, y - 0.35 * bar_h, x + mark_w, y + 1.35 * bar_h),
                c.tone(*tone),
            ));
        }
        out.push(text_in(
            Rect::new(bar_x1, rr.min.y, rr.max.x, rr.max.y),
            g.value.clone(),
            f,
            c.tone(g.tone),
            Align::Right,
        ));
    }
    out
}

/// Trim lamps, pumps and the switch lamps, in `r`.
fn systems_left(r: Rect, hud: &HudState, f: f32, lh: f32, c: &Colours) -> Vec<Draw> {
    let mut out = vec![text_in(row(r, 0.0, lh), "TRIM", f, c.dim, Align::Left)];
    let lamp_h = (0.95 * f).round().min(lh - 2.0).max(4.0);
    let gap = (0.3 * f).round();
    let w3 = ((r.width() - 2.0 * gap) / 3.0).floor();
    let rr = row(r, 1.0, lh);
    let y = (rr.center().y - 0.5 * lamp_h).round();
    for (k, (text, at)) in [
        ("POS", HudTrim::Positive),
        ("NEU", HudTrim::Neutral),
        ("NEG", HudTrim::Negative),
    ]
    .into_iter()
    .enumerate()
    {
        let x = r.min.x + k as f32 * (w3 + gap);
        let on = hud.trim == at;
        let lr = Rect::new(x, y, x + w3, y + lamp_h);
        out.push(Draw::fill(lr, if on { c.screen } else { c.track }));
        out.push(text_in(
            lr,
            text,
            (0.85 * f).round(),
            if on { c.ink } else { c.dim },
            Align::Centre,
        ));
    }
    let pumps = match hud.pumps {
        PumpActivity::Idle => ("IDLE", Tone::Dim),
        PumpActivity::Filling => ("FILLING", Tone::Normal),
        PumpActivity::Emptying => ("EMPTYING", Tone::Normal),
    };
    out.extend(hud_row(
        row(r, 2.0, lh),
        &HudLine {
            label: "PUMPS  ".into(),
            value: pumps.0.into(),
            tone: pumps.1,
        },
        f,
        c,
    ));
    let switch = |l: SwitchLamp| match l {
        SwitchLamp::On => Tone::Normal,
        SwitchLamp::Off => Tone::Dim,
        SwitchLamp::NoPower => Tone::Danger,
    };
    let lamps = [
        ("SCRUB", switch(hud.systems.scrubber)),
        ("HEAT", switch(hud.systems.heater)),
        ("THRUST", switch(hud.systems.thrusters)),
        (
            "SILENT",
            if hud.silent_running {
                Tone::Normal
            } else {
                Tone::Dim
            },
        ),
    ];
    let w2 = ((r.width() - gap) / 2.0).floor();
    for (k, (text, tone)) in lamps.into_iter().enumerate() {
        let rr = row(r, 3.5 + (k / 2) as f32 * 1.2, lh);
        let x = r.min.x + (k % 2) as f32 * (w2 + gap);
        let y = (rr.center().y - 0.5 * lamp_h).round();
        out.extend(lamp(Rect::new(x, y, x + w2, y + lamp_h), text, f, tone, c));
    }
    out
}

/// Every readout of `layout` for `data`.
pub fn all(layout: &ConsoleLayout, data: &ConsoleData, c: &Colours) -> Vec<Draw> {
    let mut out = titles(layout, c);
    out.extend(annunciator(
        layout.annunciator,
        layout.annunciator_font_px,
        data.hud,
        c,
    ));
    for slot in &layout.slots {
        out.extend(match slot.instrument {
            Instrument::Sonar => sonar(slot, data, c),
            Instrument::Fathometer => fathometer(slot, data, c),
            Instrument::Comms => comms(slot, data, c),
            Instrument::Systems => {
                systems(slot, data, c, layout.focused() == Some(Instrument::Systems))
            }
            Instrument::Btr => Vec::new(),
        });
    }
    out
}

/// The six gauges of the systems panel for `hud`, with alarm marks from
/// `t` and the load's full scale `max_load_w`.
pub fn gauges(hud: &HudState, t: &pinger_vessel::ResourceTuning) -> Vec<Gauge> {
    let life = panel_lines(HudPanel::Life, hud);
    let value = |i: usize| life.get(i).map_or_else(String::new, |l| l.value.clone());
    let tone = |i: usize| life.get(i).map_or(Tone::Normal, |l| l.tone);
    let marks = |a: &pinger_vessel::Thresholds, full: f32| {
        vec![
            (a.warning / full, Tone::Warning),
            (a.critical / full, Tone::Danger),
        ]
    };
    let co2_full = t
        .co2_alarms
        .failure
        .unwrap_or(t.co2_alarms.critical * 1.5)
        .max(f32::EPSILON);
    let temp_full = (t.heater_setpoint_c + 6.0).max(1.0);
    let max_load = (t.hotel_w
        + t.thruster_idle_w
        + t.thruster_max_w
        + t.scrubber_w
        + t.heater_w
        + t.manipulator_w)
        .max(1.0);
    vec![
        Gauge {
            label: "O2",
            value: value(2),
            fill: hud.o2_pct / 100.0,
            tone: tone(2),
            marks: marks(&t.oxygen_alarms, 100.0),
        },
        Gauge {
            label: "CO2",
            value: value(3),
            fill: hud.co2_pct / co2_full,
            tone: tone(3),
            marks: marks(&t.co2_alarms, co2_full),
        },
        Gauge {
            label: "TEMP",
            value: value(4),
            fill: hud.cabin_temp_c / temp_full,
            tone: tone(4),
            marks: marks(&t.temperature_alarms, temp_full),
        },
        Gauge {
            label: "BATT",
            value: value(0),
            fill: hud.battery_pct / 100.0,
            tone: tone(0),
            marks: marks(&t.battery_alarms, 100.0),
        },
        Gauge {
            label: "LOAD",
            value: value(1),
            fill: hud.power_w as f32 / max_load,
            tone: Tone::Dim,
            marks: Vec::new(),
        },
        Gauge {
            label: "HULL",
            value: value(5),
            fill: hud.hull_pct / 100.0,
            tone: tone(5),
            marks: marks(&t.hull_alarms, 100.0),
        },
    ]
}

/// Whether `px` is inside the target of `layout` (for tests and clipping).
pub fn on_target(layout: &ConsoleLayout, r: Rect) -> bool {
    r.min.x >= -0.5
        && r.min.y >= -0.5
        && r.max.x <= layout.viewport.x + 0.5
        && r.max.y <= layout.viewport.y + 0.5
        && r.min.cmple(r.max + Vec2::splat(0.01)).all()
}

#[cfg(test)]
mod tests {
    use pinger_agent_protocol::ConsoleView;
    use pinger_vessel::{ResourceTuning, Severity};

    use super::*;
    use crate::perception::hud::{HudImpact, HudWarning, SonarGauge, SonarReady};
    use crate::recorders::HudCargo;

    fn busy() -> HudState {
        HudState {
            depth_m: 3042.5,
            depth_rating_m: 3150.0,
            heading_deg: 45,
            speed_mps: 1.2,
            throttle_pct: 40,
            battery_pct: 22.0,
            o2_pct: 80.0,
            co2_pct: 2.4,
            cabin_temp_c: 12.0,
            hull_pct: 90.0,
            power_w: 900,
            warnings: vec![
                HudWarning {
                    kind: WarningKind::Battery,
                    severity: Severity::Warning,
                },
                HudWarning {
                    kind: WarningKind::Co2,
                    severity: Severity::Critical,
                },
            ],
            impact: Some(HudImpact {
                side: crate::perception::impact::ImpactSide::Bow,
                severity: ImpactSeverity::Damaging,
            }),
            sonar: Some(SonarGauge {
                segments: 8,
                lit: 5,
                ready: SonarReady {
                    tick: true,
                    sweep: false,
                },
            }),
            decoys: Some(3),
            scope_range_m: Some(80),
            cargo: Some(HudCargo {
                recorders: 1,
                recorders_total: 3,
                in_reach: true,
                ..HudCargo::default()
            }),
            ..HudState::default()
        }
    }

    fn data(hud: &HudState) -> ConsoleData<'_> {
        ConsoleData {
            hud,
            comms: CommsReadout {
                speaker: "MOSS".into(),
                call: Some("Head north-east, 130 metres, depth 3040.".into()),
                fix: "FIX 12 S OLD".into(),
                link: true,
                fresh: true,
                stale: false,
                signal: 1.0,
            },
            fathometer: FathometerReadout {
                above_m: Some(18.4),
                below_m: None,
                ceiling_warning: true,
                leg_m: Some(3040.0),
                layer_below_m: Some(3100.0),
                ..FathometerReadout::default()
            },
            gauges: gauges(hud, &ResourceTuning::default()),
            ranges_m: [220, 80],
        }
    }

    fn texts(d: &[Draw]) -> Vec<String> {
        d.iter()
            .filter_map(|d| match d {
                Draw::Text { text, .. } => Some(text.clone()),
                Draw::Box { .. } => None,
            })
            .collect()
    }

    #[test]
    fn every_readout_of_every_view_stays_on_the_target_and_on_its_panel() {
        let hud = busy();
        let c = Colours::new(&Palette::default());
        for size in [
            Vec2::new(1920.0, 1080.0),
            Vec2::new(1280.0, 720.0),
            Vec2::new(1680.0, 1050.0),
            Vec2::new(2560.0, 1080.0),
        ] {
            for view in ConsoleView::ALL {
                let l = ConsoleLayout::new(size, view);
                let d = data(&hud);
                for slot in &l.slots {
                    let draws = match slot.instrument {
                        Instrument::Sonar => sonar(slot, &d, &c),
                        Instrument::Fathometer => fathometer(slot, &d, &c),
                        Instrument::Comms => comms(slot, &d, &c),
                        Instrument::Systems => {
                            systems(slot, &d, &c, l.focused() == Some(Instrument::Systems))
                        }
                        Instrument::Btr => Vec::new(),
                    };
                    for draw in draws {
                        let r = draw.rect();
                        assert!(on_target(&l, r), "{size} {view:?}: {draw:?}");
                        let p = slot.panel;
                        assert!(
                            r.min.x >= p.min.x - 0.5
                                && r.max.x <= p.max.x + 0.5
                                && r.min.y >= p.min.y - 0.5
                                && r.max.y <= p.max.y + 0.5,
                            "{size} {view:?} {:?}: {draw:?} off {p:?}",
                            slot.instrument
                        );
                    }
                }
                for draw in annunciator(l.annunciator, l.annunciator_font_px, &hud, &c) {
                    let r = draw.rect();
                    let a = l.annunciator;
                    assert!(
                        r.min.x >= a.min.x - 0.5 && r.max.x <= a.max.x + 0.5,
                        "{size} {view:?}: {draw:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_annunciator_carries_the_cargo_the_prompt_and_every_alarm() {
        let hud = busy();
        let c = Colours::new(&Palette::default());
        let l = ConsoleLayout::new(Vec2::new(1280.0, 720.0), ConsoleView::Btr);
        let d = annunciator(l.annunciator, l.annunciator_font_px, &hud, &c);
        let t = texts(&d).join("|");
        assert!(t.contains("RECORD") && t.contains("1/3"), "{t}");
        assert!(t.contains("RECORDER IN REACH"), "{t}");
        assert!(
            t.contains("BATTERY LOW") && t.contains("CO2 CRITICAL"),
            "{t}"
        );
        assert!(t.contains("IMPACT BOW"), "{t}");
        // The lamps: battery amber, CO2 and the impact red, the rest dark.
        let lamps = warning_lamps(&hud);
        assert!(lamps.contains(&("BATT", Tone::Warning)));
        assert!(lamps.contains(&("CO2", Tone::Danger)));
        assert!(lamps.contains(&("IMPACT", Tone::Danger)));
        assert!(lamps.contains(&("O2", Tone::Dim)));
        let quiet = warning_lamps(&HudState::default());
        assert!(quiet.iter().all(|(_, t)| *t == Tone::Dim));
    }

    #[test]
    fn the_sonar_lights_the_range_in_use_and_the_ready_lamps() {
        let hud = busy();
        let c = Colours::new(&Palette::default());
        let l = ConsoleLayout::new(Vec2::new(1920.0, 1080.0), ConsoleView::Console);
        let d = sonar(l.slot(Instrument::Sonar), &data(&hud), &c);
        let t = texts(&d);
        for want in [
            "HDG", "045°", "+1.2 m/s", "+40%", "RANGE", "220", "80", "DECOYS", "3",
        ] {
            assert!(t.iter().any(|s| s == want), "{want} in {t:?}");
        }
        // The 80 m lamp is lit (screen colour), the 220 m one is not.
        let lit = d
            .iter()
            .filter(|d| matches!(d, Draw::Box { fill, .. } if *fill == c.screen))
            .count();
        // 5 lit capacitor segments and the lit range lamp.
        assert_eq!(lit, 6);
        // A tile has no readouts.
        let tiles = ConsoleLayout::new(Vec2::new(1920.0, 1080.0), ConsoleView::Btr);
        assert!(sonar(tiles.slot(Instrument::Sonar), &data(&hud), &c).is_empty());
    }

    #[test]
    fn the_fathometer_and_comms_say_what_the_strip_and_moss_know() {
        let hud = busy();
        let c = Colours::new(&Palette::default());
        let l = ConsoleLayout::new(Vec2::new(1920.0, 1080.0), ConsoleView::Console);
        let t = texts(&fathometer(l.slot(Instrument::Fathometer), &data(&hud), &c));
        for want in ["3042.5", "3150 m", "18 M", "---", "3040 m", "58 m"] {
            assert!(t.iter().any(|s| s == want), "{want} in {t:?}");
        }
        let t = texts(&comms(l.slot(Instrument::Comms), &data(&hud), &c));
        for want in ["RX", "SIGNAL", "MOSS", "FIX 12 S OLD"] {
            assert!(t.iter().any(|s| s == want), "{want} in {t:?}");
        }
        assert!(t.iter().any(|s| s.starts_with("Head north-east")));
    }

    #[test]
    fn the_gauges_mark_the_alarms_and_fill_with_the_value() {
        let hud = busy();
        let g = gauges(&hud, &ResourceTuning::default());
        let labels: Vec<_> = g.iter().map(|g| g.label).collect();
        assert_eq!(labels, ["O2", "CO2", "TEMP", "BATT", "LOAD", "HULL"]);
        let batt = &g[3];
        assert!((batt.fill - 0.22).abs() < 1e-5);
        assert_eq!(batt.tone, Tone::Warning);
        assert_eq!(batt.value, "22%");
        assert_eq!(
            batt.marks,
            vec![(0.25, Tone::Warning), (0.10, Tone::Danger)]
        );
        let co2 = &g[1];
        assert_eq!(co2.tone, Tone::Danger);
        assert!((co2.marks[0].0 - 0.4).abs() < 1e-5, "2 % of 5 %");
        assert!(g.iter().all(|g| (0.0..=1.0).contains(&g.fill)));
    }

    #[test]
    fn titles_sit_on_their_plates() {
        let c = Colours::new(&Palette::default());
        for view in ConsoleView::ALL {
            let l = ConsoleLayout::new(Vec2::new(1920.0, 1080.0), view);
            let t = titles(&l, &c);
            assert_eq!(t.len(), 5 + usize::from(l.console_tile.is_some()));
            for (d, s) in t.iter().zip(&l.slots) {
                assert!((d.rect().center().y - s.title.center().y).abs() < 1.0);
            }
        }
    }
}

//! The BTR's and the fathometer's axes and keys, and what the tiles show
//! (Q270, round 2): pure functions to [`Draw`]s, tested without a
//! renderer, like the rest of [`super::readouts`].
//!
//! * BTR ([`btr`]): time down the left of the record (`NOW` at the top,
//!   then every 10, 20 or 30 s to the record's real span, under the axis
//!   name `TIME`), true bearings every 45° along the bottom (`180` at both
//!   ends, `000` in the middle) with ticks, the axis name under them. A
//!   focused BTR adds 15° ticks and a key beside it ([`btr_key`]).
//! * Fathometer ([`fathometer`]): depths with ticks down the left, the
//!   three parts named on top (`PAST`, `NOW`, `AHEAD 156°`), seconds ago
//!   and metres ahead along the bottom (and where a wall closes the way),
//!   and the marked depths (`RATED`, `LEG`, `LAYER`) on the right, each at
//!   its line, never on top of one another.
//! * Tiles ([`tile`]): a form of each instrument that reads at tile size.
//!
//! The instruments draw only their pictures (`plot` of their slot); every
//! letter round them is drawn here, in the gutters the layout leaves.

use bevy::color::Alpha;
use bevy::math::Rect;
use bevy::prelude::Color;

use super::draw::{Align, Draw};
use super::layout::{GLYPH_EM, Instrument, Slot};
use super::readouts::{Colours, ConsoleData, LINE, line_h, row, text_in};
use crate::hud::{HudPanel, Tone, panel_lines};

/// Width of `text` at `px`, pixels (monospace).
fn text_w(text: &str, px: f32) -> f32 {
    (text.chars().count() as f32 * GLYPH_EM * px).ceil() + 2.0
}

/// A one-line text of `px` centred on `(x, y)`, kept inside `bounds`
/// across.
fn label_at(x: f32, y: f32, text: &str, px: f32, color: Color, bounds: Rect) -> Draw {
    let w = text_w(text, px);
    let x0 = (x - 0.5 * w)
        .min(bounds.max.x - w)
        .max(bounds.min.x)
        .round();
    let h = (px * 1.05).round();
    let y0 = (y - 0.5 * h).round();
    Draw::text(
        Rect::new(x0, y0, x0 + w, y0 + h),
        text,
        px,
        color,
        Align::Left,
    )
}

/// A one-line text of `px` ending at `x`, centred on `y`.
fn label_left_of(x: f32, y: f32, text: &str, px: f32, color: Color) -> Draw {
    let w = text_w(text, px);
    let h = (px * 1.05).round();
    let y0 = (y - 0.5 * h).round();
    Draw::text(
        Rect::new((x - w).round(), y0, x.round(), y0 + h),
        text,
        px,
        color,
        Align::Right,
    )
}

/// A one-line text of `px` starting at `x`, centred on `y`.
fn label_right_of(x: f32, y: f32, text: &str, px: f32, color: Color) -> Draw {
    let w = text_w(text, px);
    let h = (px * 1.05).round();
    let y0 = (y - 0.5 * h).round();
    Draw::text(
        Rect::new(x.round(), y0, (x + w).round(), y0 + h),
        text,
        px,
        color,
        Align::Left,
    )
}

/// A line across from `x0` to `x1` at `y`, `w` thick.
fn hline(x0: f32, x1: f32, y: f32, w: f32, color: Color) -> Draw {
    let y0 = (y - 0.5 * w).round();
    Draw::fill(
        Rect::new(x0.round(), y0, x1.round().max(x0.round() + 1.0), y0 + w),
        color,
    )
}

/// A line down from `y0` to `y1` at `x`, `w` thick.
fn vline(x: f32, y0: f32, y1: f32, w: f32, color: Color) -> Draw {
    let x0 = (x - 0.5 * w).round();
    Draw::fill(
        Rect::new(x0, y0.round(), x0 + w, y1.round().max(y0.round() + 1.0)),
        color,
    )
}

/// The text size that fits `rows` lines of `cols` columns in `r`, from
/// `base` up to half as large again (a tile's readouts use the room).
fn fit(r: Rect, rows: f32, cols: f32, base: f32) -> f32 {
    (1.5 * base)
        .min(r.height() / (rows * LINE))
        .min(r.width() / (cols * GLYPH_EM))
        .max(base)
        .round()
}

/// The width of the axes' lines and ticks for lettering `l` px high.
fn line_w(l: f32) -> f32 {
    (0.09 * l).round().max(1.0)
}

/// The finest of `steps` at least `min_px` apart at `px_per_unit`.
fn step_for(steps: &[f32], px_per_unit: f32, min_px: f32) -> f32 {
    steps
        .iter()
        .copied()
        .find(|s| s * px_per_unit >= min_px)
        .unwrap_or(*steps.last().unwrap_or(&1.0))
}

/// The BTR's axes round its record (`plot`), in its screen's gutters
/// (nothing on a tile). `focus`: 15° ticks and the long axis name.
pub fn btr(slot: &Slot, data: &ConsoleData, c: &Colours, focus: bool) -> Vec<Draw> {
    if slot.tile || slot.plot == slot.screen {
        return Vec::new();
    }
    let (l, p, screen) = (slot.label_px, slot.plot, slot.screen);
    let lw = line_w(l);
    let mut out = Vec::new();
    let span = data.btr.history_s.max(1.0);
    // Time, down the left: now at the top.
    let px_per_s = p.height() / span;
    let step = step_for(&[10.0, 20.0, 30.0, 60.0, 120.0], px_per_s, 2.2 * l).min(span);
    let mut k = 0.0f32;
    while k * step <= span + 0.01 {
        let t = k * step;
        let y = p.min.y + t * px_per_s;
        out.push(hline(p.min.x - 0.55 * l, p.min.x, y, lw, c.dim));
        let text = if t == 0.0 {
            "NOW".to_owned()
        } else {
            format!("{t:.0} S")
        };
        out.push(label_left_of(p.min.x - 0.75 * l, y, &text, l, c.screen));
        // A short tick halfway to the next.
        let half = t + 0.5 * step;
        if half < span && 0.5 * step * px_per_s >= 6.0 {
            let y = p.min.y + half * px_per_s;
            out.push(hline(p.min.x - 0.3 * l, p.min.x, y, lw, c.dim));
        }
        k += 1.0;
    }
    out.push(label_left_of(
        p.min.x - 0.75 * l,
        p.min.y - 1.3 * l,
        "TIME",
        l,
        c.dim,
    ));
    // Bearings, along the bottom: 180 at both ends, north in the middle.
    let spacing = p.width() / 8.0;
    let every = if spacing >= text_w("000", l) + 0.4 * l {
        1
    } else {
        2
    };
    for k in 0..=8 {
        let x = p.min.x + p.width() * k as f32 / 8.0;
        out.push(vline(x, p.max.y, p.max.y + 0.45 * l, lw, c.dim));
        if k % every == 0 {
            let b = (180 + 45 * k) % 360;
            out.push(label_at(
                x,
                p.max.y + 1.05 * l,
                &format!("{b:03}"),
                l,
                c.screen,
                screen,
            ));
        }
    }
    if focus && spacing / 3.0 >= 6.0 {
        for k in (0..=24).filter(|k| k % 3 != 0) {
            let x = p.min.x + p.width() * k as f32 / 24.0;
            out.push(vline(x, p.max.y, p.max.y + 0.25 * l, lw, c.dim));
        }
    }
    // In full where a focused record is wide enough for it.
    let full = "TRUE BEARING, DEGREES (000 = NORTH)";
    let fits = slot.screen.width() >= full.len() as f32 * GLYPH_EM * l;
    let name = if focus && fits { full } else { "BEARING" };
    out.push(label_at(
        p.center().x,
        p.max.y + 2.4 * l,
        name,
        l,
        c.dim,
        screen,
    ));
    out
}

/// A key row: a swatch `sw` (drawn by `swatch`) and `text`.
fn key_row(
    r: Rect,
    f: f32,
    text: &str,
    c: &Colours,
    swatch: impl Fn(Rect) -> Vec<Draw>,
) -> Vec<Draw> {
    let sw_w = (2.5 * GLYPH_EM * f).round();
    let sw = Rect::new(
        r.min.x,
        r.center().y - 0.3 * f,
        r.min.x + sw_w,
        r.center().y + 0.3 * f,
    );
    let mut out = swatch(sw);
    out.push(text_in(
        Rect::new(sw.max.x + 0.6 * f, r.min.y, r.max.x, r.max.y),
        text,
        f,
        c.screen,
        Align::Left,
    ));
    out
}

/// A swatch filled with `color`.
fn solid(color: Color) -> impl Fn(Rect) -> Vec<Draw> {
    move |r| vec![Draw::fill(r, color)]
}

/// A swatch with a line of `color` through it.
fn rule(color: Color, w: f32) -> impl Fn(Rect) -> Vec<Draw> {
    move |r| vec![hline(r.min.x, r.max.x, r.center().y, w, color)]
}

/// The key beside a focused BTR: heading, span, and what the colours mean.
pub fn btr_key(slot: &Slot, data: &ConsoleData, c: &Colours) -> Vec<Draw> {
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
    let heading = (data.btr.heading_deg.round() as i32).rem_euclid(360);
    let mut out = vec![
        text_in(row(r, 0.0, lh), "HDG", f, c.dim, Align::Left),
        text_in(
            row(r, 0.0, lh),
            format!("{heading:03}\u{b0}"),
            f,
            c.screen,
            Align::Right,
        ),
        text_in(row(r, 1.0, lh), "SPAN", f, c.dim, Align::Left),
        text_in(
            row(r, 1.0, lh),
            format!("{:.0} S", data.btr.history_s),
            f,
            c.screen,
            Align::Right,
        ),
        text_in(row(r, 2.5, lh), "STRENGTH", f, c.dim, Align::Left),
    ];
    for (i, (text, colour)) in [
        ("FAINT", c.dim),
        ("CLEAR", c.screen),
        ("STRONG", c.contact),
        ("LOUD", c.danger),
    ]
    .into_iter()
    .enumerate()
    {
        out.extend(key_row(
            row(r, 3.5 + i as f32, lh),
            f,
            text,
            c,
            solid(colour),
        ));
    }
    for (i, text) in ["TOP MARK: OWN HEADING", "BEARING ONLY, NO RANGE"]
        .into_iter()
        .enumerate()
    {
        // A phone's key is too narrow for these.
        if text_w(text, f) <= r.width() {
            out.push(text_in(
                row(r, 8.0 + i as f32, lh),
                text,
                f,
                c.dim,
                Align::Left,
            ));
        }
    }
    out.retain(|d| d.rect().max.y <= aside.max.y + 0.5);
    out
}

/// The fathometer's axes round its strip (`plot`), in its screen's
/// gutters (nothing on a tile).
pub fn fathometer(slot: &Slot, data: &ConsoleData, c: &Colours) -> Vec<Draw> {
    if slot.tile || slot.plot == slot.screen {
        return Vec::new();
    }
    let fa = &data.fathometer;
    let (l, p, screen) = (slot.label_px, slot.plot, slot.screen);
    let lw = line_w(l);
    let mut out = Vec::new();
    let (top, bottom) = fa.range_m;
    let span = (bottom - top).max(1.0e-3);
    let px_per_m = p.height() / span;
    let y_of = |d: f32| p.min.y + (d - top) * px_per_m;

    // Depths down the left, the unit above them.
    let base = fa.label_step_m.max(1.0);
    let step = step_for(
        &[base, 2.0 * base, 5.0 * base, 10.0 * base],
        px_per_m,
        1.7 * l,
    );
    let mut d = (top / step).ceil() * step;
    while d <= bottom + 0.01 {
        let y = y_of(d);
        out.push(hline(p.min.x - 0.5 * l, p.min.x, y, lw, c.dim));
        if y - p.min.y >= 0.6 * l {
            out.push(label_left_of(
                p.min.x - 0.7 * l,
                y,
                &format!("{d:.0}"),
                l,
                c.screen,
            ));
        }
        let half = d + 0.5 * step;
        if half < bottom && 0.5 * step * px_per_m >= 6.0 {
            out.push(hline(p.min.x - 0.28 * l, p.min.x, y_of(half), lw, c.dim));
        }
        d += step;
    }
    out.push(label_left_of(
        p.min.x - 0.7 * l,
        p.min.y - 0.85 * l,
        "m",
        l,
        c.dim,
    ));

    // The three parts, named on top.
    let trace_x = p.min.x + fa.shares.0 * p.width();
    let ahead_x = p.min.x + fa.shares.1 * p.width();
    let name_y = p.min.y - 0.8 * l;
    let ahead_name = match fa.ahead_bearing_deg {
        Some(b) if text_w("AHEAD 000°", l) <= p.max.x - ahead_x => format!("AHEAD {b:03}°"),
        _ => "AHEAD".to_owned(),
    };
    for (x0, x1, name) in [
        (p.min.x, trace_x, "PAST".to_owned()),
        (trace_x, ahead_x, "NOW".to_owned()),
        (ahead_x, p.max.x, ahead_name),
    ] {
        if text_w(&name, l) <= (x1 - x0) + 0.2 * l {
            out.push(label_at(
                0.5 * (x0 + x1),
                name_y,
                &name,
                l,
                c.screen,
                screen,
            ));
        }
    }

    // Along the bottom: seconds ago under the past, metres ahead under
    // the look-ahead.
    let foot_y = p.max.y + 1.0 * l;
    let hist = fa.history_s.max(1.0);
    let past_w = trace_x - p.min.x;
    let x_ago = |s: f32| trace_x - s / hist * past_w;
    let tick_s = step_for(&[5.0, 10.0, 15.0, 30.0], past_w / hist, 6.0);
    let mut s = 0.0;
    while s <= hist + 0.01 {
        out.push(vline(x_ago(s), p.max.y, p.max.y + 0.3 * l, lw, c.dim));
        s += tick_s;
    }
    for secs in [hist, 0.5 * hist] {
        let text = format!("{secs:.0} S");
        if text_w(&text, l) * 1.2 < 0.5 * past_w {
            let d = label_at(
                x_ago(secs),
                foot_y,
                &text,
                l,
                c.screen,
                Rect::new(screen.min.x, p.min.y, trace_x, p.max.y),
            );
            out.push(vline(x_ago(secs), p.max.y, p.max.y + 0.45 * l, lw, c.dim));
            out.push(d);
        }
    }
    let ahead_w = (p.max.x - ahead_x).max(1.0);
    let scale = fa.ahead_scale_m.max(1.0);
    let x_ahead = |m: f32| ahead_x + m / scale * ahead_w;
    let tick_m = step_for(&[5.0, 10.0, 15.0, 30.0], ahead_w / scale, 6.0);
    let mut m = 0.0;
    while m <= scale + 0.01 {
        out.push(vline(x_ahead(m), p.max.y, p.max.y + 0.3 * l, lw, c.dim));
        m += tick_m;
    }
    let ahead_bounds = Rect::new(ahead_x, p.min.y, screen.max.x, p.max.y);
    let wall = fa.wall_m.filter(|w| *w <= scale).map(|w| {
        let text = format!("WALL {w:.0} M");
        let x = x_ahead(w);
        out.push(vline(x, p.max.y, p.max.y + 0.6 * l, lw.max(2.0), c.caution));
        label_at(x, foot_y, &text, l, c.caution, ahead_bounds)
    });
    for metres in [scale, 0.5 * scale] {
        let text = format!("{metres:.0} M");
        let d = label_at(x_ahead(metres), foot_y, &text, l, c.screen, ahead_bounds);
        let clear = wall
            .as_ref()
            .is_none_or(|w| !overlaps(w.rect(), d.rect(), 0.5 * l));
        if clear && text_w(&text, l) * 1.2 < 0.5 * ahead_w {
            out.push(vline(
                x_ahead(metres),
                p.max.y,
                p.max.y + 0.45 * l,
                lw,
                c.dim,
            ));
            out.push(d);
        }
    }
    out.extend(wall);

    // The marked depths, on the right, each at its line; a lower one
    // gives way to a higher one where they would touch.
    let mut marks: Vec<(f32, &str, Color)> = vec![(fa.crush_depth_m, "RATED", c.danger)];
    // Moss's leg off the strip: at the edge it lies beyond (where the
    // strip's chevron points).
    if let Some(leg) = fa.leg_m {
        marks.push((leg.clamp(top, bottom), "LEG", c.screen));
    }
    for t in &fa.thermoclines_m {
        marks.push((*t, "LAYER", c.caution));
    }
    // A layer off the strip: at the edge it lies beyond.
    for t in [fa.layer_above_m, fa.layer_below_m].into_iter().flatten() {
        if !(top..=bottom).contains(&t) {
            marks.push((t.clamp(top, bottom), "LAYER", c.caution));
        }
    }
    let mut placed: Vec<f32> = Vec::new();
    for (depth, text, colour) in marks {
        if !(top..=bottom).contains(&depth) {
            continue;
        }
        let y = y_of(depth).clamp(p.min.y + 0.55 * l, p.max.y - 0.55 * l);
        if placed.iter().any(|q| (q - y).abs() < 1.1 * l) {
            continue;
        }
        placed.push(y);
        let line_y = y_of(depth);
        out.push(hline(
            p.max.x,
            p.max.x + 0.45 * l,
            line_y,
            lw.max(2.0),
            colour,
        ));
        out.push(label_right_of(p.max.x + 0.55 * l, y, text, l, colour));
    }
    out
}

/// Whether `a` and `b` come within `margin` of each other.
fn overlaps(a: Rect, b: Rect, margin: f32) -> bool {
    a.min.x < b.max.x + margin
        && b.min.x < a.max.x + margin
        && a.min.y < b.max.y
        && b.min.y < a.max.y
}

/// The key under a focused sonar's readouts, from row `from` of `r`.
pub fn sonar_key(r: Rect, from: f32, f: f32, c: &Colours) -> Vec<Draw> {
    let lh = line_h(f);
    let w = (0.15 * f).round().max(2.0);
    let mut out = vec![text_in(row(r, from, lh), "KEY", f, c.dim, Align::Left)];
    let square = |colour: Color| {
        move |r: Rect| {
            let side = r.height();
            let sq = Rect::new(r.min.x, r.min.y, r.min.x + side, r.max.y);
            vec![Draw::Box {
                rect: sq,
                fill: Color::NONE,
                border: Some((w, colour)),
                round: false,
            }]
        }
    };
    let rows: [(&str, Box<dyn Fn(Rect) -> Vec<Draw>>); 4] = [
        ("ECHO", Box::new(solid(c.screen))),
        ("STRONG ECHO", Box::new(solid(c.contact))),
        ("GHOST CONTOUR", Box::new(solid(c.caution))),
        ("MOSS'S NEXT LEG", Box::new(square(c.contact))),
    ];
    for (i, (text, swatch)) in rows.into_iter().enumerate() {
        out.extend(key_row(
            row(r, from + 1.0 + i as f32, lh),
            f,
            text,
            c,
            swatch,
        ));
    }
    out
}

/// The key under a focused fathometer's readouts, from row `from` of `r`.
pub fn fathometer_key(r: Rect, from: f32, f: f32, c: &Colours) -> Vec<Draw> {
    let lh = line_h(f);
    // The swatch and the gap beside it take three and a half columns.
    let full = "ROCK (HATCHED)";
    let fits = text_w(full, f) + 3.5 * GLYPH_EM * f <= r.width();
    let rock = if fits { full } else { "ROCK" };
    let w = (0.15 * f).round().max(2.0);
    let mut out = vec![text_in(row(r, from, lh), "KEY", f, c.dim, Align::Left)];
    let rows: [(&str, Box<dyn Fn(Rect) -> Vec<Draw>>); 7] = [
        (rock, Box::new(solid(c.dim.with_alpha(0.55)))),
        ("WARM WATER", Box::new(solid(c.warm.with_alpha(0.45)))),
        ("COLD WATER", Box::new(solid(c.cold.with_alpha(0.6)))),
        ("LAYER", Box::new(rule(c.caution, w))),
        ("RATED DEPTH", Box::new(rule(c.danger, w))),
        ("MOSS'S LEG DEPTH", Box::new(rule(c.screen, w))),
        ("YOUR DEPTH TRACK", Box::new(rule(c.dim, w))),
    ];
    for (i, (text, swatch)) in rows.into_iter().enumerate() {
        out.extend(key_row(
            row(r, from + 1.0 + i as f32, lh),
            f,
            text,
            c,
            swatch,
        ));
    }
    out
}

/// What a tile shows beside (or instead of) its live picture: a few
/// readouts that read at tile size. The BTR's record fills its tile alone.
pub fn tile(slot: &Slot, data: &ConsoleData, c: &Colours) -> Vec<Draw> {
    if !slot.tile {
        return Vec::new();
    }
    match slot.instrument {
        Instrument::Systems => systems_tile(slot, data, c),
        Instrument::Btr => Vec::new(),
        Instrument::Sonar | Instrument::Fathometer | Instrument::Comms => {
            let Some(aside) = slot.aside else {
                return Vec::new();
            };
            let pad = (0.5 * slot.font_px).round();
            let r = Rect::new(
                aside.min.x + pad,
                aside.min.y + pad,
                aside.max.x - pad,
                aside.max.y - pad,
            );
            let f = match slot.instrument {
                Instrument::Sonar => fit(r, 3.2, 13.0, slot.font_px),
                Instrument::Fathometer => fit(r, 4.8, 10.0, slot.font_px),
                _ => fit(r, 6.0, 19.0, slot.font_px),
            };
            let lh = line_h(f);
            let hud = data.hud;
            let mut out = Vec::new();
            match slot.instrument {
                Instrument::Sonar => {
                    let nav = panel_lines(HudPanel::Nav, hud);
                    let value = |i: usize| nav.get(i).map_or_else(String::new, |l| l.value.clone());
                    let range = hud
                        .scope_range_m
                        .map_or_else(|| "---".to_owned(), |m| format!("{m} M"));
                    for (i, (k, v)) in [("HDG", value(2)), ("SPD", value(3)), ("RNG", range)]
                        .into_iter()
                        .enumerate()
                    {
                        out.push(text_in(row(r, i as f32, lh), k, f, c.dim, Align::Left));
                        out.push(text_in(row(r, i as f32, lh), v, f, c.screen, Align::Right));
                    }
                }
                Instrument::Fathometer => {
                    let fa = &data.fathometer;
                    let big = (1.5 * f).round().min(r.width() / (7.0 * GLYPH_EM)).max(f);
                    out.push(text_in(row(r, 0.0, lh), "DEPTH m", f, c.dim, Align::Left));
                    out.push(text_in(
                        Rect::new(r.min.x, r.min.y + lh, r.max.x, r.min.y + lh + line_h(big)),
                        format!("{:.0}", hud.depth_m),
                        big,
                        c.screen,
                        Align::Left,
                    ));
                    let y = r.min.y + lh + line_h(big);
                    let rows = Rect::new(r.min.x, y, r.max.x, r.max.y);
                    let clear = |m: Option<f32>| {
                        let s = crate::fathometer::clearance_label(m);
                        if s.is_empty() { "---".to_owned() } else { s }
                    };
                    for (i, (k, v, warn)) in [
                        ("ABOVE", clear(fa.above_m), fa.ceiling_warning),
                        ("BELOW", clear(fa.below_m), fa.floor_warning),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        out.push(text_in(row(rows, i as f32, lh), k, f, c.dim, Align::Left));
                        out.push(text_in(
                            row(rows, i as f32, lh),
                            v,
                            f,
                            if warn { c.caution } else { c.screen },
                            Align::Right,
                        ));
                    }
                }
                _ => {
                    let cm = &data.comms;
                    out.push(text_in(
                        row(r, 0.0, lh),
                        cm.speaker.clone(),
                        f,
                        c.dim,
                        Align::Left,
                    ));
                    // As on the panel: while Moss says a voiced line it is
                    // the subtitle, in place of the call (Q298: with the
                    // sonar up large the tile is where his words are read).
                    let (text, colour) = match (cm.said.as_ref().or(cm.call.as_ref()), cm.link) {
                        (_, false) => (cm.fix.clone(), c.caution),
                        (Some(call), true) => (
                            call.clone(),
                            if cm.fresh || cm.said.is_some() {
                                c.contact
                            } else {
                                c.screen
                            },
                        ),
                        (None, true) => (String::new(), c.screen),
                    };
                    out.push(Draw::Text {
                        rect: Rect::new(r.min.x, r.min.y + lh, r.max.x, r.max.y),
                        text,
                        px: f,
                        color: colour,
                        align: Align::Left,
                        wrap: true,
                    });
                }
            }
            out.retain(|d| d.rect().max.y <= aside.max.y + 0.5);
            out
        }
    }
}

/// The systems tile: the six gauges, two columns of three, each a label,
/// a bar and the value.
fn systems_tile(slot: &Slot, data: &ConsoleData, c: &Colours) -> Vec<Draw> {
    let s = slot.screen;
    let pad = (0.5 * slot.font_px).round();
    let r = Rect::new(s.min.x + pad, s.min.y + pad, s.max.x - pad, s.max.y - pad);
    let rows = 3.0;
    // Each column: a label, a short bar and the value, 16 columns.
    let f = fit(r, rows, 33.0, slot.font_px)
        .min((r.height() / (rows * LINE)).floor())
        .max(slot.floor_px);
    let lh = (r.height() / rows).floor();
    let col_gap = f;
    let col_w = ((r.width() - col_gap) / 2.0).floor();
    let bar_h = (0.45 * f).round().max(2.0);
    let mut out = Vec::new();
    for (i, g) in data.gauges.iter().take(6).enumerate() {
        let (col, rw) = ((i / 3) as f32, (i % 3) as f32);
        let x0 = r.min.x + col * (col_w + col_gap);
        let cell = Rect::new(x0, r.min.y + rw * lh, x0 + col_w, r.min.y + (rw + 1.0) * lh);
        let label_w = (4.5 * GLYPH_EM * f).round();
        let value_w = (6.5 * GLYPH_EM * f).round();
        out.push(text_in(
            Rect::new(cell.min.x, cell.min.y, cell.min.x + label_w, cell.max.y),
            g.label,
            f,
            c.dim,
            Align::Left,
        ));
        out.push(text_in(
            Rect::new(cell.max.x - value_w, cell.min.y, cell.max.x, cell.max.y),
            g.value.clone(),
            f,
            c.tone(g.tone),
            Align::Right,
        ));
        let bx0 = cell.min.x + label_w;
        let bx1 = cell.max.x - value_w - 0.3 * f;
        // On a phone's narrow panel the numbers have to do.
        if bx1 - bx0 < 1.2 * f {
            continue;
        }
        let y = (cell.center().y - 0.5 * bar_h).round();
        out.push(Draw::fill(Rect::new(bx0, y, bx1, y + bar_h), c.track));
        let fill = g.fill.clamp(0.0, 1.0);
        if fill > 0.0 {
            let tone = if g.tone == Tone::Dim {
                c.dim
            } else {
                c.tone(g.tone)
            };
            out.push(Draw::fill(
                Rect::new(bx0, y, bx0 + fill * (bx1 - bx0), y + bar_h),
                tone,
            ));
        }
    }
    out
}

/// The CONSOLE tile's caption under its map, and the focused
/// instrument's place on the map marked.
pub fn console_tile(caption: Rect, here: Option<Rect>, px: f32, c: &Colours) -> Vec<Draw> {
    let text = "< BACK TO CONSOLE";
    let px = (1.3 * px)
        .min(caption.width() / (text.len() as f32 * GLYPH_EM))
        .max(px)
        .round();
    let mut out = vec![text_in(caption, text, px, c.screen, Align::Centre)];
    if let Some(h) = here {
        let w = (0.12 * px).round().max(1.0);
        out.push(Draw::Box {
            rect: h,
            fill: c.screen.with_alpha(0.18),
            border: Some((w, c.screen)),
            round: false,
        });
    }
    out
}

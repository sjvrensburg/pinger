//! The console on a phone (Q332): the instruments that fit between the touch
//! controls ([`TouchLayout::main`]), without panels' titles.
//!
//! * **The console view** is a view to fly by: the scope as large as it goes,
//!   beside it (on a phone held upright, under it) Moss's words, the
//!   fathometer and the six gauges, each in its tile form.
//! * **A focus view** is one instrument large, with the scope kept beside it
//!   as a tile (nobody flies blind to read a gauge) and Moss's words.
//!
//! What a view has no room for is a slot without any size
//! ([`Slot::hidden`]): nothing is drawn for it.

use bevy::math::{Rect, Vec2};
use pinger_agent_protocol::ConsoleView;

use super::layout::{
    ConsoleLayout, Instrument, PORTRAIT_ASPECT, PanelMetrics, Slot, full_slot, snap, tile_slot,
};
use crate::touch::{Form, TouchLayout};

/// The panels' text on a phone, CSS pixels at [`Form::scale`] 1.
const FONT_PX: f32 = 16.0;
/// The smallest text.
const FLOOR_PX: f32 = 13.0;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x, y, x + w.max(0.0), y + h.max(0.0))
}

/// `r` in two, `at` its left (`true`) or top part's share, `gap` between.
fn split(r: Rect, share: f32, gap: f32, across: bool) -> (Rect, Rect) {
    if across {
        let w = ((r.width() - gap) * share).round();
        (
            rect(r.min.x, r.min.y, w, r.height()),
            Rect::new(r.min.x + w + gap, r.min.y, r.max.x, r.max.y),
        )
    } else {
        let h = ((r.height() - gap) * share).round();
        (
            rect(r.min.x, r.min.y, r.width(), h),
            Rect::new(r.min.x, r.min.y + h + gap, r.max.x, r.max.y),
        )
    }
}

/// The scope alone, square, in the middle of `r`; its readouts, if any, on
/// `aside`.
fn scope(r: Rect, aside: Option<Rect>, m: PanelMetrics) -> Slot {
    let side = r.width().min(r.height());
    let panel = snap(Rect::from_center_size(r.center(), Vec2::splat(side)));
    let screen = snap(m.content(panel));
    Slot {
        panel,
        screen,
        plot: screen,
        aside: aside.map(|a| snap(m.content(a))),
        ..Slot::hidden(Instrument::Sonar, m)
    }
}

/// Moss's words on `r`, his picture beside them where there is room.
fn words(r: Rect, m: PanelMetrics) -> Slot {
    let content = m.content(r);
    let gap = m.gap();
    let h = content
        .height()
        .min(0.36 * content.width() / PORTRAIT_ASPECT);
    let picture = (content.width() - h * PORTRAIT_ASPECT - gap >= m.cols(22.0))
        .then(|| rect(content.min.x, content.min.y, h * PORTRAIT_ASPECT, h));
    let screen = picture.unwrap_or_default();
    let aside = Rect::new(
        picture.map_or(content.min.x, |p| p.max.x + gap),
        content.min.y,
        content.max.x,
        content.max.y,
    );
    Slot {
        panel: snap(r),
        screen: snap(screen),
        plot: snap(screen),
        aside: Some(snap(aside)),
        tile: true,
        ..Slot::hidden(Instrument::Comms, m)
    }
}

/// The console for `touch` (a phone's) showing `view`.
pub(super) fn layout(touch: &TouchLayout, view: ConsoleView) -> ConsoleLayout {
    let k = touch.form.scale(touch.viewport);
    let floor = (FLOOR_PX * k).round().max(11.0);
    let font = (FONT_PX * k).round().max(floor);
    let m = PanelMetrics::bare(font, floor);
    let small = PanelMetrics::bare(floor, floor);
    let gap = touch.gap;
    let main = touch.main;
    let wide = touch.form == Form::PhoneWide;
    let (w, h) = (main.width(), main.height());
    let mut slots = Instrument::ALL.map(|i| Slot::hidden(i, m));
    let mut put = |s: Slot| slots[s.instrument.index()] = s;
    match (Instrument::of(view), wide) {
        // Flying, on its side: the scope, and a column of three.
        (None, true) => {
            let side = h.min(w - gap - 128.0 * k);
            let (left, column) = split(main, side / (w - gap), gap, true);
            put(scope(left, None, m));
            let (comms, rest) = split(column, 0.4, gap, false);
            let (depth, life) = split(rest, 0.58, gap, false);
            put(words(comms, m));
            put(tile_slot(Instrument::Fathometer, depth, small));
            put(tile_slot(Instrument::Systems, life, small));
        }
        // Flying, upright: the scope over two rows, or with too little height
        // for that the fathometer beside it.
        (None, false) => {
            if h - w >= 170.0 * k {
                let (top, rest) = split(main, w / (h - gap), gap, false);
                put(scope(top, None, small));
                let (comms, row) = split(rest, 0.45, gap, false);
                let (depth, life) = split(row, 0.44, gap, true);
                put(words(comms, m));
                put(tile_slot(Instrument::Fathometer, depth, m));
                put(tile_slot(Instrument::Systems, life, small));
            } else {
                let under = (0.28 * h).max(96.0 * k);
                let side = (h - gap - under).min(w - gap - 88.0 * k);
                let (top, row) = split(main, side / (h - gap), gap, false);
                let (left, depth) = split(top, side / (w - gap), gap, true);
                put(scope(left, None, small));
                put(column_strip(depth, m));
                let (comms, life) = split(row, 0.5, gap, true);
                put(words(comms, m));
                put(tile_slot(Instrument::Systems, life, small));
            }
        }
        // The scope with its readouts.
        (Some(Instrument::Sonar), _) => {
            let (r, readouts, comms) = if wide {
                let side = h.min(w - gap - 150.0 * k);
                let (left, column) = split(main, side / (w - gap), gap, true);
                let (readouts, comms) = split(column, 0.6, gap, false);
                (left, readouts, comms)
            } else {
                let side = w.min(h - gap - 96.0 * k);
                let (top, row) = split(main, side / (h - gap), gap, false);
                let (readouts, comms) = split(row, 0.48, gap, true);
                (top, readouts, comms)
            };
            put(scope(r, Some(readouts), if wide { m } else { small }));
            put(words(comms, m));
        }
        (Some(focused), _) => {
            let (large, tile, other) = if wide {
                let side = (0.3 * w).clamp(110.0 * k, 0.55 * h);
                let (large, column) = split(main, 1.0 - side / (w - gap), gap, true);
                let (tile, other) = split(column, side / (h - gap), gap, false);
                (large, tile, other)
            } else {
                let side = (0.26 * h).clamp(100.0 * k, 0.4 * w);
                let (large, row) = split(main, 1.0 - side / (h - gap), gap, false);
                let (tile, other) = split(row, side / (w - gap), gap, true);
                (large, tile, other)
            };
            // A key beside it only where that leaves the picture enough.
            put(full_slot(focused, large, m, large.width() >= 330.0 * k));
            put(Slot {
                tile: true,
                ..scope(tile, None, small)
            });
            if focused == Instrument::Comms {
                put(tile_slot(Instrument::Fathometer, other, small));
            } else {
                put(words(other, m));
            }
        }
    }
    ConsoleLayout {
        viewport: touch.viewport,
        view,
        form: Some(touch.form),
        annunciator: touch.annunciator,
        annunciator_font_px: font,
        title_px: font,
        text_floor_px: floor,
        slots,
        console_tile: None,
    }
}

/// The fathometer in a narrow upright `panel`: the strip over its readouts.
fn column_strip(panel: Rect, m: PanelMetrics) -> Slot {
    let content = m.content(panel);
    let readouts = (5.4 * m.font * 1.3).min(0.6 * content.height());
    let (screen, aside) = split(
        content,
        1.0 - readouts / (content.height() - m.gap()).max(1.0),
        m.gap(),
        false,
    );
    Slot {
        panel: snap(panel),
        screen: snap(screen),
        plot: snap(screen),
        aside: Some(snap(aside)),
        tile: true,
        ..Slot::hidden(Instrument::Fathometer, m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::touch::layout::tests::SCREENS;

    fn overlap(a: Rect, b: Rect) -> bool {
        a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
    }

    fn phones() -> impl Iterator<Item = Vec2> {
        SCREENS
            .into_iter()
            .filter(|(_, _, form)| *form != Form::Tablet)
            .map(|(w, h, _)| Vec2::new(w, h))
    }

    #[test]
    fn nothing_overlaps_or_leaves_the_middle_in_any_view_on_any_phone() {
        for size in phones() {
            let touch = TouchLayout::new(size, false);
            for view in ConsoleView::ALL {
                let l = ConsoleLayout::of(size, view, true);
                assert_eq!(l, layout(&touch, view));
                let areas: Vec<_> = l
                    .slots
                    .iter()
                    .filter(|s| !s.is_hidden())
                    .flat_map(|s| [Some(s.screen), s.aside].into_iter().flatten())
                    .filter(|r| !r.is_empty())
                    .collect();
                for (i, a) in areas.iter().enumerate() {
                    let m = touch.main;
                    assert!(
                        a.min.cmpge(m.min - 1.0).all() && a.max.cmple(m.max + 1.0).all(),
                        "{size} {view:?}: {a:?} leaves {m:?}"
                    );
                    assert!(
                        a.width() >= 24.0 && a.height() >= 24.0,
                        "{size} {view:?}: {a:?}"
                    );
                    for b in &areas[i + 1..] {
                        assert!(!overlap(*a, *b), "{size} {view:?}: {a:?} over {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_scope_and_moss_are_in_every_view() {
        for size in phones() {
            for view in ConsoleView::ALL {
                let l = ConsoleLayout::of(size, view, true);
                let sonar = l.slot(Instrument::Sonar);
                let least = if view == ConsoleView::Console || view == ConsoleView::Sonar {
                    0.46 * size.x.min(size.y)
                } else {
                    72.0
                };
                if view == ConsoleView::Sonar {
                    let flying = ConsoleLayout::of(size, ConsoleView::Console, true);
                    let flying = flying.slot(Instrument::Sonar).screen.width();
                    // Its readouts may take a little of it.
                    let large = sonar.screen.width();
                    assert!(large >= 0.9 * flying, "{size}: {large} under {flying}");
                }
                assert!(
                    sonar.screen.width() >= least,
                    "{size} {view:?}: {:?}",
                    sonar.screen
                );
                assert!((sonar.screen.width() - sonar.screen.height()).abs() < 2.0);
                let words = l.slot(Instrument::Comms).aside.expect("Moss's words");
                assert!(
                    words.width() >= 88.0 && words.height() >= 50.0,
                    "{size} {view:?}: {words:?}"
                );
                if let Some(focused) = Instrument::of(view) {
                    assert!(!l.slot(focused).tile && !l.slot(focused).is_hidden());
                }
            }
        }
    }

    #[test]
    fn a_tap_enlarges_an_instrument_and_a_second_one_goes_back() {
        for size in phones() {
            let fly = ConsoleLayout::of(size, ConsoleView::Console, true);
            for i in [
                Instrument::Sonar,
                Instrument::Fathometer,
                Instrument::Comms,
                Instrument::Systems,
            ] {
                let at = fly.slot(i).panel.center();
                assert_eq!(fly.hit(at), Some(i.view()), "{size} {i:?}");
            }
            for view in ConsoleView::ALL.into_iter().skip(1) {
                let l = ConsoleLayout::of(size, view, true);
                let focused = Instrument::of(view).expect("a focus view");
                let at = l.slot(focused).panel.center();
                assert_eq!(l.hit(at), Some(ConsoleView::Console), "{size} {view:?}");
                if focused != Instrument::Sonar {
                    let at = l.slot(Instrument::Sonar).panel.center();
                    assert_eq!(l.hit(at), Some(ConsoleView::Sonar));
                }
            }
        }
    }
}

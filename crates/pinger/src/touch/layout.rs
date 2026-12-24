//! Where the touch controls sit (Q332): pure geometry, tested without
//! rendering. [`TouchLayout::new`] takes the screen's size in logical (CSS)
//! pixels and picks one of three arrangements ([`Form`]).
//!
//! ```text
//! Tablet                          Phone on its side          Phone upright
//! +---------------------------+   +-----------------------+  +-------------+
//! |                           |   | annunciator           |  | annunciator |
//! |  the console as on a      |   |[views]|       |[  ][ ]|  |             |
//! |  desktop                  |   |[views]| main  |[  ][ ]|  |    main     |
//! |                           |   | (   ) |       |[  ][ ]|  |[views, menu]|
//! |(   )[ ][ ][ ][ ][ ][ ][ ] |   | (   ) |       |[  ][ ]|  | (   ) [ ][ ]|
//! |(   )[ ][ ][ ][ ][ ][ ][ ] |   +-----------------------+  | (   ) [ ][ ]|
//! +---------------------------+                              +-------------+
//! ```
//! The thumb stick is at the lower left, the pings under the right thumb. A
//! phone has no room for every control: the ones used rarely are on a second
//! page behind [`Button::More`]. What goes into `main` on a phone is
//! `console::phone`'s business.

use bevy::math::{Rect, Vec2};
use pinger_agent_protocol::ConsoleView;

/// The smallest side a control is meant to have, CSS pixels (about 9 mm of
/// glass at the usual 160 per inch is 57; the platform guides ask for 44).
pub const TARGET_PX: f32 = 44.0;
/// From this size, and lying on its side, a screen shows the whole console.
pub const TABLET_MIN: Vec2 = Vec2::new(940.0, 640.0);

/// The arrangement for a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Form {
    /// The whole console with the controls under it.
    Tablet,
    /// A phone on its side: the controls left and right of the instruments.
    PhoneWide,
    /// A phone (or a tablet) held upright: the controls under the instruments.
    PhoneTall,
}

impl Form {
    /// The arrangement for a screen of `size` logical pixels.
    pub fn of(size: Vec2) -> Self {
        if size.x >= TABLET_MIN.x && size.y >= TABLET_MIN.y && size.x >= 1.1 * size.y {
            Form::Tablet
        } else if size.x > size.y {
            Form::PhoneWide
        } else {
            Form::PhoneTall
        }
    }

    /// Sizes on a phone relative to a common one (844 × 334 of a browser on
    /// its side, 390 × 664 upright).
    pub fn scale(self, size: Vec2) -> f32 {
        match self {
            Form::Tablet => 1.0,
            Form::PhoneWide => (size.y / 330.0).min(size.x / 640.0).clamp(0.8, 1.6),
            Form::PhoneTall => (size.x / 390.0).min(size.y / 640.0).clamp(0.8, 1.6),
        }
    }
}

/// A control on the glass. What each one does is `input::touch`'s business.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    /// The short, all-round ping (`1`).
    Ping,
    /// The long ping ahead (`2`).
    Sweep,
    /// Trim one notch up (`R`).
    Rise,
    /// Hold this depth (`T`).
    Hold,
    /// Trim one notch down (`F`).
    Sink,
    /// The scope's range switch (`Tab`).
    Range,
    /// Silent running (`Q`).
    Quiet,
    /// The manipulator arm (`E`).
    Arm,
    /// The bottle of air (`O`).
    Air,
    /// A clatter charge (`G`).
    Decoy,
    /// Flood ballast (`V`).
    Flood,
    /// Blow ballast (`B`).
    Blow,
    /// The CO2 scrubber (`Z`).
    Scrub,
    /// The thrusters (`C`).
    Thrust,
    /// The accessibility bearing ring (`H`).
    Ring,
    /// The second page of controls, on a phone.
    More,
    /// The pause menu (`Esc`).
    Menu,
    /// A view of the console, on a phone.
    View(ConsoleView),
}

impl Button {
    /// Its label.
    pub fn label(self) -> &'static str {
        match self {
            Button::Ping => "PING",
            Button::Sweep => "SWEEP",
            Button::Rise => "RISE",
            Button::Hold => "HOLD",
            Button::Sink => "SINK",
            Button::Range => "RANGE",
            Button::Quiet => "QUIET",
            Button::Arm => "ARM",
            Button::Air => "AIR",
            Button::Decoy => "DECOY",
            Button::Flood => "FLOOD",
            Button::Blow => "BLOW",
            Button::Scrub => "SCRUB",
            Button::Thrust => "THRUST",
            Button::Ring => "RING",
            Button::More => "MORE",
            Button::Menu => "MENU",
            Button::View(v) => match v {
                ConsoleView::Console => "FLY",
                ConsoleView::Sonar => "SONAR",
                ConsoleView::Btr => "BTR",
                ConsoleView::Fathometer => "DEPTH",
                ConsoleView::Comms => "COMMS",
                ConsoleView::Systems => "LIFE",
            },
        }
    }
}

/// The view tabs, in the order they are shown.
const VIEWS: [Button; 6] = [
    Button::View(ConsoleView::Console),
    Button::View(ConsoleView::Sonar),
    Button::View(ConsoleView::Btr),
    Button::View(ConsoleView::Fathometer),
    Button::View(ConsoleView::Comms),
    Button::View(ConsoleView::Systems),
];

/// A phone's eight controls, two columns of four, row by row. The second
/// page puts nothing that costs the player anything where the pings were.
const PAGES: [[Button; 8]; 2] = [
    [
        Button::Range,
        Button::Quiet,
        Button::Rise,
        Button::Arm,
        Button::Hold,
        Button::Sweep,
        Button::Sink,
        Button::Ping,
    ],
    [
        Button::Decoy,
        Button::Quiet,
        Button::Blow,
        Button::Flood,
        Button::Air,
        Button::Thrust,
        Button::Scrub,
        Button::Ring,
    ],
];

/// A tablet's controls: columns of two (top, bottom) or one tall one.
const TABLET: [(Button, Option<Button>); 9] = [
    (Button::Menu, None),
    (Button::Scrub, Some(Button::Thrust)),
    (Button::Decoy, Some(Button::Ring)),
    (Button::Blow, Some(Button::Flood)),
    (Button::Air, Some(Button::Arm)),
    (Button::Range, Some(Button::Quiet)),
    (Button::Rise, Some(Button::Sink)),
    (Button::Hold, None),
    (Button::Sweep, Some(Button::Ping)),
];

/// Every rect of the touch controls for one screen. See the
/// [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct TouchLayout {
    /// The screen's size.
    pub viewport: Vec2,
    /// The arrangement.
    pub form: Form,
    /// The strip for the cargo line and the warning lamps. On a tablet the
    /// console has its own: empty.
    pub annunciator: Rect,
    /// Where the instruments go: on a tablet the whole console.
    pub main: Rect,
    /// The thumb stick (a square; the stick is the circle in it).
    pub stick: Rect,
    /// The buttons on show.
    pub buttons: Vec<(Button, Rect)>,
    /// The gap between controls.
    pub gap: f32,
    /// The labels' text size.
    pub font_px: f32,
}

fn at(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(
        x.round(),
        y.round(),
        (x + w).round().max(x.round()),
        (y + h).round().max(y.round()),
    )
}

/// `n` cells across `r`, `cols` to a row, filled row by row.
fn grid(r: Rect, n: usize, cols: usize, gap: f32) -> Vec<Rect> {
    let rows = n.div_ceil(cols);
    let w = (r.width() - (cols - 1) as f32 * gap) / cols as f32;
    let h = (r.height() - (rows - 1) as f32 * gap) / rows as f32;
    (0..n)
        .map(|i| {
            let (c, k) = ((i % cols) as f32, (i / cols) as f32);
            at(r.min.x + c * (w + gap), r.min.y + k * (h + gap), w, h)
        })
        .collect()
}

impl TouchLayout {
    /// The controls on a screen of `viewport` logical pixels; on a phone,
    /// with `more`, the second page.
    pub fn new(viewport: Vec2, more: bool) -> Self {
        let size = viewport.max(Vec2::splat(64.0));
        let form = Form::of(size);
        match form {
            Form::Tablet => Self::tablet(size),
            Form::PhoneWide => Self::phone_wide(size, more),
            Form::PhoneTall => Self::phone_tall(size, more),
        }
    }

    fn tablet(size: Vec2) -> Self {
        let gap = 8.0;
        let strip = (0.2 * size.y).clamp(132.0, 172.0).round();
        let top = size.y - strip;
        let h = strip - 1.5 * gap;
        let stick = at(gap, top, h, h);
        let columns = TABLET.len() as f32;
        let room = size.x - stick.max.x - 3.0 * gap;
        let w = ((room - (columns - 1.0) * gap) / columns).min(118.0);
        let left = size.x - gap - columns * w - (columns - 1.0) * gap;
        let half = 0.5 * (h - gap);
        let mut buttons = Vec::new();
        for (i, (upper, lower)) in TABLET.into_iter().enumerate() {
            let x = left + i as f32 * (w + gap);
            match lower {
                Some(lower) => {
                    buttons.push((upper, at(x, top, w, half)));
                    buttons.push((lower, at(x, top + half + gap, w, half)));
                }
                None => buttons.push((upper, at(x, top, w, h))),
            }
        }
        Self {
            viewport: size,
            form: Form::Tablet,
            annunciator: Rect::default(),
            main: Rect::new(0.0, 0.0, size.x, top - 0.5 * gap),
            stick,
            buttons,
            gap,
            font_px: 20.0,
        }
    }

    fn phone_wide(size: Vec2, more: bool) -> Self {
        let k = Form::PhoneWide.scale(size);
        let gap = (5.0 * k).round();
        let annunciator = at(gap, gap, size.x - 2.0 * gap, 22.0 * k);
        let top = annunciator.max.y + gap;
        let h = size.y - gap - top;
        let side = (0.18 * size.x).clamp(112.0, 160.0 * k).round();
        let stick_side = side.min(0.56 * h);
        let left = at(gap, top, side, h);
        let stick = at(
            left.center().x - 0.5 * stick_side,
            left.max.y - stick_side,
            stick_side,
            stick_side,
        );
        let tabs = Rect::new(left.min.x, top, left.max.x, stick.min.y - gap);
        let mut buttons: Vec<_> = VIEWS.into_iter().zip(grid(tabs, 6, 2, gap)).collect();
        let right = at(size.x - gap - side, top, side, h);
        let page = PAGES[usize::from(more)];
        let all = [Button::More, Button::Menu].into_iter().chain(page);
        buttons.extend(all.zip(grid(right, 10, 2, gap)));
        Self {
            viewport: size,
            form: Form::PhoneWide,
            annunciator,
            main: Rect::new(left.max.x + gap, top, right.min.x - gap, size.y - gap),
            stick,
            buttons,
            gap,
            font_px: (17.0 * k).round(),
        }
    }

    fn phone_tall(size: Vec2, more: bool) -> Self {
        let k = Form::PhoneTall.scale(size);
        let gap = (5.0 * k).round();
        let annunciator = at(gap, gap, size.x - 2.0 * gap, 22.0 * k);
        let w = size.x - 2.0 * gap;
        // Four rows of controls, and a row of tabs over them.
        let row = (45.0 * k).max(40.0);
        let h = 4.0 * row + 3.0 * gap;
        let top = size.y - gap - h;
        let stick_side = (0.42 * w).min(h);
        let stick = at(gap, size.y - gap - stick_side, stick_side, stick_side);
        let tabs = at(gap, top - gap - row, w, row);
        let tab_row = VIEWS.into_iter().chain([Button::More, Button::Menu]);
        let mut buttons: Vec<_> = tab_row.zip(grid(tabs, 8, 8, gap)).collect();
        let pad = Rect::new(stick.max.x + 2.0 * gap, top, size.x - gap, size.y - gap);
        let page = PAGES[usize::from(more)];
        buttons.extend(page.into_iter().zip(grid(pad, 8, 2, gap)));
        Self {
            viewport: size,
            form: Form::PhoneTall,
            annunciator,
            main: Rect::new(gap, annunciator.max.y + gap, size.x - gap, tabs.min.y - gap),
            stick,
            buttons,
            gap,
            font_px: (17.0 * k).round(),
        }
    }

    /// The button at `px`: the one under it, or the nearest one whose edge
    /// is within half a gap (a finger between two buttons means one of them).
    pub fn button_at(&self, px: Vec2) -> Option<Button> {
        let near = 0.5 * self.gap + 0.5;
        self.buttons
            .iter()
            .map(|(b, r)| (*b, px.distance(px.clamp(r.min, r.max))))
            .filter(|(_, d)| *d <= near)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(b, _)| b)
    }

    /// Where `button` is, if it is on show.
    pub fn rect_of(&self, button: Button) -> Option<Rect> {
        self.buttons.iter().find(|(b, _)| *b == button).map(|b| b.1)
    }

    /// Whether a finger set down at `px` takes the stick.
    pub fn on_stick(&self, px: Vec2) -> bool {
        self.stick.contains(px)
    }

    /// Where a finger at `px` that holds the stick wants to go: the way on
    /// the scope (`x` east, `y` north), as long as the share of full speed,
    /// `0..=1`. The finger may leave the stick; it then stays at the rim.
    pub fn stick_value(&self, px: Vec2) -> Vec2 {
        let d = (px - self.stick.center()) / (0.5 * self.stick.width().max(1.0));
        let push = ((d.length() - STICK_DEAD) / (STICK_REACH - STICK_DEAD)).clamp(0.0, 1.0);
        Vec2::new(d.x, -d.y).normalize_or_zero() * push
    }
}

/// The share of the stick's radius at which the sub is asked for full speed.
const STICK_REACH: f32 = 0.9;
/// The middle of the stick, where a resting finger asks for nothing.
const STICK_DEAD: f32 = 0.15;
/// Levers move in steps of this: a finger never lies quite still, and every
/// change is a line in a recording.
const LEVER_STEP: f32 = 0.05;
/// Nearer than this the bow is on course, degrees.
const ON_COURSE_DEG: f32 = 2.0;
/// Further off than this the yaw lever is at its end, degrees.
const HARD_OVER_DEG: f32 = 35.0;
/// The sub drives at the speed asked for while its bow is within the first of
/// these of the way to go, and only turns beyond the second, degrees.
const DRIVE_DEG: (f32, f32) = (25.0, 70.0);

/// The throttle and yaw levers that take a sub heading `heading_deg` where
/// the stick points ([`TouchLayout::stick_value`]).
///
/// The scope is north up, so a stick for ahead and astern works backwards
/// whenever the sub heads south (the lead, 2026-12-24): this one points where
/// to go on the scope, and the sub turns its bow there and drives. A small
/// push turns gently and hardly drives, which aims a sweep.
pub fn steer(way: Vec2, heading_deg: f32) -> (f32, f32) {
    let push = way.length().min(1.0);
    if push <= 0.0 {
        return (0.0, 0.0);
    }
    let bearing = way.x.atan2(way.y).to_degrees();
    let off = (bearing - heading_deg + 180.0).rem_euclid(360.0) - 180.0;
    let step = |v: f32| (v / LEVER_STEP).round() * LEVER_STEP;
    let yaw = if off.abs() <= ON_COURSE_DEG {
        0.0
    } else {
        // At least one step: a course a few degrees off is still corrected.
        let hard = (off.abs() / HARD_OVER_DEG).min(1.0) * (0.4 + 0.6 * push);
        step(hard).max(LEVER_STEP) * off.signum()
    };
    // Drag grows with the square of the speed: so does the throttle, for a
    // speed that follows the finger.
    let (all, none) = DRIVE_DEG;
    let ahead = ((none - off.abs()) / (none - all)).clamp(0.0, 1.0);
    (step(push * push * ahead), yaw)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Screens as a browser leaves them, logical pixels.
    pub(crate) const SCREENS: [(f32, f32, Form); 16] = [
        (1024.0, 690.0, Form::Tablet),
        (1024.0, 768.0, Form::Tablet),
        (1133.0, 670.0, Form::Tablet),
        (1366.0, 950.0, Form::Tablet),
        (960.0, 540.0, Form::PhoneWide),
        (932.0, 370.0, Form::PhoneWide),
        (844.0, 334.0, Form::PhoneWide),
        (844.0, 390.0, Form::PhoneWide),
        (740.0, 300.0, Form::PhoneWide),
        (667.0, 325.0, Form::PhoneWide),
        (390.0, 664.0, Form::PhoneTall),
        (390.0, 844.0, Form::PhoneTall),
        (430.0, 740.0, Form::PhoneTall),
        (360.0, 620.0, Form::PhoneTall),
        (375.0, 550.0, Form::PhoneTall),
        (768.0, 950.0, Form::PhoneTall),
    ];

    fn overlap(a: Rect, b: Rect) -> bool {
        a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
    }

    #[test]
    fn every_screen_gets_its_arrangement_with_nothing_on_top_of_anything() {
        for (w, h, form) in SCREENS {
            for more in [false, true] {
                let l = TouchLayout::new(Vec2::new(w, h), more);
                assert_eq!(l.form, form, "{w} x {h}");
                let mut rects = vec![("stick".to_owned(), l.stick), ("main".to_owned(), l.main)];
                if !l.annunciator.is_empty() {
                    rects.push(("annunciator".to_owned(), l.annunciator));
                }
                rects.extend(l.buttons.iter().map(|(b, r)| (format!("{b:?}"), *r)));
                for (i, (a, ra)) in rects.iter().enumerate() {
                    assert!(
                        ra.min.cmpge(Vec2::ZERO).all() && ra.max.x <= w && ra.max.y <= h,
                        "{w} x {h}: {a} {ra:?} is off the screen"
                    );
                    for (b, rb) in &rects[i + 1..] {
                        assert!(!overlap(*ra, *rb), "{w} x {h}: {a} {ra:?} over {b} {rb:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_control_is_large_enough_for_a_finger() {
        for (w, h, form) in SCREENS {
            for more in [false, true] {
                let l = TouchLayout::new(Vec2::new(w, h), more);
                // The view tabs may be a little under: a wrong one costs nothing.
                for (b, r) in &l.buttons {
                    let tab = matches!(b, Button::View(_));
                    let (least_w, least_h) = match (tab, form) {
                        (true, _) => (38.0, 34.0),
                        (false, Form::PhoneTall) => (38.0, 40.0),
                        _ => (TARGET_PX, TARGET_PX),
                    };
                    assert!(
                        r.width() >= least_w && r.height() >= least_h,
                        "{w} x {h}: {b:?} is {} x {}",
                        r.width(),
                        r.height()
                    );
                    // Its label fits.
                    let text = b.label().len() as f32 * 0.4 * l.font_px;
                    assert!(text <= r.width() - 4.0, "{w} x {h}: {b:?}");
                }
                assert!(l.stick.width() >= 105.0, "{w} x {h}: {:?}", l.stick);
                let ping = l.rect_of(Button::Ping);
                assert_eq!(ping.is_some(), !more || form == Form::Tablet);
                if let Some(r) = ping {
                    assert!(r.width().min(r.height()) >= 40.0);
                }
            }
        }
    }

    #[test]
    fn every_control_can_be_reached() {
        use Button::*;
        for (w, h, form) in SCREENS {
            let size = Vec2::new(w, h);
            let pages = [TouchLayout::new(size, false), TouchLayout::new(size, true)];
            let shown = |b: Button| pages.iter().any(|p| p.rect_of(b).is_some());
            for b in [
                Ping, Sweep, Rise, Hold, Sink, Range, Quiet, Arm, Air, Decoy, Flood, Blow, Scrub,
                Thrust, Ring, Menu,
            ] {
                assert!(shown(b), "{w} x {h}: {b:?}");
            }
            // On a tablet every instrument is on the console to be tapped.
            for v in ConsoleView::ALL {
                assert_eq!(shown(View(v)), form != Form::Tablet, "{v:?}");
            }
            // The way out of the second page is where the way in was.
            if form != Form::Tablet {
                assert_eq!(pages[0].rect_of(More), pages[1].rect_of(More));
                assert_eq!(pages[0].rect_of(Menu), pages[1].rect_of(Menu));
            }
        }
    }

    #[test]
    fn the_instruments_keep_most_of_the_screen() {
        for (w, h, form) in SCREENS {
            let l = TouchLayout::new(Vec2::new(w, h), false);
            let share = l.main.width() * l.main.height() / (w * h);
            let least = if form == Form::Tablet { 0.75 } else { 0.42 };
            assert!(share > least, "{w} x {h}: {share}");
        }
    }

    #[test]
    fn a_finger_between_two_buttons_gets_one_of_them() {
        let l = TouchLayout::new(Vec2::new(844.0, 334.0), false);
        for (b, r) in &l.buttons {
            assert_eq!(l.button_at(r.center()), Some(*b));
            // Just past its right and lower edges, in the gap.
            assert!(
                l.button_at(Vec2::new(r.max.x + 1.0, r.center().y))
                    .is_some()
            );
            assert!(
                l.button_at(Vec2::new(r.center().x, r.max.y + 1.0))
                    .is_some()
            );
        }
        assert_eq!(l.button_at(l.main.center()), None);
        assert_eq!(l.button_at(l.stick.center()), None);
    }

    #[test]
    fn the_stick_points_on_the_scope_and_reaches_full_speed() {
        for (w, h, _) in SCREENS {
            let l = TouchLayout::new(Vec2::new(w, h), false);
            let c = l.stick.center();
            let r = 0.5 * l.stick.width();
            let at = |x: f32, y: f32| l.stick_value(c + Vec2::new(x, y) * r);
            assert_eq!(at(0.0, 0.0), Vec2::ZERO);
            assert_eq!(at(0.05, -0.05), Vec2::ZERO, "a finger at rest");
            assert!(at(0.0, -1.0).distance(Vec2::Y) < 1e-3, "up is north");
            assert!(at(1.0, 0.0).distance(Vec2::X) < 1e-3, "right is east");
            assert!(at(-3.0, 0.0).distance(-Vec2::X) < 1e-3, "off the stick");
            let half = at(0.0, 0.525);
            assert!(half.distance(Vec2::new(0.0, -0.5)) < 1e-2, "{half}");
        }
    }

    #[test]
    fn the_levers_turn_the_short_way_and_drive_once_on_course() {
        let north = Vec2::Y;
        assert_eq!(steer(Vec2::ZERO, 200.0), (0.0, 0.0));
        assert_eq!(steer(north, 0.0), (1.0, 0.0));
        assert_eq!(steer(north, 359.0), (1.0, 0.0));
        // Heading south-west, north is to starboard; south-east, to port.
        assert_eq!(steer(north, 225.0), (0.0, 1.0));
        assert_eq!(steer(north, 135.0), (0.0, -1.0));
        assert_eq!(steer(Vec2::X, 0.0), (0.0, 1.0));
        // Nearly there: driving, and still correcting.
        let (throttle, yaw) = steer(north, 10.0);
        assert!(throttle == 1.0 && (-0.4..0.0).contains(&yaw), "{yaw}");
        // Half way is about half speed: a quarter of the thrust.
        assert_eq!(steer(0.5 * north, 0.0).0, 0.25);
        // A touch turns slowly, on the spot.
        let (throttle, yaw) = steer(0.1 * north, 270.0);
        assert!(throttle == 0.0 && (0.3..0.6).contains(&yaw), "{yaw}");
    }

    /// The sub itself, from every heading: it comes round to the course and
    /// stays on it, without swinging past.
    #[test]
    fn a_sub_steered_by_the_stick_settles_on_its_course() {
        use bevy::math::Vec3;
        use pinger_core::DensityField;
        use pinger_core::TrenchPos;
        use pinger_vessel::{MotionInput, MotionTuning, VesselState, step};
        struct OpenWater;
        impl DensityField for OpenWater {
            fn density(&self, _: TrenchPos) -> f32 {
                0.0
            }
            fn gradient(&self, _: TrenchPos) -> Vec3 {
                Vec3::ZERO
            }
        }
        let tuning = MotionTuning::default();
        let from = TrenchPos::new(0.0, 0.0, 3000.0);
        for start in (0..360).step_by(30) {
            for push in [0.4, 1.0] {
                let way = push * Vec2::from_angle(20_f32.to_radians());
                let course = 70.0;
                let mut s = VesselState::new(from, (start as f32).to_radians(), &tuning);
                let off = |s: &VesselState| {
                    (s.heading.to_degrees() - course + 180.0).rem_euclid(360.0) - 180.0
                };
                let side = off(&s).signum();
                for tick in 0..20 * 60 {
                    // The compass shows whole degrees.
                    let (throttle, yaw) = steer(way, s.heading.to_degrees().round());
                    let input = MotionInput {
                        throttle,
                        yaw,
                        ..MotionInput::default()
                    };
                    step(&mut s, &input, &OpenWater, &tuning, 1.0 / 60.0);
                    let o = off(&s);
                    assert!(o * side > -4.0 || o.abs() > 90.0, "{start}: past by {o}");
                    if tick > 14 * 60 {
                        assert!(o.abs() <= 3.5, "{start} at {push}: {o} off");
                    }
                }
                let (e, n) = (s.pos.x - from.x, s.pos.y - from.y);
                let went = e.atan2(n).to_degrees();
                assert!(
                    (went - course).abs() < 12.0,
                    "{start} at {push}: went {went}"
                );
            }
        }
    }
}

//! Draws Moss's directions (Q255, Q259): one mark on the scope's rim, the
//! way the current leg runs, or the buoy on the leg that ends there (Q301,
//! Q358), and the call as text in the left margin.
//! Rendering only: everything shown comes from the [`Guidance`] perception
//! resource (ADR 0008 R3), which agents read as `Observation.guidance`.
//!
//! # The mark
//!
//! A hollow square just inside the scope's rim at the compass point Moss
//! called ([`rim_px`]), with the point and the called distance under it
//! (`NE 130 M`). It says which way, never where: the leg's end itself is
//! not drawn (Q259), and the mark does not move until Moss has a new fix.
//! Dim once the fix is older than `stale_s`. Not drawn while the link is
//! down.
//!
//! # The buoy's ring (Q301)
//!
//! A hollow ring on the rim at the compass point the buoy hangs at, read
//! from the same fix ([`BuoyMark`]), with `BUOY NE 170 M / 45 DOWN` over
//! it. It takes the square's place on the leg that ends at the buoy, and is
//! there on no other (Q358): **one mark at a time**, so there is never a
//! choice of which to follow. At the fix itself (distance 0) the ring sits
//! on the sub. Dim and hidden as the square is.
//!
//! # The comms readout
//!
//! The call, the speaker and the fix's age are on the console's comms panel
//! ([`crate::console`], Q270) beside Moss's slow-scan picture; this module
//! keeps [`fix_line`] for it.

use bevy::prelude::*;
use bevy::text::FontSize;
use bevy::ui::UiSystems;
use bevy::window::PrimaryWindow;
use pinger_agent_protocol::GuidanceGoal;
use pinger_core::units::CELL_SIZE_M;

use crate::console::layout::GLYPH_EM;
use crate::crt::{CrtLayout, CrtTuning};
use crate::flow::CommsText;
use crate::hud::{HUD_FONT, HudLayout, HudTuning};
use crate::palette::Palette;
use crate::perception::guidance::{Called, compass_name};
use crate::perception::{BuoyMark, Guidance, GuidanceFix, GuidanceTuning};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::tuning::Tuned;

/// Where the mark sits on the screen `layout` describes (pixels, `y`
/// down) for a leg called at compass bearing `point_deg`: `rim_inset` of the
/// scope's radius inside its rim, at that bearing from the scope's centre.
/// `None` when the scope is off the tube.
pub fn rim_px(layout: &CrtLayout, point_deg: u16, rim_inset: f32) -> Option<Vec2> {
    let centre = (layout.view_centre + layout.origin.0.as_vec2()) * CELL_SIZE_M;
    let reach = layout.view_cells * 0.5 * CELL_SIZE_M * (1.0 - rim_inset);
    let (east, north) = f32::from(point_deg).to_radians().sin_cos();
    layout.world_to_screen(centre + Vec2::new(east, north) * reach)
}

/// Where the mark sits for `called`: on the rim at its compass point
/// ([`rim_px`]), or on the sub itself (the scope's centre) when the
/// recorder is right under or above the fix (distance 0, Q291), where no
/// compass point means anything.
pub fn mark_px(layout: &CrtLayout, called: &Called, rim_inset: f32) -> Option<Vec2> {
    if called.distance_m == 0 {
        let centre = (layout.view_centre + layout.origin.0.as_vec2()) * CELL_SIZE_M;
        return layout.world_to_screen(centre);
    }
    rim_px(layout, called.point_deg, rim_inset)
}

/// The mark's label: the compass point and the distance, as called. On a
/// recorder leg also how far below or above the fix it lies (Q291):
/// `N 10 M / 20 DOWN`, and `HERE / 20 DOWN` right over it.
pub fn marker_label(fix: &GuidanceFix) -> String {
    let c = &fix.called;
    let over_ground = if c.distance_m == 0 {
        "HERE".to_string()
    } else {
        format!("{} {} M", compass_name(c.point_deg).0, c.distance_m)
    };
    match c.down_m {
        None => over_ground,
        Some(0) => format!("{over_ground} / LEVEL"),
        Some(d) if d > 0 => format!("{over_ground} / {d} DOWN"),
        Some(d) => format!("{over_ground} / {} UP", d.unsigned_abs()),
    }
}

/// Where the buoy's ring sits for `mark`: on the rim at its compass point,
/// or on the sub when the fix was at the buoy.
pub fn buoy_px(layout: &CrtLayout, mark: &BuoyMark, rim_inset: f32) -> Option<Vec2> {
    if mark.distance_m == 0 {
        let centre = (layout.view_centre + layout.origin.0.as_vec2()) * CELL_SIZE_M;
        return layout.world_to_screen(centre);
    }
    rim_px(layout, mark.point_deg, rim_inset)
}

/// The ring's label (Q301): `BUOY NE 170 M / 45 DOWN`, and `BUOY HERE`
/// with the height when the fix was at it.
pub fn buoy_label(mark: &BuoyMark) -> String {
    let over_ground = if mark.distance_m == 0 {
        "BUOY HERE".to_string()
    } else {
        format!(
            "BUOY {} {} M",
            compass_name(mark.point_deg).0,
            mark.distance_m
        )
    };
    match mark.down_m {
        0 => format!("{over_ground} / LEVEL"),
        d if d > 0 => format!("{over_ground} / {d} DOWN"),
        d => format!("{over_ground} / {} UP", d.unsigned_abs()),
    }
}

/// How much larger the buoy's ring is than the leg's square.
const RING_SCALE: f32 = 1.6;

/// The comms readout's last row: the age of the fix at `tick`, or the
/// no-link text.
pub fn fix_line(fix: &GuidanceFix, tick: u64, text: &CommsText) -> String {
    if !fix.link {
        return text.link_down.clone();
    }
    text.fix_age(fix.fix_age_s(tick) as u32)
}

/// Draws Moss's mark on the scope. Added by the presentation
/// plugin; active where the HUD is (a real window, or a replay rendered
/// offscreen).
pub struct GuidanceRenderPlugin;

impl Plugin for GuidanceRenderPlugin {
    fn build(&self, app: &mut App) {
        let mode = app.world().get_resource::<crate::RuntimeMode>().copied();
        let replay = app.world().contains_resource::<crate::runtime::ReplayRun>();
        let wanted = match mode {
            Some(crate::RuntimeMode::Windowed) => true,
            Some(crate::RuntimeMode::HeadlessGpu) => replay,
            _ => false,
        };
        if !(wanted
            && app.is_plugin_added::<bevy::window::WindowPlugin>()
            && app.is_plugin_added::<bevy::ui::UiPlugin>())
        {
            return;
        }
        app.add_systems(OnEnter(AppState::Dive), spawn_guidance)
            .add_systems(
                PostUpdate,
                draw_guidance
                    .run_if(in_state(AppState::Dive))
                    // On the scope as this frame draws it, not the last one's.
                    .after(crate::crt::update_crt)
                    .before(UiSystems::Content),
            );
    }
}

/// Which of the two rim marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RimMark {
    /// The current leg: a square.
    Leg,
    /// The buoy (Q301): a ring.
    Buoy,
}

/// A rim mark's shape.
#[derive(Component, Debug, Clone, Copy)]
pub struct LegMarker(pub RimMark);

/// The border of a rim mark, pixels.
const MARK_BORDER_PX: f32 = 2.0;

/// A rim mark's label.
#[derive(Component, Debug, Clone, Copy)]
pub struct LegMarkerLabel(pub RimMark);

/// `OnEnter(Dive)`: the marker, hidden until there is a fix.
fn spawn_guidance(mut commands: Commands, assets: Res<AssetServer>) {
    let font: Handle<Font> = assets.load(HUD_FONT);
    let text_font = TextFont {
        font: font.into(),
        font_size: FontSize::Px(16.0),
        ..default()
    };
    for kind in [RimMark::Leg, RimMark::Buoy] {
        // The square's label hangs under it, the ring's stands over it.
        let (name, radius, label) = match kind {
            RimMark::Leg => (
                "leg marker",
                BorderRadius::ZERO,
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Percent(100.0),
                    margin: UiRect::top(Val::Px(3.0)),
                    ..default()
                },
            ),
            RimMark::Buoy => (
                "buoy marker",
                BorderRadius::MAX,
                Node {
                    position_type: PositionType::Absolute,
                    bottom: Val::Percent(100.0),
                    margin: UiRect::bottom(Val::Px(3.0)),
                    ..default()
                },
            ),
        };
        commands
            .spawn((
                Name::new(name),
                LegMarker(kind),
                Node {
                    position_type: PositionType::Absolute,
                    display: Display::None,
                    border: UiRect::all(Val::Px(MARK_BORDER_PX)),
                    border_radius: radius,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BorderColor::all(Palette::default().screen.color()),
                DespawnOnExit(AppState::Dive),
            ))
            .with_children(|parent| {
                parent.spawn((
                    LegMarkerLabel(kind),
                    Text::default(),
                    text_font.clone(),
                    TextColor(Palette::default().screen.color()),
                    TextLayout::no_wrap(),
                    TextShadow::default(),
                    label,
                ));
            });
    }
}

/// The left edge of a label of `chars` letters of `font_px` on a mark at `x`:
/// centred on it, but kept between `from` and `to` (Q332: a mark on the rim's
/// side wrote over the next panel).
fn label_left(x: f32, chars: usize, font_px: f32, (from, to): (f32, f32)) -> f32 {
    let width = GLYPH_EM * font_px * chars as f32;
    (x - 0.5 * width).min(to - width).max(from).round()
}

/// `PostUpdate` (in a dive): place the marker from the [`Guidance`].
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_guidance(
    guidance: Res<Guidance>,
    tuning: Res<Tuned<GuidanceTuning>>,
    hud: Res<Tuned<HudTuning>>,
    crt: Res<Tuned<CrtTuning>>,
    scope: Option<Res<CrtLayout>>,
    tick: Res<SimTick>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut markers: Query<(&LegMarker, &mut Node, &mut BorderColor)>,
    mut labels: Query<
        (
            &LegMarkerLabel,
            &mut Node,
            &mut Text,
            &mut TextFont,
            &mut TextColor,
            &mut TextShadow,
        ),
        Without<LegMarker>,
    >,
    (console, palette): (
        Option<Res<crate::console::ConsoleScreen>>,
        Option<Res<Tuned<Palette>>>,
    ),
) {
    // The size of what the UI camera draws into: the window, or the replay
    // viewer's game-screen image.
    let Some(size) = ui_cameras
        .iter()
        .find_map(Camera::logical_target_size)
        .or_else(|| windows.single().ok().map(Window::size))
    else {
        return;
    };
    let palette = crate::palette::in_force(palette.as_deref());
    // On the console (Q270) the mark scales with the sonar's screen, and
    // its label goes on a tile.
    let slot = console
        .as_deref()
        .map(|c| *c.layout.slot(crate::console::Instrument::Sonar));
    let (scope_h, font_px, labelled) = match slot {
        Some(s) => (
            s.screen.height(),
            (0.8 * s.font_px).round().max(10.0),
            !s.tile,
        ),
        None => {
            let screen = CrtLayout::new(
                &crt,
                size,
                pinger_core::CellCoord::new(0, 0),
                Vec2::ZERO,
                0.0,
            );
            (size.y, HudLayout::new(&hud, &screen).font_px, true)
        }
    };
    let font_size = FontSize::Px(font_px);
    let bounds = slot.map_or((0.0, size.x), |s| {
        (s.screen.min.x + 4.0, s.screen.max.x - 4.0)
    });
    let fix = guidance.fix.as_ref();

    // The marks: only with the link up, on the rim of the scope as it is
    // drawn now. Dim once the fix is old.
    let side = (tuning.marker_size * scope_h).max(6.0);
    let scope = scope.as_deref().map(|s| s.with_viewport(size));
    let buoy = guidance.buoy.as_ref();
    // On the leg that ends at the buoy the ring takes the square's place;
    // on every other there is no ring (Q358, `Guidance::mark_buoy`).
    let leg_at = fix
        .filter(|f| f.link && f.target.goal != GuidanceGoal::Buoy)
        .and_then(|f| mark_px(scope.as_ref()?, &f.called, tuning.rim_inset));
    let buoy_at = buoy
        .filter(|m| m.link)
        .and_then(|m| buoy_px(scope.as_ref()?, m, tuning.rim_inset));
    let tone = |stale: bool, fresh: Color| {
        if stale {
            palette.screen_dim.color()
        } else {
            fresh
        }
    };
    let leg_tone = tone(
        fix.is_some_and(|f| f.fix_age_s(tick.0) > tuning.stale_s),
        palette.contact.color(),
    );
    let buoy_tone = tone(
        buoy.is_some_and(|m| m.fix_age_s(tick.0) > tuning.stale_s),
        palette.screen.color(),
    );
    for (marker, mut node, mut border) in &mut markers {
        let (at, side, mark_tone) = match marker.0 {
            RimMark::Leg => (leg_at, side, leg_tone),
            RimMark::Buoy => (buoy_at, RING_SCALE * side, buoy_tone),
        };
        let want = match at {
            Some(px) => (
                Display::Flex,
                Val::Px(px.x - 0.5 * side),
                Val::Px(px.y - 0.5 * side),
                Val::Px(side),
                Val::Px(side),
            ),
            None => (Display::None, node.left, node.top, node.width, node.height),
        };
        if (node.display, node.left, node.top, node.width, node.height) != want {
            (node.display, node.left, node.top, node.width, node.height) = want;
        }
        let want = BorderColor::all(mark_tone);
        if *border != want {
            *border = want;
        }
    }
    for (kind, mut node, mut label, mut font, mut color, mut shadow) in &mut labels {
        let display = if labelled {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        let (want, mark_tone) = match kind.0 {
            RimMark::Leg => (fix.map_or_else(String::new, marker_label), leg_tone),
            RimMark::Buoy => (buoy.map_or_else(String::new, buoy_label), buoy_tone),
        };
        let (at, side) = match kind.0 {
            RimMark::Leg => (leg_at, side),
            RimMark::Buoy => (buoy_at, RING_SCALE * side),
        };
        if let Some(px) = at {
            // From the mark's own left edge, inside its border.
            let left = label_left(px.x, want.chars().count(), font_px, bounds);
            let left = Val::Px(left - (px.x - 0.5 * side) - MARK_BORDER_PX);
            if node.left != left {
                node.left = left;
            }
        }
        if label.0 != want {
            label.0 = want;
        }
        if font.font_size != font_size {
            font.font_size = font_size;
        }
        if color.0 != mark_tone {
            color.0 = mark_tone;
        }
        let g = TextShadow {
            offset: Vec2::splat(hud.glow_offset_px),
            color: mark_tone.with_alpha(hud.glow_alpha),
        };
        if *shadow != g {
            *shadow = g;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_1_SQRT_2;

    use pinger_core::TrenchPos;

    use super::*;
    use crate::perception::Leg;

    fn fix(point_deg: u16, link: bool) -> GuidanceFix {
        GuidanceFix {
            leg: 1,
            target: Leg {
                pos: TrenchPos::new(0.0, 0.0, 3040.0),
                goal: GuidanceGoal::Waypoint,
            },
            called: Called {
                point_deg,
                distance_m: 130,
                depth_m: 3040,
                down_m: None,
            },
            fix_tick: 60,
            link,
            call: String::new(),
            call_tick: 60,
        }
    }

    #[test]
    fn the_mark_sits_on_the_rim_at_the_called_point() {
        let l = CrtLayout::default();
        let c = l.ppi_centre_px();
        let r = l.ppi_radius_px();
        for (deg, east, south) in [
            (0u16, 0.0f32, -1.0f32),
            (90, 1.0, 0.0),
            (180, 0.0, 1.0),
            (270, -1.0, 0.0),
            (45, FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
        ] {
            let px = rim_px(&l, deg, 0.05).expect("on the tube");
            let off = (px - c) / r;
            assert!(
                (off.x - 0.95 * east).abs() < 0.02 && (off.y - 0.95 * south).abs() < 0.02,
                "{deg}: {off:?}"
            );
        }
    }

    /// Q291: a recorder's mark says how far down (or up) it is, and sits on
    /// the sub when the fix is right over it.
    #[test]
    fn a_recorders_mark_gives_the_height_and_sits_on_the_sub_when_over_it() {
        let recorder = |distance_m: u32, down_m: i32| {
            let mut f = fix(0, true);
            f.target.goal = GuidanceGoal::Recorder;
            f.called.distance_m = distance_m;
            f.called.down_m = Some(down_m);
            f
        };
        assert_eq!(marker_label(&recorder(10, 20)), "N 10 M / 20 DOWN");
        assert_eq!(marker_label(&recorder(15, -5)), "N 15 M / 5 UP");
        assert_eq!(marker_label(&recorder(5, 0)), "N 5 M / LEVEL");
        assert_eq!(marker_label(&recorder(0, 20)), "HERE / 20 DOWN");
        assert_eq!(marker_label(&recorder(0, 0)), "HERE / LEVEL");
        let l = CrtLayout::default();
        let on_sub = mark_px(&l, &recorder(0, 20).called, 0.05).expect("on the tube");
        assert!((on_sub - l.ppi_centre_px()).length() < 2.0, "{on_sub:?}");
        let on_rim = mark_px(&l, &recorder(10, 20).called, 0.05).expect("on the tube");
        assert_eq!(Some(on_rim), rim_px(&l, 0, 0.05));
    }

    /// Q301: the buoy's ring names itself, gives the height, and sits on
    /// the sub when the fix was at the buoy.
    #[test]
    fn a_label_stays_on_the_scope() {
        let bounds = (100.0, 300.0);
        // 20 letters of 10 px are 80 px wide.
        assert_eq!(label_left(200.0, 20, 10.0, bounds), 160.0);
        assert_eq!(label_left(290.0, 20, 10.0, bounds), 220.0);
        assert_eq!(label_left(105.0, 20, 10.0, bounds), 100.0);
    }

    #[test]
    fn the_buoys_ring_is_labelled_and_sits_on_the_rim_or_on_the_sub() {
        let mark = |distance_m: u32, down_m: i32| BuoyMark {
            point_deg: 45,
            distance_m,
            down_m,
            fix_tick: 60,
            link: true,
        };
        assert_eq!(buoy_label(&mark(170, 45)), "BUOY NE 170 M / 45 DOWN");
        assert_eq!(buoy_label(&mark(20, -5)), "BUOY NE 20 M / 5 UP");
        assert_eq!(buoy_label(&mark(10, 0)), "BUOY NE 10 M / LEVEL");
        assert_eq!(buoy_label(&mark(0, 5)), "BUOY HERE / 5 DOWN");
        let l = CrtLayout::default();
        assert_eq!(buoy_px(&l, &mark(170, 45), 0.05), rim_px(&l, 45, 0.05));
        let on_sub = buoy_px(&l, &mark(0, 5), 0.05).expect("on the tube");
        assert!((on_sub - l.ppi_centre_px()).length() < 2.0, "{on_sub:?}");
    }

    #[test]
    fn the_label_gives_the_point_and_the_distance_and_the_row_the_age() {
        assert_eq!(marker_label(&fix(45, true)), "NE 130 M");
        assert_eq!(marker_label(&fix(270, true)), "W 130 M");
        let text = crate::flow::GameText::default().comms;
        // Fixed at tick 60, read 42 s later.
        let line = fix_line(&fix(0, true), 60 + 42 * 60, &text);
        assert!(line.contains("42"), "{line}");
        assert_eq!(fix_line(&fix(0, false), 9999, &text), text.link_down);
    }
}

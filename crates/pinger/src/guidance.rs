//! Draws Moss's directions (Q255, Q259): one mark on the scope's rim, the
//! way the current leg runs, and the call as text in the left margin.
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
//! # The comms readout
//!
//! The call, the speaker and the fix's age are on the console's comms panel
//! ([`crate::console`], Q270) beside Moss's slow-scan picture; this module
//! keeps [`fix_line`] for it.

use bevy::prelude::*;
use bevy::text::FontSize;
use bevy::window::PrimaryWindow;
use pinger_core::units::CELL_SIZE_M;

use crate::crt::{CrtLayout, CrtTuning};
use crate::flow::CommsText;
use crate::hud::{HUD_FONT, HudLayout, HudTuning};
use crate::palette::Palette;
use crate::perception::guidance::{Called, compass_name};
use crate::perception::{Guidance, GuidanceFix, GuidanceTuning};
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
            .add_systems(PostUpdate, draw_guidance.run_if(in_state(AppState::Dive)));
    }
}

/// The mark's square.
#[derive(Component, Debug, Clone, Copy)]
pub struct LegMarker;

/// The marker's label.
#[derive(Component, Debug, Clone, Copy)]
pub struct LegMarkerLabel;

/// `OnEnter(Dive)`: the marker, hidden until there is a fix.
fn spawn_guidance(mut commands: Commands, assets: Res<AssetServer>) {
    let font: Handle<Font> = assets.load(HUD_FONT);
    let text_font = TextFont {
        font: font.into(),
        font_size: FontSize::Px(16.0),
        ..default()
    };
    commands
        .spawn((
            Name::new("leg marker"),
            LegMarker,
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                border: UiRect::all(Val::Px(2.0)),
                justify_content: JustifyContent::Center,
                ..default()
            },
            BorderColor::all(Palette::default().screen.color()),
            DespawnOnExit(AppState::Dive),
        ))
        .with_children(|parent| {
            parent.spawn((
                LegMarkerLabel,
                Text::default(),
                text_font.clone(),
                TextColor(Palette::default().screen.color()),
                TextLayout::no_wrap(),
                TextShadow::default(),
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Percent(100.0),
                    margin: UiRect::top(Val::Px(3.0)),
                    ..default()
                },
            ));
        });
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
    mut markers: Query<(&mut Node, &mut BorderColor), With<LegMarker>>,
    mut labels: Query<
        (
            &mut Node,
            &mut Text,
            &mut TextFont,
            &mut TextColor,
            &mut TextShadow,
        ),
        (With<LegMarkerLabel>, Without<LegMarker>),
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
    let fix = guidance.fix.as_ref();

    // The mark: only with the link up, on the rim of the scope as it is
    // drawn now. Dim once the fix is old.
    let side = (tuning.marker_size * scope_h).max(6.0);
    let at = fix.filter(|f| f.link).and_then(|f| {
        let scope = scope.as_deref()?.with_viewport(size);
        mark_px(&scope, &f.called, tuning.rim_inset)
    });
    let stale = fix.is_some_and(|f| f.fix_age_s(tick.0) > tuning.stale_s);
    let mark_tone = if stale {
        palette.screen_dim.color()
    } else {
        palette.contact.color()
    };
    for (mut node, mut border) in &mut markers {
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
    for (mut node, mut label, mut font, mut color, mut shadow) in &mut labels {
        let display = if labelled {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        let want = fix.map_or_else(String::new, marker_label);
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

    use pinger_agent_protocol::GuidanceGoal;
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

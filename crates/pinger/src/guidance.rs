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
//! [`comms_rect`]: the left margin between the alerts and the trim readouts.
//! The speaker, the last call (bright for a few seconds after it is made)
//! and the age of the fix it stands on, or "no link". It is text for now;
//! the video comms display and Moss's voice come later and take this place.

use bevy::prelude::*;
use bevy::text::{FontSize, LineHeight};
use bevy::window::PrimaryWindow;
use pinger_core::units::{CELL_SIZE_M, FIXED_TICK_HZ};

use crate::crt::{CrtLayout, CrtTuning};
use crate::flow::{CommsText, GameText};
use crate::hud::{HUD_FONT, HudLayout, HudPanel, HudTuning};
use crate::palette;
use crate::perception::guidance::compass_name;
use crate::perception::{Guidance, GuidanceFix, GuidanceTuning};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::tuning::Tuned;

/// Text rows of the comms readout: the speaker, up to four of the call and
/// the fix.
pub const COMMS_ROWS: usize = 6;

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

/// The mark's label: the compass point and the distance, as called.
pub fn marker_label(fix: &GuidanceFix) -> String {
    format!(
        "{} {} M",
        compass_name(fix.called.point_deg).0,
        fix.called.distance_m
    )
}

/// The comms readout's last row: the age of the fix at `tick`, or the
/// no-link text.
pub fn fix_line(fix: &GuidanceFix, tick: u64, text: &CommsText) -> String {
    if !fix.link {
        return text.link_down.clone();
    }
    text.fix_age(fix.fix_age_s(tick) as u32)
}

/// Where the comms readout sits on the screen `crt` describes (pixels, `y`
/// down): in the scope tube's left margin, just above the trim readout,
/// left-aligned with the HUD's left panels, never over the round scope.
/// `None` when there is no room for it.
pub fn comms_rect(hud: &HudTuning, crt: &CrtLayout) -> Option<Rect> {
    let layout = HudLayout::new(hud, crt);
    let (alerts, trim) = (layout.rect(HudPanel::Alerts), layout.rect(HudPanel::Trim));
    let gap = layout.line_px;
    let height = COMMS_ROWS as f32 * layout.line_px;
    let bottom = trim.min.y - gap;
    let top = bottom - height;
    if top < alerts.max.y + gap {
        return None;
    }
    // Clear of the scope's rim along the readout's whole height: the rim is
    // nearest at the row closest to the scope's centre line.
    let centre = crt.ppi_centre_px();
    let dy = if (top..=bottom).contains(&centre.y) {
        0.0
    } else {
        (top - centre.y).abs().min((bottom - centre.y).abs())
    };
    let r = crt.ppi_radius_px();
    let rim_x = centre.x - (r * r - dy * dy).max(0.0).sqrt();
    let width = alerts.width().min(rim_x - gap - alerts.min.x);
    if width < 0.6 * alerts.width() {
        return None;
    }
    Some(Rect::new(alerts.min.x, top, alerts.min.x + width, bottom))
}

/// Draws the marker and the comms readout. Added by the presentation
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

/// The comms readout's box.
#[derive(Component, Debug, Clone, Copy)]
pub struct CommsReadout;

/// A row of the comms readout.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommsRow {
    /// Who is speaking.
    Speaker,
    /// The last call.
    Call,
    /// The age of the fix.
    Fix,
}

/// `OnEnter(Dive)`: the marker and the readout, hidden until there is a fix.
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
            BorderColor::all(palette::PHOSPHOR),
            DespawnOnExit(AppState::Dive),
        ))
        .with_children(|parent| {
            parent.spawn((
                LegMarkerLabel,
                Text::default(),
                text_font.clone(),
                TextColor(palette::PHOSPHOR),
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
    commands
        .spawn((
            Name::new("comms readout"),
            CommsReadout,
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::FlexEnd,
                overflow: Overflow::clip(),
                ..default()
            },
            DespawnOnExit(AppState::Dive),
        ))
        .with_children(|parent| {
            for row in [CommsRow::Speaker, CommsRow::Call, CommsRow::Fix] {
                parent.spawn((
                    row,
                    Text::default(),
                    text_font.clone(),
                    TextColor(palette::PHOSPHOR_DIM),
                    LineHeight::Px(16.0),
                    TextShadow::default(),
                ));
            }
        });
}

/// `PostUpdate` (in a dive): place the marker and write the readout from
/// the [`Guidance`].
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_guidance(
    guidance: Res<Guidance>,
    tuning: Res<Tuned<GuidanceTuning>>,
    hud: Res<Tuned<HudTuning>>,
    crt: Res<Tuned<CrtTuning>>,
    scope: Option<Res<CrtLayout>>,
    text: Option<Res<GameText>>,
    tick: Res<SimTick>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut markers: Query<(&mut Node, &mut BorderColor), (With<LegMarker>, Without<CommsReadout>)>,
    mut labels: Query<
        (&mut Text, &mut TextFont, &mut TextColor, &mut TextShadow),
        (With<LegMarkerLabel>, Without<CommsRow>),
    >,
    mut readouts: Query<&mut Node, (With<CommsReadout>, Without<LegMarker>)>,
    mut rows: Query<
        (
            &CommsRow,
            &mut Text,
            &mut TextFont,
            &mut LineHeight,
            &mut TextColor,
            &mut TextShadow,
        ),
        Without<LegMarkerLabel>,
    >,
) {
    // The size of what the UI camera draws into: the window, or the replay
    // viewer's game-screen image (as the HUD does).
    let Some(size) = ui_cameras
        .iter()
        .find_map(Camera::logical_target_size)
        .or_else(|| windows.single().ok().map(Window::size))
    else {
        return;
    };
    let screen = CrtLayout::new(
        &crt,
        size,
        pinger_core::CellCoord::new(0, 0),
        Vec2::ZERO,
        0.0,
    );
    let layout = HudLayout::new(&hud, &screen);
    let font_size = FontSize::Px(layout.font_px);
    let glow = |color: Color| TextShadow {
        offset: Vec2::splat(hud.glow_offset_px),
        color: color.with_alpha(hud.glow_alpha),
    };
    let fix = guidance.fix.as_ref();

    // The mark: only with the link up, on the rim of the scope as it is
    // drawn now. Dim once the fix is old.
    let side = (tuning.marker_size * size.y).max(8.0);
    let at = fix.filter(|f| f.link).and_then(|f| {
        let scope = scope.as_deref()?.with_viewport(size);
        rim_px(&scope, f.called.point_deg, tuning.rim_inset)
    });
    let stale = fix.is_some_and(|f| f.fix_age_s(tick.0) > tuning.stale_s);
    let mark_tone = if stale {
        palette::PHOSPHOR_DIM
    } else {
        palette::PHOSPHOR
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
    for (mut label, mut font, mut color, mut shadow) in &mut labels {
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
        let g = glow(mark_tone);
        if *shadow != g {
            *shadow = g;
        }
    }

    // The comms readout.
    let rect = fix.and_then(|_| comms_rect(&hud, &screen));
    for mut node in &mut readouts {
        let want = match rect {
            Some(r) => (
                Display::Flex,
                Val::Px(r.min.x),
                Val::Px(r.min.y),
                Val::Px(r.width()),
                Val::Px(r.height()),
            ),
            None => (Display::None, node.left, node.top, node.width, node.height),
        };
        if (node.display, node.left, node.top, node.width, node.height) != want {
            (node.display, node.left, node.top, node.width, node.height) = want;
        }
    }
    let Some(fix) = fix else {
        return;
    };
    let fallback;
    let comms = match text.as_deref() {
        Some(t) => &t.comms,
        None => {
            fallback = GameText::default().comms;
            &fallback
        }
    };
    let fresh =
        tick.0.saturating_sub(fix.call_tick) as f32 <= tuning.call_bright_s * FIXED_TICK_HZ as f32;
    for (row, mut label, mut font, mut line_height, mut color, mut shadow) in &mut rows {
        let (want, tone) = match row {
            CommsRow::Speaker => (comms.speaker.clone(), palette::PHOSPHOR_DIM),
            CommsRow::Call => (
                fix.call.clone(),
                if fresh {
                    palette::PHOSPHOR
                } else {
                    palette::PHOSPHOR_DIM
                },
            ),
            CommsRow::Fix if !fix.link => (fix_line(fix, tick.0, comms), palette::AMBER),
            CommsRow::Fix if stale => (fix_line(fix, tick.0, comms), palette::PHOSPHOR_DIM),
            CommsRow::Fix => (fix_line(fix, tick.0, comms), palette::PHOSPHOR),
        };
        if label.0 != want {
            label.0 = want;
        }
        if font.font_size != font_size {
            font.font_size = font_size;
        }
        let lh = LineHeight::Px(layout.line_px);
        if *line_height != lh {
            *line_height = lh;
        }
        if color.0 != tone {
            color.0 = tone;
        }
        let g = glow(tone);
        if *shadow != g {
            *shadow = g;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_1_SQRT_2;

    use pinger_agent_protocol::GuidanceGoal;
    use pinger_core::{CellCoord, TrenchPos};

    use super::*;
    use crate::perception::Leg;
    use crate::perception::guidance::Called;

    fn screen(w: f32, h: f32) -> CrtLayout {
        CrtLayout::new(
            &CrtTuning::default(),
            Vec2::new(w, h),
            CellCoord::new(0, 0),
            Vec2::ZERO,
            0.0,
        )
    }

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

    #[test]
    fn the_label_gives_the_point_and_the_distance_and_the_row_the_age() {
        assert_eq!(marker_label(&fix(45, true)), "NE 130 M");
        assert_eq!(marker_label(&fix(270, true)), "W 130 M");
        let text = GameText::default().comms;
        // Fixed at tick 60, read 42 s later.
        let line = fix_line(&fix(0, true), 60 + 42 * 60, &text);
        assert!(line.contains("42"), "{line}");
        assert_eq!(fix_line(&fix(0, false), 9999, &text), text.link_down);
    }

    #[test]
    fn the_comms_readout_keeps_off_the_scope_and_the_readouts() {
        let hud = HudTuning::default();
        for (w, h) in [
            (1920.0, 1080.0),
            (1600.0, 900.0),
            (960.0, 540.0),
            (2560.0, 1080.0),
        ] {
            let crt = screen(w, h);
            let r = comms_rect(&hud, &crt).expect("room on a 16:9 or wider screen");
            let layout = HudLayout::new(&hud, &crt);
            for panel in HudPanel::ALL {
                let p = layout.rect(panel);
                let apart = r.max.x <= p.min.x
                    || p.max.x <= r.min.x
                    || r.max.y <= p.min.y
                    || p.max.y <= r.min.y;
                assert!(apart, "{w}x{h}: over {panel:?}");
            }
            // No corner of it is inside the rim.
            let c = crt.ppi_centre_px();
            for corner in [r.max, Vec2::new(r.max.x, r.min.y)] {
                assert!(
                    corner.distance(c) > crt.ppi_radius_px(),
                    "{w}x{h}: over the scope"
                );
            }
            assert!(r.height() >= COMMS_ROWS as f32 * layout.line_px - 0.5);
        }
    }
}

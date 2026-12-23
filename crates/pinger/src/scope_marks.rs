//! The scope's lettering (Q256): the bearing numbers round the rim, the
//! range of each ring and the range in force. Rendering only: it labels the
//! graticule the composite draws (`assets/shaders/crt_composite.wgsl`: the
//! rings, the bearing ticks and the sub's hull), from the same
//! [`CrtLayout`], so the letters sit where the lines are on either range.
//!
//! * **Bearings:** a number every `tick_major_deg` (`000`, `030`, …) just
//!   inside the long ticks. True bearings: the scope is north-up.
//! * **Rings:** each ring's range with its unit (`50 M`), beside the north
//!   line.
//! * **Range:** `RNG 220 M` at the top-left corner of the scope's square,
//!   the radius the rim stands for. The range switch
//!   ([`ScopeRange`], `PilotAction::ScopeRange`) changes all three.
//! * **Arm prompt** (Q290): while the cockpit's prompt asks for the arm
//!   (`RECORDER IN REACH - PRESS E`, [`crate::hud::cargo_prompt`]) the same
//!   words stand under the sub, larger and lit, where the pilot is looking.
//!   On the lead's second dive the annunciator's line was lit for 75 s
//!   without being seen. The words are the fair `hud.cargo` prompt's.
//!
//! Agents get the range as `HudFrame.scope_range_m`; the rest is lettering
//! on lines whose geometry the `scope` observation already fixes (north-up,
//! centred on the sub, `scope_range_m` to the edge).

use bevy::color::Alpha;
use bevy::prelude::*;
use bevy::text::FontSize;
use bevy::ui::UiSystems;
use bevy::window::PrimaryWindow;
use pinger_core::units::CELL_SIZE_M;

use crate::console::layout::GLYPH_EM;
use crate::crt::{CrtLayout, CrtTuning};
use crate::hud::{HUD_FONT, HudLayout, HudTuning};
use crate::palette::Palette;
use crate::perception::{HudState, ScopeRange};
use crate::settings::KeyBindings;
use crate::state::AppState;
use crate::tuning::Tuned;

/// The most bearing numbers drawn (one every 10° at the least).
pub const MAX_BEARING_LABELS: usize = 36;
/// The most rings labelled.
pub const MAX_RING_LABELS: usize = 8;

/// The bearings that get a number, whole degrees from 0: one every
/// `tick_major_deg` (none when that is 0 or would give more than
/// [`MAX_BEARING_LABELS`]).
pub fn labelled_bearings(crt: &CrtTuning) -> Vec<u16> {
    let step = crt.tick_major_deg;
    if !(step.is_finite() && step * MAX_BEARING_LABELS as f32 >= 360.0) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut k = 0u16;
    while f32::from(k) * step < 359.5 {
        out.push((f32::from(k) * step).round() as u16);
        k += 1;
    }
    out
}

/// The ranges of the rings that get a label, whole metres, nearest first:
/// every ring clear of the rim's own lettering, for the scope as `crt`
/// draws it (already on its range, [`CrtTuning::for_range`]).
pub fn labelled_rings(crt: &CrtTuning) -> Vec<u16> {
    let (step, range) = (crt.ring_spacing_m, crt.range_m());
    let mut out = Vec::new();
    let mut k = 1.0f32;
    // The outer 15 % belongs to the bearing ticks and numbers.
    while k * step <= 0.85 * range && out.len() < MAX_RING_LABELS {
        out.push((k * step).round() as u16);
        k += 1.0;
    }
    out
}

/// The pixel of the point `range_m` from the scope's centre at compass
/// bearing `bearing_deg` (pixels of `layout`'s viewport, `y` down). `None`
/// off the PPI.
pub fn scope_px(layout: &CrtLayout, bearing_deg: f32, range_m: f32) -> Option<Vec2> {
    let (s, c) = bearing_deg.to_radians().sin_cos();
    layout.logical_to_screen(layout.view_centre + Vec2::new(s, c) * range_m / CELL_SIZE_M)
}

/// How far in from the rim the bearing numbers' centres sit, as a share of
/// the scope's radius: inside the long ticks, with room for the digits.
pub fn bearing_label_inset(crt: &CrtTuning) -> f32 {
    2.0 * crt.tick_length + 0.035
}

/// How far under the sub the arm prompt's top edge sits, as a share of the
/// scope's radius: clear of the hull and of the leg mark's `HERE` label.
pub const PROMPT_DROP: f32 = 0.16;
/// The arm prompt's letters against the rest of the lettering.
pub const PROMPT_SCALE: f32 = 1.4;

/// The arm prompt's text size on a scope lettered in `font_px`: smaller where
/// its `chars` would come near the rim (Q332: a phone's scope).
fn prompt_font_px(layout: &CrtLayout, chars: usize, font_px: f32) -> f32 {
    let widest = 1.7 * layout.ppi_radius_px() / (GLYPH_EM * chars.max(1) as f32);
    (PROMPT_SCALE * font_px).min(widest).floor().max(font_px)
}

/// The top-left pixel of the arm prompt: `chars` glyphs of `font_px`,
/// centred under the scope's centre.
pub fn prompt_px(layout: &CrtLayout, chars: usize, font_px: f32) -> Vec2 {
    let c = layout.ppi_centre_px();
    Vec2::new(
        c.x - 0.5 * GLYPH_EM * font_px * chars as f32,
        c.y + PROMPT_DROP * layout.ppi_radius_px(),
    )
}

/// Draws the lettering. Added by the presentation plugin; active where the
/// HUD is (a real window, or a replay rendered offscreen).
pub struct ScopeMarksPlugin;

impl Plugin for ScopeMarksPlugin {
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
        app.add_systems(OnEnter(AppState::Dive), spawn_marks)
            .add_systems(
                PostUpdate,
                draw_marks
                    .run_if(in_state(AppState::Dive))
                    // On the scope as this frame draws it, not the last one's.
                    .after(crate::crt::update_crt)
                    .before(UiSystems::Content),
            );
    }
}

/// One piece of lettering.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeMark {
    /// The `n`th bearing number.
    Bearing(usize),
    /// The `n`th ring's range.
    Ring(usize),
    /// The range in force.
    Range,
    /// The arm prompt under the sub (Q290).
    Prompt,
}

/// `OnEnter(Dive)`: every label, hidden until [`draw_marks`] places it.
fn spawn_marks(mut commands: Commands, assets: Res<AssetServer>) {
    let font: Handle<Font> = assets.load(HUD_FONT);
    let marks = (0..MAX_BEARING_LABELS)
        .map(ScopeMark::Bearing)
        .chain((0..MAX_RING_LABELS).map(ScopeMark::Ring))
        .chain([ScopeMark::Range, ScopeMark::Prompt]);
    for mark in marks {
        commands.spawn((
            Name::new(format!("scope mark {mark:?}")),
            mark,
            Text::default(),
            TextFont {
                font: font.clone().into(),
                font_size: FontSize::Px(14.0),
                ..default()
            },
            TextColor(Palette::default().screen_dim.color()),
            TextLayout::no_wrap(),
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                ..default()
            },
            DespawnOnExit(AppState::Dive),
        ));
    }
}

/// `PostUpdate` (in a dive): place and write the lettering for the scope as
/// it is drawn now.
fn draw_marks(
    crt: Res<Tuned<CrtTuning>>,
    hud: Res<Tuned<HudTuning>>,
    range: Res<ScopeRange>,
    scope: Option<Res<CrtLayout>>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut marks: Query<(
        &ScopeMark,
        &mut Node,
        &mut Text,
        &mut TextFont,
        &mut TextColor,
    )>,
    console: Option<Res<crate::console::ConsoleScreen>>,
    palette: Option<Res<Tuned<Palette>>>,
    (gauges, bindings, controls): (
        Option<Res<HudState>>,
        Option<Res<KeyBindings>>,
        Option<Res<crate::touch::TouchControls>>,
    ),
) {
    // On the console (Q270) the lettering follows the sonar's panel, and a
    // tile is too small for it.
    let slot = console
        .as_deref()
        .map(|c| *c.layout.slot(crate::console::Instrument::Sonar));
    if slot.is_some_and(|s| s.tile) {
        for (_, mut node, _, _, _) in &mut marks {
            if node.display != Display::None {
                node.display = Display::None;
            }
        }
        return;
    }
    let Some(size) = ui_cameras
        .iter()
        .find_map(Camera::logical_target_size)
        .or_else(|| windows.single().ok().map(Window::size))
    else {
        return;
    };
    let Some(layout) = scope.as_deref().map(|l| l.with_viewport(size)) else {
        return;
    };
    let crt = range.of(&crt);
    // On the console: the panel's own text size, never under the floor,
    // so the numbers read at 1280 x 720.
    let font_px = match slot {
        Some(s) => s.font_px.max(s.floor_px).round(),
        None => (0.85 * HudLayout::new(&hud, &layout).font_px).max(8.0),
    };
    // Bright enough to read over the glass, a little under the traces;
    // follows a live retint (palette.ron).
    let colour = crate::palette::in_force(palette.as_deref())
        .screen
        .color()
        .with_alpha(0.85);
    // The glyph box of the HUD font: about half an em wide.
    let (glyph_w, glyph_h) = (GLYPH_EM * font_px, font_px);
    let bearings = labelled_bearings(&crt);
    let rings = labelled_rings(&crt);
    let range_m = crt.range_m();
    let rim_m = range_m * (1.0 - bearing_label_inset(&crt));
    // The arm prompt, only while it asks for the arm.
    let arm_ask = crate::hud::ask(
        bindings.as_deref(),
        controls.as_deref(),
        console.as_deref().and_then(|c| c.target.form),
        ("manipulator", crate::touch::Button::Arm),
    );
    let prompt = gauges
        .as_deref()
        .and_then(|h| crate::hud::cargo_prompt(h, arm_ask.as_deref(), None))
        .filter(|(_, wants_arm)| *wants_arm)
        .map(|(line, _)| line.value);
    let prompt_font_px = prompt_font_px(
        &layout,
        prompt.as_ref().map_or(0, |p| p.chars().count()),
        font_px,
    );
    let lit = crate::palette::in_force(palette.as_deref()).ok.color();
    for (mark, mut node, mut text, mut font, mut tint) in &mut marks {
        let (colour, font_px) = match mark {
            ScopeMark::Prompt => (lit, prompt_font_px),
            _ => (colour, font_px),
        };
        if tint.0 != colour {
            tint.0 = colour;
        }
        // (text, top-left pixel).
        let shown: Option<(String, Vec2)> = match *mark {
            ScopeMark::Bearing(i) => bearings.get(i).and_then(|&b| {
                let label = format!("{b:03}");
                let half = Vec2::new(0.5 * glyph_w * label.len() as f32, 0.5 * glyph_h);
                scope_px(&layout, f32::from(b), rim_m).map(|px| (label, px - half))
            }),
            ScopeMark::Ring(i) => rings.get(i).and_then(|&r| {
                scope_px(&layout, 0.0, f32::from(r)).map(|px| {
                    (
                        format!("{r} M"),
                        px + Vec2::new(0.3 * font_px, 0.15 * glyph_h),
                    )
                })
            }),
            ScopeMark::Range => {
                let r = layout.ppi_radius_px();
                let corner = layout.ppi_centre_px() - Vec2::splat(r);
                Some((format!("RNG {} M", range_m.round() as u32), corner))
            }
            ScopeMark::Prompt => prompt.clone().map(|label| {
                let at = prompt_px(&layout, label.chars().count(), font_px);
                (label, at)
            }),
        };
        let want = match &shown {
            Some((_, at)) => (Display::Flex, Val::Px(at.x), Val::Px(at.y)),
            None => (Display::None, node.left, node.top),
        };
        if (node.display, node.left, node.top) != want {
            (node.display, node.left, node.top) = want;
        }
        if let Some((label, _)) = shown
            && text.0 != label
        {
            text.0 = label;
        }
        let size = FontSize::Px(font_px);
        if font.font_size != size {
            font.font_size = size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_every_thirty_degrees() {
        let crt = CrtTuning::default();
        assert_eq!(
            labelled_bearings(&crt),
            [0, 30, 60, 90, 120, 150, 180, 210, 240, 270, 300, 330]
        );
        let none = CrtTuning {
            tick_major_deg: 0.0,
            ..crt
        };
        assert!(labelled_bearings(&none).is_empty());
        let too_many = CrtTuning {
            tick_major_deg: 1.0,
            ..crt
        };
        assert!(labelled_bearings(&too_many).is_empty());
    }

    #[test]
    fn each_range_labels_its_own_rings() {
        let crt = CrtTuning::default();
        assert_eq!(crt.range_m(), 220.0);
        assert_eq!(labelled_rings(&crt), [50, 100, 150]);
        let close = crt.for_range(true);
        assert_eq!(close.range_m(), 80.0);
        assert_eq!(labelled_rings(&close), [20, 40, 60]);
    }

    #[test]
    fn letters_sit_on_the_lines_they_name() {
        for close in [false, true] {
            let crt = CrtTuning::default().for_range(close);
            let l = CrtLayout::new(
                &crt,
                Vec2::new(1600.0, 900.0),
                pinger_core::CellCoord::new(0, 0),
                Vec2::splat(256.0),
                0.0,
            );
            let (c, r) = (l.ppi_centre_px(), l.ppi_radius_px());
            // North is up, east is right; curvature pulls the rim in a little.
            let n = scope_px(&l, 0.0, 0.9 * crt.range_m()).expect("on the scope");
            assert!((n.x - c.x).abs() < 0.5 && n.y < c.y);
            let share = (c.y - n.y) / r;
            assert!((0.8..0.9).contains(&share), "{share}");
            let e = scope_px(&l, 90.0, 0.5 * crt.range_m()).expect("on the scope");
            assert!((e.y - c.y).abs() < 0.5 && e.x > c.x);
            // A ring's label is on its ring: the same pixel distance from
            // the centre at any bearing.
            for ring in labelled_rings(&crt) {
                let a = scope_px(&l, 0.0, f32::from(ring)).expect("on the scope");
                let b = scope_px(&l, 137.0, f32::from(ring)).expect("on the scope");
                assert!((a.distance(c) - b.distance(c)).abs() < 1.0);
            }
            // The numbers are inside the rim and outside every labelled ring.
            let inset = bearing_label_inset(&crt);
            assert!(1.0 - inset > 0.85 && inset > 2.0 * crt.tick_length);
            assert_eq!(scope_px(&l, 45.0, 1.01 * crt.range_m()), None);
            // The arm prompt (Q290): centred under the sub, inside the
            // first ring's label and well inside the rim.
            let words = "RECORDER IN REACH - PRESS E";
            let font_px = 20.0;
            let at = prompt_px(&l, words.len(), font_px);
            let width = GLYPH_EM * font_px * words.len() as f32;
            assert!((at.x + 0.5 * width - c.x).abs() < 0.5, "{at}");
            assert!(at.y > c.y + 0.1 * r && at.y + font_px < c.y + 0.4 * r);
            assert!(width < 1.2 * r, "{width} of {r}");
            // On a scope with little room it is as large as fits (Q332).
            let fitted = prompt_font_px(&l, words.len(), 0.14 * r);
            assert!(GLYPH_EM * fitted * words.len() as f32 <= 1.7 * r);
        }
    }
}

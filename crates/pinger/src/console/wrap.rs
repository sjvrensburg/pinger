//! The console wraps round the pilot (Q336): the sonar faces them squarely,
//! the BTR and the fathometer turn in from the sides, and the upper row
//! leans over them.
//!
//! The console is drawn flat, as [`ConsoleLayout`] places it, and one pass
//! after the UI ([`ConsoleWrap`], `assets/shaders/console_wrap.wgsl`) folds
//! it: three [`Face`]s, each a rect of the flat picture seen as a rectangle
//! in perspective. Everything between the sides stays where it was drawn,
//! pixel for pixel, so the scope is round and as sharp as without it.
//!
//! ```text
//!  \------------------------------------------/
//!   \   COMMS            |      SYSTEMS      /
//!    --------------------------------------
//!  |---___                          ___---|
//!  |      |  +------------------+  |      |
//!  | BTR  |  |      SONAR       |  | FATH |
//!  |   ___|  +------------------+  |___   |
//!  |---                                ---|
//! ```
//!
//! Only the console view of a desktop screen is folded, and only while it
//! rests: a focus view, a menu and every touch screen are flat. A change of
//! view unfolds the console first ([`WRAP_S`]), then moves the panels.
//!
//! # The death scenes (Q351)
//! When the pilot dies the same pass draws the cockpit's end
//! ([`ConsoleWrap::with_scene`], [`crate::death_scene`]): the screens going
//! out, the red light, the water, the eyes closing. It then runs on a flat
//! console too (touch screens, a focus view), which it leaves flat.
//!
//! Pointers are given in the picture the player sees; [`Fold::flat`] takes
//! them back to the flat console, where [`ConsoleLayout::hit`] looks.

use bevy::core_pipeline::Core2d;
use bevy::core_pipeline::fullscreen_material::FullscreenMaterial;
use bevy::core_pipeline::upscaling::upscaling;
use bevy::ecs::schedule::{ScheduleConfigs, ScheduleLabel};
use bevy::ecs::system::BoxedSystem;
use bevy::math::{DMat3, DVec2, DVec3, Rect, Vec2, Vec4};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_resource::ShaderType;
use bevy::shader::ShaderRef;
use bevy::ui::IsDefaultUiCamera;
use bevy::ui_render::render_pass::ui_pass;

use super::layout::{ConsoleLayout, Instrument};
use super::readouts::readout_glass;
use super::{ConsoleScreen, ConsoleSystems, console_wanted};
use crate::death_scene::{AlarmLight, DeathSceneTuning, INSTRUMENTS, Moment, moment_of};
use crate::flow::DeathSequence;
use crate::palette::{self, Palette};
use crate::perception::HudState;
use crate::perception::hud::WarningKind;
use crate::state::AppState;
use crate::tuning::Tuned;
use pinger_vessel::Severity;

/// The folding shader.
pub const WRAP_SHADER: &str = "shaders/console_wrap.wgsl";
/// Seconds the console takes to fold or unfold.
pub const WRAP_S: f32 = 0.12;
/// How far the lower corners of the upper row draw in, share of the width.
const LEAN: f32 = 0.0275;
/// How far the outer edge of a side reaches past the flat row, shares of
/// the height: above it, and below it (off the screen's bottom).
const REACH: (f32, f32) = (0.008, 0.034);
/// Faces of the fold: the upper row, the left side, the right side.
pub const FACES: usize = 3;
/// Glass that goes dark in a death scene: each instrument's picture and
/// aside, and the strip of lamps.
pub const SCREENS: usize = 2 * INSTRUMENTS + 1;

/// One face: a rect of the flat console and where its corners are seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    /// On the flat console.
    pub src: Rect,
    /// Top left, top right, bottom right, bottom left, as seen.
    pub dst: [Vec2; 4],
    /// Seen to flat (projective).
    inverse: DMat3,
    forward: DMat3,
}

fn project(m: &DMat3, p: Vec2) -> Vec2 {
    let h = *m * DVec3::new(f64::from(p.x), f64::from(p.y), 1.0);
    DVec2::new(h.x / h.z, h.y / h.z).as_vec2()
}

fn corners(r: Rect) -> [Vec2; 4] {
    [
        r.min,
        Vec2::new(r.max.x, r.min.y),
        r.max,
        Vec2::new(r.min.x, r.max.y),
    ]
}

impl Face {
    /// `src` seen with its corners at `dst` (a convex quad, in the order of
    /// [`Face::dst`]).
    pub fn new(src: Rect, dst: [Vec2; 4]) -> Self {
        // The unit square to the quad (Heckbert 1989), after `src` to the
        // unit square.
        let [p0, p1, p2, p3] = dst.map(Vec2::as_dvec2);
        let (d1, d2, s) = (p1 - p2, p3 - p2, p0 - p1 + p2 - p3);
        let det = d1.x * d2.y - d2.x * d1.y;
        let g = (s.x * d2.y - d2.x * s.y) / det;
        let h = (d1.x * s.y - s.x * d1.y) / det;
        let quad = DMat3::from_cols(
            (p1 - p0 + g * p1).extend(g),
            (p3 - p0 + h * p3).extend(h),
            p0.extend(1.0),
        );
        let (min, size) = (src.min.as_dvec2(), src.size().as_dvec2());
        let unit = DMat3::from_scale(1.0 / size) * DMat3::from_translation(-min);
        let forward = quad * unit;
        Self {
            src,
            dst,
            inverse: forward.inverse(),
            forward,
        }
    }

    /// Where a point of the flat console is seen.
    pub fn seen(&self, flat: Vec2) -> Vec2 {
        project(&self.forward, flat)
    }

    /// The point of the flat console seen at `px`, if it is on this face.
    pub fn flat(&self, px: Vec2) -> Option<Vec2> {
        let p = project(&self.inverse, px);
        self.src.contains(p).then_some(p)
    }
}

/// The console folded `amount` of the way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fold {
    /// The upper row, the left side, the right side.
    pub faces: [Face; FACES],
    /// What stays as it is drawn: the sonar's panel, with its margin.
    pub centre: Rect,
}

impl Fold {
    /// The fold of `console` (its console view, [`ConsoleLayout::folds`]),
    /// `amount` 0 (flat) to 1.
    pub fn new(console: &ConsoleLayout, amount: f32) -> Self {
        let (w, h) = (console.viewport.x, console.viewport.y);
        let panel = |i| console.slot(i).panel;
        let (top, btr) = (panel(Instrument::Comms), panel(Instrument::Btr));
        let (sonar, fath) = (panel(Instrument::Sonar), panel(Instrument::Fathometer));
        // Half the gap between two panels: the faces meet in the dark.
        let pad = 0.5 * (btr.min.y - top.max.y);
        let row = (btr.min.y - pad, btr.max.y + pad);
        let centre = Rect::from_corners(sonar.min - pad, sonar.max + pad);

        let upper = Rect::new(0.0, 0.0, w, top.max.y + pad);
        let lean = LEAN * w;
        let upper_dst = [
            upper.min,
            Vec2::new(w, 0.0),
            Vec2::new(w - lean, upper.max.y),
            Vec2::new(lean, upper.max.y),
        ];
        let (rise, fall) = (row.0 - REACH.0 * h, row.1 + REACH.1 * h);
        let left = Rect::new(0.0, row.0, centre.min.x, row.1);
        let left_dst = [
            Vec2::new(0.0, rise),
            centre.min,
            Vec2::new(centre.min.x, centre.max.y),
            Vec2::new(0.0, fall),
        ];
        let right = Rect::new(fath.min.x - pad, row.0, w, row.1);
        let right_dst = [
            Vec2::new(centre.max.x, centre.min.y),
            Vec2::new(w, rise),
            Vec2::new(w, fall),
            centre.max,
        ];
        let face = |src: Rect, dst: [Vec2; 4]| {
            let from = corners(src);
            Face::new(
                src,
                std::array::from_fn(|k| from[k].lerp(dst[k], amount.clamp(0.0, 1.0))),
            )
        };
        Self {
            faces: [
                face(upper, upper_dst),
                face(left, left_dst),
                face(right, right_dst),
            ],
            centre,
        }
    }

    /// The point of the flat console seen at `px` (`None`: the dark between
    /// the panels).
    pub fn flat(&self, px: Vec2) -> Option<Vec2> {
        self.faces
            .iter()
            .find_map(|f| f.flat(px))
            .or_else(|| self.centre.contains(px).then_some(px))
    }

    /// Where a point of the flat console is seen.
    pub fn seen(&self, flat: Vec2) -> Vec2 {
        self.faces
            .iter()
            .find(|f| f.src.contains(flat))
            .map_or(flat, |f| f.seen(flat))
    }
}

/// The folding pass: a component of the presentation camera while the
/// console is folded, and the pass's uniform (`@group(0) @binding(2)`).
///
/// WGSL twin: `struct WrapParams` in `assets/shaders/console_wrap.wgsl`
/// (`tests/console.rs` compares the layouts with naga): 576 bytes. Pixels
/// are physical, `y` down.
#[repr(C)]
#[derive(Component, ExtractComponent, ShaderType, Debug, Clone, Copy, PartialEq, Default)]
#[extract_app(RenderApp)]
pub struct ConsoleWrap {
    /// Target size.
    pub resolution: Vec2,
    /// How far folded, 0-1. 0: flat, and only drawn for a death scene.
    pub amount: f32,
    /// Physical pixels per logical pixel.
    pub scale: f32,
    /// The part that is not folded (min, max).
    pub centre: Vec4,
    /// Linear RGB of the dark behind the panels (`Palette::console_shadow`).
    pub recess: Vec4,
    /// Per face, its rect on the flat console (min, max).
    pub src: [Vec4; FACES],
    /// Per face, brightness at its left, right, top and bottom edge.
    pub shade: [Vec4; FACES],
    /// Per face, the three rows of the matrix from seen to flat.
    pub inverse: [Vec4; 3 * FACES],
    /// The death scene's: the glass of every screen on the flat console
    /// (min, max): five pictures, their five asides, the strip of lamps.
    pub screens: [Vec4; SCREENS],
    /// How far each of them is on, 0-1, four to a vector.
    pub power: [Vec4; SCREENS.div_ceil(4)],
    /// The cabin lamp, the red light, the dark over everything (0-1), and 1
    /// while a scene plays.
    pub light: Vec4,
    /// The water's surface (pixels from the top), seconds into the scene,
    /// how far apart the pilot sees double (pixels), how far the eyes have
    /// closed (0-1).
    pub water: Vec4,
    /// How far the view is thrown, pixels (two unused).
    pub shake: Vec4,
    /// How far each jet of water has come in (right, left, above), and how
    /// white the water is, 0-1.
    pub breach: Vec4,
}

impl ConsoleWrap {
    /// The uniform for `console` folded by `amount`, on a target of `scale`
    /// physical pixels per logical one.
    pub fn build(console: &ConsoleLayout, amount: f32, scale: f32, palette: &Palette) -> Self {
        let fold = Fold::new(console, amount);
        let v4 = |r: Rect| Vec4::new(r.min.x, r.min.y, r.max.x, r.max.y) * scale;
        // The sides catch more of the cabin's light towards the pilot; the
        // upper row hangs over them, its lower edge the furthest away.
        let shade = [
            Vec4::new(1.0, 1.0, 1.02, 0.94),
            Vec4::new(1.06, 0.90, 1.0, 1.0),
            Vec4::new(0.90, 1.06, 1.0, 1.0),
        ];
        let mut inverse = [Vec4::ZERO; 3 * FACES];
        for (k, f) in fold.faces.iter().enumerate() {
            // Physical pixels in, physical pixels out.
            let s = f64::from(scale);
            let m = DMat3::from_diagonal(DVec3::new(s, s, 1.0))
                * f.inverse
                * DMat3::from_diagonal(DVec3::new(1.0 / s, 1.0 / s, 1.0));
            let t = (m * (1.0 / m.z_axis.z)).transpose();
            for (j, row) in [t.x_axis, t.y_axis, t.z_axis].into_iter().enumerate() {
                inverse[3 * k + j] = row.as_vec3().extend(0.0);
            }
        }
        Self {
            resolution: console.viewport * scale,
            amount,
            scale,
            centre: v4(fold.centre),
            recess: palette.console_shadow.linear(),
            src: fold.faces.map(|f| v4(f.src)),
            shade: shade.map(|s| Vec4::ONE.lerp(s, amount)),
            inverse,
            ..Self::default()
        }
    }

    /// The uniform for a console that lies flat.
    pub fn flat(console: &ConsoleLayout, scale: f32, palette: &Palette) -> Self {
        Self {
            resolution: console.viewport * scale,
            scale,
            recess: palette.console_shadow.linear(),
            ..Self::default()
        }
    }

    /// The same with the death scene at `m` on it, `layout` being drawn.
    pub fn with_scene(mut self, layout: &ConsoleLayout, m: &Moment) -> Self {
        let v4 = |r: Rect| Vec4::new(r.min.x, r.min.y, r.max.x, r.max.y) * self.scale;
        let mut on = [1.0; 4 * SCREENS.div_ceil(4)];
        for (k, slot) in layout.slots.iter().enumerate() {
            self.screens[k] = v4(slot.screen);
            self.screens[INSTRUMENTS + k] = v4(readout_glass(slot).unwrap_or_default());
            on[k] = m.instruments[k];
            on[INSTRUMENTS + k] = m.instruments[k];
        }
        self.screens[2 * INSTRUMENTS] = v4(layout.annunciator);
        on[2 * INSTRUMENTS] = m.strip;
        for (v, four) in self.power.iter_mut().zip(on.as_chunks::<4>().0) {
            *v = Vec4::from_array(*four);
        }
        let size = self.resolution;
        // A dry scene has its water well under the view: no ripple shows.
        let surface = if m.water > 0.0 {
            size.y * (1.02 - 1.06 * m.water)
        } else {
            2.0 * size.y
        };
        self.light = Vec4::new(m.lamp, m.red, m.black, 1.0);
        self.water = Vec4::new(surface, m.seconds, m.daze * size.x, m.closed);
        self.shake = (m.shake * size.y).extend(0.0).extend(0.0);
        self.breach = Vec4::new(m.jets[0], m.jets[1], m.jets[2], m.foam);
        self
    }
}

impl FullscreenMaterial for ConsoleWrap {
    fn fragment_shader() -> ShaderRef {
        WRAP_SHADER.into()
    }

    fn schedule() -> impl ScheduleLabel + Clone {
        Core2d
    }

    fn schedule_configs(system: ScheduleConfigs<BoxedSystem>) -> ScheduleConfigs<BoxedSystem> {
        system.after(ui_pass).before(upscaling)
    }
}

/// Adds the pass where the console is built.
pub(super) struct WrapPlugin;

impl Plugin for WrapPlugin {
    fn build(&self, app: &mut App) {
        if !console_wanted(app) {
            return;
        }
        app.add_plugins(
            bevy::core_pipeline::fullscreen_material::FullscreenMaterialPlugin::<ConsoleWrap>::default(),
        )
        .add_systems(PostUpdate, fold_console.in_set(ConsoleSystems::Place))
        .add_systems(OnExit(AppState::Dive), unfold);
    }
}

/// Air that has gone critical, O2 or CO2, as the HUD's own lamps say it.
fn air_is_critical(hud: &HudState) -> bool {
    [WarningKind::Oxygen, WarningKind::Co2]
        .into_iter()
        .any(|k| hud.warning(k).is_some_and(|s| s >= Severity::Critical))
}

/// `PostUpdate`: the pass follows [`ConsoleScreen::wrap`], the red light of
/// bad air, and the death scene (not under a menu, which the pass would
/// darken too).
#[allow(clippy::too_many_arguments)] // Bevy system params.
fn fold_console(
    mut commands: Commands,
    screen: Option<Res<ConsoleScreen>>,
    tuned: Option<Res<Tuned<Palette>>>,
    death: Option<Res<DeathSequence>>,
    scenes: Option<Res<Tuned<DeathSceneTuning>>>,
    hud: Option<Res<HudState>>,
    time: Res<Time>,
    mut alarm: Local<f32>,
    mut cameras: Query<(Entity, Option<&mut ConsoleWrap>), With<IsDefaultUiCamera>>,
) {
    let light = scenes
        .as_deref()
        .map_or_else(AlarmLight::default, |t| t.0.alarm);
    let step = time.delta_secs() / light.rise_s;
    *alarm = if hud.as_deref().is_some_and(air_is_critical) {
        *alarm + step
    } else {
        *alarm - step
    }
    .clamp(0.0, 1.0);
    let moment = match moment_of(death.as_deref(), scenes.as_deref()) {
        Some(m) => Some(m.under(&light.at(*alarm))),
        None => (*alarm > 0.0).then(|| light.at(*alarm)),
    };
    let want = screen.and_then(|s| {
        let palette = palette::in_force(tuned.as_deref());
        let folded = (s.wrap > 0.0 && s.target.folds())
            .then(|| ConsoleWrap::build(&s.target, super::layout::ease(s.wrap), s.scale, &palette));
        match moment.filter(|_| !s.menu) {
            Some(m) => Some(
                folded
                    .unwrap_or_else(|| ConsoleWrap::flat(&s.layout, s.scale, &palette))
                    .with_scene(&s.layout, &m),
            ),
            None => folded,
        }
    });
    for (camera, pass) in &mut cameras {
        match (want, pass) {
            (Some(w), Some(mut p)) => {
                p.set_if_neq(w);
            }
            (Some(w), None) => {
                commands.entity(camera).insert(w);
            }
            (None, Some(_)) => {
                commands.entity(camera).remove::<ConsoleWrap>();
            }
            (None, None) => {}
        }
    }
}

/// `OnExit(Dive)`: the debrief is flat.
fn unfold(mut commands: Commands, cameras: Query<Entity, With<ConsoleWrap>>) {
    for camera in &cameras {
        commands.entity(camera).remove::<ConsoleWrap>();
    }
}

#[cfg(test)]
mod tests {
    use pinger_agent_protocol::ConsoleView;

    use super::*;

    const SIZES: [(f32, f32); 5] = [
        (1280.0, 720.0),
        (1600.0, 900.0),
        (1920.0, 1080.0),
        (1920.0, 1200.0),
        (3440.0, 1440.0),
    ];

    fn console(w: f32, h: f32) -> ConsoleLayout {
        ConsoleLayout::new(Vec2::new(w, h), ConsoleView::Console)
    }

    #[test]
    fn a_face_takes_its_corners_there_and_back() {
        for (w, h) in SIZES {
            for amount in [0.0, 0.4, 1.0] {
                let fold = Fold::new(&console(w, h), amount);
                for f in fold.faces {
                    for (from, to) in corners(f.src).into_iter().zip(f.dst) {
                        assert!(f.seen(from).distance(to) < 1e-2, "{w}x{h} {f:?}");
                    }
                    let c = f.src.center();
                    let back = f.flat(f.seen(c)).expect("on the face");
                    assert!(back.distance(c) < 1e-2, "{w}x{h}: {back} {c}");
                }
            }
        }
    }

    #[test]
    fn unfolded_nothing_moves() {
        let fold = Fold::new(&console(1600.0, 900.0), 0.0);
        for p in [
            Vec2::new(200.0, 100.0),
            Vec2::new(100.0, 600.0),
            Vec2::new(1500.0, 600.0),
        ] {
            assert!(fold.seen(p).distance(p) < 1e-2, "{p}");
        }
    }

    /// The scope is what the player steers by: it is never bent, and no
    /// other panel covers it.
    #[test]
    fn the_sonar_is_not_bent() {
        for (w, h) in SIZES {
            let l = console(w, h);
            let fold = Fold::new(&l, 1.0);
            let r = l.slot(Instrument::Sonar).panel;
            for p in corners(r).into_iter().chain([r.center()]) {
                assert_eq!(fold.flat(p), Some(p), "{w}x{h}");
            }
        }
    }

    /// Every other instrument is still read whole: its picture and readouts
    /// stay on the screen, at nearly their size.
    #[test]
    fn the_sides_stay_on_the_screen_and_legible() {
        for (w, h) in SIZES {
            let l = console(w, h);
            let fold = Fold::new(&l, 1.0);
            let screen = Rect::new(0.0, 0.0, w, h);
            for s in &l.slots {
                for r in [Some(s.screen), s.aside, Some(s.title)]
                    .into_iter()
                    .flatten()
                {
                    for p in corners(r) {
                        let q = fold.seen(p);
                        // A bottom corner of the outer frame may dip a
                        // little under the edge, never the lettering.
                        let slack = 0.02 * h;
                        assert!(
                            screen.inflate(slack).contains(q),
                            "{w}x{h} {:?}: {p} seen at {q}",
                            s.instrument
                        );
                    }
                    let c = r.center();
                    let k = fold.seen(c + Vec2::Y).distance(fold.seen(c));
                    assert!((0.9..1.15).contains(&k), "{w}x{h} {:?}: {k}", s.instrument);
                }
                for p in corners(s.plot) {
                    assert!(screen.contains(fold.seen(p)), "{w}x{h} {:?}", s.instrument);
                }
            }
        }
    }

    /// A click lands on the instrument the player sees under it.
    #[test]
    fn a_click_finds_the_instrument_seen_there() {
        for (w, h) in SIZES {
            let l = console(w, h);
            let fold = Fold::new(&l, 1.0);
            for i in Instrument::ALL {
                let seen = fold.seen(l.slot(i).title.center());
                let hit = fold.flat(seen).and_then(|p| l.hit(p));
                assert_eq!(hit, Some(i.view()), "{w}x{h} {i:?}");
            }
        }
    }

    #[test]
    fn only_a_desktop_console_folds() {
        let size = Vec2::new(1366.0, 1024.0);
        for view in ConsoleView::ALL {
            let folds = ConsoleLayout::new(size, view).folds();
            assert_eq!(folds, view == ConsoleView::Console, "{view:?}");
            assert!(!ConsoleLayout::of(size, view, true).folds(), "{view:?}");
        }
    }

    /// Q351: the scene knows every piece of glass, in the order the shader
    /// reads their power, and leaves the fold alone.
    #[test]
    fn a_death_scene_lies_over_the_fold() {
        let l = console(1600.0, 900.0);
        let (pal, scale) = (Palette::default(), 2.0);
        let folded = ConsoleWrap::build(&l, 1.0, scale, &pal);
        assert_eq!(folded.light.w, 0.0, "no scene");
        let script = DeathSceneTuning::default().hull;
        // The fathometer is out, the BTR on its way, the rest still on.
        let m = script.at(1.7);
        let p = folded.with_scene(&l, &m);
        assert_eq!(
            (p.src, p.inverse, p.amount),
            (folded.src, folded.inverse, 1.0)
        );
        assert_eq!(p.light.w, 1.0);
        let on = |k: usize| p.power[k / 4][k % 4];
        for i in Instrument::ALL {
            let k = i.index();
            let r = l.slot(i).screen;
            assert_eq!(p.screens[k].x, r.min.x * scale);
            assert_eq!(on(k), m.instruments[k], "{i:?}");
            assert_eq!(on(INSTRUMENTS + k), on(k), "{i:?}: its readouts too");
        }
        assert_eq!(on(Instrument::Fathometer.index()), 0.0);
        assert!(on(Instrument::Btr.index()) < 1.0);
        assert_eq!(on(Instrument::Sonar.index()), 1.0);
        assert_eq!(on(2 * INSTRUMENTS), 1.0, "the strip");
        // The water is in the lower part of the view, and nowhere when dry.
        assert!(p.water.x > 300.0 && p.water.x < 1800.0, "{}", p.water.x);
        assert_eq!(p.breach, Vec4::new(1.0, 1.0, m.jets[2], 1.0));
        let dry = ConsoleWrap::flat(&l, scale, &pal).with_scene(&l, &script.at(0.2));
        assert_eq!((dry.amount, dry.light.w), (0.0, 1.0));
        assert!(dry.water.x > 1.5 * dry.resolution.y);
    }

    #[test]
    fn the_uniform_is_576_bytes_in_physical_pixels() {
        assert_eq!(ConsoleWrap::min_size().get(), 576);
        let l = console(1600.0, 900.0);
        let p = ConsoleWrap::build(&l, 1.0, 2.0, &Palette::default());
        assert_eq!(p.resolution, Vec2::new(3200.0, 1800.0));
        // The matrix takes the physical pixel seen to the physical flat one.
        let fold = Fold::new(&l, 1.0);
        let flat = l.slot(Instrument::Btr).screen.center();
        let seen = (fold.seen(flat) * 2.0).extend(1.0);
        let row = |j: usize| p.inverse[3 + j].truncate().dot(seen);
        let got = Vec2::new(row(0), row(1)) / row(2);
        assert!(got.distance(flat * 2.0) < 0.05, "{got} {flat}");
    }
}

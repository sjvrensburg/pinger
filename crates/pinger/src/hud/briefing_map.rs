//! Draws the briefing's map (Q324): the [`BriefingMap`] as a slowly turning
//! wireframe beside the contract, and beside the pause menu (Q357), seen from
//! above at an angle.
//!
//! A bright level plane sweeps up and down through it. Where the plane cuts
//! the walls is the outline the scope draws at that depth, in the scope's own
//! colour: the pilot sees, before the dive, that the flat picture in the sub
//! is one slice of a cave with height. The thermal layer is a dashed plane.
//! The start is an arrow along the sub's bow, a room with recorders carries a
//! mark in its middle, the buoy hangs where it hangs.
//!
//! Drawing only. The lines are projected here and drawn on the CPU into one
//! image: the game has no 3D pipeline, and a few hundred lines need none.
//! On the briefing the map turns with the tick, so a replay video shows it as
//! the player saw it (on the pause screen, which no replay has, no tick runs
//! and the frames' time turns it), less the turning by hand (LEFT/RIGHT, [`MapView::turn`]), which is
//! not a command and changes nothing but this picture.

use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::text::FontSize;
use pinger_core::TrenchPos;

use super::HUD_FONT;
use crate::flow::menu::{MenuOverlay, clock_runs};
use crate::palette::{self, Hex, Palette};
use crate::perception::{BriefingMap, BriefingMapTuning};
use crate::sim::SimTick;
use crate::tuning::Tuned;

/// The picture is at most this many pixels wide or high; a larger panel
/// shows it enlarged.
const MAX_SIDE_PX: f32 = 1200.0;
/// The labels' text size, a share of the screen's height; and at most this
/// share of the map's width, at least so many pixels (a phone, Q332).
const LABEL_SHARE: f32 = 0.03;
const LABEL_OF_WIDTH: f32 = 0.036;
const LABEL_MIN_PX: f32 = 12.0;
/// Straight pieces in the rim of a level plane.
const RIM_SEGMENTS: usize = 96;
/// Shown while the sector is still being charted.
pub const PENDING_TEXT: &str = "CHARTING THE SECTOR\u{2026}";

/// The map's panel in the menu card.
#[derive(Component, Debug)]
pub struct MapPanel;

/// A label on the panel.
#[derive(Component, Debug)]
pub struct MapLabel;

/// Which way the map is seen. Presentation only.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct MapView {
    /// The compass direction that points away from the viewer, radians.
    pub yaw: f32,
    /// The player has turned it by hand: it no longer turns by itself.
    pub by_hand: bool,
    /// The last tick drawn, while there is a map.
    tick: Option<u64>,
    /// Seconds since the map appeared.
    seconds: f32,
}

impl MapView {
    /// Turn it by `angle` radians by hand.
    pub fn turn(&mut self, angle: f32) {
        self.by_hand = true;
        self.yaw = (self.yaw + angle).rem_euclid(TAU);
    }

    /// Let it turn by itself until `tick`, and `held_s` more that passed while
    /// a menu held the clock; gives the seconds since the map appeared.
    fn advance(&mut self, tick: u64, held_s: f32, tuning: &BriefingMapTuning) -> f32 {
        let hz = pinger_core::units::FIXED_TICK_HZ as f32;
        if let Some(last) = self.tick.replace(tick) {
            let dt = tick.saturating_sub(last) as f32 / hz + held_s;
            self.seconds += dt;
            if !self.by_hand {
                self.yaw = (self.yaw + TAU * dt / tuning.turn_s).rem_euclid(TAU);
            }
        }
        self.seconds
    }
}

/// Where the level plane is, 0 at the top of the map and 1 at the bottom,
/// `t` seconds in: down and up again in `period_s`.
pub fn sweep_at(t: f32, period_s: f32) -> f32 {
    let phase = (t / period_s).rem_euclid(1.0);
    1.0 - (2.0 * phase - 1.0).abs()
}

/// A parallel projection of world metres onto the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Projection {
    /// The point in the middle of the picture.
    centre: Vec3,
    yaw: f32,
    tilt: f32,
    depth_scale: f32,
    /// Pixels per metre.
    scale: f32,
    size: Vec2,
    /// How far from the middle anything lies, metres.
    reach: f32,
}

impl Projection {
    /// Fit a map that stays within `radius` of `centre` over the ground and
    /// `half_height` in depth, whichever way it is turned.
    fn fit(
        size: Vec2,
        centre: Vec3,
        radius: f32,
        half_height: f32,
        yaw: f32,
        tuning: &BriefingMapTuning,
    ) -> Self {
        let tilt = tuning.tilt_deg.to_radians();
        let high = radius * tilt.sin() + half_height * tuning.depth_scale * tilt.cos();
        let scale = (0.5 * size.x / radius.max(1.0)).min(0.5 * size.y / high.max(1.0));
        Self {
            centre,
            yaw,
            tilt,
            depth_scale: tuning.depth_scale,
            scale: 0.98 * scale,
            size,
            reach: radius.max(1.0),
        }
    }

    /// Metres right of, above and behind the middle, as seen.
    fn seen(&self, p: Vec3) -> Vec3 {
        let d = p - self.centre;
        let (s, c) = self.yaw.sin_cos();
        let (right, away) = (d.x * c - d.y * s, d.x * s + d.y * c);
        let down = d.z * self.depth_scale;
        let (st, ct) = self.tilt.sin_cos();
        Vec3::new(right, away * st - down * ct, away * ct + down * st)
    }

    /// The pixel of `p`.
    fn px(&self, p: Vec3) -> Vec2 {
        let v = self.seen(p);
        0.5 * self.size + self.scale * Vec2::new(v.x, -v.y)
    }

    /// How bright a line there is: near ones full, far ones faint.
    fn light(&self, p: Vec3) -> f32 {
        (0.7 - 0.45 * self.seen(p).z / self.reach).clamp(0.18, 1.0)
    }
}

/// The picture: RGBA rows from the top.
struct Canvas {
    width: usize,
    height: usize,
    data: Vec<u8>,
    face: [f32; 3],
}

fn rgb(c: Hex) -> [f32; 3] {
    [c.0.red, c.0.green, c.0.blue]
}

impl Canvas {
    fn new(size: UVec2, face: Hex) -> Self {
        let face = rgb(face);
        let [r, g, b] = face.map(|v| (v * 255.0).round() as u8);
        Self {
            width: size.x as usize,
            height: size.y as usize,
            data: [r, g, b, 255].repeat((size.x * size.y) as usize),
            face,
        }
    }

    /// Light one pixel; the brighter of what is there and this stays.
    fn plot(&mut self, x: i32, y: i32, colour: [f32; 3], light: f32) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        let at = 4 * (y as usize * self.width + x as usize);
        for (k, c) in colour.into_iter().enumerate() {
            let v = self.face[k] + (c - self.face[k]) * light.clamp(0.0, 1.0);
            self.data[at + k] = self.data[at + k].max((v * 255.0).round() as u8);
        }
    }

    /// A smooth line one pixel wide.
    fn line(&mut self, a: Vec2, b: Vec2, colour: [f32; 3], light: f32) {
        let d = b - a;
        let steps = d.abs().max_element().ceil();
        // Not finite, or far off the picture: nothing sensible to draw.
        if !steps.is_finite() || steps > 1e5 {
            return;
        }
        let steep = d.y.abs() > d.x.abs();
        let n = steps.max(1.0) as usize;
        for i in 0..=n {
            let p = a + d * (i as f32 / n as f32);
            let (main, side) = if steep { (p.y, p.x) } else { (p.x, p.y) };
            let (main, base) = (main.round() as i32, side.floor());
            let share = side - base;
            for (k, w) in [(0, 1.0 - share), (1, share)] {
                let side = base as i32 + k;
                let (x, y) = if steep { (side, main) } else { (main, side) };
                self.plot(x, y, colour, light * w);
            }
        }
    }

    /// A line three pixels wide.
    fn bold(&mut self, a: Vec2, b: Vec2, colour: [f32; 3]) {
        for o in [Vec2::ZERO, Vec2::X, Vec2::Y] {
            self.line(a + o, b + o, colour, 1.0);
        }
    }

    /// A diamond outline around `at`.
    fn diamond(&mut self, at: Vec2, r: f32, colour: [f32; 3]) {
        let c = [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y].map(|d| at + d * r);
        for k in 0..4 {
            self.bold(c[k], c[(k + 1) % 4], colour);
        }
    }
}

/// What a label says, where (picture pixels) and in which colour.
#[derive(Debug, Clone, PartialEq)]
struct Label {
    text: String,
    at: Vec2,
    colour: Hex,
}

fn to_vec(p: TrenchPos) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// Draw `map` seen along `yaw` with the level plane at `level` (0 top, 1
/// bottom of the map).
fn paint(
    map: &BriefingMap,
    size: UVec2,
    yaw: f32,
    level: f32,
    tuning: &BriefingMapTuning,
    pal: &Palette,
) -> (Canvas, Vec<Label>) {
    let mut canvas = Canvas::new(size, pal.screen_face);
    let mut labels = Vec::new();
    let Some((lo, hi)) = map.walls.bounds() else {
        return (canvas, labels);
    };
    let (middle, radius) = map.girth;
    let centre = middle.extend(0.5 * (lo.z + hi.z));
    let view = Projection::fit(
        size.as_vec2(),
        centre,
        radius,
        0.5 * (hi.z - lo.z),
        yaw,
        tuning,
    );
    let (dim, bright) = (rgb(pal.screen_dim), rgb(pal.screen));
    for [a, b] in map.walls.shells().flat_map(|s| s.edges()) {
        canvas.line(view.px(a), view.px(b), dim, view.light(0.5 * (a + b)));
    }

    // Level planes: a disc that just holds the map, round like the scope.
    let rim = |z: f32| {
        (0..=RIM_SEGMENTS)
            .map(|k| {
                let (s, c) = (TAU * k as f32 / RIM_SEGMENTS as f32 + yaw).sin_cos();
                view.px((middle + radius * Vec2::new(s, c)).extend(z))
            })
            .collect::<Vec<_>>()
    };
    let side = |z: f32, right: f32| {
        let (s, c) = yaw.sin_cos();
        view.px((middle + right * radius * Vec2::new(c, -s)).extend(z))
    };
    for &z in &map.layers_m {
        for w in rim(z).windows(2).step_by(2) {
            canvas.line(w[0], w[1], rgb(pal.layer_cold), 1.0);
        }
        labels.push(Label {
            text: format!("THERMAL LAYER {z:.0} M"),
            at: side(z, -1.0),
            colour: pal.layer_cold,
        });
    }
    let z = lo.z + (hi.z - lo.z) * level.clamp(0.0, 1.0);
    for w in rim(z).windows(2) {
        canvas.line(w[0], w[1], bright, 0.45);
    }
    for [a, b] in map.walls.shells().flat_map(|s| s.slice(z)) {
        canvas.bold(view.px(a), view.px(b), bright);
    }
    labels.push(Label {
        text: format!("SCOPE AT {z:.0} M"),
        at: side(z, 1.0),
        colour: pal.screen,
    });

    let mark = 0.012 * size.as_vec2().min_element().max(300.0);
    for (room, &n) in map.survey.rooms.iter().zip(&map.recorders) {
        if n > 0 {
            let at = view.px(to_vec(room.centre));
            canvas.diamond(at, mark, rgb(pal.contact));
            labels.push(Label {
                text: if n == 1 {
                    "RECORDER".into()
                } else {
                    format!("{n} RECORDERS")
                },
                at,
                colour: pal.contact,
            });
        }
    }
    if let Some(b) = map.buoy {
        let at = view.px(to_vec(b));
        canvas.diamond(at, mark, rgb(pal.ok));
        labels.push(Label {
            text: "BUOY".into(),
            at,
            colour: pal.ok,
        });
    }
    let start = to_vec(map.start);
    let ahead = |angle: f32, m: f32| {
        let (s, c) = (map.heading + angle).sin_cos();
        start + Vec3::new(s, c, 0.0) * m
    };
    // About as long as a room is wide, so it can be read at any size.
    let tip = ahead(0.0, 0.16 * radius);
    canvas.bold(view.px(start), view.px(tip), rgb(pal.label));
    for side in [-0.35, 0.35] {
        let barb = ahead(side, 0.11 * radius);
        canvas.bold(view.px(tip), view.px(barb), rgb(pal.label));
    }
    labels.push(Label {
        text: "START".into(),
        at: view.px(start),
        colour: pal.label,
    });

    // A compass in the corner, lying level like the planes.
    let r = 0.06 * size.as_vec2().min_element();
    let hub = Vec2::new(1.6 * r, size.y as f32 - 1.6 * r);
    let point = |bearing: f32, k: f32| {
        let a = bearing - yaw;
        hub + r * k * Vec2::new(a.sin(), -a.cos() * view.tilt.sin())
    };
    for k in 0..4 {
        let b = FRAC_PI_2 * k as f32;
        canvas.line(hub, point(b, if k == 0 { 1.0 } else { 0.5 }), dim, 1.0);
    }
    canvas.bold(hub, point(0.0, 1.0), rgb(pal.label));
    labels.push(Label {
        text: "N".into(),
        at: point(0.0, 1.35),
        colour: pal.label,
    });
    (canvas, labels)
}

/// The labels' top left corners on a panel of `size` (its own pixels), each
/// beside its point, inside the panel and clear of the ones before it.
fn place_labels(labels: &[Label], size: Vec2, font_px: f32) -> Vec<Vec2> {
    let mut taken: Vec<Rect> = Vec::new();
    labels
        .iter()
        .map(|l| {
            let box_size = Vec2::new(0.42 * font_px * l.text.len() as f32, font_px);
            let most = (size - box_size).max(Vec2::ZERO);
            let right = l.at + Vec2::new(0.6 * font_px, -0.9 * font_px);
            let left = right - Vec2::X * (box_size.x + 1.2 * font_px);
            // To the right of its point or to the left, else as little lower
            // or higher as it takes.
            let at = (0..12)
                .flat_map(|i| [i, -i])
                .flat_map(|i| [right, left].map(|p| p + Vec2::Y * font_px * i as f32))
                .map(|p| p.clamp(Vec2::ZERO, most))
                .find(|&p| {
                    let r = Rect::from_corners(p, p + box_size);
                    taken.iter().all(|t| t.intersect(r).is_empty())
                })
                .unwrap_or(right.clamp(Vec2::ZERO, most));
            taken.push(Rect::from_corners(at, at + box_size));
            at
        })
        .collect()
}

/// `Update`: draw the map into its panel, while a card shows one.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_map(
    mut commands: Commands,
    assets: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    map: Option<Res<BriefingMap>>,
    tuning: Option<Res<Tuned<BriefingMapTuning>>>,
    tuned_palette: Option<Res<Tuned<Palette>>>,
    tick: Res<SimTick>,
    (time, overlay): (Res<Time<Virtual>>, Option<Res<MenuOverlay>>),
    mut view: ResMut<MapView>,
    panels: Query<(Entity, &ComputedNode), With<MapPanel>>,
    labels: Query<Entity, With<MapLabel>>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    mut picture: Local<Option<Handle<Image>>>,
    mut last_size: Local<Vec2>,
) {
    if map.is_none() && view.tick.is_some() {
        *view = MapView::default();
    }
    let Ok((panel, node)) = panels.single() else {
        return;
    };
    // A panel just spawned has no size yet; the last one's will do.
    let size = node.size() * node.inverse_scale_factor();
    if size.min_element() >= 1.0 {
        *last_size = size;
    }
    let size = *last_size;
    if size.min_element() < 1.0 {
        return;
    }
    let pal = palette::in_force(tuned_palette.as_deref());
    let screen = ui_cameras.iter().find_map(Camera::logical_target_size);
    let label_px = (LABEL_SHARE * screen.map_or(1.4 * size.y, |s| s.y))
        .min(LABEL_OF_WIDTH * size.x)
        .max(LABEL_MIN_PX);
    for e in &labels {
        commands.entity(e).despawn();
    }
    let write = |commands: &mut Commands, text: String, at: Vec2, colour: Hex| {
        commands.spawn((
            MapLabel,
            Text::new(text),
            TextFont {
                font: assets.load(HUD_FONT).into(),
                font_size: FontSize::Px(label_px),
                ..default()
            },
            TextLayout::no_wrap(),
            TextColor(colour.color()),
            TextShadow {
                offset: Vec2::ONE,
                color: pal.screen_face.color(),
            },
            Node {
                position_type: PositionType::Absolute,
                left: px(at.x),
                top: px(at.y),
                ..default()
            },
            ChildOf(panel),
        ));
    };
    let Some(map) = map else {
        write(
            &mut commands,
            PENDING_TEXT.into(),
            Vec2::new(0.3, 0.45) * size,
            pal.screen_dim,
        );
        return;
    };
    let tuning = tuning.map(|t| t.0).unwrap_or_default();
    let held_s = if clock_runs(overlay) {
        0.0
    } else {
        time.delta_secs()
    };
    let seconds = view.advance(tick.0, held_s, &tuning);
    let shrink = (MAX_SIDE_PX / size.max_element()).min(1.0);
    let pixels = (size * shrink).ceil().as_uvec2().max(UVec2::ONE);
    let (canvas, mut texts) = paint(
        &map,
        pixels,
        view.yaw,
        sweep_at(seconds, tuning.sweep_s),
        &tuning,
        &pal,
    );
    let image = picture_of(canvas);
    let handle = match picture.as_ref() {
        Some(h) => {
            if let Err(err) = images.insert(h, image) {
                warn!("briefing map: not drawn: {err}");
            }
            h.clone()
        }
        None => picture.insert(images.add(image)).clone(),
    };
    commands.entity(panel).insert(ImageNode::new(handle));
    for l in &mut texts {
        l.at /= shrink;
    }
    for (l, at) in texts.iter().zip(place_labels(&texts, size, 1.2 * label_px)) {
        write(&mut commands, l.text.clone(), at, l.colour);
    }
}

fn picture_of(canvas: Canvas) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: canvas.width as u32,
            height: canvas.height as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        canvas.data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::linear();
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorders::RecorderTuning;
    use crate::trench::SectorLayout;
    use crate::vessel::DiveTuning;

    fn test_map() -> BriefingMap {
        map_of(&RecorderTuning::default())
    }

    fn map_of(recorders: &RecorderTuning) -> BriefingMap {
        BriefingMap::new(
            &SectorLayout::test(),
            &DiveTuning::default(),
            recorders,
            &BriefingMapTuning::default().detail(),
        )
    }

    fn flat(yaw: f32) -> Projection {
        Projection::fit(
            Vec2::new(400.0, 300.0),
            Vec3::new(100.0, 200.0, 3050.0),
            150.0,
            60.0,
            yaw,
            &BriefingMapTuning::default(),
        )
    }

    #[test]
    fn north_is_up_east_is_right_and_deep_is_down() {
        let v = flat(0.0);
        let mid = v.px(v.centre);
        assert_eq!(mid, Vec2::new(200.0, 150.0));
        let north = v.px(v.centre + Vec3::Y * 50.0) - mid;
        let east = v.px(v.centre + Vec3::X * 50.0) - mid;
        let deep = v.px(v.centre + Vec3::Z * 50.0) - mid;
        assert!(north.x.abs() < 1e-3 && north.y < -5.0, "{north}");
        assert!(east.x > 5.0 && east.y.abs() < 1e-3, "{east}");
        assert!(deep.x.abs() < 1e-3 && deep.y > 5.0, "{deep}");
        // Turned a quarter, east points away from the viewer.
        let v = flat(FRAC_PI_2);
        let east = v.px(v.centre + Vec3::X * 50.0) - mid;
        assert!(east.x.abs() < 1e-3 && east.y < -5.0, "{east}");
        // What is far is fainter.
        assert!(v.light(v.centre + Vec3::X * 90.0) < v.light(v.centre - Vec3::X * 90.0));
    }

    #[test]
    fn the_map_stays_in_the_picture_all_the_way_round() {
        let map = test_map();
        let (lo, hi) = map.walls.bounds().expect("walls");
        let (middle, radius) = map.girth;
        let centre = middle.extend(0.5 * (lo.z + hi.z));
        for size in [Vec2::new(520.0, 330.0), Vec2::new(300.0, 700.0)] {
            for k in 0..24 {
                let v = Projection::fit(
                    size,
                    centre,
                    radius,
                    0.5 * (hi.z - lo.z),
                    TAU * k as f32 / 24.0,
                    &BriefingMapTuning::default(),
                );
                for p in map.walls.shells().flat_map(|s| s.rings.iter().flatten()) {
                    let q = v.px(*p);
                    assert!(
                        q.cmpge(Vec2::ZERO).all() && q.cmple(size).all(),
                        "{p} at {q} of {size}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_plane_lights_the_outline_the_scope_draws() {
        let map = test_map();
        let pal = Palette::default();
        let size = UVec2::new(500, 340);
        let bright = |level: f32| {
            let (c, _) = paint(&map, size, 0.3, level, &BriefingMapTuning::default(), &pal);
            assert_eq!(c.data.len(), 4 * 500 * 340);
            // Greener than the walls' dimmer colour ever gets.
            let green = (255.0 * 0.5 * (pal.screen.0.green + pal.screen_dim.0.green)) as u8;
            c.data.chunks(4).filter(|p| p[1] > green).count()
        };
        // Through the rooms it lights walls; at the very top almost none.
        assert!(bright(0.25) > 200, "{}", bright(0.25));
        assert!(bright(0.25) > 4 * bright(0.0), "{}", bright(0.0));
    }

    #[test]
    fn the_labels_name_what_the_map_marks_and_never_overlap() {
        let size = Vec2::new(520.0, 330.0);
        let known = map_of(&RecorderTuning {
            exit_in_recorders: false,
            ..Default::default()
        });
        assert!(test_map().buoy.is_none() && known.buoy.is_some());
        for (map, k) in [test_map(), known]
            .iter()
            .flat_map(|m| (0..12).map(move |k| (m, k)))
        {
            let (_, labels) = paint(
                map,
                size.as_uvec2(),
                TAU * k as f32 / 12.0,
                k as f32 / 11.0,
                &BriefingMapTuning::default(),
                &Palette::default(),
            );
            let texts: Vec<&str> = labels.iter().map(|l| l.text.as_str()).collect();
            for want in ["START", "N"] {
                assert_eq!(texts.iter().filter(|t| **t == want).count(), 1, "{want}");
            }
            // The way out is not known yet (Q326); before, the map marked it.
            assert_eq!(texts.contains(&"BUOY"), map.buoy.is_some());
            assert!(texts.iter().any(|t| t.contains("RECORDER")), "{texts:?}");
            assert!(texts.iter().any(|t| t.starts_with("SCOPE AT")));
            assert!(texts.iter().any(|t| t.starts_with("THERMAL LAYER")));
            let font = 16.0;
            let boxes: Vec<Rect> = place_labels(&labels, size, font)
                .into_iter()
                .zip(&labels)
                .map(|(p, l)| {
                    Rect::from_corners(p, p + Vec2::new(0.42 * font * l.text.len() as f32, font))
                })
                .collect();
            for (i, a) in boxes.iter().enumerate() {
                assert!(a.min.cmpge(Vec2::ZERO).all() && a.max.cmple(size).all());
                for b in &boxes[..i] {
                    assert!(a.intersect(*b).is_empty(), "{texts:?}");
                }
            }
        }
    }

    #[test]
    fn it_turns_by_itself_until_a_hand_turns_it() {
        let t = BriefingMapTuning::default();
        let mut v = MapView::default();
        assert_eq!(v.advance(1000, 0.0, &t), 0.0);
        assert_eq!(v.yaw, 0.0, "it starts north up");
        assert_eq!(v.advance(1600, 0.0, &t), 10.0);
        let turned = v.yaw;
        assert!((turned - TAU * 10.0 / t.turn_s).abs() < 1e-4);
        v.turn(-0.2);
        v.advance(2200, 0.0, &t);
        assert!((v.yaw - (turned - 0.2)).abs() < 1e-4, "it stays put");
        // On the pause screen the tick stands still and the frames turn it.
        let mut v = MapView::default();
        assert_eq!(v.advance(1000, 0.5, &t), 0.0);
        assert_eq!(v.advance(1000, 0.5, &t), 0.5);
        assert!(v.yaw > 0.0);
    }

    #[test]
    fn the_plane_goes_down_and_comes_back() {
        assert_eq!(sweep_at(0.0, 10.0), 0.0);
        assert_eq!(sweep_at(2.5, 10.0), 0.5);
        assert_eq!(sweep_at(5.0, 10.0), 1.0);
        assert_eq!(sweep_at(7.5, 10.0), 0.5);
        assert_eq!(sweep_at(10.0, 10.0), 0.0);
    }
}

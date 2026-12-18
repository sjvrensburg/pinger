//! The viewer's presentation: the game screen as an image beside the
//! spectator map, the overlay text, and (windowed) the playback keys.
//!
//! Every game camera (the CRT view, the scene/UI camera) is pointed at the
//! [`GameScreen`] image instead of the window, so the scope, HUD and
//! fathometer render exactly as in the game, just into a texture. The
//! viewer's own camera ([`ViewerCamera`], drawing only the viewer's UI, which
//! targets it with `UiTargetCamera`) composes that image, the map and the
//! text into the window, or into the `headless-gpu` offscreen target for
//! `--export-frames`.
//!
//! ```text
//! +--------------------------------------------------+
//! | REPLAY file  seed  channel  backend   status     |
//! +-------------------------------+------------------+
//! |                               |                  |
//! |   game screen (16:9)          |   map (square)   |
//! |                               |                  |
//! +-------------------------------+------------------+
//! | notes (subtitles)                                |
//! | keys                                             |
//! +--------------------------------------------------+
//! ```

use std::time::Instant;

use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::camera::visibility::RenderLayers;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::text::FontSize;
use pinger_core::units::FIXED_TICK_HZ;

use super::map::{self, MapFrame, WALL_REDRAW_M};
use super::notes::{active_notes, note_linger_ticks, subtitle};
use super::spectator::SpectatorLog;
use super::{ChecksumCheck, MapMode, Playback, Speed, ViewedReplay, restart_at};
use crate::hud::HUD_FONT;
use crate::palette::Palette;
use crate::runtime::OffscreenTarget;
use crate::sim::SimTick;
use crate::trench::CurrentSector;

/// Render layer of the viewer camera (it sees no world entities).
const VIEWER_LAYER: usize = 29;
/// Order of the viewer camera: after every game camera.
const VIEWER_CAMERA_ORDER: isize = 100;
/// Game screen size in a window (scaled to fit the layout, linear filtering).
const WINDOWED_GAME_SCREEN: UVec2 = UVec2::new(1280, 720);
/// The game screen of an export is rendered this much larger than its place
/// in the frame.
const EXPORT_SUPERSAMPLE: f32 = 1.5;
/// The follow view's side, metres.
const FOLLOW_SIDE_M: f32 = 140.0;
/// Seconds of a forward jump, short and long.
const JUMP_S: (f64, f64) = (10.0, 60.0);
/// Redraw the map every this many frames in a window (each frame in an export).
const MAP_REDRAW_FRAMES: u32 = 4;

/// The viewer's presentation plugin (added by `build_viewer_app` where the
/// mode renders).
pub struct ReplayViewerUiPlugin {
    /// `--export-frames`: no keys, the map redrawn every frame.
    pub export: bool,
    /// `--screen-size`: the composite's size (export) or window size.
    pub screen_size: Option<UVec2>,
}

/// The viewer's camera (draws the composite).
#[derive(Component, Debug, Clone, Copy)]
pub struct ViewerCamera;

/// The image every game camera renders into.
#[derive(Resource, Debug, Clone)]
pub struct GameScreen {
    /// The render target.
    pub image: Handle<Image>,
    /// Its size, pixels.
    pub size: UVec2,
}

/// Whether this is an export (no keys, map every frame).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportPresentation(pub bool);

/// Where the viewer's parts go on a `size` target (logical pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewerLayout {
    /// The status lines at the top.
    pub status: Rect,
    /// The game screen (16:9).
    pub screen: Rect,
    /// The map (square), if shown.
    pub map: Option<Rect>,
    /// Subtitles and the key line.
    pub notes: Rect,
    /// Font size, pixels.
    pub font_px: f32,
}

/// Lay out a `size` target: status band, then the 16:9 game screen and (if
/// `map`) a square map side by side at the same height, centred, then the
/// notes band. See the [module docs](self).
pub fn viewer_layout(size: Vec2, map: bool) -> ViewerLayout {
    let font_px = (size.y * 0.026).max(12.0).round();
    let status_h = (font_px * 2.4).round();
    let notes_min = (font_px * 5.0).round();
    let avail_h = (size.y - status_h - notes_min).max(1.0);
    let aspect = 16.0 / 9.0;
    let width_units = if map { aspect + 1.0 } else { aspect };
    let h = avail_h.min(size.x / width_units).floor();
    let total_w = h * width_units;
    let x0 = ((size.x - total_w) * 0.5).floor();
    let screen = Rect::new(x0, status_h, x0 + (h * aspect).round(), status_h + h);
    let map = map.then(|| Rect::new(screen.max.x, status_h, screen.max.x + h, status_h + h));
    ViewerLayout {
        status: Rect::new(0.0, 0.0, size.x, status_h),
        screen,
        map,
        notes: Rect::new(0.0, status_h + h, size.x, size.y),
        font_px,
    }
}

#[derive(Component)]
struct StatusText;
#[derive(Component)]
struct ScreenNode;
#[derive(Component)]
struct MapPanel;
#[derive(Component)]
struct MapImage;
#[derive(Component)]
struct MapLegend;
#[derive(Component)]
struct MapKey;
#[derive(Component)]
struct GaugeThermo;
#[derive(Component)]
struct GaugeSub;
#[derive(Component)]
struct GaugeLabel(bool);
#[derive(Component)]
struct NotesText;
#[derive(Component)]
struct HelpText;
#[derive(Component)]
struct BannerText;

/// The map raster and what it was drawn from.
#[derive(Resource, Default)]
struct MapView {
    image: Handle<Image>,
    gauge: Handle<Image>,
    frame: Option<MapFrame>,
    walls: Vec<u8>,
    plan: Vec<bool>,
    walls_depth: f32,
    sector: Option<usize>,
    drawn: Option<u64>,
    frames_since: u32,
    scale: (f32, f32),
    thermocline: Option<f32>,
}

impl Plugin for ReplayViewerUiPlugin {
    fn build(&self, app: &mut App) {
        let screen_size = if self.export {
            let composite = self
                .screen_size
                .unwrap_or(super::export::DEFAULT_EXPORT_SIZE);
            // Rendered larger and filtered down: the HUD keeps room for its
            // rows, and the CRT grain averages out (smaller videos).
            let r = viewer_layout(composite.as_vec2(), true).screen;
            let s = EXPORT_SUPERSAMPLE;
            UVec2::new(
                ((r.width() * s) as u32).clamp(16, 2560),
                ((r.height() * s) as u32).clamp(9, 1440),
            )
        } else {
            WINDOWED_GAME_SCREEN
        };
        let mut image = Image::new_target_texture(
            screen_size.x,
            screen_size.y,
            TextureFormat::Rgba8UnormSrgb,
            None,
        );
        image.sampler = ImageSampler::linear();
        image.asset_usage = RenderAssetUsages::RENDER_WORLD;
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let handle = images.add(image);
        let gauge = images.add(gauge_image());
        let map_image = images.add(map_image(UVec2::splat(4), map::WATER.repeat(16)));
        app.insert_resource(GameScreen {
            image: handle,
            size: screen_size,
        })
        .insert_resource(ExportPresentation(self.export))
        .insert_resource(MapView {
            image: map_image,
            gauge,
            ..default()
        })
        .add_systems(Startup, spawn_viewer)
        .add_systems(PostStartup, retarget_game_cameras)
        .add_systems(
            Update,
            (
                retarget_game_cameras,
                layout_viewer,
                draw_status,
                draw_notes,
                draw_map,
            ),
        );
        if !self.export {
            app.add_systems(Update, viewer_keys.before(draw_status));
        }
    }
}

fn map_image(size: UVec2, rgba: Vec<u8>) -> Image {
    Image::new(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    )
}

/// The depth gauge's colour bar: shallow at the top.
fn gauge_image() -> Image {
    let rgba: Vec<u8> = (0..64)
        .flat_map(|i| map::depth_colour(i as f32, 0.0, 63.0))
        .collect();
    let mut image = map_image(UVec2::new(1, 64), rgba);
    image.sampler = ImageSampler::linear();
    image
}

fn text(font: &Handle<Font>, px: f32, colour: Color) -> (TextFont, TextColor) {
    (
        TextFont {
            font: font.clone().into(),
            font_size: FontSize::Px(px),
            ..default()
        },
        TextColor(colour),
    )
}

fn spawn_viewer(
    mut commands: Commands,
    assets: Res<AssetServer>,
    screen: Res<GameScreen>,
    view: Res<MapView>,
    offscreen: Option<Res<OffscreenTarget>>,
) {
    let font: Handle<Font> = assets.load(HUD_FONT);
    let target = offscreen.map_or_else(RenderTarget::default, |o| {
        RenderTarget::from(o.image.clone())
    });
    let camera = commands
        .spawn((
            Name::new("replay viewer camera"),
            ViewerCamera,
            Camera2d,
            Camera {
                order: VIEWER_CAMERA_ORDER,
                clear_color: ClearColorConfig::Custom(Color::BLACK),
                ..default()
            },
            target,
            RenderLayers::layer(VIEWER_LAYER),
        ))
        .id();
    let root = commands
        .spawn((
            Name::new("replay viewer"),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();
    let abs = || Node {
        position_type: PositionType::Absolute,
        ..default()
    };
    commands.spawn((
        StatusText,
        Text::default(),
        text(&font, 16.0, Palette::default().screen.color()),
        abs(),
        ChildOf(root),
    ));
    commands.spawn((
        ScreenNode,
        ImageNode::new(screen.image.clone()),
        abs(),
        ChildOf(root),
    ));
    let panel = commands
        .spawn((
            MapPanel,
            abs(),
            BackgroundColor(Color::srgb(0.02, 0.04, 0.06)),
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        MapImage,
        ImageNode::new(view.image.clone()),
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            top: px(0),
            width: percent(100),
            height: percent(100),
            ..default()
        },
        ChildOf(panel),
    ));
    // Depth gauge along the right edge.
    let gauge = commands
        .spawn((
            ImageNode::new(view.gauge.clone()),
            Node {
                position_type: PositionType::Absolute,
                right: percent(1.5),
                top: percent(12),
                width: percent(2.2),
                height: percent(70),
                border: UiRect::all(px(1)),
                ..default()
            },
            BorderColor::all(Palette::default().screen_dim.color()),
            ChildOf(panel),
        ))
        .id();
    for (marker, colour, h) in [
        (true, Palette::default().caution.color(), 2.0),
        (false, Color::WHITE, 4.0),
    ] {
        let mut e = commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: percent(-60),
                width: percent(220),
                height: px(h),
                top: percent(0),
                ..default()
            },
            BackgroundColor(colour),
            ChildOf(gauge),
        ));
        if marker {
            e.insert(GaugeThermo);
        } else {
            e.insert(GaugeSub);
        }
    }
    for top in [true, false] {
        let mut node = abs();
        node.right = percent(4.5);
        node.top = percent(if top { 10.5 } else { 79.0 });
        commands.spawn((
            GaugeLabel(top),
            Text::default(),
            text(&font, 14.0, Palette::default().screen.color()),
            node,
            ChildOf(panel),
        ));
    }
    let mut key = abs();
    key.left = percent(1.5);
    key.bottom = percent(1);
    commands.spawn((
        MapKey,
        Text::default(),
        text(&font, 14.0, Palette::default().screen.color()),
        key,
        ChildOf(panel),
    ));
    let mut legend = abs();
    legend.left = percent(1.5);
    legend.top = percent(1);
    commands.spawn((
        MapLegend,
        Text::default(),
        text(&font, 14.0, Palette::default().screen.color()),
        legend,
        ChildOf(panel),
    ));
    commands.spawn((
        NotesText,
        Text::default(),
        text(&font, 16.0, Palette::default().caution.color()),
        abs(),
        ChildOf(root),
    ));
    commands.spawn((
        HelpText,
        Text::default(),
        text(&font, 14.0, Palette::default().screen_dim.color()),
        abs(),
        ChildOf(root),
    ));
    commands.spawn((
        BannerText,
        Text::default(),
        text(&font, 28.0, Color::WHITE),
        TextShadow::default(),
        abs(),
        ChildOf(root),
    ));
}

/// Every camera but the viewer's renders into the [`GameScreen`].
fn retarget_game_cameras(
    mut commands: Commands,
    screen: Res<GameScreen>,
    cameras: Query<(Entity, Option<&RenderTarget>), (With<Camera>, Without<ViewerCamera>)>,
) {
    for (entity, target) in &cameras {
        let wanted = matches!(target, Some(RenderTarget::Image(t)) if t.handle == screen.image);
        if !wanted {
            commands
                .entity(entity)
                .insert(RenderTarget::from(screen.image.clone()));
        }
    }
}

fn viewer_size(cameras: &Query<&Camera, With<ViewerCamera>>) -> Option<Vec2> {
    cameras.iter().next().and_then(Camera::logical_target_size)
}

fn place(node: &mut Node, r: Rect) {
    let want = (
        px(r.min.x),
        px(r.min.y),
        px(r.width().max(0.0)),
        px(r.height().max(0.0)),
    );
    if (node.left, node.top, node.width, node.height) != want {
        (node.left, node.top, node.width, node.height) = want;
    }
}

fn set_font(font: &mut TextFont, px: f32) {
    let want = FontSize::Px(px.round().max(8.0));
    if font.font_size != want {
        font.font_size = want;
    }
}

#[allow(clippy::type_complexity)]
fn layout_viewer(
    cameras: Query<&Camera, With<ViewerCamera>>,
    playback: Res<Playback>,
    mut nodes: ParamSet<(
        Query<&mut Node, With<ScreenNode>>,
        Query<(&mut Node, &mut Visibility), With<MapPanel>>,
        Query<(&mut Node, &mut TextFont), With<StatusText>>,
        Query<(&mut Node, &mut TextFont), With<NotesText>>,
        Query<(&mut Node, &mut TextFont), With<HelpText>>,
        Query<(&mut Node, &mut TextFont), With<BannerText>>,
        Query<&mut TextFont, Or<(With<MapLegend>, With<MapKey>, With<GaugeLabel>)>>,
    )>,
) {
    let Some(size) = viewer_size(&cameras) else {
        return;
    };
    let l = viewer_layout(size, playback.map != MapMode::Off);
    let pad = (l.font_px * 0.6).round();
    for mut n in &mut nodes.p0() {
        place(&mut n, l.screen);
    }
    for (mut n, mut vis) in &mut nodes.p1() {
        let want = if l.map.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != want {
            *vis = want;
        }
        if let Some(r) = l.map {
            place(&mut n, r);
        }
    }
    for (mut n, mut f) in &mut nodes.p2() {
        place(
            &mut n,
            Rect::new(pad, pad * 0.5, l.status.max.x - pad, l.status.max.y),
        );
        set_font(&mut f, l.font_px);
    }
    for (mut n, mut f) in &mut nodes.p3() {
        place(
            &mut n,
            Rect::new(
                pad,
                l.notes.min.y + pad * 0.5,
                l.notes.max.x - pad,
                l.notes.max.y - l.font_px * 1.6,
            ),
        );
        set_font(&mut f, l.font_px * 1.05);
    }
    for (mut n, mut f) in &mut nodes.p4() {
        place(
            &mut n,
            Rect::new(
                pad,
                l.notes.max.y - l.font_px * 1.4,
                l.notes.max.x - pad,
                l.notes.max.y,
            ),
        );
        set_font(&mut f, l.font_px * 0.85);
    }
    for (mut n, mut f) in &mut nodes.p5() {
        // Bottom middle of the scope, under the tube's centre: clear of
        // the HUD panels in the corners.
        let cx = l.screen.min.x + l.screen.width() * 0.38;
        place(
            &mut n,
            Rect::new(
                cx - l.font_px * 3.0,
                l.screen.max.y - l.font_px * 2.2,
                l.screen.max.x - l.screen.width() * 0.15,
                l.screen.max.y,
            ),
        );
        set_font(&mut f, l.font_px * 1.3);
    }
    let small = l.map.map_or(l.font_px, |m| (m.height() * 0.032).max(11.0));
    for mut f in &mut nodes.p6() {
        set_font(&mut f, small);
    }
}

/// Effective playback speed, measured (presentation only).
#[derive(Default)]
struct SpeedMeter {
    last: Option<(Instant, u64)>,
    speed: f64,
}

fn draw_status(
    tick: Res<SimTick>,
    replay: Res<ViewedReplay>,
    playback: Res<Playback>,
    check: Res<ChecksumCheck>,
    export: Res<ExportPresentation>,
    mut meter: Local<SpeedMeter>,
    mut status: Query<&mut Text, (With<StatusText>, Without<BannerText>, Without<HelpText>)>,
    mut status_colour: Query<&mut TextColor, With<StatusText>>,
    mut banner: Query<&mut Text, (With<BannerText>, Without<StatusText>, Without<HelpText>)>,
    mut help: Query<&mut Text, (With<HelpText>, Without<StatusText>, Without<BannerText>)>,
) {
    let t = tick.0;
    if !export.0 {
        let now = Instant::now();
        match meter.last {
            Some((then, from)) if now.duration_since(then).as_secs_f64() >= 0.5 => {
                let dt = now.duration_since(then).as_secs_f64();
                meter.speed = t.saturating_sub(from) as f64 / FIXED_TICK_HZ / dt;
                meter.last = Some((now, t));
            }
            None => meter.last = Some((now, t)),
            _ => {}
        }
    }
    let file = replay
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
    let h = &replay.header;
    let state = if playback.seek_to.is_some() {
        "SEEKING".to_string()
    } else if t >= replay.end_tick {
        "END".to_string()
    } else if playback.paused {
        "PAUSED".to_string()
    } else if playback.speed == Speed::Max && !export.0 {
        format!("> max ({:.1}x)", meter.speed)
    } else {
        format!("> {}x", playback.speed.label())
    };
    let sums = match check.first_divergence {
        Some(d) => format!("DIVERGED at tick {d}"),
        None if check.compared == 0 => "checksums: none yet".to_string(),
        None => format!("checksums ok {}/{}", check.matched, replay.expected.len()),
    };
    let backend = if replay.same_backend {
        format!("{} wave", replay.backend.label())
    } else {
        format!(
            "{} wave (recorded {}: checksums will differ)",
            replay.backend.label(),
            h.backend
        )
    };
    let line = format!(
        "REPLAY {file}   seed {}   channel {}   {backend}\n\
         t {:7.1} / {:.1} s   tick {t} / {}   {state}   {sums}",
        h.seed,
        h.channel,
        t as f64 / FIXED_TICK_HZ,
        replay.duration_s(),
        replay.end_tick,
    );
    for mut s in &mut status {
        if s.0 != line {
            s.0.clone_from(&line);
        }
    }
    let colour = if check.first_divergence.is_some() {
        Palette::default().danger.color()
    } else {
        Palette::default().screen.color()
    };
    for mut c in &mut status_colour {
        if c.0 != colour {
            c.0 = colour;
        }
    }
    let banner_text = match (playback.seek_progress(t), check.first_divergence) {
        (Some(p), _) => format!(
            "SEEKING {:3.0}%   {:.1} s",
            p * 100.0,
            playback.seek_to.unwrap_or(t) as f64 / FIXED_TICK_HZ
        ),
        (None, Some(d)) => format!("DIVERGED at tick {d}"),
        (None, None) if t >= replay.end_tick && !export.0 => "END OF REPLAY".into(),
        (None, None) if playback.paused && !export.0 => "PAUSED".into(),
        _ => String::new(),
    };
    for mut b in &mut banner {
        if b.0 != banner_text {
            b.0.clone_from(&banner_text);
        }
    }
    let help_text = if export.0 {
        format!("PINGER replay  {}x", playback.speed.label())
    } else if playback.help {
        "SPACE pause   . step   -/+ speed   1 1x   0 max   RIGHT +10s   SHIFT+RIGHT +60s   \
         LEFT -10s   SHIFT+LEFT -60s   R restart   M map   H keys   ESC quit"
            .into()
    } else {
        String::new()
    };
    for mut hlp in &mut help {
        if hlp.0 != help_text {
            hlp.0.clone_from(&help_text);
        }
    }
}

fn draw_notes(
    tick: Res<SimTick>,
    replay: Res<ViewedReplay>,
    playback: Res<Playback>,
    mut notes: Query<&mut Text, With<NotesText>>,
) {
    let linger = note_linger_ticks(playback.speed);
    let lines: Vec<String> = active_notes(&replay.notes, tick.0, linger)
        .into_iter()
        .map(subtitle)
        .collect();
    let text = lines.join("\n");
    for mut n in &mut notes {
        if n.0 != text {
            n.0.clone_from(&text);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_map(
    log: Res<SpectatorLog>,
    sector: Option<Res<CurrentSector>>,
    playback: Res<Playback>,
    export: Res<ExportPresentation>,
    mut view: ResMut<MapView>,
    mut images: ResMut<Assets<Image>>,
    mut map_nodes: Query<&mut ImageNode, With<MapImage>>,
    mut legend: Query<&mut Text, (With<MapLegend>, Without<GaugeLabel>, Without<MapKey>)>,
    mut key: Query<&mut Text, (With<MapKey>, Without<GaugeLabel>, Without<MapLegend>)>,
    mut labels: Query<(&GaugeLabel, &mut Text), (Without<MapLegend>, Without<MapKey>)>,
    mut thermo: Query<&mut Node, (With<GaugeThermo>, Without<GaugeSub>)>,
    mut sub: Query<&mut Node, (With<GaugeSub>, Without<GaugeThermo>)>,
) {
    if playback.map == MapMode::Off {
        return;
    }
    view.frames_since += 1;
    let depth = log.now.map_or(0.0, |f| f.depth);
    let mut walls_changed = false;
    match sector.as_deref() {
        Some(s) => {
            let id = std::sync::Arc::as_ptr(&s.volume) as usize;
            if view.sector != Some(id)
                || view.frame.is_none()
                || (depth - view.walls_depth).abs() > WALL_REDRAW_M
            {
                let frame = MapFrame::sector(&s.volume);
                if view.sector != Some(id) {
                    view.plan = map::open_anywhere(&s.volume);
                }
                view.walls = map::raster_walls(&s.volume, &frame, depth, Some(&view.plan));
                view.frame = Some(frame);
                view.walls_depth = depth;
                view.sector = Some(id);
                view.thermocline = s.volume.thermoclines().first().map(|t| t.depth_m);
                walls_changed = true;
            }
        }
        None => {
            let frame = MapFrame::around_track(&log);
            if view.sector.is_some() || view.frame != Some(frame) {
                view.walls = map::raster_empty(&frame);
                view.frame = Some(frame);
                view.sector = None;
                view.thermocline = None;
                walls_changed = true;
            }
        }
    }
    let Some(frame) = view.frame else { return };
    let due = export.0 || view.frames_since >= MAP_REDRAW_FRAMES;
    if !walls_changed && (view.drawn == Some(log.generation) || !due) {
        return;
    }
    view.frames_since = 0;
    view.drawn = Some(log.generation);
    view.scale = map::depth_scale(&log, view.thermocline);
    let rgba = map::draw_log(&view.walls, &frame, &log, view.scale);
    let handle = view.image.clone();
    let fits = images.get(&handle).is_some_and(|i| i.size() == frame.size);
    if fits {
        if let Some(mut image) = images.get_mut(&handle) {
            image.data = Some(rgba);
        }
    } else {
        let new = images.add(map_image(frame.size, rgba));
        view.image = new.clone();
        for mut n in &mut map_nodes {
            n.image = new.clone();
        }
    }
    let rect = match (playback.map, log.now) {
        (MapMode::Follow, Some(f)) => {
            let (min, max) = map::follow_rect(&frame, f.pos, FOLLOW_SIDE_M / frame.metres_per_px);
            Some(Rect::from_corners(min, max))
        }
        _ => None,
    };
    for mut n in &mut map_nodes {
        if n.rect != rect {
            n.rect = rect;
        }
    }
    let (lo, hi) = view.scale;
    let frac = |d: f32| ((d - lo) / (hi - lo).max(1e-3)).clamp(0.0, 1.0) * 100.0;
    for mut n in &mut sub {
        n.top = percent(frac(depth));
    }
    for mut n in &mut thermo {
        n.top = percent(view.thermocline.map_or(-10.0, frac));
    }
    for (label, mut t) in &mut labels {
        let text = if label.0 {
            format!("{lo:.0} m")
        } else {
            format!("{hi:.0} m")
        };
        if t.0 != text {
            t.0 = text;
        }
    }
    let thermo_text = view
        .thermocline
        .map_or_else(String::new, |t| format!("   thermocline {t:.0} m"));
    let title = format!(
        "SPECTATOR MAP: {}   true track   depth {depth:.1} m{thermo_text}",
        playback.map.label(),
    );
    let walls = if sector.is_some() {
        format!(
            "walls at {:.0} m: blue open here, grey open at another depth",
            view.walls_depth
        )
    } else {
        "no sector: the track only".into()
    };
    let creatures = if log.creatures.is_empty() {
        String::new()
    } else {
        format!("\n<> {}", log.creature_lines())
    };
    let prey = if log.prey.is_empty() {
        String::new()
    } else {
        format!("\no  {}", log.prey_lines())
    };
    let key_text = format!(
        "pings  o tick {}   - sweep {}     x impacts {}     o dry clicks {}\n{walls}{creatures}{prey}",
        log.pings(pinger_core::PingKind::Tick),
        log.pings(pinger_core::PingKind::Sweep),
        log.impacts(),
        log.dry_clicks(),
    );
    for mut l in &mut legend {
        if l.0 != title {
            l.0.clone_from(&title);
        }
    }
    for mut k in &mut key {
        if k.0 != key_text {
            k.0.clone_from(&key_text);
        }
    }
}

/// The playback keys (windowed). Viewer-only: none of them reaches the
/// command stream.
#[allow(clippy::too_many_arguments)]
fn viewer_keys(
    keys: Res<ButtonInput<KeyCode>>,
    tick: Res<SimTick>,
    replay: Res<ViewedReplay>,
    mut playback: ResMut<Playback>,
    mut exit: MessageWriter<AppExit>,
) {
    let t = tick.0;
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let pressed = |k: KeyCode| keys.just_pressed(k);
    if pressed(KeyCode::Space) {
        playback.paused = !playback.paused;
        playback.pacer.reset_accumulator();
    }
    if pressed(KeyCode::Period) {
        playback.paused = true;
        playback.step += 1;
    }
    if pressed(KeyCode::Equal) || pressed(KeyCode::NumpadAdd) {
        playback.speed = playback.speed.faster();
    }
    if pressed(KeyCode::Minus) || pressed(KeyCode::NumpadSubtract) {
        playback.speed = playback.speed.slower();
    }
    if pressed(KeyCode::Digit0) {
        playback.speed = Speed::Max;
    }
    if pressed(KeyCode::Digit1) {
        playback.speed = Speed::X1;
    }
    if pressed(KeyCode::KeyM) {
        playback.map = playback.map.next();
    }
    if pressed(KeyCode::KeyH) {
        playback.help = !playback.help;
    }
    let jump = (if shift { JUMP_S.1 } else { JUMP_S.0 } * FIXED_TICK_HZ) as u64;
    if pressed(KeyCode::ArrowRight) {
        let to = (t + jump).min(replay.end_tick);
        playback.seek(t, to);
    }
    if pressed(KeyCode::ArrowLeft) {
        let to = t.saturating_sub(jump);
        restart_at(to, &playback, &mut exit);
    }
    if pressed(KeyCode::KeyR) || pressed(KeyCode::Home) {
        restart_at(0, &playback, &mut exit);
    }
    if pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_puts_screen_and_map_side_by_side() {
        let l = viewer_layout(Vec2::new(1280.0, 720.0), true);
        let m = l.map.expect("map");
        assert_eq!(l.screen.height(), m.height());
        assert_eq!(m.width(), m.height(), "square map");
        assert!((l.screen.width() / l.screen.height() - 16.0 / 9.0).abs() < 0.01);
        assert_eq!(l.screen.max.x, m.min.x, "touching");
        assert!(m.max.x <= 1280.0 && l.screen.min.x >= 0.0);
        assert!(l.status.max.y <= l.screen.min.y);
        assert!(l.notes.min.y >= l.screen.max.y && l.notes.height() >= l.font_px * 5.0);
        // 1280x720: a 818x460 screen beside a 460 map.
        assert_eq!((l.screen.width(), m.width()), (818.0, 460.0));
        let off = viewer_layout(Vec2::new(1600.0, 900.0), false);
        assert!(off.map.is_none());
        assert!(off.screen.width() > l.screen.width());
        // Tall windows: limited by the width.
        let tall = viewer_layout(Vec2::new(800.0, 1200.0), true);
        let m = tall.map.expect("map");
        assert!(m.max.x <= 800.0);
    }
}

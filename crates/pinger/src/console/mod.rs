//! The cockpit console (Q270): five instruments on a metal console, drawn
//! by the game (`docs/design/cockpit-and-comms.md`).
//!
//! * [`layout`]: where every panel, screen and readout sits, for any
//!   target size and view (pure, tested).
//! * `phone`: the arrangement on a phone's screen (Q332).
//! * [`backdrop`]: the console itself (panels, bevels, screws, bezels,
//!   glass, title plates), one `Material2d` behind everything.
//! * [`readouts`]: what the panels say (pure, tested), drawn by [`draw`]'s
//!   pool of UI nodes.
//! * [`slowscan`]: Moss's slow-scan picture on the comms screen.
//! * [`clips`]: Moss's talking-head clips in that picture while he speaks.
//! * [`vignette`]: the whole view closing in as the air goes bad (Q297).
//! * [`wrap`]: the console folded round the pilot, in one pass over the
//!   finished picture (Q336).
//!
//! The other instruments draw themselves into their slot's screen: the CRT
//! composite into the sonar's (its camera's viewport, `crt::update_crt`),
//! the fathometer strip and the bearing-time display as UI nodes, the
//! scope's lettering and Moss's mark from the `CrtLayout`.
//!
//! # Views
//! Which instrument is up is the latched [`ConsoleFocus`]
//! (`PilotAction::Focus`, recorded and replayed; agents read it as
//! `hud.view`). [`ConsoleScreen`] eases from one view's layout to the
//! next over [`TRANSITION_S`]. Clicks and keys only push commands
//! (`input.rs`).
//!
//! # Where
//! Where the HUD used to be: a real window, or a replay rendered offscreen
//! ([`console_wanted`]). Agents' headless-gpu screenshots keep the
//! full-screen scope; headless cpu builds none of this. The sandbox keeps
//! its own full-screen scope (the console exists only in a dive).

pub mod axes;
pub mod backdrop;
pub mod clips;
pub mod draw;
pub mod flood;
pub mod layout;
mod phone;
pub mod readouts;
pub mod slowscan;
pub mod vignette;
pub mod wrap;

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraUpdateSystems, ScalingMode, Viewport};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::sprite_render::{Material2dPlugin, MeshMaterial2d};
use pinger_agent_protocol::ConsoleView;
use pinger_core::units::FIXED_TICK_HZ;

pub use backdrop::{ConsoleMaterial, ConsoleParams};
pub use draw::{Align, Draw, Draws};
pub use layout::{ConsoleLayout, Instrument, Slot};
pub use readouts::readout_glass;
pub use slowscan::{SlowScan, SlowScanMaterial, SlowScanParams};

use crate::crt::{CrtCamera, CrtPrimaryView, CrtTuning};
use crate::flow::GameText;
use crate::palette::{self, Palette};
use crate::perception::fathometer::{Fathometer, FathometerTuning};
use crate::perception::waterfall::{BearingWaterfall, WaterfallTuning};
use crate::perception::{ConsoleFocus, Guidance, GuidanceTuning, HudState, MossComms};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::touch::{Button, TouchControls};
use crate::tuning::Tuned;

/// Camera order of the backdrop: before the CRT (`crt::CRT_CAMERA_ORDER`).
pub const BACKDROP_CAMERA_ORDER: isize = -3;
/// Render layer of the backdrop's camera and quad.
pub const BACKDROP_RENDER_LAYER: usize = 11;
/// Seconds a change of view takes (eased).
pub const TRANSITION_S: f32 = 0.22;

/// Whether the console is built in `app`: where the HUD was (a real
/// window, or a replay rendered offscreen), with window and UI plugins.
pub fn console_wanted(app: &App) -> bool {
    let mode = app.world().get_resource::<crate::RuntimeMode>().copied();
    let replay = app.world().contains_resource::<crate::runtime::ReplayRun>();
    let wanted = match mode {
        Some(crate::RuntimeMode::Windowed) => true,
        Some(crate::RuntimeMode::HeadlessGpu) => replay,
        _ => false,
    };
    wanted
        && app.is_plugin_added::<bevy::window::WindowPlugin>()
        && app.is_plugin_added::<bevy::ui::UiPlugin>()
        && app.get_sub_app(RenderApp).is_some()
}

/// The console as drawn this frame: present only in a dive where the
/// console is built. Every instrument places itself from [`Self::layout`].
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct ConsoleScreen {
    /// The layout drawn now (part way through a change of view).
    pub layout: ConsoleLayout,
    /// The layout of the view in force (where a change ends).
    pub target: ConsoleLayout,
    /// Physical pixels per logical pixel of the target.
    pub scale: f32,
    /// How far the console is folded round the pilot, 0-1 ([`wrap`], Q336).
    pub wrap: f32,
    /// A menu is open over the console, which lies flat under it (its rows
    /// are clicked where they are drawn).
    pub menu: bool,
    from: ConsoleLayout,
    started_s: f32,
    now_s: f32,
}

impl ConsoleScreen {
    /// The console settled in `view` on a target of `size` logical pixels.
    /// (`touch`: with the touch controls on it, Q332).
    pub fn new(size: Vec2, view: ConsoleView, touch: bool, scale: f32, now_s: f32) -> Self {
        let l = ConsoleLayout::of(size, view, touch);
        Self {
            layout: l,
            target: l,
            scale,
            wrap: if l.folds() { 1.0 } else { 0.0 },
            menu: false,
            from: l,
            started_s: now_s - TRANSITION_S,
            now_s,
        }
    }

    /// Advance to `now_s` with the target `size` and `view` in force: a
    /// new view starts an eased change from what is drawn now; a new size
    /// snaps.
    pub fn advance(&mut self, size: Vec2, view: ConsoleView, touch: bool, scale: f32, now_s: f32) {
        self.scale = scale;
        if size != self.target.viewport || touch != self.target.form.is_some() {
            *self = Self::new(size, view, touch, scale, now_s);
            return;
        }
        // A folded console lies flat first; only then do its panels move.
        if view != self.target.view && self.wrap == 0.0 {
            self.from = self.layout;
            self.target = self.target.with_view(view);
            self.started_s = now_s;
        }
        let t = ((now_s - self.started_s) / TRANSITION_S).clamp(0.0, 1.0);
        self.layout = ConsoleLayout::lerp(&self.from, &self.target, layout::ease(t));
        let step = (now_s - self.now_s).max(0.0) / wrap::WRAP_S;
        self.now_s = now_s;
        let rests = t >= 1.0 && view == self.target.view;
        self.wrap = if rests && self.target.folds() && !self.menu {
            (self.wrap + step).min(1.0)
        } else {
            (self.wrap - step).max(0.0)
        };
    }

    /// The point of the flat console that the player sees at `px` (`None`:
    /// the dark between the panels).
    pub fn flat(&self, px: Vec2) -> Option<Vec2> {
        if self.wrap > 0.0 && self.target.folds() {
            wrap::Fold::new(&self.target, layout::ease(self.wrap)).flat(px)
        } else {
            Some(px)
        }
    }

    /// A slot's rect in physical pixels of the target.
    pub fn physical(&self, r: Rect) -> Rect {
        Rect::from_corners(r.min * self.scale, r.max * self.scale)
    }
}

/// System sets of the console, in `PostUpdate` (before the cameras and UI
/// lay out).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum ConsoleSystems {
    /// [`ConsoleScreen`] is up to date after this.
    Layout,
    /// The instruments place themselves in their slots.
    Place,
}

/// The backdrop's camera.
#[derive(Component, Debug, Clone, Copy)]
pub struct BackdropCamera;

/// The backdrop's quad.
#[derive(Component, Debug, Clone, Copy)]
pub struct BackdropQuad;

/// The comms screen's picture node.
#[derive(Component, Debug, Clone, Copy)]
pub struct CommsPicture;

/// The comms still: the portrait, or the placeholder card.
#[derive(Resource, Debug, Clone)]
pub struct CommsStill(pub Handle<Image>);

/// The slow-scan receiver of the dive.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct SlowScanState(pub SlowScan);

/// Draws the console in a dive. Part of the presentation plugin; builds
/// nothing unless [`console_wanted`].
pub struct ConsolePlugin;

impl Plugin for ConsolePlugin {
    fn build(&self, app: &mut App) {
        if !console_wanted(app) {
            return;
        }
        app.add_plugins((
            Material2dPlugin::<ConsoleMaterial>::default(),
            UiMaterialPlugin::<SlowScanMaterial>::default(),
            wrap::WrapPlugin,
            flood::FloodPlugin,
        ))
        .init_resource::<Draws>()
        .configure_sets(
            PostUpdate,
            (ConsoleSystems::Layout, ConsoleSystems::Place)
                .chain()
                .before(CameraUpdateSystems),
        )
        .add_systems(
            Startup,
            (load_still, clips::load_clips, vignette::load_vignette),
        )
        .add_systems(
            OnEnter(AppState::Dive),
            (spawn_console, vignette::spawn_vignette),
        )
        .add_systems(OnExit(AppState::Dive), leave_console)
        .add_systems(
            PostUpdate,
            (
                update_screen.in_set(ConsoleSystems::Layout),
                (
                    place_crt,
                    update_backdrop,
                    update_picture,
                    vignette::update_vignette,
                    (fill_readouts, draw::apply_draws).chain(),
                )
                    .in_set(ConsoleSystems::Place),
            )
                .run_if(in_state(AppState::Dive)),
        )
        .add_systems(
            PostUpdate,
            crate::touch::draw::draw_controls.in_set(ConsoleSystems::Place),
        );
    }
}

/// `Startup`: the portrait if it is there, else the placeholder card.
fn load_still(mut commands: Commands, assets: Res<AssetServer>, mut images: ResMut<Assets<Image>>) {
    let still = if slowscan::portrait_exists() {
        assets.load(slowscan::PORTRAIT_PATH)
    } else {
        info!(
            "console: no {}, showing the test card",
            slowscan::PORTRAIT_PATH
        );
        images.add(slowscan::placeholder_image())
    };
    commands.insert_resource(CommsStill(still));
}

/// `OnEnter(Dive)`: the backdrop's camera and quad, the comms picture node,
/// a fresh receiver and the text font.
fn spawn_console(
    mut commands: Commands,
    tick: Res<SimTick>,
    still: Res<CommsStill>,
    font: Option<Res<crate::presentation::HudFontHandle>>,
    assets: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut backdrops: ResMut<Assets<ConsoleMaterial>>,
    mut pictures: ResMut<Assets<SlowScanMaterial>>,
) {
    commands.spawn((
        Name::new("console backdrop camera"),
        Camera2d,
        Camera {
            order: BACKDROP_CAMERA_ORDER,
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::Fixed {
                width: 1.0,
                height: 1.0,
            },
            ..OrthographicProjection::default_2d()
        }),
        Msaa::Off,
        RenderLayers::layer(BACKDROP_RENDER_LAYER),
        BackdropCamera,
        DespawnOnExit(AppState::Dive),
    ));
    commands.spawn((
        Name::new("console backdrop"),
        Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
        MeshMaterial2d(backdrops.add(ConsoleMaterial {
            params: ConsoleParams::default(),
        })),
        Transform::default(),
        RenderLayers::layer(BACKDROP_RENDER_LAYER),
        BackdropQuad,
        DespawnOnExit(AppState::Dive),
    ));
    commands.spawn((
        Name::new("comms picture"),
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            ..default()
        },
        MaterialNode(pictures.add(SlowScanMaterial {
            params: SlowScanParams::default(),
            picture: still.0.clone(),
        })),
        CommsPicture,
        DespawnOnExit(AppState::Dive),
    ));
    commands.insert_resource(SlowScanState(SlowScan::new(tick.0)));
    let font = font.map_or_else(|| assets.load(crate::hud::HUD_FONT), |f| f.0.clone());
    commands.insert_resource(draw::ConsoleFont(font));
}

/// `OnExit(Dive)`: the scope back to the whole target.
fn leave_console(mut commands: Commands, mut cameras: Query<&mut Camera, With<CrtCamera>>) {
    commands.remove_resource::<ConsoleScreen>();
    for mut camera in &mut cameras {
        camera.viewport = None;
        camera.clear_color = ClearColorConfig::Custom(Color::BLACK);
    }
}

/// The size of the UI's target (logical pixels) and its scale factor.
fn ui_target(cameras: &Query<&Camera, With<IsDefaultUiCamera>>) -> Option<(Vec2, f32)> {
    cameras.iter().find_map(|c| {
        Some((
            c.logical_target_size()?,
            c.target_scaling_factor().unwrap_or(1.0),
        ))
    })
}

/// `PostUpdate` (dive): bring [`ConsoleScreen`] up to the view in force.
fn update_screen(
    mut commands: Commands,
    focus: Option<Res<ConsoleFocus>>,
    time: Res<Time>,
    ui_cameras: Query<&Camera, With<IsDefaultUiCamera>>,
    screen: Option<ResMut<ConsoleScreen>>,
    touch: Option<Res<TouchControls>>,
    menu: Option<Res<crate::flow::MenuOverlay>>,
) {
    let Some((size, scale)) = ui_target(&ui_cameras) else {
        return;
    };
    let view = focus.map_or(ConsoleView::Console, |f| f.0);
    let now = time.elapsed_secs();
    let touch = touch.is_some_and(|t| t.on);
    match screen {
        Some(mut s) => {
            s.menu = menu.is_some_and(|m| m.is_open());
            s.advance(size, view, touch, scale, now);
        }
        None => commands.insert_resource(ConsoleScreen::new(size, view, touch, scale, now)),
    }
}

/// `PostUpdate` (dive): the scope's camera draws into the sonar's screen
/// only, over the backdrop (no clear: a clear wipes the whole target).
fn place_crt(
    screen: Option<Res<ConsoleScreen>>,
    primary: Option<Res<CrtPrimaryView>>,
    mut cameras: Query<&mut Camera, With<CrtCamera>>,
) {
    let (Some(screen), Some(primary)) = (screen, primary) else {
        return;
    };
    let Ok(mut camera) = cameras.get_mut(primary.0) else {
        return;
    };
    let target = screen.target.viewport * screen.scale;
    let r = screen.physical(screen.layout.slot(Instrument::Sonar).screen);
    let min = r.min.max(Vec2::ZERO).min(target - 1.0).round();
    let max = r.max.min(target).max(min + 1.0).round();
    let (position, size) = (min.as_uvec2(), (max - min).max(Vec2::ONE).as_uvec2());
    let same = camera
        .viewport
        .as_ref()
        .is_some_and(|v| v.physical_position == position && v.physical_size == size);
    if !same {
        camera.viewport = Some(Viewport {
            physical_position: position,
            physical_size: size,
            ..default()
        });
    }
    if !matches!(camera.clear_color, ClearColorConfig::None) {
        camera.clear_color = ClearColorConfig::None;
    }
}

/// `PostUpdate` (dive): the backdrop's uniform for the layout drawn now.
fn update_backdrop(
    screen: Option<Res<ConsoleScreen>>,
    tuned: Option<Res<Tuned<Palette>>>,
    quads: Query<&MeshMaterial2d<ConsoleMaterial>, With<BackdropQuad>>,
    mut materials: ResMut<Assets<ConsoleMaterial>>,
) {
    let Some(screen) = screen else {
        return;
    };
    let palette = palette::in_force(tuned.as_deref());
    let map = screen.target.with_view(ConsoleView::Console);
    let params = ConsoleParams::build(&screen.layout, &map, screen.scale, &palette);
    for quad in &quads {
        if materials.get(&quad.0).is_some_and(|m| m.params != params)
            && let Some(mut m) = materials.get_mut(&quad.0)
        {
            m.params = params;
        }
    }
}

/// `PostUpdate` (dive): the comms picture in its screen, the receiver
/// stepped with the link.
#[allow(clippy::too_many_arguments)]
fn update_picture(
    screen: Option<Res<ConsoleScreen>>,
    tuned: Option<Res<Tuned<Palette>>>,
    guidance: Option<Res<Guidance>>,
    tick: Res<SimTick>,
    mut scan: ResMut<SlowScanState>,
    mut nodes: Query<(&mut Node, &MaterialNode<SlowScanMaterial>), With<CommsPicture>>,
    mut materials: ResMut<Assets<SlowScanMaterial>>,
    text: Option<Res<crate::flow::GameText>>,
    (moss, sheets, live, still, mut images): (
        Option<Res<MossComms>>,
        Option<Res<clips::ClipSheets>>,
        Option<ResMut<clips::ClipPicture>>,
        Option<Res<CommsStill>>,
        ResMut<Assets<Image>>,
    ),
    scene: Scene,
) {
    let Some(screen) = screen else {
        return;
    };
    let link = guidance
        .as_deref()
        .and_then(|g| g.fix.as_ref())
        .is_none_or(|f| f.link)
        && scene.moment().is_none_or(|m| m.carrier);
    let mut frame = scan.0.step(tick.0, link);
    // A talking-head clip while Moss says a line that has one.
    let clip = moss
        .as_deref()
        .and_then(|m| m.speaking.as_ref())
        .and_then(|s| {
            Some((
                s.id.clone(),
                s.elapsed_s(tick.0),
                sheets.as_deref()?.0.get(&s.id)?,
            ))
        });
    // Between lines, now and then a silent idle loop (Q287), while the link
    // is up (a lost link freezes the picture).
    let idle = || {
        let m = moss.as_deref().filter(|m| m.speaking.is_none() && link)?;
        let hz = pinger_core::units::FIXED_TICK_HZ as u64;
        let idle = &text.as_deref()?.moss.idle;
        let (which, start) = clips::idle_at(tick.0, m.dive_tick()?, idle, hz)?;
        let id = &idle.clips[which].id;
        let elapsed = tick.0.saturating_sub(start) as f32 / hz as f32;
        Some((id.clone(), elapsed, sheets.as_deref()?.0.get(id)?))
    };
    let clip = clip.or_else(idle);
    let mut picture = still.as_deref().map(|s| s.0.clone());
    if let (Some((id, elapsed, frames)), Some(mut live)) = (clip, live) {
        let n = clips::frame_at(elapsed, frames.0.len() as u32);
        let want = Some((id, n));
        if live.shown != want
            && let Some(mut img) = images.get_mut(&live.image)
            && let Some(px) = frames.0.get(n as usize)
        {
            img.data = Some(px.clone());
            live.shown = want;
        }
        picture = Some(live.image.clone());
        // Live video, not a scan being built.
        frame.progress = 1.0;
    }
    let palette = palette::in_force(tuned.as_deref());
    let r = screen.layout.slot(Instrument::Comms).screen;
    for (mut node, material) in &mut nodes {
        let want = (
            Display::Flex,
            Val::Px(r.min.x),
            Val::Px(r.min.y),
            Val::Px(r.width()),
            Val::Px(r.height()),
        );
        if (node.display, node.left, node.top, node.width, node.height) != want {
            (node.display, node.left, node.top, node.width, node.height) = want;
        }
        // Wraps after ~2 years at 60 Hz; only feeds the noise.
        let params = SlowScanParams::build(&frame, tick.0 as u32, &palette);
        if materials
            .get(&material.0)
            .is_some_and(|m| m.params != params)
            && let Some(mut m) = materials.get_mut(&material.0)
        {
            m.params = params;
        }
        if let Some(p) = &picture
            && materials.get(&material.0).is_some_and(|m| &m.picture != p)
            && let Some(mut m) = materials.get_mut(&material.0)
        {
            m.picture = p.clone();
        }
    }
}

/// The death scene, if one plays (Q351).
#[derive(bevy::ecs::system::SystemParam)]
struct Scene<'w> {
    death: Option<Res<'w, crate::flow::DeathSequence>>,
    tuning: Option<Res<'w, Tuned<crate::death_scene::DeathSceneTuning>>>,
}

impl Scene<'_> {
    fn moment(&self) -> Option<crate::death_scene::Moment> {
        crate::death_scene::moment_of(self.death.as_deref(), self.tuning.as_deref())
    }
}

/// `PostUpdate` (dive): this frame's readouts into [`Draws`].
#[allow(clippy::too_many_arguments)]
fn fill_readouts(
    screen: Option<Res<ConsoleScreen>>,
    hud: Res<HudState>,
    tuned: Option<Res<Tuned<Palette>>>,
    guidance: Option<Res<Guidance>>,
    guidance_tuning: Option<Res<Tuned<GuidanceTuning>>>,
    text: Option<Res<GameText>>,
    fathometer: Option<Res<Fathometer>>,
    resources: Option<Res<Tuned<pinger_vessel::ResourceTuning>>>,
    crt: Res<Tuned<CrtTuning>>,
    scan: Res<SlowScanState>,
    tick: Res<SimTick>,
    mut draws: ResMut<Draws>,
    (fath_tuning, waterfall_tuning, waterfall, moss, bindings, controls): (
        Option<Res<Tuned<FathometerTuning>>>,
        Option<Res<Tuned<WaterfallTuning>>>,
        Option<Res<BearingWaterfall>>,
        Option<Res<MossComms>>,
        Option<Res<crate::settings::KeyBindings>>,
        Option<Res<TouchControls>>,
    ),
    scene: Scene,
) {
    let Some(screen) = screen else {
        return;
    };
    let palette = palette::in_force(tuned.as_deref());
    let colours = readouts::Colours::new(&palette);
    let gt = guidance_tuning.as_deref().map(|t| t.0).unwrap_or_default();
    let fallback = GameText::default();
    let comms_text = &text.as_deref().unwrap_or(&fallback).comms;
    let fix = guidance.as_deref().and_then(|g| g.fix.as_ref());
    let frame = scan.0.frame();
    let comms = readouts::CommsReadout {
        speaker: comms_text.speaker.clone(),
        // Nobody is left to steer (Q351).
        call: fix
            .filter(|_| scene.death.is_none())
            .map(|f| f.call.clone()),
        said: moss
            .as_deref()
            .and_then(|m| m.speaking.as_ref())
            .map(|s| s.text.clone()),
        fix: fix.map_or_else(String::new, |f| {
            crate::guidance::fix_line(f, tick.0, comms_text)
        }),
        link: fix.is_none_or(|f| f.link),
        fresh: fix.is_some_and(|f| {
            tick.0.saturating_sub(f.call_tick) as f32 <= gt.call_bright_s * FIXED_TICK_HZ as f32
        }),
        stale: fix.is_some_and(|f| f.fix_age_s(tick.0) > gt.stale_s),
        signal: if frame.link { frame.quality_now } else { 0.0 },
    };
    let ft = fath_tuning.as_deref().map(|t| t.0).unwrap_or_default();
    let fathometer = fathometer
        .as_deref()
        .map_or_else(readouts::FathometerReadout::default, |f| {
            let s = f.state();
            let shares = crate::fathometer::strip_shares(&ft);
            readouts::FathometerReadout {
                above_m: s.clearance_up_m,
                below_m: s.clearance_down_m,
                ceiling_warning: s.ceiling_warning,
                floor_warning: s.floor_warning,
                leg_m: guidance.as_deref().and_then(crate::fathometer::leg_depth_m),
                layer_above_m: s.layer_above_m,
                layer_below_m: s.layer_below_m,
                range_m: (s.range.top_m, s.range.bottom_m),
                crush_depth_m: s.crush_depth_m,
                thermoclines_m: s.thermoclines_m.clone(),
                label_step_m: ft.label_step_m,
                history_s: s.history_s,
                shares: (shares.trace, shares.ahead),
                ahead_scale_m: ft.ahead_scale_m(),
                ahead_bearing_deg: s
                    .ahead
                    .as_ref()
                    .map(|a| (a.bearing_deg.round() as i32).rem_euclid(360) as u16),
                wall_m: s
                    .ahead
                    .as_ref()
                    .and_then(|a| a.blocked_m.map(|w| (w - a.advanced_m).max(0.0).floor())),
            }
        });
    let btr = readouts::BtrReadout {
        history_s: waterfall_tuning
            .as_deref()
            .map_or(WaterfallTuning::default().history_s, |t| t.history_s),
        heading_deg: waterfall
            .as_deref()
            .map_or(0.0, BearingWaterfall::heading_deg),
    };
    let resources = resources
        .as_deref()
        .map(|t| t.0.clone())
        .unwrap_or_default();
    let ask = |action, button| {
        crate::hud::ask(
            bindings.as_deref(),
            controls.as_deref(),
            screen.target.form,
            (action, button),
        )
    };
    let range = |close: bool| crt.for_range(close).range_m().round() as u16;
    let data = readouts::ConsoleData {
        hud: &hud,
        comms,
        fathometer,
        btr,
        gauges: readouts::gauges(&hud, &resources),
        ranges_m: [range(false), range(true)],
        arm_ask: ask("manipulator", Button::Arm),
        air_ask: ask("call_air", Button::Air),
    };
    draws.0 = readouts::all(&screen.layout, &data, &colours);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(1600.0, 900.0);

    fn run(s: &mut ConsoleScreen, view: ConsoleView, now: &mut f32, seconds: f32) {
        for _ in 0..(seconds * 60.0).round() as u32 {
            *now += 1.0 / 60.0;
            s.advance(SIZE, view, false, 1.0, *now);
        }
    }

    /// Q336: the console lies flat before its panels move, and folds again
    /// only once they are back.
    #[test]
    fn a_change_of_view_unfolds_first_and_folds_last() {
        let mut now = 5.0;
        let mut s = ConsoleScreen::new(SIZE, ConsoleView::Console, false, 1.0, now);
        let console = s.layout;
        assert_eq!(s.wrap, 1.0);
        for view in [ConsoleView::Sonar, ConsoleView::Console] {
            for _ in 0..60 {
                run(&mut s, view, &mut now, 1.0 / 60.0);
                let resting = s.layout.slots == console.slots;
                assert!(s.wrap == 0.0 || resting, "{view:?}: {}", s.wrap);
            }
            let folded = view == ConsoleView::Console;
            assert_eq!(s.wrap, f32::from(u8::from(folded)), "{view:?} at rest");
            assert_eq!(s.layout, s.target);
        }
    }

    /// A menu's rows are clicked where they are drawn.
    #[test]
    fn a_menu_lays_the_console_flat() {
        let mut now = 0.0;
        let mut s = ConsoleScreen::new(SIZE, ConsoleView::Console, false, 1.0, now);
        let corner = Vec2::new(8.0, 895.0);
        assert_ne!(s.flat(corner), Some(corner));
        s.menu = true;
        run(&mut s, ConsoleView::Console, &mut now, 0.5);
        assert_eq!((s.wrap, s.flat(corner)), (0.0, Some(corner)));
        s.menu = false;
        run(&mut s, ConsoleView::Console, &mut now, 0.5);
        assert_eq!(s.wrap, 1.0);
        // Touch screens never fold.
        let t = ConsoleScreen::new(SIZE, ConsoleView::Console, true, 1.0, now);
        assert_eq!((t.wrap, t.flat(corner)), (0.0, Some(corner)));
    }
}

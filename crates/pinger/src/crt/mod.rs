//! The CRT composite (P1-07): the phosphor display texture
//! ([`WavePhosphorImage`]) drawn as an old PPI sonar scope.
//!
//! # How it draws
//!
//! A **`Material2d` on a full-screen quad, seen by its own camera** (a "CRT
//! view"): the [`CrtCamera`] has a fixed `1 × 1` orthographic projection, so
//! the unit quad ([`CrtScreen`]) fills whatever it renders into, a window or
//! a `RenderTarget::Image`, at any size. Camera and quad share a render layer
//! ([`CRT_RENDER_LAYER`]), so the scene camera never sees the quad and the CRT
//! camera never sees the scene. The CRT camera renders first
//! ([`CRT_CAMERA_ORDER`]) and clears to black; the presentation camera draws
//! text and sprites over it without clearing.
//!
//! Why not Bevy's `FullscreenMaterial` (`examples/shader_advanced/fullscreen_material.rs`):
//! in 0.20.1 it binds only the camera's screen texture and one uniform, and
//! the composite must read the phosphor texture. A `Material2d` binds any
//! `Handle<Image>` through `AsBindGroup`, uses Bevy's own 2D mesh pipeline,
//! and works unchanged on an image target (P1-14).
//!
//! # Per frame
//!
//! `update_crt` (`PostUpdate`, after the cameras update) rebuilds each view's
//! [`CrtParams`] from `Res<Tuned<CrtTuning>>` (`assets/tuning/crt.ron`), the
//! [`WaveWindow`] origin, the [`WaveFocus`] (the PPI centre), [`CrtView`]
//! (orientation), the target size, the fixed tick (noise / flicker frame) and
//! the run seed. Nothing reads the wall clock, so a `headless-gpu` frame is
//! reproducible.
//!
//! # For later tasks
//!
//! * P1-14 (done): in `headless-gpu` the default view renders into
//!   `OffscreenTarget` (cameras left on the default primary-window target are
//!   retargeted there), which `perception::screenshot` reads back. Another
//!   target: [`spawn_crt_view`] with its own `RenderTarget` and render layer
//!   (kept as given).
//! * P1-08b (sandbox picking, overlays): [`CrtLayout`] (`Res<CrtLayout>`
//!   for the default view, or [`CrtLayout::new`]) maps screen pixels ↔
//!   logical cells / world metres, curvature included. [`CrtOverlay`] is an
//!   `n × n` RGBA texture in the phosphor texture's storage order that the
//!   composite blends over the phosphor (inside the PPI, same mapping and
//!   curvature) with weight `alpha`; the sandbox's material overlay draws into it.
//! * P1-13: [`mapping`] is the composite's geometry in Rust;
//!   [`CrtTuning::effects_off`] is the clean image to compare against.
//! * Phase 2 heading-up: set [`CrtView::rotation`].
//! * P2-11: the right `1 − scope_fraction` of the screen is left black.
//! * Q270: on the cockpit console the default view's camera draws into the
//!   sonar screen's rect only (`Camera::viewport`, set by
//!   [`crate::console`], no clear), the tube filling it (`scope_fraction`
//!   1); [`CrtLayout`] then carries that rect. The colours are the
//!   palette's (`CrtParams::with_palette`).
//! * P2-13: [`jolt`] shakes the CRT quads after a hull impact (their
//!   `Transform`; nothing else may move them).
//! * P2-18: [`passive`] draws the passive ambient sweep (faint dots and the
//!   beam line) in a dive: its own uniform and texture (bindings 3 and 4),
//!   never [`CrtOverlay`].
//! * P5-06: [`bearing`] draws the accessibility bearing ring (arcs just
//!   inside the PPI rim) and the heard-bearing smear on the passive sweep:
//!   their own uniform (binding 5).
//! * P6-01: [`death`] ramps the effects through the death sequence (static,
//!   fade or collapse), on the drawn picture only.
//! * P5-04: [`static_burst`] adds a short, capped burst of static after a
//!   thermocline crossing (noise, never flicker; the `video.static` setting
//!   scales it), on the drawn picture only, under the death sequence.

pub mod bearing;
pub mod death;
pub mod jolt;
pub mod layout;
pub mod mapping;
pub mod params;
pub mod passive;
pub mod static_burst;
pub mod tuning;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraUpdateSystems, RenderTarget, ScalingMode};
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{Material2d, Material2dPlugin};
use bevy::transform::TransformSystems;

pub use bearing::{BearingParams, CrtBearings};
pub use layout::CrtLayout;
pub use params::{CrtFrameInputs, CrtParams, SubMark, view_centre};
pub use passive::{CrtPassive, PASSIVE_DOTS_IMAGE, PassiveParams};
pub use tuning::CrtTuning;

use crate::runtime::RunSeed;
use crate::sim::SimTick;
use crate::tuning::Tuned;
use crate::wave::{WaveFocus, WavePhosphorImage, WaveSimSettings, WaveWindow};
use pinger_vessel::ResourceTuning;

/// The composite shader.
pub const CRT_SHADER: &str = "shaders/crt_composite.wgsl";
/// Render layer of the default CRT view (camera and quad).
pub const CRT_RENDER_LAYER: usize = 7;
/// Camera order of CRT views: before the presentation camera (order 0).
pub const CRT_CAMERA_ORDER: isize = -1;

/// The camera of the default view (the one [`CrtLayout`] describes).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrtPrimaryView(pub Entity);

/// Presentation-only overlay blended over the phosphor by the composite
/// (`@group(2) @binding(2)`): `n × n` RGBA (sRGB), texel `(x, y)` is storage
/// cell `(x, y)` like the phosphor display texture, so it scrolls with the
/// wave window. `alpha` scales the texel alpha; 0 (the default) hides it.
#[derive(Resource, Debug, Clone)]
pub struct CrtOverlay {
    /// The overlay texture (main-world data kept, so it can be edited in place).
    pub image: Handle<Image>,
    /// Blend weight, 0 = hidden.
    pub alpha: f32,
}

/// The composite material: the uniform, the phosphor display texture, the
/// overlay, the passive ambient sweep (P2-18), and the bearing ring and
/// sweep smear (P5-06).
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct CrtMaterial {
    /// `@group(2) @binding(0)`.
    #[uniform(0)]
    pub params: CrtParams,
    /// `@group(2) @binding(1)`: the phosphor display texture (read with `textureLoad`).
    #[texture(1)]
    pub phosphor: Handle<Image>,
    /// `@group(2) @binding(2)`: the [`CrtOverlay`] texture (read with `textureLoad`).
    #[texture(2)]
    pub overlay: Handle<Image>,
    /// `@group(2) @binding(3)`: the passive sweep's beam and texture layout
    /// ([`CrtPassive`]; all zero: off).
    #[uniform(3)]
    pub passive: PassiveParams,
    /// `@group(2) @binding(4)`: the passive sweep's dots
    /// ([`PASSIVE_DOTS_IMAGE`], read with `textureLoad`).
    #[texture(4)]
    pub passive_dots: Handle<Image>,
    /// `@group(2) @binding(5)`: the bearing ring and sweep smear
    /// ([`CrtBearings`]; all zero: off).
    #[uniform(5)]
    pub bearings: BearingParams,
}

impl Material2d for CrtMaterial {
    fn fragment_shader() -> ShaderRef {
        CRT_SHADER.into()
    }
}

/// Marks a CRT view's camera.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct CrtCamera;

/// A CRT view's quad, and the camera whose target size it draws for.
#[derive(Component, Debug, Clone, Copy)]
pub struct CrtScreen {
    /// The [`CrtCamera`] that sees this quad.
    pub camera: Entity,
}

/// Scope orientation (not tunable: it follows the game).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct CrtView {
    /// Bearing shown at the top of the scope, radians counter-clockwise from
    /// north. 0 = north-up (phase 1). Heading-up (phase 2) sets it to the
    /// heading's angle from north.
    pub rotation: f32,
}

/// The CRT composite. Added by the presentation plugin (render modes only).
pub struct CrtPlugin;

impl Plugin for CrtPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            warn!("crt: no render app; the CRT composite is disabled");
            return;
        }
        app.add_plugins(Material2dPlugin::<CrtMaterial>::default())
            .init_resource::<CrtView>()
            .init_resource::<CrtLayout>()
            .add_systems(
                Startup,
                (passive::init_passive_image, spawn_default_view).chain(),
            )
            .init_resource::<CrtBearings>()
            .add_systems(
                PostUpdate,
                (passive::paint_passive, bearing::paint_bearings, update_crt)
                    .chain()
                    .after(CameraUpdateSystems),
            )
            .add_systems(
                PostUpdate,
                jolt::apply_jolt.before(TransformSystems::Propagate),
            );
    }
}

/// Spawn a CRT view into `target` on render `layer`: its camera (returned)
/// and its quad showing `phosphor` with `overlay` ([`CrtOverlay::image`]) on
/// top. The default view is `(RenderTarget::default(), CRT_RENDER_LAYER)`.
pub fn spawn_crt_view(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<CrtMaterial>,
    phosphor: Handle<Image>,
    overlay: Handle<Image>,
    target: RenderTarget,
    layer: usize,
) -> Entity {
    let camera = commands
        .spawn((
            Camera2d,
            Camera {
                order: CRT_CAMERA_ORDER,
                clear_color: ClearColorConfig::Custom(Color::BLACK),
                ..default()
            },
            target,
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::Fixed {
                    width: 1.0,
                    height: 1.0,
                },
                ..OrthographicProjection::default_2d()
            }),
            // One full-screen quad: multisampling changes no pixel, and off
            // it saves the 4× target, its resolve and the next camera's
            // write-back (P6-07, docs/perf.md).
            Msaa::Off,
            RenderLayers::layer(layer),
            CrtCamera,
        ))
        .id();
    commands.spawn((
        Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
        MeshMaterial2d(materials.add(CrtMaterial {
            params: CrtParams::default(),
            phosphor,
            overlay,
            passive: PassiveParams::default(),
            passive_dots: PASSIVE_DOTS_IMAGE,
            bearings: BearingParams::default(),
        })),
        Transform::default(),
        RenderLayers::layer(layer),
        CrtScreen { camera },
    ));
    camera
}

/// A transparent `n × n` overlay texture in the phosphor's storage order.
fn overlay_image(n: u32) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: n,
            height: n,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

fn spawn_default_view(
    mut commands: Commands,
    image: Option<Res<WavePhosphorImage>>,
    settings: Res<WaveSimSettings>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<CrtMaterial>>,
) {
    let Some(image) = image else {
        warn!("crt: no phosphor display texture (wave GPU backend off); nothing to show");
        return;
    };
    let overlay = images.add(overlay_image(settings.grid_size));
    commands.insert_resource(CrtOverlay {
        image: overlay.clone(),
        alpha: 0.0,
    });
    let camera = spawn_crt_view(
        &mut commands,
        &mut meshes,
        &mut materials,
        image.0.clone(),
        overlay,
        RenderTarget::default(),
        CRT_RENDER_LAYER,
    );
    commands.insert_resource(CrtPrimaryView(camera));
}

/// `PostUpdate`: rebuild every view's uniform for this frame, and the
/// default view's [`CrtLayout`] (physical pixels of its target).
pub(crate) fn update_crt(
    shipped: Res<Tuned<CrtTuning>>,
    view: Res<CrtView>,
    window: Res<WaveWindow>,
    settings: Res<WaveSimSettings>,
    focus: Query<&WaveFocus>,
    tick: Res<SimTick>,
    seed: Res<RunSeed>,
    screens: Query<(&CrtScreen, &MeshMaterial2d<CrtMaterial>)>,
    cameras: Query<&Camera, With<CrtCamera>>,
    primary: Option<Res<CrtPrimaryView>>,
    overlay: Option<Res<CrtOverlay>>,
    passive: Option<Res<CrtPassive>>,
    bearings: Option<Res<CrtBearings>>,
    mut layout: ResMut<CrtLayout>,
    mut materials: ResMut<Assets<CrtMaterial>>,
    (
        death,
        flow,
        crossings,
        fx,
        player,
        range,
        hull,
        subs,
        console,
        palette,
        hud,
        squeeze_tuning,
        resources,
        flow_tuning,
    ): (
        Option<Res<crate::flow::DeathSequence>>,
        Option<Res<Tuned<crate::flow::FlowTuning>>>,
        Option<Res<crate::perception::ThermoclineObservation>>,
        Option<Res<Tuned<crate::perception::ThermoclineFxTuning>>>,
        Option<Res<crate::settings::Settings>>,
        Option<Res<crate::perception::ScopeRange>>,
        Option<Res<Tuned<pinger_vessel::MotionTuning>>>,
        Query<(), With<crate::vessel::Vessel>>,
        Option<Res<crate::console::ConsoleScreen>>,
        Option<Res<Tuned<crate::palette::Palette>>>,
        Option<Res<crate::perception::HudState>>,
        Option<Res<Tuned<crate::squeeze::SqueezeTuning>>>,
        Option<Res<Tuned<ResourceTuning>>>,
        Option<Res<Tuned<crate::flow::FlowTuning>>>,
    ),
) {
    // The range switch (Q256) picks the scale; the player's video settings
    // (P6-04) only ever take effects away
    // (review B6): the layout follows them (curvature), the rest is drawn.
    let ranged = shipped.for_range(range.as_deref().is_some_and(|r| r.close));
    let tuned_for_player = match player.as_deref() {
        Some(p) => ranged.for_player(p.crt_effects, p.flicker),
        None => ranged,
    };
    // Closing-in effects (Q288): vignette and dimming from the cockpit gauges.
    // Computed inline (no Squeeze resource) to avoid GPU uniform layout issues.
    let tuning = match (
        hud.as_deref(),
        squeeze_tuning.as_deref(),
        resources.as_deref(),
        flow_tuning.as_deref(),
    ) {
        (Some(h), Some(st), Some(rt), Some(ft)) if h.depth_m > 0.0 || h.battery_pct > 0.0 => {
            let sq = crate::squeeze::Squeeze::from_gauges(h, st, rt, &shipped, ft);
            sq.apply_crt(&tuned_for_player)
        }
        _ => tuned_for_player,
    };
    let crt_static = player.as_deref().map_or(1.0, |p| p.crt_static);
    // A thermocline's static burst (P5-04) and the death sequence (P6-01)
    // bend only the drawn picture; the layout keeps the undamaged geometry.
    let burst = match (crossings.as_deref(), fx.as_deref()) {
        (Some(obs), Some(fx)) => static_burst::burst_tuning(
            &tuning,
            &fx.static_burst,
            crt_static,
            obs.last.and_then(|c| c.ticks_since(tick.0)),
        ),
        _ => tuning,
    };
    let shown = match (death.as_deref(), flow.as_deref()) {
        (Some(seq), Some(flow)) => Some(death::death_tuning(
            &burst,
            &death::look_for_player(&flow.death_look, &burst, crt_static),
            seq,
        )),
        _ => (burst != tuning).then_some(burst),
    };
    let n = settings.grid_size;
    let inputs = CrtFrameInputs {
        origin: window.origin,
        grid_size: n,
        view_centre: view_centre(focus.single().ok().map(|f| f.pos), window.origin, n),
        rotation: view.rotation,
        resolution: Vec2::ONE,
        // Wraps after ~2 years at 60 Hz; only feeds a hash.
        frame: tick.0 as u32,
        seed: seed.0.derive("crt").0 as u32,
        // The sub's hull at the centre: only where the focus is a sub.
        sub: match (focus.single().ok(), hull.as_deref(), subs.is_empty()) {
            (Some(f), Some(hull), false) => Some(SubMark {
                forward: f.heading,
                length_m: hull.hull_length_m,
                beam_m: hull.hull_beam_m,
            }),
            _ => None,
        },
    };
    let palette = crate::palette::in_force(palette.as_deref());
    for (screen, material) in &screens {
        let Some(camera) = cameras.get(screen.camera).ok() else {
            continue;
        };
        let Some(target) = camera.physical_target_size() else {
            continue;
        };
        let is_primary = primary.as_ref().is_some_and(|p| p.0 == screen.camera);
        // On the console (Q270) the primary view draws into the sonar's
        // screen (its camera's viewport), the tube filling it.
        let on_console = is_primary && console.is_some();
        let (size, viewport) = match camera.physical_viewport_rect() {
            Some(r) if on_console => (r.size(), Some(r)),
            _ => (target, None),
        };
        let cond_strength = match (hud.as_deref(), squeeze_tuning.as_deref()) {
            (Some(h), Some(st)) if h.depth_m > 0.0 || h.battery_pct > 0.0 => {
                st.condensation_for_temp(h.cabin_temp_c)
            }
            _ => 0.0,
        };
        let build = |t: &CrtTuning| {
            let p = CrtParams::build(
                t,
                &CrtFrameInputs {
                    resolution: size.as_vec2(),
                    ..inputs
                },
            )
            .with_palette(&palette);
            CrtParams {
                overlay_alpha: overlay.as_ref().map_or(0.0, |o| o.alpha),
                scope_fraction: if on_console { 1.0 } else { p.scope_fraction },
                condensation_strength: cond_strength,
                ..p
            }
        };
        let params = build(&tuning);
        if is_primary {
            let mut new = CrtLayout::from_params(&params, window.origin);
            if let Some(r) = viewport {
                new = new.with_scope_rect(Rect::new(
                    r.min.x as f32,
                    r.min.y as f32,
                    r.max.x as f32,
                    r.max.y as f32,
                ));
                new.viewport = target.as_vec2();
            }
            if *layout != new {
                *layout = new;
            }
        }
        let params = match &shown {
            Some(t) => build(t),
            None => params,
        };
        let sweep = passive.as_deref().copied().unwrap_or_default().0;
        let heard = bearings.as_deref().copied().unwrap_or_default().0;
        if materials
            .get(&material.0)
            .is_some_and(|m| m.params != params || m.passive != sweep || m.bearings != heard)
            && let Some(mut m) = materials.get_mut(&material.0)
        {
            m.params = params;
            m.passive = sweep;
            m.bearings = heard;
        }
    }
}

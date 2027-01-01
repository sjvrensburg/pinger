//! The sea breaking into the cabin (Q351): a film of simulated water, played
//! over the live cockpit when the hull goes.
//!
//! The film (`assets/art/flood/flood.bin`) is made offline with Blender's
//! fluid solver and some millions of drops and bubbles (`scripts/flood/`).
//! Each frame is one JPEG ([`FRAME`]) with the water's own light and, for
//! every pixel, where it looks through the water and how clearly. So the
//! screens that bend and drown in it are the ones of this dive.
//!
//! [`FloodFilm`] holds the frames as they are in the file; the one that is on
//! is decoded into one texture, and a pass after the folding pass
//! ([`super::wrap`], `assets/shaders/flood.wgsl`) puts it over the picture.
//! Without the file the cockpit still goes dark under water, only without
//! the torrent.
//!
//! Presentation only: the frame follows the death sequence's ticks, so a
//! replay shows the same one.

use std::path::Path;

use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::upscaling::upscaling;
use bevy::core_pipeline::{Core2d, FullscreenShader};
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::extract_component::{
    ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin,
    UniformComponentPlugin,
};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId,
    ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState, Operations, PipelineCache,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
    SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, TextureDimension,
    TextureFormat, TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::ui::IsDefaultUiCamera;

use super::wrap::WrapPassSystems;
use super::{ConsoleScreen, ConsoleSystems, console_wanted};
use crate::death_scene::{DeathSceneTuning, moment_of};
use crate::flow::DeathSequence;
use crate::state::AppState;
use crate::tuning::Tuned;

/// The film, under `assets/`.
pub const FILM_PATH: &str = "art/flood/flood.bin";
/// The film's shader.
pub const FLOOD_SHADER: &str = "shaders/flood.wgsl";
/// One frame, pixels: see the shader for what is where.
pub const FRAME: UVec2 = UVec2::new(768, 1080);
/// What the film's file begins with.
const MAGIC: &[u8; 4] = b"PFL1";

/// The film's frames, as JPEGs.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct FloodFilm {
    /// Frames a second.
    pub fps: u32,
    /// Each frame's bytes.
    pub frames: Vec<Vec<u8>>,
}

impl FloodFilm {
    /// From the file's bytes: [`MAGIC`], frames a second, their number, each
    /// one's length, then the JPEGs (little-endian `u32`s).
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let word = |i: usize| {
            bytes
                .get(4 * i..4 * i + 4)
                .and_then(|b| b.try_into().ok())
                .map(|b| u32::from_le_bytes(b) as usize)
                .ok_or("it ends in its header")
        };
        if !bytes.starts_with(MAGIC) {
            return Err("not a flood film (git lfs pull?)".into());
        }
        let (fps, count) = (word(1)?, word(2)?);
        if fps == 0 || count > 10_000 {
            return Err(format!("{count} frames at {fps} a second"));
        }
        let mut at = 4 * (3 + count);
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let end = at + word(3 + i)?;
            frames.push(
                bytes
                    .get(at..end)
                    .ok_or_else(|| format!("frame {i} is cut off"))?
                    .to_vec(),
            );
            at = end;
        }
        Ok(Self {
            fps: fps as u32,
            frames,
        })
    }

    /// Read it from `path`.
    pub fn load(path: &Path) -> Result<Self, String> {
        Self::parse(&crate::files::read(path).map_err(|e| e.to_string())?)
    }

    /// The frame on `s` seconds into it (`None`: before it, or it is empty);
    /// it stays on its last one.
    pub fn frame_at(&self, s: f32) -> Option<usize> {
        (s >= 0.0 && !self.frames.is_empty())
            .then(|| ((s * self.fps as f32) as usize).min(self.frames.len() - 1))
    }

    /// Frame `i`, RGBA8.
    pub fn decode(&self, i: usize) -> Result<Vec<u8>, String> {
        let img = image::load_from_memory_with_format(&self.frames[i], image::ImageFormat::Jpeg)
            .map_err(|e| e.to_string())?;
        if (img.width(), img.height()) != (FRAME.x, FRAME.y) {
            return Err(format!("{} x {} pixels", img.width(), img.height()));
        }
        Ok(img.to_rgba8().into_raw())
    }
}

/// The texture the film is decoded into, and the frame in it.
#[derive(Resource, Debug, Clone)]
struct FloodScreen {
    image: Handle<Image>,
    shown: Option<usize>,
}

/// On the presentation camera while the film plays: its texture.
#[derive(Component, ExtractComponent, Debug, Clone, PartialEq)]
#[extract_app(RenderApp)]
pub struct FloodImage(pub Handle<Image>);

/// The pass's uniform (`@group(0) @binding(3)`). WGSL twin: `struct
/// FloodParams` in `assets/shaders/flood.wgsl`, 16 bytes.
#[repr(C)]
#[derive(Component, ExtractComponent, ShaderType, Debug, Clone, Copy, PartialEq, Default)]
#[extract_app(RenderApp)]
pub struct FloodParams {
    /// How far the film is over the picture, 0-1.
    pub amount: f32,
    /// The dark over everything, 0-1.
    pub black: f32,
    /// 1: as filmed, -1: mirrored.
    pub side: f32,
    /// Unused.
    pub _pad: f32,
}

/// Adds the film where the console is built.
pub(super) struct FloodPlugin;

impl Plugin for FloodPlugin {
    fn build(&self, app: &mut App) {
        if !console_wanted(app) {
            return;
        }
        app.add_plugins((
            ExtractComponentPlugin::<FloodImage>::default(),
            ExtractComponentPlugin::<FloodParams>::default(),
            UniformComponentPlugin::<FloodParams>::default(),
        ))
        .add_systems(Startup, load_film)
        .add_systems(PostUpdate, play_film.in_set(ConsoleSystems::Place))
        .add_systems(OnExit(AppState::Dive), stop_film);
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .add_systems(RenderStartup, init_pipeline)
                .add_systems(Render, prepare_pipeline.in_set(RenderSystems::Prepare))
                .add_systems(Core2d, flood_pass.after(WrapPassSystems).before(upscaling));
        }
    }
}

/// `Startup`: the film, and a texture for it.
fn load_film(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let path = crate::files::base_path().join("assets").join(FILM_PATH);
    match FloodFilm::load(&path) {
        Ok(film) => {
            let mut image = Image::new_fill(
                Extent3d {
                    width: FRAME.x,
                    height: FRAME.y,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                &[0, 0, 0, 255],
                // Not sRGB: half of it is not a picture.
                TextureFormat::Rgba8Unorm,
                RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
            );
            image.sampler = ImageSampler::linear();
            commands.insert_resource(film);
            commands.insert_resource(FloodScreen {
                image: images.add(image),
                shown: None,
            });
        }
        Err(e) => warn!(
            "flood film {}: {e}; the sea comes in unseen",
            path.display()
        ),
    }
}

/// `PostUpdate`: the frame of this moment, and the pass that shows it (not
/// under a menu).
#[allow(clippy::too_many_arguments)] // Bevy system params.
fn play_film(
    mut commands: Commands,
    film: Option<Res<FloodFilm>>,
    screen: Option<ResMut<FloodScreen>>,
    console: Option<Res<ConsoleScreen>>,
    death: Option<Res<DeathSequence>>,
    scenes: Option<Res<Tuned<DeathSceneTuning>>>,
    mut images: ResMut<Assets<Image>>,
    cameras: Query<(Entity, Has<FloodParams>), With<IsDefaultUiCamera>>,
) {
    let (Some(film), Some(mut screen)) = (film, screen) else {
        return;
    };
    let on = moment_of(death.as_deref(), scenes.as_deref())
        .filter(|m| m.torrent > 0.0 && console.is_some_and(|c| !c.menu))
        .and_then(|m| Some((film.frame_at(m.flood_s?)?, m)));
    let Some((frame, m)) = on else {
        for (camera, _) in cameras.iter().filter(|(_, has)| *has) {
            commands
                .entity(camera)
                .remove::<(FloodImage, FloodParams)>();
        }
        return;
    };
    if screen.shown != Some(frame) {
        screen.shown = Some(frame);
        match film.decode(frame) {
            Ok(pixels) => {
                if let Some(mut image) = images.get_mut(&screen.image) {
                    image.data = Some(pixels);
                }
            }
            Err(e) => warn!("flood film, frame {frame}: {e}"),
        }
    }
    for (camera, _) in &cameras {
        commands.entity(camera).insert((
            FloodImage(screen.image.clone()),
            FloodParams {
                amount: m.torrent,
                black: m.black,
                side: if m.mirrored { -1.0 } else { 1.0 },
                _pad: 0.0,
            },
        ));
    }
}

/// `OnExit(Dive)`: nothing of it is left over the debrief.
fn stop_film(mut commands: Commands, cameras: Query<Entity, With<FloodParams>>) {
    for camera in &cameras {
        commands
            .entity(camera)
            .remove::<(FloodImage, FloodParams)>();
    }
}

/// Render world: what the pass is drawn with.
#[derive(Resource)]
struct FloodPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    descriptor: RenderPipelineDescriptor,
    made: Option<(TextureFormat, CachedRenderPipelineId)>,
}

fn init_pipeline(
    mut commands: Commands,
    device: Res<RenderDevice>,
    assets: Res<AssetServer>,
    fullscreen: Res<FullscreenShader>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "flood_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_2d(TextureSampleType::Float { filterable: true }),
                uniform_buffer::<FloodParams>(true),
            ),
        ),
    );
    let descriptor = RenderPipelineDescriptor {
        label: Some("flood_pipeline".into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: assets.load(FLOOD_SHADER),
            targets: vec![],
            ..default()
        }),
        ..default()
    };
    commands.insert_resource(FloodPipeline {
        layout,
        sampler: device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..default()
        }),
        descriptor,
        made: None,
    });
}

/// `Render`, `Prepare`: the pipeline for the camera's target. It is made
/// with the first camera, not with the first death, so that nothing has to
/// be compiled in the middle of one.
fn prepare_pipeline(
    pipeline: Option<ResMut<FloodPipeline>>,
    cache: Res<PipelineCache>,
    views: Query<(&ExtractedView, Has<FloodParams>), With<ViewTarget>>,
) {
    let Some(mut pipeline) = pipeline else {
        return;
    };
    let Some((view, _)) = views.iter().max_by_key(|(_, floods)| *floods) else {
        return;
    };
    let format = view.target_format;
    if pipeline.made.is_some_and(|(f, _)| f == format) {
        return;
    }
    let mut descriptor = pipeline.descriptor.clone();
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.targets = vec![Some(ColorTargetState {
            format,
            blend: None,
            write_mask: ColorWrites::ALL,
        })];
    }
    pipeline.made = Some((format, cache.queue_render_pipeline(descriptor)));
}

/// `Core2d`, after the folding pass.
fn flood_pass(
    view: ViewQuery<(&ViewTarget, &FloodImage, &DynamicUniformIndex<FloodParams>)>,
    pipeline: Option<Res<FloodPipeline>>,
    cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    uniforms: Res<ComponentUniforms<FloodParams>>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (target, film, index) = view.into_inner();
    let Some(pipeline) = pipeline else {
        return;
    };
    let (Some(ready), Some(film), Some(params)) = (
        pipeline
            .made
            .and_then(|(_, id)| cache.get_render_pipeline(id)),
        images.get(&film.0),
        uniforms.uniforms().binding(),
    ) else {
        return;
    };
    let post = target.post_process_write();
    let group = device.create_bind_group(
        "flood_bind_group",
        &cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::sequential((post.source, &pipeline.sampler, &film.texture_view, params)),
    );
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("flood_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(ready);
    pass.set_bind_group(0, &group, &[index.index()]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(frames: &[&[u8]]) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.extend(30u32.to_le_bytes());
        b.extend((frames.len() as u32).to_le_bytes());
        for f in frames {
            b.extend((f.len() as u32).to_le_bytes());
        }
        b.extend(frames.concat());
        b
    }

    #[test]
    fn a_film_is_its_frames() {
        let f = FloodFilm::parse(&film(&[b"one", b"", b"three"])).expect("parses");
        assert_eq!(f.fps, 30);
        assert_eq!(f.frames, [&b"one"[..], b"", b"three"]);
        assert_eq!(f.frame_at(-0.01), None);
        assert_eq!(f.frame_at(0.0), Some(0));
        assert_eq!(f.frame_at(0.05), Some(1));
        assert_eq!(f.frame_at(99.0), Some(2), "it holds its last");
        assert_eq!(FloodFilm::default().frame_at(1.0), None);
        // A pointer file, and a file cut short.
        assert!(FloodFilm::parse(b"version https://git-lfs").is_err());
        let b = film(&[b"one"]);
        for n in 0..b.len() {
            assert!(FloodFilm::parse(&b[..n]).is_err(), "{n} bytes");
        }
    }

    #[test]
    fn the_shipped_film_plays() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets")
            .join(FILM_PATH);
        let f = FloodFilm::load(&path).expect("the film (git lfs pull?)");
        // It lasts until the water has cleared.
        let t = DeathSceneTuning::default();
        for s in [&t.hull, &t.listener] {
            let end = s.flood_clear_s.1 - s.flood_s.expect("it floods");
            assert!(f.frames.len() as f32 / f.fps as f32 >= end, "{}", s.take);
        }
        for i in [0, f.frames.len() / 2, f.frames.len() - 1] {
            let px = f.decode(i).expect("a frame");
            assert_eq!(px.len() as u32, FRAME.x * FRAME.y * 4);
        }
        // Most of the cockpit is hidden in the middle of it, and not at the
        // start.
        let clear = |i: usize| {
            let px = f.decode(i).expect("a frame");
            let low = &px[(FRAME.x * 648 * 4) as usize..];
            low.iter().step_by(4).map(|v| f32::from(*v)).sum::<f32>() / (low.len() / 4) as f32
        };
        assert!(clear(0) > 200.0, "{}", clear(0));
        assert!(clear(60) < 90.0, "{}", clear(60));
    }
}

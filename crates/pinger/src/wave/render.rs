//! The GPU wave backend: render-world buffers, uploads and dispatch (ADR 0002).
//!
//! | Where | System | Does |
//! |---|---|---|
//! | main `FixedUpdate` ([`WaveSystems::Backend`], [`WaveBackend::Gpu`](super::WaveBackend) only) | `queue_gpu_tick` | [`WaveTick`](super::WaveTick) → [`GpuTick`] in [`WaveGpuQueue`] |
//! | `ExtractSchedule` | `extract_wave` | drains [`WaveGpuQueue`] into the render-world [`WaveBacklog`]; copies the world source and the display image handle |
//! | `RenderStartup` | `init_wave_gpu` | bind group layouts, the six compute pipelines, all buffers |
//! | `Render` / `Prepare` | `prepare_wave` | once the pipelines and the display texture exist: [`PackedFrame::pack`] the backlog, upload uniforms, emitters, material strips and the ghost slices' changed rectangles (P2-10) |
//! | `Render` / `PrepareBindGroups` | `prepare_wave_bind_groups` | the two ping-pong FDTD groups, the clear-rect group, the phosphor group |
//! | `RenderGraph` (before `camera_driver`) | `dispatch_wave` | runs the [`WaveOp`]s: material and ghost copies, `clear_rect`s, `zero_solid` after a trench depth resample (P2-09), envelope clear, N × `wave_step` (each followed by `sample_listeners` when the tick has listeners, after one bank clear per frame, P3-02), `phosphor_update`, per tick; GPU timing spans ([`super::diagnostics`]; the listener dispatches fall inside the FDTD span) |
//! | main `Update` (GPU backend) | `manage_listener_readback` | a `Readback::buffer` of the listener bank ([`WaveListenerBank`]) while listeners exist; its observer writes [`WaveHearing`](super::WaveHearing) ([`super::listeners`]) |
//!
//! Uniforms that change within a frame (one `SimParams` per substep, one
//! `PhosphorParams` per tick, one `ClearRect` per strip) live in one buffer
//! each, one slot per use at `min_uniform_buffer_offset_alignment`, bound with
//! a dynamic offset: `queue.write_buffer` lands before the frame's commands, so
//! one buffer written several times would only keep the last value.
//!
//! Ticks are kept in the backlog until the pipelines are compiled (the shaders
//! load asynchronously), then run in order, so no tick is lost at start-up.
//! If the backlog passes [`MAX_BACKLOG_TICKS`] (pipelines failing), the oldest
//! ticks are dropped and the next one refills the whole window.

use std::borrow::Cow;
use std::num::NonZeroU64;

use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::schedule::camera_driver;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, storage_buffer_sized, texture_storage_2d, uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderQueue};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::GpuImage;
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::ShaderCacheError;
use pinger_acoustics::gpu::{ClearRect, GpuEmitter, GpuPalette, SimParams};
use pinger_acoustics::listener::{ListenerBank, ListenerStep, MAX_LISTENERS};
use pinger_acoustics::phosphor::{PhosphorParams, PhosphorTexel};

use super::diagnostics::{SPAN_FDTD, SPAN_PHOSPHOR, SPAN_WAVE};
use super::frame::{GpuTick, PackedFrame, WaveOp};
use super::listeners::{WaveListenerBank, listener_bank_buffer, manage_listener_readback};
use super::{WaveGpuQueue, WavePhosphorImage, WaveSimSettings, WaveSystems, WaveWorldSource};

/// The FDTD kernel (`wave_step`, `clear_rect`).
pub const FDTD_SHADER: &str = "shaders/fdtd_wave_step.wgsl";
/// The phosphor kernel (`phosphor_update`, `clear_rect`).
pub const PHOSPHOR_SHADER: &str = "shaders/phosphor_display.wgsl";
/// The listener kernel (`sample_listeners`, P3-02): one workgroup of
/// `MAX_LISTENERS` threads per substep.
pub const LISTENER_SHADER: &str = "shaders/sample_listeners.wgsl";
/// Workgroup side of every entry point (`@workgroup_size(16, 16, 1)`).
pub const WORKGROUP: u32 = 16;
/// Ticks the render world holds while its pipelines compile (10 s at 60 Hz).
pub const MAX_BACKLOG_TICKS: usize = 600;

/// The GPU backend. Added by [`super::WavePlugin`] when the runtime renders.
pub struct WaveRenderPlugin;

impl Plugin for WaveRenderPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            warn!("wave: no render app; the GPU wave backend is disabled");
            return;
        };
        // WebGL2 has no compute shaders: the CPU backend simulates, and only
        // the display texture is uploaded.
        if cfg!(feature = "webgl2") {
            app.add_systems(
                Update,
                super::cpu::upload_cpu_phosphor.run_if(super::cpu::cpu_backend),
            );
            return;
        }
        render_app
            .init_resource::<WaveBacklog>()
            .init_resource::<PreparedWaveFrame>()
            .add_systems(ExtractSchedule, extract_wave)
            .add_systems(RenderStartup, init_wave_gpu)
            .add_systems(
                Render,
                (
                    prepare_wave.in_set(RenderSystems::Prepare),
                    prepare_wave_bind_groups.in_set(RenderSystems::PrepareBindGroups),
                ),
            )
            .add_systems(RenderGraph, dispatch_wave.before(camera_driver));
        app.init_resource::<WaveGpuQueue>()
            .add_systems(
                FixedUpdate,
                super::queue_gpu_tick
                    .in_set(WaveSystems::Backend)
                    .run_if(super::gpu_backend),
            )
            // With `--wave-backend cpu` the display texture shows the CPU field.
            .add_systems(
                Update,
                (
                    super::cpu::upload_cpu_phosphor.run_if(super::cpu::cpu_backend),
                    manage_listener_readback.run_if(super::gpu_backend),
                ),
            );
    }

    fn finish(&self, app: &mut App) {
        // Sized here, after `build_app`, so tests can pick a smaller window.
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        let settings = *app.world().resource::<WaveSimSettings>();
        let image = display_image(settings.grid_size);
        let handle = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.insert_resource(WavePhosphorImage(handle));
        if cfg!(feature = "webgl2") {
            return;
        }
        if let Some(mut buffers) = app.world_mut().get_resource_mut::<Assets<ShaderBuffer>>() {
            let bank = buffers.add(listener_bank_buffer());
            app.insert_resource(WaveListenerBank(bank));
        }
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.insert_resource(settings);
        }
    }
}

/// The phosphor display texture: `rgba16float`, `n × n`, storage-writable,
/// sampled with wrap-around (it is toroidally addressed) and no filtering.
pub fn display_image(n: u32) -> Image {
    let mut image = Image::new_uninit(
        Extent3d {
            width: n,
            height: n,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST;
    if !cfg!(feature = "webgl2") {
        image.texture_descriptor.usage |= TextureUsages::STORAGE_BINDING;
    }
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::nearest()
    });
    image
}

/// Render world: ticks waiting to run, and what they need from the main world.
#[derive(Resource, Default)]
pub struct WaveBacklog {
    ticks: Vec<GpuTick>,
    source: Option<WaveWorldSource>,
    image: Option<Handle<Image>>,
    listener_bank: Option<Handle<ShaderBuffer>>,
}

/// Render world: this frame's packed work (empty when there is nothing to do).
#[derive(Resource, Default)]
pub struct PreparedWaveFrame(pub PackedFrame);

fn extract_wave(mut main: ResMut<MainWorld>, mut backlog: ResMut<WaveBacklog>) {
    if let Some(mut queue) = main.get_resource_mut::<WaveGpuQueue>() {
        let ticks = std::mem::take(&mut queue.ticks);
        backlog.ticks.extend(ticks);
    }
    if backlog.ticks.len() > MAX_BACKLOG_TICKS {
        let drop = backlog.ticks.len() - MAX_BACKLOG_TICKS;
        warn!("wave: GPU not ready; dropping {drop} ticks of wave simulation");
        backlog.ticks.drain(..drop);
        if let Some(first) = backlog.ticks.first_mut() {
            first.refill_whole_window();
        }
    }
    backlog.source = main.get_resource::<WaveWorldSource>().cloned();
    backlog.image = main
        .get_resource::<WavePhosphorImage>()
        .map(|i| i.0.clone());
    backlog.listener_bank = main.get_resource::<WaveListenerBank>().map(|b| b.0.clone());
}

/// Bind group layouts and pipelines.
#[derive(Resource)]
pub struct WavePipelines {
    fdtd_layout: BindGroupLayoutDescriptor,
    clear_layout: BindGroupLayoutDescriptor,
    phosphor_layout: BindGroupLayoutDescriptor,
    listener_layout: BindGroupLayoutDescriptor,
    step: CachedComputePipelineId,
    fdtd_clear: CachedComputePipelineId,
    zero_solid: CachedComputePipelineId,
    phosphor: CachedComputePipelineId,
    phosphor_clear: CachedComputePipelineId,
    listeners: CachedComputePipelineId,
    failed: bool,
    announced: bool,
}

impl WavePipelines {
    fn ids(&self) -> [CachedComputePipelineId; 6] {
        [
            self.step,
            self.fdtd_clear,
            self.zero_solid,
            self.phosphor,
            self.phosphor_clear,
            self.listeners,
        ]
    }
}

fn size_of<T>() -> Option<NonZeroU64> {
    NonZeroU64::new(std::mem::size_of::<T>() as u64)
}

fn init_wave_gpu(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    settings: Option<Res<WaveSimSettings>>,
) {
    // Bindings and types: assets/shaders/README.md.
    let fdtd_layout = BindGroupLayoutDescriptor::new(
        "wave_fdtd",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(true, size_of::<SimParams>()),
                uniform_buffer_sized(false, size_of::<GpuPalette>()),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_sized(false, None),
                storage_buffer_read_only_sized(false, size_of::<GpuEmitter>()),
            ),
        ),
    );
    let clear_layout = BindGroupLayoutDescriptor::new(
        "wave_clear_rect",
        &BindGroupLayoutEntries::single(
            ShaderStages::COMPUTE,
            uniform_buffer_sized(true, size_of::<ClearRect>()),
        ),
    );
    let phosphor_layout = BindGroupLayoutDescriptor::new(
        "wave_phosphor",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(true, size_of::<PhosphorParams>()),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_sized(false, None),
                texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
            ),
        ),
    );
    let listener_layout = BindGroupLayoutDescriptor::new(
        "wave_listeners",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(true, size_of::<ListenerStep>()),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_read_only_sized(false, None),
                storage_buffer_sized(false, size_of::<ListenerBank>()),
            ),
        ),
    );
    let fdtd = asset_server.load(FDTD_SHADER);
    let phosphor = asset_server.load(PHOSPHOR_SHADER);
    let listeners = asset_server.load(LISTENER_SHADER);
    let pipeline = |label: &'static str,
                    layout: Vec<BindGroupLayoutDescriptor>,
                    shader: &Handle<Shader>,
                    entry: &'static str| {
        cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(Cow::Borrowed(label)),
            layout,
            shader: shader.clone(),
            entry_point: Some(Cow::Borrowed(entry)),
            ..default()
        })
    };
    commands.insert_resource(WavePipelines {
        step: pipeline("wave_step", vec![fdtd_layout.clone()], &fdtd, "wave_step"),
        fdtd_clear: pipeline(
            "wave_clear_rect",
            vec![fdtd_layout.clone(), clear_layout.clone()],
            &fdtd,
            "clear_rect",
        ),
        zero_solid: pipeline(
            "wave_zero_solid",
            vec![fdtd_layout.clone()],
            &fdtd,
            "zero_solid",
        ),
        phosphor: pipeline(
            "phosphor_update",
            vec![phosphor_layout.clone()],
            &phosphor,
            "phosphor_update",
        ),
        phosphor_clear: pipeline(
            "phosphor_clear_rect",
            vec![phosphor_layout.clone(), clear_layout.clone()],
            &phosphor,
            "clear_rect",
        ),
        listeners: pipeline(
            "sample_listeners",
            vec![listener_layout.clone()],
            &listeners,
            "sample_listeners",
        ),
        fdtd_layout,
        clear_layout,
        phosphor_layout,
        listener_layout,
        failed: false,
        announced: false,
    });
    let n = settings.map_or(super::WAVE_GRID_SIZE, |s| s.grid_size);
    commands.insert_resource(WaveBuffers::new(&device, n));
}

/// A buffer that grows (to the next power of two) when a frame needs more.
struct GrowBuffer {
    label: &'static str,
    usage: BufferUsages,
    buffer: Buffer,
    size: u64,
}

impl GrowBuffer {
    fn new(device: &RenderDevice, label: &'static str, usage: BufferUsages, size: u64) -> Self {
        let size = size.max(256).next_power_of_two();
        Self {
            label,
            usage,
            buffer: create_buffer(device, label, usage, size),
            size,
        }
    }

    fn ensure(&mut self, device: &RenderDevice, size: u64) {
        if size > self.size {
            *self = Self::new(device, self.label, self.usage, size);
        }
    }
}

fn create_buffer(device: &RenderDevice, label: &str, usage: BufferUsages, size: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

/// Every GPU buffer of the wave simulation (wgpu zero-initialises them, so the
/// field starts at rest and the phosphor dark).
#[derive(Resource)]
pub struct WaveBuffers {
    n: u32,
    align: u64,
    state: [Buffer; 2],
    material: Buffer,
    envelope: Buffer,
    ghost: Buffer,
    phosphor_state: Buffer,
    palette: Buffer,
    sim_params: GrowBuffer,
    clear_rects: GrowBuffer,
    phosphor_params: GrowBuffer,
    emitters: GrowBuffer,
    material_staging: GrowBuffer,
    ghost_staging: GrowBuffer,
    /// One `ListenerStep` slot per sampled substep (P3-02).
    listener_steps: GrowBuffer,
    /// The frame's listener sites.
    listener_sites: GrowBuffer,
    /// State buffer holding the current field (0 or 1).
    current: u8,
}

impl WaveBuffers {
    fn new(device: &RenderDevice, n: u32) -> Self {
        let cells = u64::from(n) * u64::from(n);
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC;
        let uniform = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        // One slot holds any of our uniforms (the largest is `PhosphorParams`,
        // 368 B) at a legal dynamic offset.
        let min_align = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        let largest = [
            std::mem::size_of::<SimParams>(),
            std::mem::size_of::<ClearRect>(),
            std::mem::size_of::<PhosphorParams>(),
            std::mem::size_of::<ListenerStep>(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0) as u64;
        let align = largest.max(256).div_ceil(min_align) * min_align;
        Self {
            n,
            align,
            state: [
                create_buffer(device, "wave_state_0", storage, cells * 8),
                create_buffer(device, "wave_state_1", storage, cells * 8),
            ],
            material: create_buffer(device, "wave_material", storage, cells * 4),
            envelope: create_buffer(device, "wave_envelope", storage, cells * 4),
            // One packed ghost cell per u32, `(n / 2)²` (P2-10).
            ghost: create_buffer(
                device,
                "wave_ghost",
                storage,
                (u64::from(n / 2).pow(2) * 4).max(4),
            ),
            phosphor_state: create_buffer(
                device,
                "wave_phosphor_state",
                storage,
                cells * std::mem::size_of::<PhosphorTexel>() as u64,
            ),
            palette: create_buffer(
                device,
                "wave_palette",
                uniform,
                std::mem::size_of::<GpuPalette>() as u64,
            ),
            sim_params: GrowBuffer::new(device, "wave_sim_params", uniform, 16 * align),
            clear_rects: GrowBuffer::new(device, "wave_clear_rects", uniform, 4 * align),
            phosphor_params: GrowBuffer::new(device, "wave_phosphor_params", uniform, 2 * align),
            emitters: GrowBuffer::new(
                device,
                "wave_emitters",
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
                4096,
            ),
            material_staging: GrowBuffer::new(
                device,
                "wave_material_staging",
                BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
                cells * 4,
            ),
            ghost_staging: GrowBuffer::new(
                device,
                "wave_ghost_staging",
                BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
                cells,
            ),
            listener_steps: GrowBuffer::new(device, "wave_listener_steps", uniform, 4 * align),
            listener_sites: GrowBuffer::new(
                device,
                "wave_listener_sites",
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
                (MAX_LISTENERS * std::mem::size_of::<pinger_acoustics::listener::GpuListener>())
                    as u64,
            ),
            current: 0,
        }
    }

    /// Byte offset of uniform slot `i`.
    fn slot(&self, i: u32) -> u32 {
        (u64::from(i) * self.align) as u32
    }

    /// Write `items` into consecutive uniform slots of `buf`, growing it first.
    fn write_slots<T: bytemuck::Pod>(
        align: u64,
        buf: &mut GrowBuffer,
        device: &RenderDevice,
        queue: &RenderQueue,
        items: &[T],
    ) {
        if items.is_empty() {
            return;
        }
        let stride = align as usize;
        debug_assert!(std::mem::size_of::<T>() <= stride);
        buf.ensure(device, (items.len() * stride) as u64);
        let mut bytes = vec![0u8; items.len() * stride];
        for (i, item) in items.iter().enumerate() {
            let b = bytemuck::bytes_of(item);
            bytes[i * stride..i * stride + b.len()].copy_from_slice(b);
        }
        queue.write_buffer(&buf.buffer, 0, &bytes);
    }
}

fn pipelines_ready(pipelines: &mut WavePipelines, cache: &PipelineCache) -> bool {
    let mut ready = true;
    for id in pipelines.ids() {
        match cache.get_compute_pipeline_state(id) {
            CachedPipelineState::Ok(_) => {}
            CachedPipelineState::Err(ShaderCacheError::ShaderNotLoaded(_)) => ready = false,
            CachedPipelineState::Err(err) => {
                if !pipelines.failed {
                    error!("wave: compute pipeline failed: {err}");
                    pipelines.failed = true;
                }
                ready = false;
            }
            _ => ready = false,
        }
    }
    if ready && !pipelines.announced {
        info!("wave: GPU pipelines ready");
        pipelines.announced = true;
    }
    ready
}

fn prepare_wave(
    mut backlog: ResMut<WaveBacklog>,
    pipelines: Option<ResMut<WavePipelines>>,
    buffers: Option<ResMut<WaveBuffers>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    images: Res<RenderAssets<GpuImage>>,
    mut frame: ResMut<PreparedWaveFrame>,
) {
    frame.0 = PackedFrame::default();
    let (Some(mut pipelines), Some(mut buffers)) = (pipelines, buffers) else {
        return;
    };
    let image_ready = backlog
        .image
        .as_ref()
        .is_some_and(|h| images.get(h).is_some());
    if !pipelines_ready(&mut pipelines, &cache) || !image_ready || backlog.ticks.is_empty() {
        return;
    }
    let Some(source) = backlog.source.clone() else {
        return;
    };
    let ticks = std::mem::take(&mut backlog.ticks);
    if let Some(bad) = ticks.iter().find(|t| t.grid_size != buffers.n) {
        error!(
            "wave: tick {} has a {}-cell window but the GPU buffers are {} cells; dropped",
            bad.tick, bad.grid_size, buffers.n
        );
        return;
    }
    let (packed, after) = PackedFrame::pack(&ticks, &source, buffers.current);
    buffers.current = after;

    let b = &mut *buffers;
    let align = b.align;
    WaveBuffers::write_slots(
        align,
        &mut b.sim_params,
        &device,
        &queue,
        &packed.sim_params,
    );
    WaveBuffers::write_slots(align, &mut b.clear_rects, &device, &queue, &packed.rects);
    WaveBuffers::write_slots(
        align,
        &mut b.phosphor_params,
        &device,
        &queue,
        &packed.phosphor,
    );
    WaveBuffers::write_slots(
        align,
        &mut b.listener_steps,
        &device,
        &queue,
        &packed.listener_steps,
    );
    if !packed.listeners.is_empty() {
        let bytes: &[u8] = bytemuck::cast_slice(&packed.listeners);
        b.listener_sites.ensure(&device, bytes.len() as u64);
        queue.write_buffer(&b.listener_sites.buffer, 0, bytes);
    }
    queue.write_buffer(&b.palette, 0, bytemuck::bytes_of(&packed.palette));
    if !packed.emitters.is_empty() {
        let bytes: &[u8] = bytemuck::cast_slice(&packed.emitters);
        b.emitters.ensure(&device, bytes.len() as u64);
        queue.write_buffer(&b.emitters.buffer, 0, bytes);
    }
    if !packed.material.is_empty() {
        let bytes: &[u8] = bytemuck::cast_slice(&packed.material);
        b.material_staging.ensure(&device, bytes.len() as u64);
        queue.write_buffer(&b.material_staging.buffer, 0, bytes);
    }
    if !packed.ghost.is_empty() {
        let bytes: &[u8] = bytemuck::cast_slice(&packed.ghost);
        b.ghost_staging.ensure(&device, bytes.len() as u64);
        queue.write_buffer(&b.ghost_staging.buffer, 0, bytes);
    }
    frame.0 = packed;
}

/// Bind groups for this frame (rebuilt every frame with work; cheap).
#[derive(Resource)]
pub struct WaveBindGroups {
    /// `[0]`: `state_in = s0, state_out = s1`; `[1]`: the reverse.
    fdtd: [BindGroup; 2],
    clear: BindGroup,
    phosphor: BindGroup,
    /// `[k]` samples state buffer `k`; and the bank buffer (P3-02). `None`
    /// until the bank's GPU buffer exists (its ops are skipped meanwhile).
    listeners: Option<([BindGroup; 2], Buffer)>,
}

fn prepare_wave_bind_groups(
    mut commands: Commands,
    frame: Res<PreparedWaveFrame>,
    pipelines: Option<Res<WavePipelines>>,
    buffers: Option<Res<WaveBuffers>>,
    backlog: Res<WaveBacklog>,
    images: Res<RenderAssets<GpuImage>>,
    storage: Res<RenderAssets<GpuShaderBuffer>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
) {
    if frame.0.is_empty() {
        return;
    }
    let (Some(pipelines), Some(b)) = (pipelines, buffers) else {
        return;
    };
    let Some(display) = backlog.image.as_ref().and_then(|h| images.get(h)) else {
        return;
    };
    let fdtd_layout = cache.get_bind_group_layout(&pipelines.fdtd_layout);
    let fdtd = |src: usize| {
        device.create_bind_group(
            "wave_fdtd",
            &fdtd_layout,
            &BindGroupEntries::sequential((
                uniform_slot(&b.sim_params.buffer, size_of::<SimParams>()),
                b.palette.as_entire_buffer_binding(),
                b.state[src].as_entire_buffer_binding(),
                b.state[1 - src].as_entire_buffer_binding(),
                b.material.as_entire_buffer_binding(),
                b.envelope.as_entire_buffer_binding(),
                b.emitters.buffer.as_entire_buffer_binding(),
            )),
        )
    };
    let fdtd = [fdtd(0), fdtd(1)];
    let clear = device.create_bind_group(
        "wave_clear_rect",
        &cache.get_bind_group_layout(&pipelines.clear_layout),
        &BindGroupEntries::single(uniform_slot(&b.clear_rects.buffer, size_of::<ClearRect>())),
    );
    let phosphor = device.create_bind_group(
        "wave_phosphor",
        &cache.get_bind_group_layout(&pipelines.phosphor_layout),
        &BindGroupEntries::sequential((
            uniform_slot(&b.phosphor_params.buffer, size_of::<PhosphorParams>()),
            b.envelope.as_entire_buffer_binding(),
            b.material.as_entire_buffer_binding(),
            b.ghost.as_entire_buffer_binding(),
            b.phosphor_state.as_entire_buffer_binding(),
            &display.texture_view,
        )),
    );
    let listeners = backlog
        .listener_bank
        .as_ref()
        .and_then(|h| storage.get(h))
        .filter(|bank| bank.buffer.size() >= ListenerBank::SIZE as u64)
        .map(|bank| {
            let layout = cache.get_bind_group_layout(&pipelines.listener_layout);
            let group = |k: usize| {
                device.create_bind_group(
                    "wave_listeners",
                    &layout,
                    &BindGroupEntries::sequential((
                        uniform_slot(&b.listener_steps.buffer, size_of::<ListenerStep>()),
                        b.state[k].as_entire_buffer_binding(),
                        b.listener_sites.buffer.as_entire_buffer_binding(),
                        bank.buffer.as_entire_buffer_binding(),
                    )),
                )
            };
            ([group(0), group(1)], bank.buffer.clone())
        });
    commands.insert_resource(WaveBindGroups {
        fdtd,
        clear,
        phosphor,
        listeners,
    });
}

/// A binding of the first `size` bytes of `buffer` (one dynamic-offset uniform slot).
fn uniform_slot(buffer: &Buffer, size: Option<NonZeroU64>) -> BufferBinding<'_> {
    BufferBinding {
        buffer,
        offset: 0,
        size,
    }
}

fn groups(cells: u32) -> u32 {
    cells.div_ceil(WORKGROUP)
}

fn dispatch_wave(
    mut ctx: RenderContext,
    frame: Res<PreparedWaveFrame>,
    pipelines: Option<Res<WavePipelines>>,
    buffers: Option<Res<WaveBuffers>>,
    bind_groups: Option<Res<WaveBindGroups>>,
    cache: Res<PipelineCache>,
) {
    let frame = &frame.0;
    if frame.is_empty() {
        return;
    }
    let (Some(pipelines), Some(b), Some(bg)) = (pipelines, buffers, bind_groups) else {
        return;
    };
    let (
        Some(step),
        Some(fdtd_clear),
        Some(zero_solid),
        Some(phosphor),
        Some(phosphor_clear),
        Some(sample_listeners),
    ) = (
        cache.get_compute_pipeline(pipelines.step),
        cache.get_compute_pipeline(pipelines.fdtd_clear),
        cache.get_compute_pipeline(pipelines.zero_solid),
        cache.get_compute_pipeline(pipelines.phosphor),
        cache.get_compute_pipeline(pipelines.phosphor_clear),
        cache.get_compute_pipeline(pipelines.listeners),
    )
    else {
        return;
    };
    let full = groups(frame.grid_size);
    // GPU timing spans (P1-10, `super::diagnostics`): no-ops without `RenderDiagnosticsPlugin`.
    let recorder = ctx.diagnostic_recorder();
    let diag = recorder.as_deref();
    let encoder = ctx.command_encoder();
    let total = diag.time_span(encoder, SPAN_WAVE);
    let ops = &frame.ops;
    let mut i = 0;
    while i < ops.len() {
        match ops[i] {
            WaveOp::CopyMaterial { first, count } => {
                for c in &frame.material_copies[first as usize..(first + count) as usize] {
                    encoder.copy_buffer_to_buffer(
                        &b.material_staging.buffer,
                        u64::from(c.src) * 4,
                        &b.material,
                        u64::from(c.dst) * 4,
                        u64::from(c.len) * 4,
                    );
                }
                i += 1;
            }
            WaveOp::CopyGhost { first, count } => {
                for c in &frame.ghost_copies[first as usize..(first + count) as usize] {
                    encoder.copy_buffer_to_buffer(
                        &b.ghost_staging.buffer,
                        u64::from(c.src) * 4,
                        &b.ghost,
                        u64::from(c.dst) * 4,
                        u64::from(c.len) * 4,
                    );
                }
                i += 1;
            }
            WaveOp::ClearEnvelope => {
                encoder.clear_buffer(&b.envelope, 0, None);
                i += 1;
            }
            WaveOp::ClearListeners => {
                if let Some((_, bank)) = &bg.listeners {
                    encoder.clear_buffer(bank, 0, None);
                }
                i += 1;
            }
            _ => {
                let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                    label: Some("wave"),
                    ..default()
                });
                // One span over a tick's substeps, one over its phosphor update.
                let mut fdtd = None;
                while let Some(&op) = ops.get(i) {
                    match op {
                        WaveOp::ClearField { rect, current } => {
                            let size = frame.rects[rect as usize].size;
                            pass.set_pipeline(fdtd_clear);
                            // The group whose `state_out` is the current buffer.
                            pass.set_bind_group(0, &bg.fdtd[1 - current as usize], &[0]);
                            pass.set_bind_group(1, &bg.clear, &[b.slot(rect)]);
                            pass.dispatch_workgroups(groups(size.x), groups(size.y), 1);
                        }
                        WaveOp::ZeroSolid { slot, current } => {
                            pass.set_pipeline(zero_solid);
                            // The group whose `state_out` is the current buffer.
                            pass.set_bind_group(0, &bg.fdtd[1 - current as usize], &[b.slot(slot)]);
                            pass.dispatch_workgroups(full, full, 1);
                        }
                        WaveOp::ClearPhosphor { rect } => {
                            let size = frame.rects[rect as usize].size;
                            pass.set_pipeline(phosphor_clear);
                            pass.set_bind_group(0, &bg.phosphor, &[0]);
                            pass.set_bind_group(1, &bg.clear, &[b.slot(rect)]);
                            pass.dispatch_workgroups(groups(size.x), groups(size.y), 1);
                        }
                        WaveOp::Step { slot, src } => {
                            if fdtd.is_none() {
                                fdtd = Some(diag.pass_span(&mut pass, SPAN_FDTD));
                            }
                            pass.set_pipeline(step);
                            pass.set_bind_group(0, &bg.fdtd[src as usize], &[b.slot(slot)]);
                            pass.dispatch_workgroups(full, full, 1);
                        }
                        WaveOp::Phosphor { slot } => {
                            if let Some(span) = fdtd.take() {
                                span.end(&mut pass);
                            }
                            let span = diag.pass_span(&mut pass, SPAN_PHOSPHOR);
                            pass.set_pipeline(phosphor);
                            pass.set_bind_group(0, &bg.phosphor, &[b.slot(slot)]);
                            pass.dispatch_workgroups(full, full, 1);
                            span.end(&mut pass);
                        }
                        WaveOp::SampleListeners { slot, field } => {
                            if let Some((groups, _)) = &bg.listeners {
                                pass.set_pipeline(sample_listeners);
                                pass.set_bind_group(0, &groups[field as usize], &[b.slot(slot)]);
                                pass.dispatch_workgroups(1, 1, 1);
                            }
                        }
                        WaveOp::CopyMaterial { .. }
                        | WaveOp::CopyGhost { .. }
                        | WaveOp::ClearEnvelope
                        | WaveOp::ClearListeners => break,
                    }
                    i += 1;
                }
                if let Some(span) = fdtd.take() {
                    span.end(&mut pass);
                }
            }
        }
    }
    total.end(encoder);
}

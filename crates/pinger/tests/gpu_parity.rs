//! P1-09: the WGSL kernels (`assets/shaders/`) against their canonical CPU
//! references in `pinger_acoustics`.
//!
//! Plain `wgpu` (the major version Bevy 0.20.1 uses), no Bevy: a headless
//! device, the shader sources loaded from `assets/shaders/` at test time, the
//! bindings documented in `assets/shaders/README.md`.
//!
//! * `gpu_fdtd_matches_cpu`: a ping ping at `TestCavern::START` in a 512²
//!   window over `test_cavern()`, 300 substeps of `WaveGrid::step` (serial,
//!   canonical) against 300 `wave_step` dispatches; then a scroll
//!   (`WaveGrid::scroll_to` against `clear_rect` plus a material upload of the
//!   strips that entered) and more substeps. `p` and `envelope` must agree
//!   within `1e-3 · peak`.
//! * `gpu_phosphor_matches_cpu`: the CPU solver's per-frame envelope (two
//!   Pulses, the second re-arming the cells) through `PhosphorGrid::update`
//!   and `phosphor_update`, with `echo_delayed_reveal` off (bit-exact up to
//!   subnormals flushed to zero) and on (within tolerance), including a scroll
//!   (`PhosphorGrid::scroll_to` against the phosphor `clear_rect`), with
//!   world-anchored ghost slices above and below (ghost contours, P2-10: the
//!   amber channel is bit-exact too); the `rgba16float` display texture must
//!   hold the CPU's green and amber within `f16` precision.
//!
//! Both are `#[ignore]`d: run them with `PINGER_GPU_TESTS=1 scripts/check.sh`
//! or `cargo test -p pinger --test gpu_parity -- --ignored --nocapture`.
//! Without a usable adapter they print a skip message and pass.

use std::future::Future;
use std::num::NonZeroU64;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use bevy::math::{IVec2, Vec2};
use pinger_acoustics::fdtd::{FdtdParams, StepOutcome, WaveGrid};
use pinger_acoustics::fixtures::{TestCavern, test_cavern};
use pinger_acoustics::ghost::{GhostInput, GhostWindow, pack_ghost};
use pinger_acoustics::gpu::{ClearRect, GpuEmitter, GpuPalette, SimParams, pack_cell};
use pinger_acoustics::phosphor::{
    PhosphorFrame, PhosphorGrid, PhosphorInput, PhosphorParams, PhosphorTexel, PhosphorTuning,
    PingFront,
};
use pinger_acoustics::timing::WaveTiming;
use pinger_acoustics::waveform::{PingKind, PingSchedule, PingTuning};
use pinger_core::{Cell, CellCoord, MaterialPalette};

/// Window side: the whole cavern (`TestCavern::SIZE`).
const N: u32 = TestCavern::SIZE as u32;
/// Workgroup edge of every kernel (`@workgroup_size(16, 16, 1)`).
const WG: u32 = 16;
/// Substeps of the FDTD comparison before the scroll (plan: 300).
const FDTD_SUBSTEPS: u32 = 300;
/// Checkpoints (substep counts) at which the FDTD fields are compared.
const FDTD_CHECKPOINTS: [u32; 3] = [100, 200, FDTD_SUBSTEPS];
/// Substeps after the scroll.
const FDTD_AFTER_SCROLL: u32 = 30;
/// Window shift of the scroll checks, in cells (both axes, both signs used).
const SCROLL: IVec2 = IVec2::new(5, -3);
/// Plan acceptance: max |GPU - CPU| ≤ this · peak.
const FDTD_TOLERANCE: f32 = 1e-3;

/// Phosphor frames per run, FDTD substeps per frame, and the scroll frame.
const PHOSPHOR_FRAMES: u32 = 150;
const SUBSTEPS_PER_FRAME: u32 = 3;
const PHOSPHOR_SCROLL_FRAME: u32 = 75;
/// Frame on which the second ping of the phosphor run fires.
const SECOND_PING_FRAME: u32 = 60;
/// Frames whose state buffer is read back and compared.
const PHOSPHOR_CHECKPOINTS: [u32; 4] = [20, 74, 75, PHOSPHOR_FRAMES - 1];

// ---------------------------------------------------------------------------
// Device setup and buffer helpers
// ---------------------------------------------------------------------------

/// Minimal executor: native wgpu futures resolve at once (or after a `poll`).
fn block_on<F: Future>(fut: F) -> F::Output {
    struct ThreadWaker(std::thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = pin!(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::park(),
        }
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// A headless device, or `None` (with a skip message) if there is no adapter.
/// `WGPU_BACKEND` / `WGPU_ADAPTER_NAME` select the adapter as usual.
fn gpu(test: &str) -> Option<Gpu> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = match block_on(wgpu::util::initialize_adapter_from_env_or_default(
        &instance, None,
    )) {
        Ok(a) => a,
        Err(e) => {
            println!("SKIP {test}: no usable wgpu adapter ({e})");
            return None;
        }
    };
    let info = adapter.get_info();
    println!(
        "{test}: adapter \"{}\" ({:?}, {:?}, driver \"{}\" {})",
        info.name, info.backend, info.device_type, info.driver, info.driver_info
    );
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("gpu_parity"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))
    .expect("the adapter offers a device with default limits");
    Some(Gpu { device, queue })
}

impl Gpu {
    fn shader(&self, file: &str) -> wgpu::ShaderModule {
        let path = format!("{}/../../assets/shaders/{file}", env!("CARGO_MANIFEST_DIR"));
        let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        self.device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(file),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            })
    }

    fn buffer(&self, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        use wgpu::util::DeviceExt;
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
    }

    fn zeroed(&self, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        // wgpu zero-initialises new buffers.
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    }

    fn pipeline(
        &self,
        module: &wgpu::ShaderModule,
        entry: &str,
        layouts: &[&wgpu::BindGroupLayout],
    ) -> wgpu::ComputePipeline {
        let layouts: Vec<Option<&wgpu::BindGroupLayout>> =
            layouts.iter().map(|l| Some(*l)).collect();
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: &layouts,
                immediate_size: 0,
            });
        self.device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
    }

    /// Wait for all submitted work.
    fn wait(&self) {
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll");
    }

    /// Copy `src` into a mappable buffer and read it back as `T`s.
    fn read<T: bytemuck::Pod>(&self, src: &wgpu::Buffer) -> Vec<T> {
        let staging = self.zeroed(
            "readback",
            src.size(),
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(src, 0, &staging, 0, src.size());
        self.queue.submit([enc.finish()]);
        self.map_read(&staging)
    }

    fn map_read<T: bytemuck::Pod>(&self, staging: &wgpu::Buffer) -> Vec<T> {
        let slice = staging.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map readback buffer"));
        self.wait();
        let out = {
            let view = slice.get_mapped_range().expect("mapped range");
            bytemuck::cast_slice::<u8, T>(&view).to_vec()
        };
        staging.unmap();
        out
    }
}

fn layout_entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}

fn uniform(dynamic: bool, size: u64) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: dynamic,
        min_binding_size: NonZeroU64::new(size),
    }
}

fn storage(read_only: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

fn groups(n: u32) -> u32 {
    n.div_ceil(WG)
}

const STORAGE_RW: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_DST)
    .union(wgpu::BufferUsages::COPY_SRC);
const UNIFORM: wgpu::BufferUsages = wgpu::BufferUsages::UNIFORM.union(wgpu::BufferUsages::COPY_DST);

/// Writes `pack_cell(world(at))` for every cell of `rects` into `material`,
/// one `write_buffer` per contiguous storage run (the upload P1-06 does for
/// the strips that enter the window).
fn upload_strips(
    gpu: &Gpu,
    material: &wgpu::Buffer,
    rects: &[ClearRect],
    world: &impl Fn(CellCoord) -> Cell,
) {
    for r in rects {
        for y in 0..r.size.y as i32 {
            let mut run: Vec<u32> = Vec::new();
            let mut run_start = 0usize;
            for x in 0..r.size.x as i32 {
                let at = CellCoord::new(r.origin.x + x, r.origin.y + y);
                let i = at.toroidal_index(r.grid_size);
                if !run.is_empty() && i != run_start + run.len() {
                    gpu.queue.write_buffer(
                        material,
                        (run_start * 4) as u64,
                        bytemuck::cast_slice(&run),
                    );
                    run.clear();
                }
                if run.is_empty() {
                    run_start = i;
                }
                run.push(pack_cell(world(at)));
            }
            gpu.queue
                .write_buffer(material, (run_start * 4) as u64, bytemuck::cast_slice(&run));
        }
    }
}

// ---------------------------------------------------------------------------
// Comparison helpers
// ---------------------------------------------------------------------------

/// Largest `|a|` (NaN counts as infinite).
fn peak(a: &[f32]) -> f32 {
    a.iter()
        .map(|v| if v.is_nan() { f32::INFINITY } else { v.abs() })
        .fold(0.0, f32::max)
}

/// Largest `|gpu - cpu|` and its index (NaN counts as infinite).
fn max_diff(gpu: &[f32], cpu: &[f32]) -> (f32, usize) {
    assert_eq!(gpu.len(), cpu.len());
    let mut worst = (0.0f32, 0usize);
    for (i, (g, c)) in gpu.iter().zip(cpu).enumerate() {
        let d = (g - c).abs();
        let d = if d.is_nan() { f32::INFINITY } else { d };
        if d > worst.0 {
            worst = (d, i);
        }
    }
    worst
}

/// Below this magnitude a difference comes from subnormals flushed to zero,
/// which WGSL allows for inputs and results (see the shader README): a
/// subnormal envelope read as 0 loses at most `subnormal · gain` (gains are
/// below 10), and a decaying glow keeps shrinking.
const FLUSH_FLOOR: f32 = 1e-36;

/// Whether a GPU value equals the CPU one bit for bit, up to the sign of zero
/// and subnormal flushing (both sides below [`FLUSH_FLOOR`]).
fn same_bits(g: f32, c: f32) -> bool {
    g.to_bits() == c.to_bits() || (g.abs() < FLUSH_FLOOR && c.abs() < FLUSH_FLOOR)
}

/// Number of entries that are not [`same_bits`].
fn bit_mismatches(gpu: &[f32], cpu: &[f32]) -> usize {
    gpu.iter()
        .zip(cpu)
        .filter(|(g, c)| !same_bits(**g, **c))
        .count()
}

/// IEEE 754 binary16 to `f32` (exact).
fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let frac = f32::from(h & 0x3ff);
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 if frac == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        e => sign * (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    }
}

// ---------------------------------------------------------------------------
// FDTD
// ---------------------------------------------------------------------------

/// The FDTD kernel's buffers, ping-pong bind groups and pipelines.
struct GpuFdtd {
    /// `state[k]` holds `(p, p_prev)`; `cur` is the one holding the current field.
    state: [wgpu::Buffer; 2],
    cur: usize,
    material: wgpu::Buffer,
    envelope: wgpu::Buffer,
    params: wgpu::Buffer,
    /// Bytes between `SimParams` slots (dynamic-offset alignment).
    slot_stride: u64,
    slots: u32,
    clear: wgpu::Buffer,
    /// `bind[k]`: `state_in = state[k]`, `state_out = state[1 - k]`.
    bind: [wgpu::BindGroup; 2],
    clear_bind: wgpu::BindGroup,
    step: wgpu::ComputePipeline,
    clear_rect: wgpu::ComputePipeline,
}

impl GpuFdtd {
    /// Upload `grid`'s material and palette; the field starts at rest.
    /// `emitters` is the `[substep][emitter]` table (`emitter_count` per row);
    /// `slots` is the most substeps one `steps` call takes.
    fn new(
        gpu: &Gpu,
        grid: &WaveGrid,
        palette: &GpuPalette,
        emitters: &[GpuEmitter],
        slots: u32,
    ) -> Self {
        let n = grid.n();
        let cells = u64::from(n) * u64::from(n);
        let align = u64::from(gpu.device.limits().min_uniform_buffer_offset_alignment);
        let size = std::mem::size_of::<SimParams>() as u64;
        let slot_stride = size.div_ceil(align) * align;
        let state = [
            gpu.zeroed("state0", cells * 8, STORAGE_RW),
            gpu.zeroed("state1", cells * 8, STORAGE_RW),
        ];
        let packed: Vec<u32> = grid.material().iter().map(|&c| pack_cell(c)).collect();
        let material = gpu.buffer("material", bytemuck::cast_slice(&packed), STORAGE_RW);
        let envelope = gpu.zeroed("envelope", cells * 4, STORAGE_RW);
        let palette = gpu.buffer("palette", bytemuck::bytes_of(palette), UNIFORM);
        let emitters = if emitters.is_empty() {
            vec![GpuEmitter::default()]
        } else {
            emitters.to_vec()
        };
        let emitters = gpu.buffer("emitters", bytemuck::cast_slice(&emitters), STORAGE_RW);
        let params = gpu.zeroed("sim_params", slot_stride * u64::from(slots), UNIFORM);
        let clear = gpu.zeroed(
            "clear_rect",
            std::mem::size_of::<ClearRect>() as u64,
            UNIFORM,
        );

        let layout0 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("fdtd group 0"),
                entries: &[
                    layout_entry(0, uniform(true, size)),
                    layout_entry(1, uniform(false, std::mem::size_of::<GpuPalette>() as u64)),
                    layout_entry(2, storage(true)),
                    layout_entry(3, storage(false)),
                    layout_entry(4, storage(true)),
                    layout_entry(5, storage(false)),
                    layout_entry(6, storage(true)),
                ],
            });
        let layout1 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("fdtd group 1"),
                entries: &[layout_entry(
                    0,
                    uniform(false, std::mem::size_of::<ClearRect>() as u64),
                )],
            });
        let bind_for = |k: usize| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fdtd group 0"),
                layout: &layout0,
                entries: &[
                    entry(
                        0,
                        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &params,
                            offset: 0,
                            size: NonZeroU64::new(size),
                        }),
                    ),
                    entry(1, palette.as_entire_binding()),
                    entry(2, state[k].as_entire_binding()),
                    entry(3, state[1 - k].as_entire_binding()),
                    entry(4, material.as_entire_binding()),
                    entry(5, envelope.as_entire_binding()),
                    entry(6, emitters.as_entire_binding()),
                ],
            })
        };
        let bind = [bind_for(0), bind_for(1)];
        let clear_bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fdtd group 1"),
            layout: &layout1,
            entries: &[entry(0, clear.as_entire_binding())],
        });
        let module = gpu.shader("fdtd_wave_step.wgsl");
        let step = gpu.pipeline(&module, "wave_step", &[&layout0]);
        let clear_rect = gpu.pipeline(&module, "clear_rect", &[&layout0, &layout1]);
        Self {
            state,
            cur: 0,
            material,
            envelope,
            params,
            slot_stride,
            slots,
            clear,
            bind,
            clear_bind,
            step,
            clear_rect,
        }
    }

    /// One `wave_step` dispatch per entry of `params`, in one submission.
    fn steps(&mut self, gpu: &Gpu, params: &[SimParams]) {
        assert!(
            params.len() <= self.slots as usize,
            "more substeps than slots"
        );
        for (s, p) in params.iter().enumerate() {
            gpu.queue.write_buffer(
                &self.params,
                s as u64 * self.slot_stride,
                bytemuck::bytes_of(p),
            );
        }
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.step);
            for (s, p) in params.iter().enumerate() {
                let offset = (s as u64 * self.slot_stride) as u32;
                pass.set_bind_group(0, &self.bind[self.cur], &[offset]);
                pass.dispatch_workgroups(groups(p.grid_size), groups(p.grid_size), 1);
                self.cur = 1 - self.cur;
            }
        }
        gpu.queue.submit([enc.finish()]);
    }

    /// `clear_rect` on the current state buffer (and the envelope).
    fn clear(&self, gpu: &Gpu, rect: &ClearRect) {
        gpu.queue
            .write_buffer(&self.clear, 0, bytemuck::bytes_of(rect));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.clear_rect);
            // The group whose `state_out` is the current buffer.
            pass.set_bind_group(0, &self.bind[1 - self.cur], &[0]);
            pass.set_bind_group(1, &self.clear_bind, &[]);
            pass.dispatch_workgroups(groups(rect.size.x), groups(rect.size.y), 1);
        }
        gpu.queue.submit([enc.finish()]);
    }

    /// `(p, envelope)` read back from the GPU.
    fn read(&self, gpu: &Gpu) -> (Vec<f32>, Vec<f32>) {
        let state: Vec<[f32; 2]> = gpu.read(&self.state[self.cur]);
        let envelope = gpu.read(&self.envelope);
        (state.iter().map(|s| s[0]).collect(), envelope)
    }
}

/// Compare the GPU field with the CPU grid; returns `(Δp / peak, Δenv / peak)`.
fn compare_fdtd(gpu: &Gpu, fdtd: &GpuFdtd, cpu: &WaveGrid, label: &str) -> (f32, f32) {
    let (p, env) = fdtd.read(gpu);
    let (peak_p, peak_env) = (peak(cpu.p()), peak(cpu.envelope()));
    let (dp, ip) = max_diff(&p, cpu.p());
    let (de, ie) = max_diff(&env, cpu.envelope());
    let (rp, re) = (dp / peak_p, de / peak_env);
    println!(
        "{label}: peak |p| {peak_p:.4e}, max |Δp| {dp:.3e} = {rp:.3e} · peak (at {:?}, {} cells differ); \
         peak env {peak_env:.4e}, max |Δenv| {de:.3e} = {re:.3e} · peak (at {:?}, {} cells differ)",
        cpu.world_of(ip).0,
        bit_mismatches(&p, cpu.p()),
        cpu.world_of(ie).0,
        bit_mismatches(&env, cpu.envelope()),
    );
    assert!(
        peak_p > 0.0 && peak_env > 0.0,
        "{label}: the field is silent"
    );
    assert!(
        rp <= FDTD_TOLERANCE,
        "{label}: max |Δp| {dp} > {FDTD_TOLERANCE} · peak {peak_p}"
    );
    assert!(
        re <= FDTD_TOLERANCE,
        "{label}: max |Δenv| {de} > {FDTD_TOLERANCE} · peak {peak_env}"
    );
    (rp, re)
}

/// A ping at the sub start in the 512² cavern window: 300 substeps on the CPU
/// (`WaveGrid::step`) and on the GPU (`wave_step`), compared at checkpoints;
/// then a scroll by `SCROLL` (CPU `scroll_to`, GPU `clear_rect` + strip upload)
/// and `FDTD_AFTER_SCROLL` more substeps.
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_fdtd_matches_cpu() {
    let Some(gpu) = gpu("gpu_fdtd_matches_cpu") else {
        return;
    };
    let timing = WaveTiming::default();
    let world = test_cavern();
    let mut cpu = WaveGrid::with_world(
        N,
        TestCavern::WINDOW_ORIGIN,
        &MaterialPalette::default(),
        FdtdParams::default(),
        &world,
    );
    let ping = PingSchedule::new(
        &PingTuning::default(),
        PingKind::Sweep,
        TestCavern::START.center(),
        Vec2::X,
        0,
    );
    let total = FDTD_SUBSTEPS + FDTD_AFTER_SCROLL;
    let rows = ping.emitter_count();
    // `[substep][emitter]`, zero rows outside the ping.
    let mut table = vec![GpuEmitter::default(); total as usize * rows];
    for s in 0..total {
        for (e, em) in ping
            .emitters_at(u64::from(s), &timing)
            .into_iter()
            .enumerate()
        {
            table[s as usize * rows + e] = em;
        }
    }
    println!(
        "ping: {} emitter(s), substeps {}..{}",
        rows,
        ping.start_substep(),
        ping.end_substep(&timing)
    );
    let mut fdtd = GpuFdtd::new(&gpu, &cpu, cpu.gpu_palette(), &table, FDTD_SUBSTEPS);

    let mut substep = 0u32;
    let mut run = |cpu: &mut WaveGrid, fdtd: &mut GpuFdtd, until: u32| {
        let mut params = Vec::new();
        while substep < until {
            let emitters = ping.emitters_at(u64::from(substep), &timing);
            assert_eq!(
                cpu.step(&timing, &emitters),
                StepOutcome::Stepped,
                "the CPU must not skip while comparing (substep {substep})"
            );
            params.push(cpu.sim_params(&timing, 0, substep, rows as u32));
            substep += 1;
        }
        fdtd.steps(&gpu, &params);
    };

    let mut worst = (0.0f32, 0.0f32);
    for until in FDTD_CHECKPOINTS {
        run(&mut cpu, &mut fdtd, until);
        let (rp, re) = compare_fdtd(&gpu, &fdtd, &cpu, &format!("substep {until}"));
        worst = (worst.0.max(rp), worst.1.max(re));
    }

    // Scroll: CPU refills and rests the entering strips; the GPU clears them
    // (before the next substeps, on the current state buffer) and uploads
    // their material.
    let old = cpu.origin();
    let new = CellCoord(old.0 + SCROLL);
    cpu.scroll_to(new, &world);
    let rects = ClearRect::scroll_strips(old, new, N);
    assert_eq!(
        rects.len(),
        2,
        "a diagonal scroll enters a column and a row strip"
    );
    for r in &rects {
        fdtd.clear(&gpu, r);
    }
    upload_strips(&gpu, &fdtd.material, &rects, &world);
    let material: Vec<u32> = gpu.read(&fdtd.material);
    let expected: Vec<u32> = cpu.material().iter().map(|&c| pack_cell(c)).collect();
    assert_eq!(material, expected, "material after the strip upload");
    run(&mut cpu, &mut fdtd, total);
    let (rp, re) = compare_fdtd(
        &gpu,
        &fdtd,
        &cpu,
        &format!("scroll {SCROLL} + {FDTD_AFTER_SCROLL} substeps"),
    );
    worst = (worst.0.max(rp), worst.1.max(re));
    println!(
        "gpu_fdtd_matches_cpu: worst max |Δp| = {:.3e} · peak, max |Δenv| = {:.3e} · peak (tolerance {FDTD_TOLERANCE:e})",
        worst.0, worst.1
    );
}

// ---------------------------------------------------------------------------
// Phosphor
// ---------------------------------------------------------------------------

/// The phosphor kernel's buffers, display texture and pipelines.
struct GpuPhosphor {
    params: wgpu::Buffer,
    envelope: wgpu::Buffer,
    material: wgpu::Buffer,
    ghost: wgpu::Buffer,
    state: wgpu::Buffer,
    display: wgpu::Texture,
    clear: wgpu::Buffer,
    bind: wgpu::BindGroup,
    clear_bind: wgpu::BindGroup,
    update: wgpu::ComputePipeline,
    clear_rect: wgpu::ComputePipeline,
}

impl GpuPhosphor {
    fn new(gpu: &Gpu, n: u32) -> Self {
        let cells = u64::from(n) * u64::from(n);
        let params_size = std::mem::size_of::<PhosphorParams>() as u64;
        let params = gpu.zeroed("phosphor_params", params_size, UNIFORM);
        let envelope = gpu.zeroed("envelope", cells * 4, STORAGE_RW);
        let material = gpu.zeroed("material", cells * 4, STORAGE_RW);
        let ghost = gpu.zeroed("ghost", cells, STORAGE_RW);
        let state = gpu.zeroed(
            "phosphor_state",
            cells * std::mem::size_of::<PhosphorTexel>() as u64,
            STORAGE_RW,
        );
        let clear = gpu.zeroed(
            "clear_rect",
            std::mem::size_of::<ClearRect>() as u64,
            UNIFORM,
        );
        let display = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("phosphor display"),
            size: wgpu::Extent3d {
                width: n,
                height: n,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = display.create_view(&Default::default());
        let layout0 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("phosphor group 0"),
                entries: &[
                    layout_entry(0, uniform(false, params_size)),
                    layout_entry(1, storage(true)),
                    layout_entry(2, storage(true)),
                    layout_entry(3, storage(true)),
                    layout_entry(4, storage(false)),
                    layout_entry(
                        5,
                        wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: wgpu::TextureFormat::Rgba16Float,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                    ),
                ],
            });
        let layout1 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("phosphor group 1"),
                entries: &[layout_entry(
                    0,
                    uniform(false, std::mem::size_of::<ClearRect>() as u64),
                )],
            });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("phosphor group 0"),
            layout: &layout0,
            entries: &[
                entry(0, params.as_entire_binding()),
                entry(1, envelope.as_entire_binding()),
                entry(2, material.as_entire_binding()),
                entry(3, ghost.as_entire_binding()),
                entry(4, state.as_entire_binding()),
                entry(5, wgpu::BindingResource::TextureView(&view)),
            ],
        });
        let clear_bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("phosphor group 1"),
            layout: &layout1,
            entries: &[entry(0, clear.as_entire_binding())],
        });
        let module = gpu.shader("phosphor_display.wgsl");
        let update = gpu.pipeline(&module, "phosphor_update", &[&layout0]);
        let clear_rect = gpu.pipeline(&module, "clear_rect", &[&layout0, &layout1]);
        Self {
            params,
            envelope,
            material,
            ghost,
            state,
            display,
            clear,
            bind,
            clear_bind,
            update,
            clear_rect,
        }
    }

    /// Upload one frame's inputs and dispatch `phosphor_update` once.
    fn frame(&self, gpu: &Gpu, params: &PhosphorParams, input: PhosphorInput<'_>) {
        let n = params.grid_size;
        let packed: Vec<u32> = input.material.iter().map(|&c| pack_cell(c)).collect();
        gpu.queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(params));
        gpu.queue
            .write_buffer(&self.envelope, 0, bytemuck::cast_slice(input.envelope));
        gpu.queue
            .write_buffer(&self.material, 0, bytemuck::cast_slice(&packed));
        let ghost = input.ghost.expect("the test always passes ghost slices");
        let packed: Vec<u32> = ghost
            .above
            .iter()
            .zip(ghost.below)
            .map(|(&a, &b)| pack_ghost(a, b))
            .collect();
        gpu.queue
            .write_buffer(&self.ghost, 0, bytemuck::cast_slice(&packed));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.update);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.dispatch_workgroups(groups(n), groups(n), 1);
        }
        gpu.queue.submit([enc.finish()]);
    }

    fn clear(&self, gpu: &Gpu, rect: &ClearRect) {
        gpu.queue
            .write_buffer(&self.clear, 0, bytemuck::bytes_of(rect));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.clear_rect);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_bind_group(1, &self.clear_bind, &[]);
            pass.dispatch_workgroups(groups(rect.size.x), groups(rect.size.y), 1);
        }
        gpu.queue.submit([enc.finish()]);
    }

    /// The display texture as `[r, g, b, a]` `f32`s per texel, row `y` = storage row `y`.
    fn read_display(&self, gpu: &Gpu, n: u32) -> Vec<[f32; 4]> {
        let bytes_per_row = n * 8;
        assert_eq!(bytes_per_row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
        let staging = gpu.zeroed(
            "display readback",
            u64::from(bytes_per_row) * u64::from(n),
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.display,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(n),
                },
            },
            wgpu::Extent3d {
                width: n,
                height: n,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([enc.finish()]);
        let halves: Vec<[u16; 4]> = gpu.map_read(&staging);
        halves.iter().map(|h| h.map(f16_to_f32)).collect()
    }
}

/// Max differences of one phosphor checkpoint: `green`, `amber` and `peak`
/// relative to the CPU's peak strike brightness, `age` absolute (seconds).
#[derive(Debug, Default, Clone, Copy)]
struct PhosphorDiff {
    green: f32,
    amber: f32,
    peak: f32,
    age: f32,
    /// Texels that are not [`same_bits`] in some field.
    mismatched: usize,
    /// Texels that differ only by a subnormal flushed to zero.
    flushed: usize,
    /// Texels whose arming or lock (`arm_peak`, `ping`, `quiet_m`, `locked`)
    /// differ: these depend only on the envelope, never on rounding.
    first_arrival: usize,
}

impl PhosphorDiff {
    fn max(self, o: Self) -> Self {
        Self {
            green: self.green.max(o.green),
            amber: self.amber.max(o.amber),
            peak: self.peak.max(o.peak),
            age: self.age.max(o.age),
            mismatched: self.mismatched.max(o.mismatched),
            flushed: self.flushed.max(o.flushed),
            first_arrival: self.first_arrival.max(o.first_arrival),
        }
    }
}

/// A texel's float fields, in struct order.
fn floats(t: &PhosphorTexel) -> [f32; 6] {
    [t.green, t.amber, t.peak, t.age, t.arm_peak, t.quiet_m]
}

fn compare_phosphor(gpu: &[PhosphorTexel], cpu: &[PhosphorTexel], label: &str) -> PhosphorDiff {
    assert_eq!(gpu.len(), cpu.len());
    let channel = |v: &[PhosphorTexel], f: fn(&PhosphorTexel) -> f32| -> Vec<f32> {
        v.iter().map(f).collect()
    };
    let diff = |f: fn(&PhosphorTexel) -> f32| max_diff(&channel(gpu, f), &channel(cpu, f)).0;
    let peak_green = peak(&channel(cpu, |t| t.peak));
    let peak_amber = peak(&channel(cpu, |t| t.amber));
    let ints_equal = |g: &PhosphorTexel, c: &PhosphorTexel| {
        (g.ping, g.locked, g.body) == (c.ping, c.locked, c.body)
    };
    let same = |g: &PhosphorTexel, c: &PhosphorTexel| {
        ints_equal(g, c)
            && floats(g)
                .iter()
                .zip(floats(c))
                .all(|(a, b)| same_bits(*a, b))
    };
    let exact = |g: &PhosphorTexel, c: &PhosphorTexel| {
        ints_equal(g, c)
            && floats(g)
                .iter()
                .zip(floats(c))
                .all(|(a, b)| a.to_bits() == b.to_bits() || (*a == 0.0 && b == 0.0))
    };
    let mismatched = gpu.iter().zip(cpu).filter(|(g, c)| !same(g, c)).count();
    let flushed = gpu
        .iter()
        .zip(cpu)
        .filter(|(g, c)| same(g, c) && !exact(g, c))
        .count();
    let first_arrival = gpu
        .iter()
        .zip(cpu)
        .filter(|(g, c)| {
            !ints_equal(g, c)
                || !same_bits(g.arm_peak, c.arm_peak)
                || !same_bits(g.quiet_m, c.quiet_m)
        })
        .count();
    let d = PhosphorDiff {
        green: diff(|t| t.green) / peak_green,
        amber: diff(|t| t.amber) / peak_amber,
        peak: diff(|t| t.peak) / peak_green,
        age: diff(|t| t.age),
        mismatched,
        flushed,
        first_arrival,
    };
    let lit = cpu.iter().filter(|t| t.green > 0.0).count();
    let locked = cpu.iter().filter(|t| t.locked == 1).count();
    println!(
        "{label}: peak strike {peak_green:.4e}, amber {peak_amber:.4e}, {lit} texels lit, \
         {locked} locked; max |Δ| green {:.3e} · peak, amber {:.3e} · peak, peak {:.3e} · peak, \
         age {:.3e} s; {} texels differ ({} in the first-arrival state), {} more only below \
         the subnormal flush floor",
        d.green, d.amber, d.peak, d.age, d.mismatched, d.first_arrival, d.flushed
    );
    assert!(
        peak_green > 0.0 && peak_amber > 0.0,
        "{label}: the phosphor is dark"
    );
    d
}

/// World-anchored ghost slices for a window at `origin` (`N / 2` ghost
/// cells, toroidal order): blocks above, diagonal bands below, so the
/// contours run along x, along y and in staircases.
fn ghost_slices(origin: CellCoord) -> (GhostWindow, Vec<Cell>, Vec<Cell>) {
    let m = N / 2;
    let g0 = CellCoord::new(origin.0.x.div_euclid(2), origin.0.y.div_euclid(2));
    let mut above = vec![Cell::WATER; (m * m) as usize];
    let mut below = above.clone();
    for y in 0..m as i32 {
        for x in 0..m as i32 {
            let g = CellCoord::new(g0.0.x + x, g0.0.y + y);
            let (gx, gy) = (g.0.x, g.0.y);
            let i = g.toroidal_index(m);
            if gx.rem_euclid(23) < 9 && gy.rem_euclid(17) < 6 {
                above[i] = Cell::solid(pinger_core::MaterialId::Rock);
            }
            if (gx + 2 * gy).rem_euclid(31) < 8 {
                below[i] = Cell::solid(pinger_core::MaterialId::Metal);
            }
        }
    }
    (
        GhostWindow {
            origin: g0,
            size: m,
        },
        above,
        below,
    )
}

/// Runs the CPU solver frame by frame (`SUBSTEPS_PER_FRAME` substeps, the
/// envelope reset each frame) and feeds each frame's envelope and material
/// through `PhosphorGrid::update` and `phosphor_update`; scrolls both at
/// `PHOSPHOR_SCROLL_FRAME`. Returns the worst difference over the checkpoints.
fn phosphor_run(gpu: &Gpu, reveal: bool) -> PhosphorDiff {
    let label = if reveal { "reveal on" } else { "reveal off" };
    let timing = WaveTiming::default();
    let palette = MaterialPalette::default();
    let tuning = PhosphorTuning {
        echo_delayed_reveal: reveal,
        ..Default::default()
    };
    let world = test_cavern();
    let mut wave = WaveGrid::with_world(
        N,
        TestCavern::WINDOW_ORIGIN,
        &palette,
        FdtdParams::default(),
        &world,
    );
    let mut cpu = PhosphorGrid::for_wave(&wave);
    let listener = TestCavern::START.center();
    // Two Pulses from the start: the second re-arms every cell its front
    // passes while the first one's reverb is still about.
    let pings = [
        (
            1,
            PingSchedule::new(
                &PingTuning::default(),
                PingKind::Sweep,
                listener,
                Vec2::X,
                0,
            ),
        ),
        (
            2,
            PingSchedule::new(
                &PingTuning::default(),
                PingKind::Sweep,
                listener,
                Vec2::X,
                u64::from(SECOND_PING_FRAME * SUBSTEPS_PER_FRAME),
            ),
        ),
    ];
    let gpu_phos = GpuPhosphor::new(gpu, N);
    let frame_dt = SUBSTEPS_PER_FRAME as f32 * timing.substep_dt();
    let mut worst = PhosphorDiff::default();
    let mut final_state = None;
    let mut substep = 0u64;
    let (mut ghost_window, mut above, mut below) = ghost_slices(wave.origin());
    for frame in 0..PHOSPHOR_FRAMES {
        if frame == PHOSPHOR_SCROLL_FRAME {
            let old = wave.origin();
            let new = CellCoord(old.0 - SCROLL);
            wave.scroll_to(new, &world);
            cpu.scroll_to(new);
            for r in ClearRect::scroll_strips(old, new, N) {
                gpu_phos.clear(gpu, &r);
            }
            // The ghost slices follow the window (the shift is odd: the ghost
            // origin moves by half a ghost cell's worth of rounding).
            (ghost_window, above, below) = ghost_slices(new);
        }
        wave.begin_frame();
        for _ in 0..SUBSTEPS_PER_FRAME {
            let emitters: Vec<_> = pings
                .iter()
                .flat_map(|(_, p)| p.emitters_at(substep, &timing))
                .collect();
            wave.step(&timing, &emitters);
            substep += 1;
        }
        // Newest first, only pings already fired.
        let fronts: Vec<PingFront> = pings
            .iter()
            .rev()
            .filter(|(_, p)| p.start_substep() < substep)
            .map(|(id, p)| {
                PingFront::at(*id, p.origin(), p.centre_substep(&timing), substep, &timing)
            })
            .collect();
        let params = PhosphorParams::build(
            &tuning,
            &palette,
            &timing,
            &PhosphorFrame {
                dt: frame_dt,
                substeps: SUBSTEPS_PER_FRAME,
                listener_pos: listener,
                window_origin: wave.origin(),
                grid_size: N,
                pings: &fronts,
                ghost: Some(ghost_window),
            },
        );
        let input = PhosphorInput {
            envelope: wave.envelope(),
            material: wave.material(),
            ghost: Some(GhostInput {
                above: &above,
                below: &below,
            }),
        };
        cpu.update(input, &params);
        gpu_phos.frame(gpu, &params, input);
        if PHOSPHOR_CHECKPOINTS.contains(&frame) {
            let state: Vec<PhosphorTexel> = gpu.read(&gpu_phos.state);
            let d = compare_phosphor(&state, cpu.texels(), &format!("{label}, frame {frame}"));
            worst = worst.max(d);
            final_state = Some(state);
        }
    }

    // The display texture holds (green, amber, 0, 1) of the final state in
    // f16: within one f16 ULP of the CPU value (round-to-nearest gives half of
    // it; allow either rounding mode; absolute below the f16 normal range),
    // plus however far the GPU's f32 state already is from the CPU.
    let display = gpu_phos.read_display(gpu, N);
    let state = final_state.expect("the last frame is a checkpoint");
    const F16_MIN_NORMAL: f32 = 6.103_515_6e-5; // 2^-14
    let mut worst_f16 = [0.0f32; 2];
    for (i, ((d, s), t)) in display.iter().zip(&state).zip(cpu.texels()).enumerate() {
        let s = [s.green, s.amber];
        for (k, c) in [t.green, t.amber].into_iter().enumerate() {
            let err = (d[k] - c).abs();
            let tol = c.abs() * 2f32.powi(-10) + 2f32.powi(-24) + (s[k] - c).abs();
            assert!(
                err <= tol,
                "{label}: display texel {:?} channel {k}: {} vs CPU {c} (GPU state {})",
                wave.world_of(i).0,
                d[k],
                s[k]
            );
            if c.abs() >= F16_MIN_NORMAL {
                worst_f16[k] = worst_f16[k].max(err / c.abs());
            }
        }
        assert_eq!((d[2], d[3]), (0.0, 1.0), "{label}: display b, a");
    }
    println!(
        "{label}: display rgba16float vs CPU (f16 normal range): max relative error \
         green {:.3e}, amber {:.3e} (f16 half-ULP 4.9e-4)",
        worst_f16[0], worst_f16[1]
    );
    worst
}

/// `phosphor_update` / `clear_rect` (phosphor) against `PhosphorGrid` over
/// `PHOSPHOR_FRAMES` frames of a ping in the cavern, with a scroll, with
/// `echo_delayed_reveal` off (bit-exact) and on (within tolerance).
#[test]
#[ignore = "needs a GPU: PINGER_GPU_TESTS=1 scripts/check.sh"]
fn gpu_phosphor_matches_cpu() {
    let Some(gpu) = gpu("gpu_phosphor_matches_cpu") else {
        return;
    };
    // Off: integer arming and no fusable `a * b + c` on identical inputs, so
    // bit-exact, except that GPUs may flush subnormal results to zero (an
    // amber glow decayed below 1e-38).
    let off = phosphor_run(&gpu, false);
    assert_eq!(
        off.mismatched, 0,
        "reveal off must be bit-exact (up to flushed subnormals): {off:?}"
    );
    // On: `echo_delay` uses `sqrt` and `/` (not correctly rounded on GPUs),
    // so a waiting strike's negative `age` may differ by a few ULP; the
    // glow it shows then differs by as little. The first-arrival state does
    // not depend on it.
    let on = phosphor_run(&gpu, true);
    assert!(on.age <= 1e-5, "age differs by {} s", on.age);
    assert_eq!(on.first_arrival, 0, "reveal on: {on:?}");
    assert!(
        on.green <= FDTD_TOLERANCE && on.peak <= FDTD_TOLERANCE && on.amber <= FDTD_TOLERANCE,
        "reveal on: {on:?}"
    );
    println!("gpu_phosphor_matches_cpu: reveal off {off:?}; reveal on {on:?}");
}

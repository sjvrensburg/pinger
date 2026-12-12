//! The wave simulation in the game (P1-06): fixed-tick clock, pings, the
//! toroidal window, and the GPU backend's render-world dispatch.
//!
//! # Main world (every runtime mode)
//!
//! Each fixed tick, in `FixedUpdate`, chained in [`WaveSystems`] order:
//!
//! | Set | System | Does |
//! |---|---|---|
//! | `Commands` | `pings_from_commands` (not in a dive), `pings_from_sound`, `fire_pings` | [`PingRequest`]s → [`PingSchedule`](pinger_acoustics::waveform::PingSchedule)s in [`PendingEmissions`]: from `PilotAction::Ping` in [`CurrentCommands`](crate::command::CurrentCommands) at the [`WaveFocus`] outside a dive, from the in-slice ping [`SoundEmitted`](crate::emission::SoundEmitted)s (the vessel's) in one ([`PingRequest`] has the table) |
//! | `Window` | `follow_focus` | [`WaveWindow`] follows the focus; records the strips that entered ([`ClearRect::scroll_strips`]) |
//! | (after `Window`) | `trench::stream_slices` (only while diving) | samples the trench into [`StreamedMaterial`] (P2-09, [`crate::trench`]) |
//! | `Clock` | `advance_clock` | [`WaveClock`]: N substeps for this tick from `Res<Tuned<WaveTiming>>`, read every tick |
//! | `Emit` | `emit_tick`, then `listeners::collect_listeners` | builds this tick's [`WaveTickInput`] into [`WaveTick`]; retires finished pings; resolves the [`WaveListener`]s' sampling sites ([`listeners`], P3-02) |
//! | `Backend` | GPU: `queue_gpu_tick`; CPU: `run_cpu_tick` ([`cpu`]), then `listeners::publish_cpu_hearing`; only the one [`WaveBackend`] names | consume [`WaveTick`]; the CPU writes [`WaveHearing`] |
//!
//! [`WaveTickInput`] is the **backend seam**: everything a backend needs for
//! one tick (window origin and entered strips, N, the `[substep][emitter]`
//! samples, the timing in force, the simulated seconds, the listener). The
//! backend is picked per runtime mode ([`backend`]); the CPU backend ([`cpu`])
//! applies it to a `WaveGrid` and writes the backend-agnostic outputs
//! [`PhosphorField`] and [`ListenerSamples`] synchronously.
//!
//! Wave-field listener sampling ([`listeners`], P3-02) gives every
//! [`WaveListener`] a [`WaveHearing`] (peak envelope, its substep, the
//! gradient there) on both backends: synchronously on the CPU, two frames
//! late through a `Readback` on the GPU. It is **diagnostic only** (open
//! question Q30): overlays, presentation and ledger calibration, never
//! gameplay or the checksum.
//!
//! The clock, window, world generation, pending pings and the record of recent
//! pings (which arms the phosphor, P1-16) are hashed into the
//! determinism checksum ([`DeterminismSystems::Contribute`]), and so is the
//! CPU backend's field (so checksums differ between backends).
//!
//! # GPU backend (`windowed`, `headless-gpu`)
//!
//! `queue_gpu_tick` turns each [`WaveTick`] into a [`frame::GpuTick`] (SimParams
//! per substep, palette, `PhosphorParams`) and queues it in [`WaveGpuQueue`];
//! the render world drains the queue at extraction and runs it (see
//! [`render`]). The phosphor display texture is [`WavePhosphorImage`], an
//! `rgba16float` `Image` in toroidal storage order (`r` = green persistence,
//! `g` = amber) for the CRT composite (P1-07).

pub mod backend;
pub mod clock;
pub mod cpu;
pub mod diagnostics;
pub mod emission;
pub mod frame;
pub mod listeners;
pub mod render;
pub mod window;

use bevy::prelude::*;
use pinger_acoustics::fdtd::FdtdParams;
use pinger_acoustics::gpu::{ClearRect, GpuEmitter, SimParams, solid_density_min};
use pinger_acoustics::listener::GpuListener;
use pinger_acoustics::phosphor::{PhosphorFrame, PhosphorParams, PhosphorTuning, PingFront};
use pinger_acoustics::timing::{WaveTiming, damping_per_substep};
use pinger_core::{CellCoord, MaterialPalette};

pub use backend::{GPU_READBACK_LAG_TICKS, ListenerSamples, PhosphorField, WaveBackend};
pub use clock::{ClockStep, WaveClock};
pub use cpu::{CpuWave, CpuWaveSettings};
pub use emission::{
    IN_SLICE_TOLERANCE_M, MAX_EMITTERS_PER_SUBSTEP, PendingEmissions, PingRequest, RecentPings,
    acoustic_kind, aimed_heading, in_slice, ping_id,
};
pub use frame::{GpuTick, PackedFrame, WaveOp};
pub use listeners::{
    CpuListenerBank, LISTENER_SLICE_TOLERANCE_M, ListenerEnvelope, MAX_WAVE_LISTENERS, WaveHearing,
    WaveListener, WaveListenerBank,
};
pub use window::{CellFn, StreamedMaterial, WaveFocus, WaveWindow, WaveWorldSource};

use crate::determinism::{DeterminismSystems, StateHash};
use crate::runtime::RuntimeMode;
use crate::sim::SimTick;
use crate::tuning::Tuned;

/// Side of the wave window in cells (ADR 0003).
pub const WAVE_GRID_SIZE: u32 = 512;

/// Fixed (non-tunable) wave settings. The solver tunables are
/// `Tuned<FdtdParams>` (`assets/tuning/fdtd.ron`) and `Tuned<WaveTiming>` (`wave.ron`).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveSimSettings {
    /// Window side `n` in cells; every per-cell buffer is `n * n`. The GPU
    /// buffers and the display texture are sized from it when the app is
    /// built, so change it before then (tests use small windows).
    pub grid_size: u32,
}

impl Default for WaveSimSettings {
    fn default() -> Self {
        Self {
            grid_size: WAVE_GRID_SIZE,
        }
    }
}

/// Everything a wave backend needs for one fixed tick (the backend seam).
///
/// Built in [`WaveSystems::Emit`] from the clock, the window, the pending pings
/// and the timing in force; identical for the CPU and the GPU backend.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WaveTickInput {
    /// The fixed tick ([`SimTick`]).
    pub tick: u64,
    /// Window side `n`.
    pub grid_size: u32,
    /// Window origin after this tick's move.
    pub window_origin: CellCoord,
    /// World-cell rectangles that entered the window this tick: clear their
    /// field and phosphor and refill their material from [`WaveWorldSource`]
    /// (or from [`Self::streamed`]) before stepping. The whole window on the
    /// first tick and after the world changes.
    pub entered: Vec<ClearRect>,
    /// Material streamed by the trench (P2-09), replacing [`WaveWorldSource`]
    /// for this tick: the entered strips are refilled from it, and when it is
    /// `resampled` the whole window's material is replaced in place after
    /// them, keeping the field. `None` outside a dive.
    pub streamed: Option<StreamedMaterial>,
    /// Absolute index of this tick's first substep.
    pub first_substep: u64,
    /// Substeps to run (`N`, `0..=MAX_SUBSTEPS_PER_FRAME`; 0 while paused).
    pub substeps: u32,
    /// The timing in force this tick (never cache anything derived from it).
    pub timing: WaveTiming,
    /// Simulated seconds this tick, for the phosphor ages (0 while paused).
    pub sim_dt: f32,
    /// Emitters per substep row.
    pub emitter_width: u32,
    /// `substeps × emitter_width` samples, `[substep][emitter]`.
    pub emitters: Vec<GpuEmitter>,
    /// Where echoes are heard (the focus, or the window centre), world metres.
    pub listener_pos: Vec2,
    /// The newest pings' fronts at the end of this tick's substeps, newest
    /// first ([`RecentPings::fronts`]): they arm the phosphor (P1-16).
    pub pings: Vec<PingFront>,
    /// The [`WaveListener`]s' sampling sites this tick, sorted by id, at most
    /// 64 ([`listeners`]; diagnostic only, Q30). Empty without listeners.
    pub listeners: Vec<GpuListener>,
}

impl WaveTickInput {
    /// The emitter samples of substep `i` (`0..substeps`).
    pub fn row(&self, i: u32) -> &[GpuEmitter] {
        let w = self.emitter_width as usize;
        let i = i as usize;
        &self.emitters[i * w..(i + 1) * w]
    }

    /// This tick's phosphor parameters with the tunables in force: the one
    /// `PhosphorParams` the CPU backend, the GPU kernel and every reference
    /// run use.
    pub fn phosphor_params(
        &self,
        tuning: &PhosphorTuning,
        palette: &MaterialPalette,
    ) -> PhosphorParams {
        PhosphorParams::build(
            tuning,
            palette,
            &self.timing,
            &PhosphorFrame {
                dt: self.sim_dt,
                substeps: self.substeps,
                listener_pos: self.listener_pos,
                window_origin: self.window_origin,
                grid_size: self.grid_size,
                pings: &self.pings,
                ghost: self
                    .streamed
                    .as_ref()
                    .and_then(StreamedMaterial::ghost_window),
            },
        )
    }

    /// The `SimParams` uniform of substep `i`, consistent with
    /// `WaveGrid::sim_params` for a grid at this origin.
    pub fn sim_params(&self, fdtd: &FdtdParams, i: u32) -> SimParams {
        SimParams {
            window_origin: self.window_origin.0,
            grid_size: self.grid_size,
            courant_sq: self.timing.courant_sq(),
            sponge_width: fdtd.sponge_width,
            sponge_max: damping_per_substep(fdtd.sponge_max, self.timing.courant),
            solid_density_min: u32::from(solid_density_min()),
            emitter_count: self.emitter_width,
            // Integer frame counter for shader hashes; wraps after ~2 years at 60 Hz.
            frame: self.tick as u32,
            substep: i,
            _pad: [0; 2],
        }
    }
}

/// This tick's [`WaveTickInput`] (valid from [`WaveSystems::Emit`] on; tick 0
/// and empty before the first fixed tick).
#[derive(Resource, Debug, Clone, PartialEq, Default, Deref)]
pub struct WaveTick(pub WaveTickInput);

/// GPU ticks waiting for the render world, drained at every extraction.
#[derive(Resource, Debug, Default)]
pub struct WaveGpuQueue {
    /// Ticks since the last extraction, in order.
    pub ticks: Vec<GpuTick>,
}

/// The phosphor display texture (`rgba16float`, `n × n`, toroidal storage
/// order: texel `(x, y)` is storage cell `(x, y)`, `y` growing north; `r` =
/// green persistence, `g` = amber). Only in render modes.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Deref)]
pub struct WavePhosphorImage(pub Handle<Image>);

/// Per-tick wave systems in `FixedUpdate`, chained in this order.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum WaveSystems {
    /// Commands and sounds → pings.
    Commands,
    /// The window follows the focus.
    Window,
    /// The clock advances.
    Clock,
    /// This tick's [`WaveTickInput`] is built.
    Emit,
    /// Backends consume [`WaveTick`].
    Backend,
}

/// The wave simulation. Part of [`PingerCorePlugin`](crate::PingerCorePlugin);
/// adds the GPU backend only when the runtime renders.
pub struct WavePlugin;

impl Plugin for WavePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WaveSimSettings>()
            .init_resource::<WaveClock>()
            .init_resource::<PendingEmissions>()
            .init_resource::<WaveWindow>()
            .init_resource::<WaveWorldSource>()
            .init_resource::<WaveTick>()
            .init_resource::<PhosphorField>()
            .init_resource::<ListenerSamples>()
            .init_resource::<CpuWave>()
            .init_resource::<CpuWaveSettings>()
            .init_resource::<CpuListenerBank>()
            .add_message::<PingRequest>()
            .add_message::<crate::emission::SoundEmitted>()
            .configure_sets(
                FixedUpdate,
                (
                    WaveSystems::Commands,
                    WaveSystems::Window,
                    WaveSystems::Clock,
                    WaveSystems::Emit,
                    WaveSystems::Backend,
                )
                    .chain(),
            )
            .add_systems(
                FixedUpdate,
                (
                    (
                        emission::pings_from_commands.run_if(emission::pings_from_commands_enabled),
                        emission::pings_from_sound,
                        emission::fire_pings,
                    )
                        .chain()
                        .in_set(WaveSystems::Commands),
                    window::follow_focus.in_set(WaveSystems::Window),
                    clock::advance_clock.in_set(WaveSystems::Clock),
                    (emit_tick, listeners::collect_listeners)
                        .chain()
                        .in_set(WaveSystems::Emit),
                    (cpu::run_cpu_tick, listeners::publish_cpu_hearing)
                        .chain()
                        .in_set(WaveSystems::Backend)
                        .run_if(cpu::cpu_backend),
                ),
            )
            .add_systems(
                FixedLast,
                (hash_wave, cpu::hash_cpu_wave.run_if(cpu::cpu_backend))
                    .in_set(DeterminismSystems::Contribute),
            );

        let mode = app.world().get_resource::<RuntimeMode>().copied();
        if !app.world().contains_resource::<WaveBackend>() {
            // `build_app` inserts the resolved backend; plugins built alone
            // (tests) get the mode's default.
            let backend = WaveBackend::default_for(mode.unwrap_or(RuntimeMode::HeadlessCpu));
            app.insert_resource(backend);
        }
        let renders = mode.is_some_and(|m| m.renders());
        // A rendering mode without a renderer (tests that build the core
        // plugin alone) runs the main-world half only.
        if renders && app.get_sub_app(bevy::render::RenderApp).is_some() {
            app.add_plugins(render::WaveRenderPlugin);
        }
    }
}

/// `FixedUpdate`: assemble this tick's [`WaveTickInput`], then retire pings
/// that have emitted their last sample.
fn emit_tick(
    tick: Res<SimTick>,
    settings: Res<WaveSimSettings>,
    timing: Res<Tuned<WaveTiming>>,
    clock: Res<WaveClock>,
    window: Res<WaveWindow>,
    streamed: Option<Res<StreamedMaterial>>,
    focus: Query<&WaveFocus>,
    mut pending: ResMut<PendingEmissions>,
    mut out: ResMut<WaveTick>,
) {
    let step = clock.last;
    let n = settings.grid_size;
    let input = WaveTickInput {
        tick: tick.0,
        grid_size: n,
        window_origin: window.origin,
        entered: window.entered.clone(),
        streamed: streamed.map(|s| s.clone()),
        first_substep: step.first_substep,
        substeps: step.substeps,
        timing: **timing,
        sim_dt: step.sim_dt,
        emitter_width: pending.width() as u32,
        emitters: pending.rows(step.first_substep, step.substeps, &timing),
        listener_pos: focus.single().map_or_else(|_| window.centre(n), |f| f.pos),
        pings: pending
            .recent
            .fronts(step.first_substep + u64::from(step.substeps), &timing),
        // Filled in by `listeners::collect_listeners`, next in the set.
        listeners: Vec::new(),
    };
    pending.retire(clock.substep, &timing);
    out.0 = input;
}

/// Checksum contribution: clock, window, world generation, pending pings and
/// the ping record.
fn hash_wave(
    clock: Res<WaveClock>,
    window: Res<WaveWindow>,
    source: Res<WaveWorldSource>,
    pending: Res<PendingEmissions>,
    mut hash: ResMut<StateHash>,
) {
    hash.add("wave", |h| {
        clock.hash_into(h);
        window.hash_into(h);
        h.write_u64(source.generation());
        pending.hash_into(h);
    });
}

/// Run condition: the GPU backend is selected.
pub(crate) fn gpu_backend(backend: Option<Res<WaveBackend>>) -> bool {
    backend.is_some_and(|b| *b == WaveBackend::Gpu)
}

/// `FixedUpdate` ([`WaveSystems::Backend`], render modes, GPU backend): queue this tick for the GPU.
pub(crate) fn queue_gpu_tick(
    tick: Res<WaveTick>,
    fdtd: Res<Tuned<FdtdParams>>,
    materials: Res<Tuned<MaterialPalette>>,
    phosphor: Res<Tuned<PhosphorTuning>>,
    mut queue: ResMut<WaveGpuQueue>,
) {
    queue
        .ticks
        .push(GpuTick::build(&tick, &fdtd, &materials, &phosphor));
}

//! The wave backend seam (P1-12, ADR 0008 decision 3): which backend runs the
//! wave field, and the backend-agnostic outputs every consumer reads.
//!
//! | Mode | Default | `--wave-backend` |
//! |---|---|---|
//! | `headless-cpu` | [`WaveBackend::Cpu`] | `cpu` only (`gpu` is an error: there is no GPU) |
//! | `headless-gpu` | [`WaveBackend::Gpu`] | `cpu` or `gpu` |
//! | `windowed` | [`WaveBackend::Gpu`] | `cpu` or `gpu` |
//!
//! Exactly one backend consumes each [`WaveTick`](super::WaveTick): the GPU's
//! `queue_gpu_tick` and the CPU's `run_cpu_tick` both run in
//! [`WaveSystems::Backend`](super::WaveSystems::Backend), each only while
//! [`WaveBackend`] names it.
//!
//! # Outputs
//!
//! * [`PhosphorField`]: the phosphor persistence (green, amber) of the wave
//!   window, toroidal storage order, plus its origin and side. The CPU backend
//!   updates it every tick, synchronously. On the GPU backend it stays empty
//!   for now: the persistence lives in [`WavePhosphorImage`](super::WavePhosphorImage)
//!   and is read back for observations by P1-14 (screenshots).
//! * [`ListenerSamples`]: the pressure at the listener cell after each
//!   substep of a tick. The CPU backend writes them in the same tick
//!   (synchronously), or [`GPU_READBACK_LAG_TICKS`] later with
//!   [`CpuWaveSettings::emulate_gpu_lag`](super::cpu::CpuWaveSettings::emulate_gpu_lag).
//!   The GPU backend does not read samples back yet (phase 3, with the
//!   hydrophone); until then it leaves the resource empty.
//!
//! # Determinism
//!
//! The CPU backend hashes its field and phosphor state into every checkpoint;
//! the GPU state is not hashed (it is only reproducible within a tolerance). So
//! **checksums differ between backends** for the same seed and commands, and a
//! replay must run on the backend it was recorded with ([`run_label`]).

use bevy::prelude::*;
use pinger_acoustics::phosphor::{PhosphorGrid, PhosphorTexel};
use pinger_agent_protocol::Backend;
use pinger_core::CellCoord;

use crate::runtime::RuntimeMode;

/// Fixed ticks between the tick whose substeps the GPU runs and the first tick
/// whose `FixedUpdate` can read their result back (ADR 0008 R2: the GPU
/// readback lag is a fixed, documented number of ticks).
///
/// Tick `T` is queued in `FixedUpdate` of update `T` and extracted at its end;
/// the render world runs it and copies the result into a readback buffer in
/// the frame of update `T`, which pipelined rendering overlaps with update
/// `T + 1`; the buffer is mapped after that frame is submitted, and Bevy hands
/// the bytes to the main world at the next extraction (end of update `T + 2`),
/// so `FixedUpdate` of tick `T + 3` is the first to see them. Measured with
/// the display texture in `headless-gpu` (`gpu_readback_lag_is_the_documented_constant`).
///
/// The GPU backend reads no listener samples back yet (phase 3); the CPU
/// backend can emulate this lag for parity runs.
pub const GPU_READBACK_LAG_TICKS: u64 = 3;

/// Which backend runs the wave field (ADR 0008 decision 3). Chosen once, when
/// the app is built ([`WaveBackend::resolve`]).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WaveBackend {
    /// `pinger_acoustics` reference solver in the main world: bit-exact,
    /// synchronous outputs, no GPU.
    Cpu,
    /// The WGSL kernels in the render world.
    Gpu,
}

/// `--wave-backend gpu` in `headless-cpu`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("--wave-backend gpu needs a GPU; headless-cpu has none (use --headless gpu)")]
pub struct NoGpuInHeadlessCpu;

impl WaveBackend {
    /// The backend `mode` runs by default.
    pub fn default_for(mode: RuntimeMode) -> Self {
        // WebGL2 has no compute shaders (Q329): the CPU simulates there.
        if mode.renders() && !cfg!(feature = "webgl2") {
            Self::Gpu
        } else {
            Self::Cpu
        }
    }

    /// The backend for `mode` with an optional override (`--wave-backend`).
    pub fn resolve(mode: RuntimeMode, wanted: Option<Self>) -> Result<Self, NoGpuInHeadlessCpu> {
        match wanted {
            Some(Self::Gpu) if !mode.renders() => Err(NoGpuInHeadlessCpu),
            Some(b) => Ok(b),
            None => Ok(Self::default_for(mode)),
        }
    }

    /// `cpu` or `gpu`, as on the command line.
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }

    /// Parse a [`WaveBackend::label`].
    pub fn from_label(s: &str) -> Option<Self> {
        match s {
            "cpu" => Some(Self::Cpu),
            "gpu" => Some(Self::Gpu),
            _ => None,
        }
    }
}

impl From<WaveBackend> for Backend {
    fn from(b: WaveBackend) -> Self {
        match b {
            WaveBackend::Cpu => Backend::Cpu,
            WaveBackend::Gpu => Backend::Gpu,
        }
    }
}

/// The `backend` written into `.pingrec` headers: the mode label
/// (`headless-cpu`, …) when the mode runs its default wave backend, otherwise
/// `<mode>+<cpu|gpu>-wave` (for example `headless-gpu+cpu-wave`), because the
/// checksums depend on the wave backend.
pub fn run_label(mode: RuntimeMode, backend: WaveBackend) -> String {
    if backend == WaveBackend::default_for(mode) {
        mode.label().to_string()
    } else {
        format!("{}+{}-wave", mode.label(), backend.label())
    }
}

/// The wave backend a [`run_label`] names, if it names one explicitly.
pub fn wave_backend_of_label(label: &str) -> Option<WaveBackend> {
    let (_, wave) = label.split_once('+')?;
    WaveBackend::from_label(wave.strip_suffix("-wave")?)
}

/// The current phosphor persistence of the wave window, backend-agnostic
/// (P1-13 downsamples it into the scope observation).
///
/// Storage is toroidal like every wave buffer (`CellCoord::toroidal_index(n)`,
/// ADR 0003): use [`PhosphorField::green_at`] / [`PhosphorField::amber_at`]
/// with world cells, or walk [`PhosphorField::texels`] with
/// [`PhosphorField::storage_index`].
#[derive(Resource, Debug, Clone, Default)]
pub struct PhosphorField {
    /// The tick whose phosphor update this is (0 before the first one).
    pub(crate) tick: u64,
    pub(crate) grid: Option<PhosphorGrid>,
}

impl PhosphorField {
    /// Whether the field has data (the CPU backend has run at least one tick).
    pub fn is_available(&self) -> bool {
        self.grid.is_some()
    }

    /// The fixed tick this persistence was computed in (0 before any).
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// The underlying grid, if any.
    pub fn grid(&self) -> Option<&PhosphorGrid> {
        self.grid.as_ref()
    }

    /// Window side `n` in cells (0 before any data).
    pub fn n(&self) -> u32 {
        self.grid.as_ref().map_or(0, PhosphorGrid::n)
    }

    /// World cell of the window's logical `(0, 0)` corner.
    pub fn origin(&self) -> CellCoord {
        self.grid
            .as_ref()
            .map_or(CellCoord::new(0, 0), PhosphorGrid::origin)
    }

    /// Every texel (`green`, `amber`, and the lifetime and first-arrival state),
    /// toroidal storage order; empty before any data.
    pub fn texels(&self) -> &[PhosphorTexel] {
        self.grid.as_ref().map_or(&[], PhosphorGrid::texels)
    }

    /// Storage index of world cell `at`, if it is inside the window.
    pub fn storage_index(&self, at: CellCoord) -> Option<usize> {
        let g = self.grid.as_ref()?;
        let d = at.0 - g.origin().0;
        let n = g.n() as i32;
        ((0..n).contains(&d.x) && (0..n).contains(&d.y)).then(|| at.toroidal_index(g.n()))
    }

    /// Green (primary) persistence at world cell `at` (0 outside the window).
    pub fn green_at(&self, at: CellCoord) -> f32 {
        self.grid.as_ref().map_or(0.0, |g| g.green_at(at))
    }

    /// Amber (ghost) persistence at world cell `at` (0 outside the window).
    pub fn amber_at(&self, at: CellCoord) -> f32 {
        self.grid.as_ref().map_or(0.0, |g| g.amber_at(at))
    }
}

/// Pressure at the listener cell, one sample per substep of one tick
/// (backend-agnostic; the hydrophone and creatures hear it in phase 3).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct ListenerSamples {
    /// The tick these substeps were simulated in: the current tick on the CPU
    /// backend, [`GPU_READBACK_LAG_TICKS`] earlier with the lag emulated.
    /// `None` until the first block arrives.
    pub tick: Option<u64>,
    /// Absolute index of the first substep.
    pub first_substep: u64,
    /// The cell sampled (the cell under the tick's listener position).
    pub cell: CellCoord,
    /// `p` at [`ListenerSamples::cell`] after each substep, in order (one per
    /// substep, so empty for a paused tick).
    pub pressure: Vec<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_mode() {
        use RuntimeMode::*;
        assert_eq!(WaveBackend::default_for(HeadlessCpu), WaveBackend::Cpu);
        assert_eq!(WaveBackend::default_for(HeadlessGpu), WaveBackend::Gpu);
        assert_eq!(WaveBackend::default_for(Windowed), WaveBackend::Gpu);
        for mode in [HeadlessCpu, HeadlessGpu, Windowed] {
            assert_eq!(
                WaveBackend::resolve(mode, None),
                Ok(WaveBackend::default_for(mode))
            );
            assert_eq!(
                WaveBackend::resolve(mode, Some(WaveBackend::Cpu)),
                Ok(WaveBackend::Cpu)
            );
        }
        assert_eq!(
            WaveBackend::resolve(HeadlessGpu, Some(WaveBackend::Gpu)),
            Ok(WaveBackend::Gpu)
        );
        assert_eq!(
            WaveBackend::resolve(HeadlessCpu, Some(WaveBackend::Gpu)),
            Err(NoGpuInHeadlessCpu)
        );
    }

    #[test]
    fn labels_round_trip() {
        for b in [WaveBackend::Cpu, WaveBackend::Gpu] {
            assert_eq!(WaveBackend::from_label(b.label()), Some(b));
        }
        assert_eq!(WaveBackend::from_label("tpu"), None);
        assert_eq!(
            run_label(RuntimeMode::HeadlessCpu, WaveBackend::Cpu),
            "headless-cpu"
        );
        assert_eq!(
            run_label(RuntimeMode::HeadlessGpu, WaveBackend::Gpu),
            "headless-gpu"
        );
        let l = run_label(RuntimeMode::HeadlessGpu, WaveBackend::Cpu);
        assert_eq!(l, "headless-gpu+cpu-wave");
        assert_eq!(wave_backend_of_label(&l), Some(WaveBackend::Cpu));
        assert_eq!(wave_backend_of_label("headless-gpu"), None);
        assert_eq!(Backend::from(WaveBackend::Gpu), Backend::Gpu);
    }
}

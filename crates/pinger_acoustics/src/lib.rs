//! Acoustics for PINGER, engine-free.
//!
//! This crate is the **reference implementation** of everything the GPU does
//! with sound, plus the analytic models the GPU cannot do:
//!
//! * [`timing`]: game-time sound speed and how many FDTD substeps run per frame
//!   (ADR 0004).
//! * [`gpu`]: `#[repr(C)]` layouts shared with the WGSL kernels (`SimParams`,
//!   `GpuEmitter`, the palette upload, `ClearRect`) and the packed cell format.
//! * [`fdtd`]: CPU 2D FDTD solver on a toroidal window. It must
//!   match `assets/shaders/fdtd_wave_step.wgsl` step for step; the GPU parity
//!   test (P1-09) compares them. The procedural generator also uses it for the
//!   headless readability check (P4-07). Feature `rayon` (default) adds
//!   `WaveGrid::step_par`.
//! * [`fixtures`]: hand-built worlds for solver tests and benchmarks.
//! * [`waveform`]: band-limited ping sources (Ricker wavelets, Tick/Sweep/Pulse,
//!   the end-fire Sweep array) and `PingSchedule`, which turns a ping into
//!   per-substep `GpuEmitter` samples.
//! * [`phosphor`]: envelope → phosphor persistence (green, amber) for the CRT
//!   display, with per-second, per-material decay. `phosphor_display.wgsl`
//!   (P1-05) ports it; the software scope raster (P1-13) runs it.
//! * `ledger` *(P3-01)*: analytic source-level / transmission-loss model for
//!   hearing across slices, thermoclines and outside the simulation window (ADR 0006).
//!
//! `tests/wgsl_validate.rs` parses and validates every shader in `assets/shaders`
//! with naga, so shader syntax and type errors fail `cargo test` without a GPU.
//! `tests/wgsl_layout.rs` checks the shaders' struct layouts, bindings and entry
//! points against the Rust twins.

pub mod fdtd;
pub mod fixtures;
pub mod gpu;
pub mod phosphor;
pub mod timing;
pub mod waveform;

//! Shared helpers for the wave integration tests.
#![allow(dead_code)]

use pinger::wave::WaveTickInput;
use pinger_acoustics::fdtd::{FdtdParams, WaveGrid};
use pinger_acoustics::phosphor::{PhosphorGrid, PhosphorParams, PhosphorTuning};
use pinger_core::{Cell, CellCoord, MaterialPalette};

/// The CPU reference applied to the same tick inputs, written out step by step
/// from the solver's and the phosphor's public API: what the GPU frame does
/// (P1-06, proven against the kernels in `gpu_wave_rings_match_cpu_and_pause_freezes`)
/// and what the in-game CPU backend (P1-12) must reproduce bit for bit.
pub struct CpuReference {
    pub grid: WaveGrid,
    pub phosphor: PhosphorGrid,
}

impl CpuReference {
    /// Apply one tick; returns `p` at the listener cell after each substep.
    pub fn apply(
        this: &mut Option<Self>,
        t: &WaveTickInput,
        fdtd: FdtdParams,
        palette: &MaterialPalette,
        tuning: &PhosphorTuning,
        world: &impl Fn(CellCoord) -> Cell,
    ) -> Vec<f32> {
        let r = this.get_or_insert_with(|| {
            let grid = WaveGrid::with_world(t.grid_size, t.window_origin, palette, fdtd, world);
            let phosphor = PhosphorGrid::for_wave(&grid);
            Self { grid, phosphor }
        });
        r.grid.scroll_to(t.window_origin, world);
        r.phosphor.scroll_to(t.window_origin);
        r.grid.begin_frame();
        let listener = CellCoord::from_world(t.listener_pos);
        let mut samples = Vec::new();
        for i in 0..t.substeps {
            r.grid.step(&t.timing, t.row(i));
            samples.push(r.grid.pressure(listener));
        }
        let params = PhosphorParams::build(
            tuning,
            palette,
            &t.timing,
            t.sim_dt,
            t.listener_pos,
            t.window_origin,
            t.grid_size,
        );
        r.phosphor.update_from_wave(&r.grid, None, &params);
        samples
    }
}

/// `f32` bits of a slice, for bit-exact comparisons.
pub fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

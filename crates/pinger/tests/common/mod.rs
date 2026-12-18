//! Shared helpers for the wave integration tests.
#![allow(dead_code)]

use pinger::wave::WaveTickInput;
use pinger_acoustics::fdtd::{FdtdParams, WaveGrid};
use pinger_acoustics::phosphor::{PhosphorGrid, PhosphorTuning};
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
        // Streamed (trench, P2-09) ticks carry their window's material.
        let n = t.grid_size;
        let world = |c: CellCoord| match &t.streamed {
            Some(s) => s.cell(c, n),
            None => world(c),
        };
        let whole = t.entered.iter().any(|r| r.size.x == n && r.size.y == n);
        if this.is_some() && whole {
            // A new world (a dive starts or ends): rebuild, like the backends.
            *this = None;
        }
        let fresh = this.is_none();
        let r = this.get_or_insert_with(|| {
            let grid = WaveGrid::with_world(n, t.window_origin, palette, fdtd, &world);
            let phosphor = PhosphorGrid::for_wave(&grid);
            Self { grid, phosphor }
        });
        r.grid.scroll_to(t.window_origin, &world);
        r.phosphor.scroll_to(t.window_origin);
        if let Some(s) = &t.streamed
            && s.resampled
            && !fresh
        {
            // A depth resample: new material in place, the field kept.
            r.grid.set_material(&s.window);
        } else if let Some(s) = &t.streamed
            && !fresh
        {
            // Overlay patches (the Listener's body, P3-06a), the field kept.
            s.apply_patches(&mut r.grid);
        }
        r.grid.begin_frame();
        let listener = CellCoord::from_world(t.listener_pos);
        let mut samples = Vec::new();
        for i in 0..t.substeps {
            r.grid.step(&t.timing, t.row(i));
            samples.push(r.grid.pressure(listener));
        }
        let params = t.phosphor_params(tuning, palette);
        let ghost = t.streamed.as_ref().and_then(|s| s.ghost_input());
        r.phosphor.update_from_wave(&r.grid, ghost, &params);
        samples
    }
}

/// `f32` bits of a slice, for bit-exact comparisons.
pub fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

/// Give the sub's omni ping (the Tick) the long-range survey wavelet
/// ([`PingSpec::SURVEY`](pinger_acoustics::waveform::PingSpec::SURVEY), the
/// Pulse until Q258 dropped it), for tests of the wave and phosphor pipeline
/// that need an omni ping reaching past the Tick's 30 m. Scenario setup only:
/// the game has no such ping.
pub fn survey_omni(app: &mut bevy::prelude::App) {
    use pinger::tuning::Tuned;
    use pinger_acoustics::waveform::{PingSpec, PingTuning};
    app.world_mut().resource_mut::<Tuned<PingTuning>>().0.tick = PingSpec::SURVEY;
}

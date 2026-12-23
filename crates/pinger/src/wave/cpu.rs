//! The CPU wave backend (P1-12): the canonical `pinger_acoustics` solver run in
//! the main world, in `FixedUpdate`, while [`WaveBackend::Cpu`] is selected.
//!
//! Per fixed tick, in [`WaveSystems::Backend`], `run_cpu_tick` applies the
//! tick's [`WaveTickInput`] exactly like the GPU frame does ([`super::frame`]):
//!
//! 1. **Window.** The first tick, a new grid size, or an entered rectangle that
//!    covers the whole window (a new world, a teleport) rebuilds the field and
//!    the phosphor from [`WaveWorldSource`]. Otherwise `WaveGrid::scroll_to` and
//!    `PhosphorGrid::scroll_to` refill only the strips that entered (the same
//!    strips as `ClearRect::scroll_strips`). Changed `fdtd` / `materials`
//!    tunables are applied first (`set_params`, `set_palette`). While the
//!    trench streams the window ([`WaveTickInput::streamed`], P2-09), the
//!    material comes from that snapshot instead of the world source, and a
//!    depth resample replaces the whole window's material after the scroll
//!    with `WaveGrid::set_material`, keeping the field, and an overlay that
//!    moved (the Listener's body, P3-06a) rewrites its patched rectangles
//!    with `WaveGrid::set_cell` ([`StreamedMaterial::apply_patches`](super::StreamedMaterial::apply_patches)).
//! 2. **Substeps.** `begin_frame` (zero the envelope), then N ×
//!    `WaveGrid::step(timing, row(i))`, or `step_par` when more than one thread
//!    is configured (bit-identical). After every substep, `p` at the listener
//!    cell goes into [`ListenerSamples`] (synchronously, this tick), and the
//!    [`WaveListener`](super::WaveListener)s' peaks into [`CpuListenerBank`]
//!    (P3-02, diagnostic only, never hashed; see [`super::listeners`]).
//! 3. **Phosphor.** One `PhosphorGrid::update` (`update_par` when parallel,
//!    bit-identical) with [`WaveTickInput::phosphor_params`] (the tick's
//!    `sim_dt`, substeps and ping fronts) and, while diving, the tick's
//!    ghost slices for the amber ghost contours (P2-10), into [`PhosphorField`].
//!
//! # Quiescence
//!
//! While the field is quiet and nothing is emitted, `step` returns at once
//! (the solver's own skip). The envelope is then still zero, so
//! `begin_frame` is skipped too, and the phosphor update is skipped while
//! the phosphor is idle (`PhosphorGrid::is_idle`: nothing glows and no cell
//! could still lock): with a zero envelope it would change nothing a viewer
//! sees, and the only state it could change (arming by a passing front) is
//! recomputed from the ping record when updates resume (see the `phosphor`
//! module docs, "Skipping updates"). Since P1-16 every green glow reaches
//! exactly zero at the end of its lifetime, so the phosphor gets idle on its
//! own; a glow (and the amber) is still **flushed** to dark once the
//! brightest texel falls below [`CpuWaveSettings::phosphor_flush_below`]
//! (`PhosphorGrid::clear_glow`, which keeps the arming and the locks so the
//! reverb cannot relight a cell; the only departure from the reference; `0`
//! disables it). A quiet tick then costs a few comparisons.
//!
//! # Determinism
//!
//! At checkpoint ticks `hash_cpu_wave` hashes `p`, `p_prev` and every phosphor
//! texel by bit pattern in storage order (folded through a 4-lane word digest
//! so a 512² window costs well under a millisecond), plus the solver's
//! quiescence state and the delayed listener blocks. The GPU state is not
//! hashed, so checksums differ between backends.

use std::collections::VecDeque;
use std::sync::Arc;

use bevy::prelude::*;
use pinger_acoustics::fdtd::{FdtdParams, StepOutcome, WaveGrid};
use pinger_acoustics::listener::{ListenerBank, ListenerStep};
use pinger_acoustics::phosphor::{PhosphorGrid, PhosphorTexel, PhosphorTuning};
use pinger_core::{CellCoord, MaterialPalette, StableHasher};

use super::backend::{GPU_READBACK_LAG_TICKS, ListenerSamples, PhosphorField, WaveBackend};
use super::listeners::CpuListenerBank;
use super::window::{CellFn, WaveWorldSource};
use super::{WaveTick, WaveTickInput};
use crate::determinism::StateHash;
use crate::tuning::Tuned;

/// Default for [`CpuWaveSettings::phosphor_flush_below`]: far below one step
/// of an 8-bit display or observation (`1/255 ≈ 4e-3` of a unit glow).
pub const DEFAULT_PHOSPHOR_FLUSH_BELOW: f32 = 1.0e-4;

/// How the CPU backend runs. Set when the app is built (`--wave-threads`);
/// tests may change it before the first tick.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct CpuWaveSettings {
    /// Threads for the FDTD substeps and the phosphor update: `0` uses rayon's global pool (all
    /// cores; serial `step` if that pool has one thread), `1` the serial
    /// canonical `step`, `n > 1` a private pool of `n` threads with
    /// `step_par`. Every choice gives bit-identical results; batch runs that
    /// start one process per core want `1`.
    pub threads: usize,
    /// Deliver [`ListenerSamples`] [`GPU_READBACK_LAG_TICKS`] ticks late, as
    /// the GPU backend will, so CPU and GPU runs can be compared tick for tick.
    pub emulate_gpu_lag: bool,
    /// Once every phosphor texel is below this (and nothing new lit up), the
    /// glow is cleared to dark (arming and locks kept) so quiet ticks can
    /// skip its update sooner. `0` keeps the exact reference. See the
    /// [module docs](self).
    pub phosphor_flush_below: f32,
}

impl Default for CpuWaveSettings {
    fn default() -> Self {
        Self {
            threads: 0,
            emulate_gpu_lag: false,
            phosphor_flush_below: DEFAULT_PHOSPHOR_FLUSH_BELOW,
        }
    }
}

/// Counters of what the CPU backend did (diagnostics, perf tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CpuWaveStats {
    /// Ticks applied.
    pub ticks: u64,
    /// Substeps that ran the stencil.
    pub substeps_stepped: u64,
    /// Substeps the solver skipped (quiet field, no emitter).
    pub substeps_skipped: u64,
    /// Phosphor updates run.
    pub phosphor_updates: u64,
    /// Phosphor updates skipped (dark phosphor, zero envelope).
    pub phosphor_skipped: u64,
    /// Times the phosphor was flushed to dark.
    pub phosphor_flushes: u64,
    /// Whole-window rebuilds (first tick, new world, teleport).
    pub rebuilds: u64,
    /// In-place material resamples ([`StreamedMaterial::resampled`](super::StreamedMaterial)).
    pub resamples: u64,
    /// Cells whose material those resamples changed.
    pub resampled_cells: u64,
    /// Cells whose material an overlay patch changed
    /// ([`StreamedMaterial::patched`](super::StreamedMaterial), P3-06a).
    pub patched_cells: u64,
}

/// The CPU backend's state: the wave field and everything it needs between
/// ticks. The phosphor persistence lives in [`PhosphorField`].
#[derive(Resource, Default)]
pub struct CpuWave {
    grid: Option<WaveGrid>,
    /// The palette the grid's coefficients were built from.
    palette: Option<MaterialPalette>,
    /// The envelope is known to be all zero (no `begin_frame` needed).
    envelope_clean: bool,
    /// Listener blocks waiting out the emulated GPU lag, oldest first.
    lagged: VecDeque<ListenerSamples>,
    pool: Option<(usize, Arc<rayon::ThreadPool>)>,
    stats: CpuWaveStats,
}

impl std::fmt::Debug for CpuWave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CpuWave")
            .field("origin", &self.grid.as_ref().map(WaveGrid::origin))
            .field("envelope_clean", &self.envelope_clean)
            .field("lagged", &self.lagged.len())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

/// The tunables in force for one tick.
#[derive(Debug, Clone, Copy)]
pub struct CpuTunables<'a> {
    /// Solver tunables (`fdtd.ron`).
    pub fdtd: &'a FdtdParams,
    /// Material palette (`materials.ron`).
    pub palette: &'a MaterialPalette,
    /// Phosphor tunables (`phosphor.ron`).
    pub phosphor: &'a PhosphorTuning,
}

impl CpuWave {
    /// The wave field (after the first tick).
    pub fn grid(&self) -> Option<&WaveGrid> {
        self.grid.as_ref()
    }

    /// What the backend has done so far.
    pub fn stats(&self) -> CpuWaveStats {
        self.stats
    }

    /// Apply one tick: window, substeps, phosphor. Returns the listener
    /// samples to publish this tick (this tick's, or a lagged block, or an
    /// empty one while the emulated lag fills). `bank` is cleared and, when
    /// the tick has [`WaveTickInput::listeners`], records them after every
    /// substep (P3-02; diagnostic only, never hashed).
    pub fn apply(
        &mut self,
        field: &mut PhosphorField,
        t: &WaveTickInput,
        tunables: CpuTunables<'_>,
        world: &CellFn,
        settings: &CpuWaveSettings,
        bank: &mut ListenerBank,
    ) -> ListenerSamples {
        let n = t.grid_size;
        let streamed = t.streamed.as_ref();
        let world = |c: CellCoord| match streamed {
            Some(s) => s.cell(c, n),
            None => world(c),
        };
        self.stats.ticks += 1;

        // 1. Window.
        let whole = UVec2::splat(n);
        let rebuild = self.grid.as_ref().is_none_or(|g| g.n() != n)
            || field.grid.as_ref().is_none_or(|g| g.n() != n)
            || t.entered.iter().any(|r| r.size == whole);
        if rebuild {
            let grid =
                WaveGrid::with_world(n, t.window_origin, tunables.palette, *tunables.fdtd, &world);
            field.grid = Some(PhosphorGrid::for_wave(&grid));
            self.grid = Some(grid);
            self.palette = Some(tunables.palette.clone());
            self.envelope_clean = true;
            self.stats.rebuilds += 1;
        }
        let grid = self.grid.as_mut().expect("wave grid built above");
        let phosphor = field.grid.as_mut().expect("phosphor grid built above");
        if grid.params() != tunables.fdtd {
            grid.set_params(*tunables.fdtd);
        }
        if self.palette.as_ref() != Some(tunables.palette) {
            grid.set_palette(tunables.palette);
            self.palette = Some(tunables.palette.clone());
        }
        grid.scroll_to(t.window_origin, &world);
        phosphor.scroll_to(t.window_origin);
        if let Some(s) = streamed
            && s.resampled
            && !rebuild
        {
            // A depth resample: new material in place, the field kept.
            self.stats.resampled_cells += grid.set_material(&s.window) as u64;
            self.stats.resamples += 1;
        } else if let Some(s) = streamed
            && !s.patched.is_empty()
            && !rebuild
        {
            // An overlay moved (the Listener's body, P3-06a): its cells in
            // place, the field kept.
            self.stats.patched_cells += s.apply_patches(grid) as u64;
        }

        // 2. Substeps.
        if !self.envelope_clean {
            grid.begin_frame();
        }
        let pool = pool_for(&mut self.pool, settings.threads);
        let cell = CellCoord::from_world(t.listener_pos);
        let mut pressure = Vec::with_capacity(t.substeps as usize);
        let mut env_max = 0.0f32;
        bank.clear();
        let listeners = t
            .listeners
            .len()
            .min(pinger_acoustics::listener::MAX_LISTENERS) as u32;
        for i in 0..t.substeps {
            let row = t.row(i);
            let outcome = match &pool {
                Parallelism::Serial => grid.step(&t.timing, row),
                Parallelism::Global => grid.step_par(&t.timing, row),
                Parallelism::Pool(p) => p.install(|| grid.step_par(&t.timing, row)),
            };
            if outcome == StepOutcome::Stepped {
                env_max = env_max.max(grid.max_abs());
                self.stats.substeps_stepped += 1;
            } else {
                self.stats.substeps_skipped += 1;
            }
            pressure.push(grid.pressure(cell));
            if listeners > 0 {
                let step = ListenerStep::new(0, listeners, t.first_substep + u64::from(i), t.tick);
                let p = grid.p();
                bank.record(&step, &t.listeners, |k| p[k]);
            }
        }
        // Every stepped substep wrote `max(env, |p|) <= env_max` into the envelope.
        self.envelope_clean = env_max == 0.0;

        // 3. Phosphor.
        if phosphor.is_idle() && env_max == 0.0 {
            // Idle texels and a zero envelope: the update would change nothing.
            self.stats.phosphor_skipped += 1;
        } else {
            let params = t.phosphor_params(tunables.phosphor, tunables.palette);
            let ghost = streamed.and_then(|s| s.ghost_input());
            match &pool {
                Parallelism::Serial => phosphor.update_from_wave(grid, ghost, &params),
                Parallelism::Global => phosphor.update_from_wave_par(grid, ghost, &params),
                Parallelism::Pool(p) => {
                    p.install(|| phosphor.update_from_wave_par(grid, ghost, &params));
                }
            }
            self.stats.phosphor_updates += 1;
            if phosphor.peak() > 0.0 && phosphor.peak() < settings.phosphor_flush_below {
                phosphor.clear_glow();
                self.stats.phosphor_flushes += 1;
            }
        }
        field.tick = t.tick;

        let block = ListenerSamples {
            tick: Some(t.tick),
            first_substep: t.first_substep,
            cell,
            pressure,
        };
        if settings.emulate_gpu_lag {
            self.lagged.push_back(block);
            if self.lagged.len() as u64 > GPU_READBACK_LAG_TICKS {
                self.lagged.pop_front().unwrap_or_default()
            } else {
                ListenerSamples::default()
            }
        } else {
            self.lagged.clear();
            block
        }
    }

    /// Feed the backend's state into a determinism checksum.
    pub fn hash_into(&self, field: &PhosphorField, h: &mut StableHasher) {
        match &self.grid {
            None => {
                h.write_bool(false);
            }
            Some(g) => {
                h.write_bool(true)
                    .write_u64(u64::from(g.n()))
                    .write_i64(i64::from(g.origin().0.x))
                    .write_i64(i64::from(g.origin().0.y))
                    .write_f32(g.max_abs())
                    .write_f32(g.max_delta())
                    .write_u64(digest(bytemuck::cast_slice(g.p())))
                    .write_u64(digest(bytemuck::cast_slice(g.p_prev())));
            }
        }
        h.write_bool(self.envelope_clean);
        h.write_u64(field.tick);
        if let Some(p) = &field.grid {
            h.write_f32(p.peak())
                .write_u64(digest(bytemuck::cast_slice::<PhosphorTexel, u32>(
                    p.texels(),
                )));
        }
        h.write_u64(self.lagged.len() as u64);
        for b in &self.lagged {
            h.write_u64(b.tick.unwrap_or(u64::MAX))
                .write_u64(b.first_substep)
                .write_f32s(&b.pressure);
        }
    }
}

enum Parallelism {
    Serial,
    Global,
    Pool(Arc<rayon::ThreadPool>),
}

/// How to step with `threads` (see [`CpuWaveSettings::threads`]), building
/// (and keeping) a private pool when one is asked for.
fn pool_for(cache: &mut Option<(usize, Arc<rayon::ThreadPool>)>, threads: usize) -> Parallelism {
    match threads {
        0 if rayon::current_num_threads() > 1 => Parallelism::Global,
        0 | 1 => Parallelism::Serial,
        n => {
            if let Some((m, pool)) = cache
                && *m == n
            {
                return Parallelism::Pool(pool.clone());
            }
            match rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .thread_name(|i| format!("pinger-wave-{i}"))
                .build()
            {
                Ok(pool) => {
                    let pool = Arc::new(pool);
                    *cache = Some((n, pool.clone()));
                    Parallelism::Pool(pool)
                }
                Err(err) => {
                    warn!("wave: cannot start {n} solver threads ({err}); using the global pool");
                    Parallelism::Global
                }
            }
        }
    }
}

/// A 64-bit digest of `words`, sensitive to every bit and to order: four
/// independent lanes `lane = rotl(lane ^ w, 27) * K`, each step a bijection
/// of the lane, so changing any single word always changes the result.
/// Several times faster than feeding bytes to `StableHasher` (FNV-1a).
pub fn digest(words: &[u32]) -> u64 {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut lanes: [u64; 4] = [
        0x243F_6A88_85A3_08D3,
        0x1319_8A2E_0370_7344,
        0xA409_3822_299F_31D0,
        0x082E_FA98_EC4E_6C89,
    ];
    let (chunks, rest) = words.as_chunks::<4>();
    for c in chunks {
        for (lane, &w) in lanes.iter_mut().zip(c) {
            *lane = (*lane ^ u64::from(w)).rotate_left(27).wrapping_mul(K);
        }
    }
    for (lane, &w) in lanes.iter_mut().zip(rest) {
        *lane = (*lane ^ u64::from(w)).rotate_left(27).wrapping_mul(K);
    }
    let mut h = StableHasher::new();
    h.write_u64(words.len() as u64);
    for lane in lanes {
        h.write_u64(lane);
    }
    h.finish()
}

/// `FixedUpdate` ([`WaveSystems::Backend`](super::WaveSystems::Backend), CPU
/// backend): apply this tick.
pub(crate) fn run_cpu_tick(
    tick: Res<WaveTick>,
    fdtd: Res<Tuned<FdtdParams>>,
    palette: Res<Tuned<MaterialPalette>>,
    phosphor: Res<Tuned<PhosphorTuning>>,
    source: Res<WaveWorldSource>,
    settings: Res<CpuWaveSettings>,
    mut cpu: ResMut<CpuWave>,
    mut field: ResMut<PhosphorField>,
    mut listener: ResMut<ListenerSamples>,
    mut bank: ResMut<CpuListenerBank>,
) {
    *listener = cpu.apply(
        &mut field,
        &tick,
        CpuTunables {
            fdtd: &fdtd,
            palette: &palette,
            phosphor: &phosphor,
        },
        source.cell_fn().as_ref(),
        &settings,
        &mut bank,
    );
}

/// Checksum contribution of the CPU backend (checkpoint ticks only).
pub(crate) fn hash_cpu_wave(
    cpu: Res<CpuWave>,
    field: Res<PhosphorField>,
    listener: Res<ListenerSamples>,
    mut hash: ResMut<StateHash>,
) {
    hash.add("wave.cpu", |h| {
        cpu.hash_into(&field, h);
        h.write_u64(listener.tick.unwrap_or(u64::MAX))
            .write_u64(listener.first_substep)
            .write_f32s(&listener.pressure);
    });
}

/// `Update` (render modes, CPU backend): copy the CPU phosphor into the
/// display texture ([`WavePhosphorImage`](super::WavePhosphorImage), `r` =
/// green, `g` = amber, `b` = a creature's outline, as the GPU writes it:
/// `PhosphorTexel::display`), so the CRT shows the CPU field.
/// Only when the field changed; a full re-upload (2 MiB at 512²), which is
/// fine for watching the CPU backend but not meant for shipping.
pub(crate) fn upload_cpu_phosphor(
    field: Res<PhosphorField>,
    image: Option<Res<super::WavePhosphorImage>>,
    mut images: ResMut<Assets<Image>>,
    mut uploaded: Local<Option<u64>>,
) {
    let (Some(image), Some(grid)) = (image, field.grid()) else {
        return;
    };
    if *uploaded == Some(field.tick()) {
        return;
    }
    let Some(mut img) = images.get_mut(&image.0) else {
        return;
    };
    let size = img.texture_descriptor.size;
    if size.width != grid.n() || size.height != grid.n() {
        return;
    }
    img.data = Some(display_bytes(grid.texels()));
    *uploaded = Some(field.tick());
}

/// The display texture's bytes (`Rgba16Float`): [`PhosphorTexel::display`] and
/// an alpha of 1. Dark texels, most of them, skip the conversion.
fn display_bytes(texels: &[PhosphorTexel]) -> Vec<u8> {
    let one = f16_bits(1.0).to_le_bytes();
    let mut data = vec![0; texels.len() * 8];
    for (out, t) in data.as_chunks_mut::<8>().0.iter_mut().zip(texels) {
        if t.green != 0.0 || t.amber != 0.0 {
            for (o, v) in out.as_chunks_mut::<2>().0.iter_mut().zip(t.display()) {
                *o = f16_bits(v).to_le_bytes();
            }
        }
        out[6..].copy_from_slice(&one);
    }
    data
}

/// `f32` to IEEE half bits (truncating; display only).
fn f16_bits(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xff) as i32;
    let man = x & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if man != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        return sign | ((man | 0x80_0000) >> (14 - e)) as u16;
    }
    sign | ((e as u16) << 10) | (man >> 13) as u16
}

/// Run condition: the CPU backend is selected.
pub(crate) fn cpu_backend(backend: Option<Res<WaveBackend>>) -> bool {
    backend.is_some_and(|b| *b == WaveBackend::Cpu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_display_bytes_are_the_texels_channels() {
        let green = PhosphorTexel {
            green: 0.5,
            ..PhosphorTexel::DARK
        };
        let contact = PhosphorTexel {
            body: 1,
            amber: 2.0,
            ..green
        };
        let bytes = display_bytes(&[PhosphorTexel::DARK, green, contact]);
        let half: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        let (one, h, two) = (f16_bits(1.0), f16_bits(0.5), f16_bits(2.0));
        assert_eq!(half, [0, 0, 0, one, h, 0, 0, one, 0, two, h, one]);
    }

    #[test]
    fn half_conversion() {
        for (v, bits) in [
            (0.0f32, 0x0000u16),
            (-0.0, 0x8000),
            (1.0, 0x3c00),
            (0.5, 0x3800),
            (-2.0, 0xc000),
            (65504.0, 0x7bff),
            (1.0e6, 0x7c00),
            (f32::INFINITY, 0x7c00),
            (2.0f32.powi(-14), 0x0400),
            (2.0f32.powi(-24), 0x0001),
            (2.0f32.powi(-25), 0x0000),
        ] {
            assert_eq!(f16_bits(v), bits, "{v}");
        }
        assert_eq!(f16_bits(f32::NAN) & 0x7c00, 0x7c00);
        assert_ne!(f16_bits(f32::NAN) & 0x3ff, 0);
    }

    #[test]
    fn digest_sees_every_word_and_order() {
        let base: Vec<u32> = (0..1031u32)
            .map(|i| i.wrapping_mul(2_654_435_761))
            .collect();
        let d = digest(&base);
        assert_eq!(d, digest(&base.clone()));
        for i in [0, 1, 2, 3, 500, 1027, 1028, 1030] {
            for bit in [0, 13, 31] {
                let mut v = base.clone();
                v[i] ^= 1 << bit;
                assert_ne!(digest(&v), d, "word {i} bit {bit}");
            }
        }
        let mut swapped = base.clone();
        swapped.swap(0, 4);
        assert_ne!(digest(&swapped), d);
        assert_ne!(digest(&base[..1030]), d);
        // -0.0 and 0.0 differ by bit pattern.
        assert_ne!(
            digest(bytemuck::cast_slice(&[0.0f32; 8])),
            digest(bytemuck::cast_slice(&[
                0.0f32, 0.0, 0.0, -0.0, 0.0, 0.0, 0.0, 0.0
            ]))
        );
    }
}

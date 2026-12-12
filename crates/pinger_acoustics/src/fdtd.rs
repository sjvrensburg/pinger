//! CPU reference 2D FDTD wave solver on a world-anchored toroidal window.
//!
//! This is the canonical simulation: `assets/shaders/fdtd_wave_step.wgsl`
//! (P1-05) ports it, the GPU parity test (P1-09) compares against it, the
//! headless CPU backend (P1-12) runs it in game, and the procedural generator's
//! readability check (P4-07) uses it.
//!
//! # Storage
//!
//! A [`WaveGrid`] covers `n x n` world cells starting at `origin`. Every buffer
//! is indexed by `CellCoord::toroidal_index(n)` (ADR 0003): a world cell keeps
//! its slot while it stays in the window, so scrolling ([`WaveGrid::scroll_to`])
//! only clears and refills the strips that wrap. The *logical* position of a cell
//! (`world - origin`, in `0..n`) decides only the sponge.
//!
//! Buffers are separate contiguous `f32` arrays (pressure now, pressure at the
//! previous step, per-frame envelope) plus three per-cell coefficient arrays
//! and a per-cell byte of cut diagonals, rebuilt only when material, palette,
//! sponge parameters, origin or Courant number change. The inner loop is then
//! branch-free and vectorises.
//!
//! # Stencil: isotropic 9-point Laplacian (P1-15)
//!
//! The Laplacian is the compact isotropic ("Mehrstellen", Patra–Karttunen) one:
//! ```text
//! L p = (4 (p_W + p_E + p_S + p_N) + (p_SW + p_SE + p_NW + p_NE) - 20 p) / 6
//! ```
//! It is the member `gamma = 1/3` of the family `(1 - gamma) L5 + gamma Lx`
//! (`L5` the 5-point stencil, `Lx` the 45°-rotated one, `(sum of diagonals - 4p) / 2`).
//! With `sx = sin(kx / 2)`, `sy = sin(ky / 2)` the leapfrog dispersion relation is
//! `sin^2(w / 2) = C^2 (sx^2 + sy^2 - 2 gamma sx^2 sy^2)`; its `k^4` error term is
//! `-C^2 (k^4 / 48 + kx^2 ky^2 (gamma / 8 - 1 / 24))`, isotropic exactly at
//! `gamma = 1/3` for every Courant number (the time discretisation adds only
//! the isotropic `w^4` term). Solving numerically for the `gamma` that equalises
//! axis and diagonal speeds gives 0.346 / 0.340 / 0.336 (phase) and 0.354 /
//! 0.345 / 0.339 (group) at wavelengths 6 / 8 / 12 cells, again independent of
//! `C`; with `gamma = 1/3` the remaining axis/diagonal group-speed difference is
//! 0.5 % at 6 cells (the 5-point stencil: 7.8 %). So `1/3` is kept: it is the
//! principled choice and its weights are exact small integers.
//!
//! **Stability.** The symbol's largest magnitude is `16/3` (checkerboard), so
//! leapfrog needs `C^2 * 16/3 <= 4`, i.e. `C <= sqrt(3)/2 ~ 0.866`
//! ([`COURANT_LIMIT_2D`](crate::timing::COURANT_LIMIT_2D)), up from `1/sqrt(2)`.
//! Walls only remove links from the graph Laplacian, which cannot raise its
//! largest eigenvalue, and any `sigma >= 0` only damps.
//!
//! **Along an axis** the stencil reduces to the 1D `p_W + p_E - 2p` exactly, so
//! plane waves along a grid axis (and the straight-wall reflection the
//! `wall_loss` calibration is derived for) behave as with the 5-point stencil.
//!
//! # Update rule (one substep)
//!
//! Neighbours of storage cell `(x, y)` are `W = x-1`, `E = x+1`, `S = y-1`,
//! `N = y+1` (faces) and `SW, SE, NW, NE` (diagonals), all wrapped mod `n`
//! (`y` grows north). A cell is *solid* if `cell.density >= solid_density_min()`
//! (128, i.e. `density >= 0.5`). Solid cells always hold `p = 0`.
//!
//! A diagonal is **cut** when both faces between the cell and that diagonal are
//! solid (SW: W and S; SE: E and S; NW: W and N; NE: E and N). The diagonal link
//! then crosses a wall (for example a one-cell-thick 45° wall, whose two sides
//! are diagonal neighbours of each other), so it is treated as a wall even if
//! the diagonal cell is water. A diagonal link with only one solid face between
//! grazes a corner and stays open: the two water cells are connected around
//! the corner anyway. The rule is symmetric (a link is cut from both ends or
//! neither), so the operator stays a symmetric graph Laplacian.
//!
//! `ONE_SIXTH` is the `f32` nearest `1/6` (`0x3E2AAAAB`, WGSL literal `0.16666667`).
//!
//! **Coefficients** (rebuilt per cell; `f32` unless noted; `mat` is the
//! cell's [`GpuMaterial`](crate::gpu::GpuMaterial) from [`GpuPalette::get`]):
//! ```text
//! solid cell:  k = 0, damp = 0, inv = 0
//! water cell:  nface = 0 (u32), wall_face = 0.0
//!              for j in [W, E, S, N]: if solid(j) { nface += 1; wall_face = wall_face + mat_j.wall_loss }
//!              ndiag = 0 (u32), wall_diag = 0.0
//!              for (j, a, b) in [(SW, W, S), (SE, E, S), (NW, W, N), (NE, E, N)]:
//!                  if solid(j)                    { ndiag += 1; wall_diag = wall_diag + mat_j.wall_loss }
//!                  else if solid(a) && solid(b)   { ndiag += 1; wall_diag = wall_diag + max(mat_a.wall_loss, mat_b.wall_loss) }
//!              k      = ((4 * nface + ndiag) as f32) - 20.0          (exact)
//!              wall   = (4.0 * wall_face + wall_diag) * ONE_SIXTH
//!              sigma  = (mat_i.absorption + sponge_i) + wall
//!              damp   = 1.0 - sigma
//!              inv    = 1.0 / (1.0 + sigma)
//! sponge_i:    lx, ly = logical position in 0..n, w = sponge_width
//!              e_x = min(lx, n-1-lx); d_x = w.saturating_sub(e_x)   (u32; same for y)
//!              d = max(d_x, d_y)
//!              sponge_i = if d == 0 { 0.0 } else { t = (d as f32) / (w as f32); sponge_max * (t * t) }
//! ```
//!
//! **Pressure update**, `c2 = WaveTiming::courant_sq()`:
//! ```text
//! d_j    = if cut(j) { 0.0 } else { p_j }       for j in SW, SE, NW, NE
//! face   = (p_W + p_E) + (p_S + p_N)
//! diag   = (d_SW + d_SE) + (d_NW + d_NE)
//! lap    = ((4.0 * face + diag) + k * p) * ONE_SIXTH
//! p_next = ((2.0 * p - damp * p_prev) + c2 * lap) * inv
//! ```
//! This is the plan's `p_next = (2p - (1-sigma) p_prev + C^2 L) / (1+sigma)`
//! with `p_j_eff = p` for every wall neighbour (rigid mirror, applied to all 8):
//! solid neighbours hold 0, so a mirrored face contributes `4 p` and a mirrored
//! diagonal `p`, which is `(4 nface + ndiag) p` in total, folded into `k`.
//! The `/ 6` is a multiplication by `ONE_SIXTH`, last, so `lap` is the Laplacian
//! itself and the `p_next` line is unchanged from the 5-point solver.
//! For solid cells the coefficients are zero, so `p_next = ±0` for any finite
//! field (the GPU writes `0.0` through an early return).
//!
//! The CPU only applies the `cut` select where the cut diagonal is water
//! (per-cell mask; rows without one take a select-free fast path). A cut
//! diagonal that is solid holds `±0` already, so replacing it by `0.0` can at
//! most change the sign of an exactly zero result; the sign of zero is not
//! part of the contract.
//!
//! **Soft sources**, after the update of the same cell, for each emitter in
//! array order, skipping inactive ones (`amplitude == 0 || radius <= 0`) and solid cells:
//! ```text
//! cx = ((wx as f32) + 0.5) * CELL_SIZE_M;  cy likewise     (wx, wy: world cell)
//! dx = cx - pos.x;  dy = cy - pos.y
//! dist = sqrt(dx * dx + dy * dy)
//! wgt  = 1.0 - dist / radius
//! if wgt > 0.0 { p_next = p_next + amplitude * wgt }
//! ```
//!
//! **Envelope**, last: `envelope = max(envelope, abs(p_next))`.
//!
//! Rust never contracts `a * b + c` into an FMA, so the CPU result is exactly the
//! sequence above. WGSL implementations may fuse multiply-adds, and f32 division
//! and `sqrt` are not required to be correctly rounded on the GPU, so GPU parity
//! is checked within a tolerance (P1-09). The shader recomputes `(k, damp, inv)`
//! and the cuts every substep from the material, the palette and the sponge, in
//! the order above (`assets/shaders/fdtd_wave_step.wgsl`, STENCIL block).
//!
//! # Walls
//!
//! The plan's wall rule (`p_j_eff = R * p` for a solid neighbour) does not give
//! a reflection of amplitude `R`: for any real `R` the discrete reflection
//! coefficient has modulus 1, and `R` only shifts its phase (from rigid at
//! `R = 1` to pressure release at `R = 0`). Silt would ring as loudly as metal.
//! The solver therefore uses a rigid mirror plus a locally reacting impedance
//! face. That is the same update with `wall_loss` added to `sigma` per wall
//! link, weighted like the link in the stencil (`4/6` per face, `1/6` per
//! diagonal) ([`crate::gpu::wall_loss`]), and it reflects with amplitude `R`
//! (calibrated at [`FdtdParams::wall_ref_wavelength_cells`]).
//!
//! A water cell on a straight wall has one solid face and two solid diagonals,
//! so its wall term is `(4 + 1 + 1) / 6 = 1` times `wall_loss`, and along the
//! wall normal the 9-point update is the 1D one. The 5-point calibration of
//! `wall_loss` therefore carries over unchanged (P1-15 re-measured it).
//!
//! The face sits half a cell from the water cell's centre, so the reflection
//! still depends on wavelength. Measured at the default Courant 0.8 with the
//! default reference wavelength of 10 cells: rock (R 0.92) 1.00 / 0.93 / 0.92 /
//! 0.92 at wavelengths 6 / 8 / 10 / 12 cells, metal (0.98) 1.04 / 0.99 / 0.98 /
//! 0.98, silt (0.25) 0.53 / 0.32 / 0.27 / 0.24 (P1-17; at Courant 0.5 it was
//! rock 0.87 / 0.91 / 0.92 / 0.92, metal 0.92 / 0.97 / 0.98 / 0.98, silt 0.41 /
//! 0.30 / 0.27 / 0.24). At 6 cells the larger Courant number (`w dt` 0.84
//! instead of 0.52) moves the face's phase further, and the pulse-window
//! measurement there is blurred by dispersion (metal above 1).
//!
//! A 45° staircase wall (each water cell on it has two solid faces and one
//! solid diagonal, wall term `9/6` of `wall_loss`) measures rock 0.91 / 0.90 /
//! 0.90 / 0.90, metal 0.98 / 0.98 / 0.98 / 0.98 and silt 0.23 / 0.19 / 0.17 /
//! 0.15 at the same wavelengths and Courant 0.8 (0.5: rock 0.78 / 0.89 / 0.90 /
//! 0.90, metal 0.85 / 0.96 / 0.97 / 0.98, silt 0.17 / 0.18 / 0.16 / 0.15):
//! within 10 % of `R` for hard walls at the reference wavelength, and dimmer
//! than `R` for soft ones.
//!
//! # Quiescence
//!
//! [`WaveGrid::step`] returns [`StepOutcome::Skipped`] without touching any
//! buffer when no emitter is active and the last step left the field either
//! silent (max `|p|` below [`FdtdParams::quiet_epsilon`]) or at rest (max
//! `|p_next - p|` below it). The second case exists because the damped wave
//! equation keeps a uniform (DC) offset forever, see [`WaveGrid::is_quiet`].
//! Direct edits (`set_pressure`, `set_cell`, `scroll_to`) always wake the field.
//! The GPU never skips; the residual it keeps evolving is below epsilon.
//!
//! # Determinism
//!
//! The serial [`WaveGrid::step`] is canonical. [`WaveGrid::step_par`] (feature
//! `rayon`) splits the same per-row work across threads and produces
//! bit-identical buffers for any thread count. No allocation happens per step.

use pinger_core::units::CELL_SIZE_M;
use pinger_core::{Cell, CellCoord, MaterialPalette};
use serde::{Deserialize, Serialize};

use crate::gpu::{GpuEmitter, GpuPalette, SimParams, is_solid, solid_density_min};
use crate::timing::{WaveTiming, damping_per_substep};

#[cfg(test)]
mod tests;

/// `1/6` rounded to `f32` (`0x3E2AAAAB`); the 9-point Laplacian's divisor is a
/// multiplication by it. WGSL twin: the literal `0.16666667`.
pub const ONE_SIXTH: f32 = 1.0 / 6.0;

/// Bits of [`WaveGrid`]'s per-cell cut mask, one per diagonal, in the
/// documented order SW, SE, NW, NE.
const CUT_SW: u8 = 1;
const CUT_SE: u8 = 2;
const CUT_NW: u8 = 4;
const CUT_NE: u8 = 8;

/// Tunables of the FDTD solver (sponge, wall calibration, quiescence).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FdtdParams {
    /// Width of the absorbing sponge along the logical window edge, in cells
    /// (ADR 0003: about 24).
    pub sponge_width: u32,
    /// Damping `sigma` per step at the outermost sponge cell; it ramps up
    /// quadratically from the inner edge of the sponge.
    pub sponge_max: f32,
    /// Wavelength, in cells, at which walls reflect with exactly their
    /// material's `reflection` (see [`crate::gpu::wall_loss`]). Pick the middle
    /// of the ping band; `0` means the uncalibrated long-wavelength value.
    pub wall_ref_wavelength_cells: f32,
    /// [`WaveGrid::step`] does nothing while no emitter is active and either
    /// max `|p|` or max `|p_next - p|` of the last step is below this.
    pub quiet_epsilon: f32,
}

impl Default for FdtdParams {
    fn default() -> Self {
        Self {
            sponge_width: 24,
            sponge_max: 0.2,
            wall_ref_wavelength_cells: 10.0,
            quiet_epsilon: 1.0e-5,
        }
    }
}

/// What [`WaveGrid::step`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    /// The field advanced one substep.
    Stepped,
    /// The field is quiet and no emitter is active, so nothing changed.
    Skipped,
}

/// The wave field of one simulation window. See the [module docs](self).
///
/// All slices returned by the accessors are in toroidal storage order
/// (`CellCoord::toroidal_index(n)`), not in logical window order.
#[derive(Debug, Clone)]
pub struct WaveGrid {
    n: usize,
    origin: CellCoord,
    p: Vec<f32>,
    p_prev: Vec<f32>,
    material: Vec<Cell>,
    envelope: Vec<f32>,
    coef_k: Vec<f32>,
    coef_damp: Vec<f32>,
    coef_inv: Vec<f32>,
    /// Per cell: diagonals that are cut (both faces between solid) *and* water,
    /// so their pressure must be masked out ([`CUT_SW`] ..). Solid cut
    /// diagonals hold 0 already and are not flagged.
    cut: Vec<u8>,
    /// Per storage row: number of cells with a non-zero `cut` mask (rows
    /// without any take the select-free fast path).
    row_cuts: Vec<u32>,
    palette: MaterialPalette,
    gpu_palette: GpuPalette,
    params: FdtdParams,
    /// Courant number the coefficients were built for (the walls depend on it).
    coef_courant: f32,
    solid_min: u8,
    /// Max `|p|` after the last step (an upper bound after edits).
    max_abs: f32,
    /// Max `|p_next - p|` of the last step (`INFINITY` after edits).
    max_delta: f32,
}

impl WaveGrid {
    /// An all-water window of side `n` at `origin`, field at rest. Coefficients
    /// are built for the default Courant number and rebuilt automatically when
    /// `step` sees another one.
    ///
    /// # Panics
    /// If `n < 8` or the sponge does not leave an interior (`2 * sponge_width >= n`).
    pub fn new(n: u32, origin: CellCoord, palette: &MaterialPalette, params: FdtdParams) -> Self {
        assert!(n >= 8, "wave window must be at least 8 cells");
        assert!(
            2 * params.sponge_width < n,
            "sponge ({}) leaves no interior in a {n}-cell window",
            params.sponge_width
        );
        let len = (n as usize) * (n as usize);
        let courant = WaveTiming::default().courant;
        let mut grid = Self {
            n: n as usize,
            origin,
            p: vec![0.0; len],
            p_prev: vec![0.0; len],
            material: vec![Cell::WATER; len],
            envelope: vec![0.0; len],
            coef_k: vec![0.0; len],
            coef_damp: vec![0.0; len],
            coef_inv: vec![0.0; len],
            cut: vec![0; len],
            row_cuts: vec![0; n as usize],
            palette: palette.clone(),
            gpu_palette: GpuPalette::build(palette, courant, params.wall_ref_wavelength_cells),
            params,
            coef_courant: courant,
            solid_min: solid_density_min(),
            max_abs: 0.0,
            max_delta: 0.0,
        };
        grid.rebuild_all_coefficients();
        grid
    }

    /// Like [`WaveGrid::new`], then fills the window from `world`.
    pub fn with_world(
        n: u32,
        origin: CellCoord,
        palette: &MaterialPalette,
        params: FdtdParams,
        world: &impl Fn(CellCoord) -> Cell,
    ) -> Self {
        let mut grid = Self::new(n, origin, palette, params);
        grid.fill(world);
        grid
    }

    /// Window side in cells.
    pub fn n(&self) -> u32 {
        self.n as u32
    }

    /// World cell at the window's logical (0, 0) corner.
    pub fn origin(&self) -> CellCoord {
        self.origin
    }

    /// Solver tunables in use.
    pub fn params(&self) -> &FdtdParams {
        &self.params
    }

    /// The palette upload matching the current coefficients (for the GPU).
    pub fn gpu_palette(&self) -> &GpuPalette {
        &self.gpu_palette
    }

    /// Pressure now, toroidal storage order.
    pub fn p(&self) -> &[f32] {
        &self.p
    }

    /// Pressure one step ago, toroidal storage order.
    pub fn p_prev(&self) -> &[f32] {
        &self.p_prev
    }

    /// Max `|p|` since [`WaveGrid::begin_frame`], toroidal storage order.
    pub fn envelope(&self) -> &[f32] {
        &self.envelope
    }

    /// Cells, toroidal storage order.
    pub fn material(&self) -> &[Cell] {
        &self.material
    }

    /// Max `|p|` after the last step (an upper bound after direct edits).
    pub fn max_abs(&self) -> f32 {
        self.max_abs
    }

    /// Max `|p_next - p|` of the last step (`INFINITY` after direct edits,
    /// so the next step always runs).
    pub fn max_delta(&self) -> f32 {
        self.max_delta
    }

    /// Whether [`WaveGrid::step`] may skip: the field is either silent (max
    /// `|p|` below [`FdtdParams::quiet_epsilon`]) or at rest (it changed by less
    /// than that in the last step).
    ///
    /// The second clause matters because the damped wave equation keeps a
    /// uniform offset forever: a source with a non-zero sum (an impulse, a
    /// truncated waveform) leaves a static DC level behind that no damping or
    /// sponge removes. A field that has stopped moving is quiet even if it is
    /// not zero.
    pub fn is_quiet(&self) -> bool {
        let eps = self.params.quiet_epsilon;
        self.max_abs < eps || self.max_delta < eps
    }

    /// Whether world cell `at` lies inside the window.
    pub fn contains(&self, at: CellCoord) -> bool {
        let d = at.0 - self.origin.0;
        let n = self.n as i32;
        (0..n).contains(&d.x) && (0..n).contains(&d.y)
    }

    /// Storage index of world cell `at`, if it is inside the window.
    pub fn index_of(&self, at: CellCoord) -> Option<usize> {
        self.contains(at).then(|| at.toroidal_index(self.n as u32))
    }

    /// World cell stored at storage index `idx`.
    ///
    /// # Panics
    /// If `idx >= n * n`.
    pub fn world_of(&self, idx: usize) -> CellCoord {
        assert!(idx < self.p.len(), "storage index out of range");
        let n = self.n as i32;
        let sx = (idx % self.n) as i32;
        let sy = (idx / self.n) as i32;
        CellCoord::new(
            self.origin.0.x + (sx - self.origin.0.x).rem_euclid(n),
            self.origin.0.y + (sy - self.origin.0.y).rem_euclid(n),
        )
    }

    /// Pressure at world cell `at` (0 outside the window).
    pub fn pressure(&self, at: CellCoord) -> f32 {
        self.index_of(at).map_or(0.0, |i| self.p[i])
    }

    /// Envelope at world cell `at` (0 outside the window).
    pub fn envelope_at(&self, at: CellCoord) -> f32 {
        self.index_of(at).map_or(0.0, |i| self.envelope[i])
    }

    /// Cell at world cell `at`, if inside the window.
    pub fn cell(&self, at: CellCoord) -> Option<Cell> {
        self.index_of(at).map(|i| self.material[i])
    }

    /// Set the pressure now and one step ago at a water cell (initial
    /// conditions, state restore). Ignored outside the window and on solid cells.
    pub fn set_pressure(&mut self, at: CellCoord, now: f32, prev: f32) {
        if let Some(i) = self.index_of(at)
            && !is_solid(self.material[i], self.solid_min)
        {
            self.p[i] = now;
            self.p_prev[i] = prev;
            self.max_abs = self.max_abs.max(now.abs()).max(prev.abs());
            self.max_delta = f32::INFINITY;
        }
    }

    /// Zero pressure, history and envelope everywhere.
    pub fn clear_field(&mut self) {
        self.p.fill(0.0);
        self.p_prev.fill(0.0);
        self.envelope.fill(0.0);
        self.max_abs = 0.0;
        self.max_delta = 0.0;
    }

    /// Start a display frame: zero the envelope.
    pub fn begin_frame(&mut self) {
        self.envelope.fill(0.0);
    }

    /// Replace the material palette (rebuilds every coefficient).
    pub fn set_palette(&mut self, palette: &MaterialPalette) {
        self.palette = palette.clone();
        self.rebuild_palette_and_coefficients();
    }

    /// Replace the solver tunables (rebuilds every coefficient).
    ///
    /// # Panics
    /// If the sponge leaves no interior (`2 * sponge_width >= n`).
    pub fn set_params(&mut self, params: FdtdParams) {
        assert!(
            2 * params.sponge_width < self.n as u32,
            "sponge leaves no interior"
        );
        self.params = params;
        self.rebuild_palette_and_coefficients();
    }

    /// Rewrite every cell of the window from `world` and zero the field.
    pub fn fill(&mut self, world: &impl Fn(CellCoord) -> Cell) {
        for idx in 0..self.material.len() {
            self.material[idx] = world(self.world_of(idx));
        }
        self.clear_field();
        self.rebuild_all_coefficients();
    }

    /// Change one cell's material. A cell that becomes solid loses its
    /// pressure. Ignored outside the window.
    pub fn set_cell(&mut self, at: CellCoord, cell: Cell) {
        let Some(i) = self.index_of(at) else {
            return;
        };
        self.material[i] = cell;
        if is_solid(cell, self.solid_min) {
            self.p[i] = 0.0;
            self.p_prev[i] = 0.0;
            self.envelope[i] = 0.0;
        }
        self.max_delta = f32::INFINITY;
        // The cell itself and every cell whose 9-point stencil reads it (as a
        // neighbour or as a face between a cell and its diagonal).
        let (x, y) = (i % self.n, i / self.n);
        let (w, e, s, nn) = self.neighbours(x, y);
        for cy in [s, y, nn] {
            for cx in [w, x, e] {
                self.rebuild_coefficient(cx, cy);
            }
        }
    }

    /// Replace the material of the whole window **without clearing the
    /// field** (a trench depth resample, P2-09). `cells` is the new material
    /// in toroidal storage order (`n * n`, like [`WaveGrid::material`]).
    ///
    /// Exactly [`WaveGrid::set_cell`] for every cell that changed: a cell that
    /// becomes solid loses its pressure (`p`, `p_prev`, envelope), water cells
    /// keep theirs, and the coefficients around every changed cell are
    /// rebuilt. Cost: one pass over the window plus 9 coefficient rebuilds per
    /// changed cell. Returns the number of cells that changed.
    ///
    /// # Panics
    /// If `cells.len() != n * n`.
    pub fn set_material(&mut self, cells: &[Cell]) -> usize {
        assert_eq!(cells.len(), self.material.len(), "material is not n x n");
        let n = self.n;
        let mut changed = Vec::new();
        for (i, (old, &new)) in self.material.iter_mut().zip(cells).enumerate() {
            if *old != new {
                *old = new;
                changed.push(i);
            }
        }
        if changed.is_empty() {
            return 0;
        }
        for &i in &changed {
            if is_solid(self.material[i], self.solid_min) {
                self.p[i] = 0.0;
                self.p_prev[i] = 0.0;
                self.envelope[i] = 0.0;
            }
        }
        self.max_delta = f32::INFINITY;
        // Every cell whose 9-point stencil reads a changed cell. Rebuilding
        // depends only on the final material, so the order and repeats do
        // not matter; a per-cell flag avoids the repeats.
        let mut dirty = vec![false; self.material.len()];
        for &i in &changed {
            let (x, y) = (i % n, i / n);
            let (w, e, s, nn) = self.neighbours(x, y);
            for cy in [s, y, nn] {
                for cx in [w, x, e] {
                    dirty[cy * n + cx] = true;
                }
            }
        }
        for (i, d) in dirty.into_iter().enumerate() {
            if d {
                self.rebuild_coefficient(i % n, i / n);
            }
        }
        changed.len()
    }

    /// Move the window so its logical corner is `new_origin`.
    ///
    /// Cells that stay inside keep their state (the buffers are world-anchored).
    /// Cells that enter are filled from `world` with the field at rest. The
    /// coefficients of the sponge bands (old and new) and of the new strips are
    /// rebuilt. Cost: O(n * (|dx| + |dy| + sponge_width)).
    pub fn scroll_to(&mut self, new_origin: CellCoord, world: &impl Fn(CellCoord) -> Cell) {
        let old = self.origin;
        if new_origin == old {
            return;
        }
        let n = self.n as i32;
        let d = new_origin.0 - old.0;
        self.origin = new_origin;
        // New boundaries may set a resting field moving again.
        self.max_delta = f32::INFINITY;
        if d.x.abs() >= n || d.y.abs() >= n {
            self.fill(world);
            return;
        }
        // Logical columns / rows (in the new window) that entered.
        let new_cols = if d.x > 0 { (n - d.x)..n } else { 0..-d.x };
        let new_rows = if d.y > 0 { (n - d.y)..n } else { 0..-d.y };
        for lx in new_cols {
            for ly in 0..n {
                self.refill_logical(lx, ly, world);
            }
        }
        for ly in new_rows {
            for lx in 0..n {
                self.refill_logical(lx, ly, world);
            }
        }
        // Coefficients: every logical column / row within sponge + shift + 1 of
        // an edge covers the old band, the new band and the new strips with
        // their neighbours.
        let w = self.params.sponge_width as i32;
        let band = |shift: i32| w + shift.abs() + 1;
        let (bx, by) = (band(d.x), band(d.y));
        if 2 * bx >= n || 2 * by >= n {
            self.rebuild_all_coefficients();
            return;
        }
        if d.x != 0 {
            for lx in (0..bx).chain(n - bx..n) {
                for ly in 0..n {
                    let (x, y) = self.storage_of_logical(lx, ly);
                    self.rebuild_coefficient(x, y);
                }
            }
        }
        if d.y != 0 {
            for ly in (0..by).chain(n - by..n) {
                for lx in 0..n {
                    let (x, y) = self.storage_of_logical(lx, ly);
                    self.rebuild_coefficient(x, y);
                }
            }
        }
    }

    /// The uniform block for one GPU substep, consistent with this grid.
    pub fn sim_params(
        &self,
        timing: &WaveTiming,
        frame: u32,
        substep: u32,
        emitter_count: u32,
    ) -> SimParams {
        SimParams {
            window_origin: self.origin.0,
            grid_size: self.n as u32,
            courant_sq: timing.courant_sq(),
            sponge_width: self.params.sponge_width,
            sponge_max: damping_per_substep(self.params.sponge_max, timing.courant),
            solid_density_min: u32::from(self.solid_min),
            emitter_count,
            frame,
            substep,
            _pad: [0; 2],
        }
    }

    /// Advance one substep (serial, canonical). `emitters` holds this
    /// substep's samples. Returns [`StepOutcome::Skipped`] without touching
    /// anything when the field is quiet and no emitter is active.
    pub fn step(&mut self, timing: &WaveTiming, emitters: &[GpuEmitter]) -> StepOutcome {
        if !self.prepare_step(timing, emitters) {
            return StepOutcome::Skipped;
        }
        let n = self.n;
        let (kernel, p_next, envelope) = self.split(timing, emitters);
        let mut stats = RowStats::default();
        for (y, (out, env)) in p_next
            .chunks_exact_mut(n)
            .zip(envelope.chunks_exact_mut(n))
            .enumerate()
        {
            stats = stats.max(kernel.row(y, out, env));
        }
        self.finish_step(stats)
    }

    /// [`WaveGrid::step`] split by rows across the current rayon pool.
    /// Bit-identical to `step` for any thread count.
    #[cfg(feature = "rayon")]
    pub fn step_par(&mut self, timing: &WaveTiming, emitters: &[GpuEmitter]) -> StepOutcome {
        use rayon::prelude::*;
        /// Rows per rayon task: big enough to amortise scheduling.
        const ROWS_PER_TASK: usize = 16;
        if !self.prepare_step(timing, emitters) {
            return StepOutcome::Skipped;
        }
        let n = self.n;
        let (kernel, p_next, envelope) = self.split(timing, emitters);
        let stats = p_next
            .par_chunks_mut(n * ROWS_PER_TASK)
            .zip(envelope.par_chunks_mut(n * ROWS_PER_TASK))
            .enumerate()
            .map(|(chunk, (out, env))| {
                let mut m = RowStats::default();
                for (r, (o, e)) in out
                    .chunks_exact_mut(n)
                    .zip(env.chunks_exact_mut(n))
                    .enumerate()
                {
                    m = m.max(kernel.row(chunk * ROWS_PER_TASK + r, o, e));
                }
                m
            })
            .reduce(RowStats::default, RowStats::max);
        self.finish_step(stats)
    }

    /// Quiescence check and coefficient sync. `false` means skip this step.
    fn prepare_step(&mut self, timing: &WaveTiming, emitters: &[GpuEmitter]) -> bool {
        if self.is_quiet() && !emitters.iter().any(GpuEmitter::is_active) {
            return false;
        }
        if timing.courant != self.coef_courant {
            self.coef_courant = timing.courant;
            self.rebuild_palette_and_coefficients();
        }
        true
    }

    fn finish_step(&mut self, stats: RowStats) -> StepOutcome {
        // p_prev now holds p_next.
        std::mem::swap(&mut self.p, &mut self.p_prev);
        self.max_abs = stats.max_abs;
        self.max_delta = stats.max_delta;
        StepOutcome::Stepped
    }

    /// Split into the read-only kernel and the two buffers a step writes
    /// (`p_prev`, which receives `p_next`, and the envelope).
    fn split<'a>(
        &'a mut self,
        timing: &WaveTiming,
        emitters: &'a [GpuEmitter],
    ) -> (Kernel<'a>, &'a mut [f32], &'a mut [f32]) {
        let kernel = Kernel {
            n: self.n,
            origin: self.origin,
            p: &self.p,
            k: &self.coef_k,
            damp: &self.coef_damp,
            inv: &self.coef_inv,
            cut: &self.cut,
            row_cuts: &self.row_cuts,
            material: &self.material,
            solid_min: self.solid_min,
            c2: timing.courant_sq(),
            emitters,
        };
        (kernel, &mut self.p_prev, &mut self.envelope)
    }

    fn rebuild_palette_and_coefficients(&mut self) {
        self.gpu_palette = GpuPalette::build(
            &self.palette,
            self.coef_courant,
            self.params.wall_ref_wavelength_cells,
        );
        self.rebuild_all_coefficients();
    }

    fn rebuild_all_coefficients(&mut self) {
        for y in 0..self.n {
            for x in 0..self.n {
                self.rebuild_coefficient(x, y);
            }
        }
    }

    /// Storage neighbours `(W, E, S, N)` of storage cell `(x, y)`: W/E are
    /// columns, S/N are rows.
    fn neighbours(&self, x: usize, y: usize) -> (usize, usize, usize, usize) {
        let n = self.n;
        ((x + n - 1) % n, (x + 1) % n, (y + n - 1) % n, (y + 1) % n)
    }

    fn storage_of_logical(&self, lx: i32, ly: i32) -> (usize, usize) {
        let n = self.n as i32;
        (
            (self.origin.0.x + lx).rem_euclid(n) as usize,
            (self.origin.0.y + ly).rem_euclid(n) as usize,
        )
    }

    fn refill_logical(&mut self, lx: i32, ly: i32, world: &impl Fn(CellCoord) -> Cell) {
        let at = CellCoord::new(self.origin.0.x + lx, self.origin.0.y + ly);
        let i = at.toroidal_index(self.n as u32);
        self.material[i] = world(at);
        self.p[i] = 0.0;
        self.p_prev[i] = 0.0;
        self.envelope[i] = 0.0;
    }

    /// Sponge damping for storage cell `(x, y)` (see the module docs).
    fn sponge(&self, x: usize, y: usize) -> f32 {
        let n = self.n as i32;
        let w = self.params.sponge_width;
        let depth = |s: usize, o: i32| -> u32 {
            let l = (s as i32 - o).rem_euclid(n);
            let e = l.min(n - 1 - l) as u32;
            w.saturating_sub(e)
        };
        let d = depth(x, self.origin.0.x).max(depth(y, self.origin.0.y));
        if d == 0 {
            0.0
        } else {
            let t = d as f32 / w as f32;
            damping_per_substep(self.params.sponge_max, self.coef_courant) * (t * t)
        }
    }

    fn rebuild_coefficient(&mut self, x: usize, y: usize) {
        let i = y * self.n + x;
        let cell = self.material[i];
        let mut cut = 0u8;
        if is_solid(cell, self.solid_min) {
            self.coef_k[i] = 0.0;
            self.coef_damp[i] = 0.0;
            self.coef_inv[i] = 0.0;
        } else {
            let n = self.n;
            let (w, e, s, nn) = self.neighbours(x, y);
            let solid = |c: Cell| is_solid(c, self.solid_min);
            let loss = |c: Cell| self.gpu_palette.get(c.material).wall_loss;
            let [cw, ce, cs, cn] =
                [y * n + w, y * n + e, s * n + x, nn * n + x].map(|j| self.material[j]);
            let mut nface = 0u32;
            let mut wall_face = 0.0f32;
            for c in [cw, ce, cs, cn] {
                if solid(c) {
                    nface += 1;
                    wall_face += loss(c);
                }
            }
            let mut ndiag = 0u32;
            let mut wall_diag = 0.0f32;
            for (bit, j, a, b) in [
                (CUT_SW, s * n + w, cw, cs),
                (CUT_SE, s * n + e, ce, cs),
                (CUT_NW, nn * n + w, cw, cn),
                (CUT_NE, nn * n + e, ce, cn),
            ] {
                let c = self.material[j];
                if solid(c) {
                    ndiag += 1;
                    wall_diag += loss(c);
                } else if solid(a) && solid(b) {
                    ndiag += 1;
                    wall_diag += loss(a).max(loss(b));
                    cut |= bit;
                }
            }
            let wall = (4.0 * wall_face + wall_diag) * ONE_SIXTH;
            let sigma = (self.gpu_palette.get(cell.material).absorption + self.sponge(x, y)) + wall;
            self.coef_k[i] = (4 * nface + ndiag) as f32 - 20.0;
            self.coef_damp[i] = 1.0 - sigma;
            self.coef_inv[i] = 1.0 / (1.0 + sigma);
        }
        let old = std::mem::replace(&mut self.cut[i], cut);
        match (old != 0, cut != 0) {
            (false, true) => self.row_cuts[y] += 1,
            (true, false) => self.row_cuts[y] -= 1,
            _ => {}
        }
    }
}

/// Per-row maxima a step reports (exact, so any reduction order agrees).
#[derive(Debug, Clone, Copy, Default)]
struct RowStats {
    max_abs: f32,
    max_delta: f32,
}

impl RowStats {
    fn max(self, other: Self) -> Self {
        Self {
            max_abs: self.max_abs.max(other.max_abs),
            max_delta: self.max_delta.max(other.max_delta),
        }
    }
}

/// Read-only view of everything one substep needs; rows are independent.
struct Kernel<'a> {
    n: usize,
    origin: CellCoord,
    p: &'a [f32],
    k: &'a [f32],
    damp: &'a [f32],
    inv: &'a [f32],
    cut: &'a [u8],
    row_cuts: &'a [u32],
    material: &'a [Cell],
    solid_min: u8,
    c2: f32,
    emitters: &'a [GpuEmitter],
}

/// The 9-point Laplacian (gather sums and divisor), in the documented
/// operation order. Faces `[W, E, S, N]`, diagonals `[SW, SE, NW, NE]` (cut
/// diagonals already replaced by `0.0`). WGSL twin: `laplacian`.
#[inline(always)]
fn laplacian(f: [f32; 4], d: [f32; 4], p: f32, k: f32) -> f32 {
    let face = (f[0] + f[1]) + (f[2] + f[3]);
    let diag = (d[0] + d[1]) + (d[2] + d[3]);
    ((4.0 * face + diag) + k * p) * ONE_SIXTH
}

/// The leapfrog update after the Laplacian. WGSL twin: `pressure_update`.
#[inline(always)]
fn update(lap: f32, p: f32, prev: f32, damp: f32, inv: f32, c2: f32) -> f32 {
    ((2.0 * p - damp * prev) + c2 * lap) * inv
}

/// `0.0` for a cut diagonal (`mask & bit != 0`), else `v`.
#[inline(always)]
fn uncut(v: f32, mask: u8, bit: u8) -> f32 {
    if mask & bit != 0 { 0.0 } else { v }
}

impl Kernel<'_> {
    /// Update storage row `y`: `out` holds `p_prev` on entry and `p_next` on
    /// exit; `env` is the row's envelope. Returns the row's max `|p_next|`
    /// and max `|p_next - p|`.
    fn row(&self, y: usize, out: &mut [f32], env: &mut [f32]) -> RowStats {
        let n = self.n;
        let ys = if y == 0 { n - 1 } else { y - 1 };
        let yn = if y + 1 == n { 0 } else { y + 1 };
        let r = y * n..(y + 1) * n;
        let c = &self.p[r.clone()];
        let s = &self.p[ys * n..(ys + 1) * n];
        let no = &self.p[yn * n..(yn + 1) * n];
        let k = &self.k[r.clone()];
        let d = &self.damp[r.clone()];
        let inv = &self.inv[r.clone()];
        let cut = &self.cut[r];
        let c2 = self.c2;

        // Any cell, with wrapped columns and the cut mask applied.
        let general = |x: usize, prev: f32| -> f32 {
            let xw = if x == 0 { n - 1 } else { x - 1 };
            let xe = if x + 1 == n { 0 } else { x + 1 };
            let m = cut[x];
            let lap = laplacian(
                [c[xw], c[xe], s[x], no[x]],
                [
                    uncut(s[xw], m, CUT_SW),
                    uncut(s[xe], m, CUT_SE),
                    uncut(no[xw], m, CUT_NW),
                    uncut(no[xe], m, CUT_NE),
                ],
                c[x],
                k[x],
            );
            update(lap, c[x], prev, d[x], inv[x], c2)
        };

        // Toroidal edges of the row.
        out[0] = general(0, out[0]);
        out[n - 1] = general(n - 1, out[n - 1]);

        let o = &mut out[1..n - 1];
        if self.row_cuts[y] == 0 {
            // Interior fast path: no wrap, no cut diagonals, equal-length
            // slices so it vectorises.
            let m = n - 2;
            let (w, e, cc) = (&c[..m], &c[2..], &c[1..n - 1]);
            let (sw, ss, se) = (&s[..m], &s[1..n - 1], &s[2..]);
            let (nw, nc, ne) = (&no[..m], &no[1..n - 1], &no[2..]);
            let (k, d, inv) = (&k[1..n - 1], &d[1..n - 1], &inv[1..n - 1]);
            for i in 0..m {
                let lap = laplacian(
                    [w[i], e[i], ss[i], nc[i]],
                    [sw[i], se[i], nw[i], ne[i]],
                    cc[i],
                    k[i],
                );
                o[i] = update(lap, cc[i], o[i], d[i], inv[i], c2);
            }
        } else {
            for (i, v) in o.iter_mut().enumerate() {
                *v = general(i + 1, *v);
            }
        }

        if !self.emitters.is_empty() {
            self.apply_sources(y, out);
        }

        let mut stats = RowStats::default();
        for ((e, &v), &now) in env.iter_mut().zip(out.iter()).zip(c) {
            let a = v.abs();
            *e = e.max(a);
            stats.max_abs = stats.max_abs.max(a);
            stats.max_delta = stats.max_delta.max((v - now).abs());
        }
        stats
    }

    /// Add every active emitter's contribution to storage row `y`.
    fn apply_sources(&self, y: usize, out: &mut [f32]) {
        let n = self.n as i32;
        let wy = self.origin.0.y + (y as i32 - self.origin.0.y).rem_euclid(n);
        let cy = (wy as f32 + 0.5) * CELL_SIZE_M;
        let x_lo = self.origin.0.x;
        let x_hi = x_lo + n - 1;
        for em in self.emitters.iter().filter(|e| e.is_active()) {
            let dy = cy - em.pos.y;
            if dy.abs() >= em.radius {
                continue;
            }
            // Conservative world-cell range; the weight test decides.
            let first = (((em.pos.x - em.radius) / CELL_SIZE_M).floor() as i32 - 1).max(x_lo);
            let last = (((em.pos.x + em.radius) / CELL_SIZE_M).ceil() as i32 + 1).min(x_hi);
            for wx in first..=last {
                let i = wx.rem_euclid(n) as usize;
                if is_solid(self.material[y * self.n + i], self.solid_min) {
                    continue;
                }
                let cx = (wx as f32 + 0.5) * CELL_SIZE_M;
                let dx = cx - em.pos.x;
                let dist = (dx * dx + dy * dy).sqrt();
                let wgt = 1.0 - dist / em.radius;
                if wgt > 0.0 {
                    out[i] += em.amplitude * wgt;
                }
            }
        }
    }
}

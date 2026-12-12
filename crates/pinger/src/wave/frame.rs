//! GPU-ready data for the wave kernels, built without touching the GPU, so
//! headless tests can check exactly what the render world will upload and
//! dispatch.
//!
//! * [`GpuTick`]: one fixed tick for the GPU backend, built in the main world
//!   from the backend-agnostic [`WaveTickInput`] and the tunables in force.
//! * [`PackedFrame`]: every tick the render world runs in one rendered frame
//!   (usually one, sometimes none or several), flattened into upload arrays
//!   plus an ordered list of [`WaveOp`]s for the `RenderGraph` system.
//!
//! Each tick is self-contained on the GPU: scrolled-in strips are cleared and
//! refilled, overlay patches (P3-06a) rewrite their material in place, the ghost slices' changed rectangles are uploaded (P2-10), the
//! envelope is zeroed, the tick's substeps run (each followed by a listener
//! sample when the tick has [`GpuTick::listeners`], P3-02), and the phosphor
//! runs **once per tick** with the tick's simulated seconds. The listener
//! bank is cleared once per frame, so it holds the frame's peaks. So the
//! display does not depend on the render frame rate, and it matches what the
//! CPU backend (P1-12) computes per tick.

use pinger_acoustics::fdtd::FdtdParams;
use pinger_acoustics::ghost::pack_ghost;
use pinger_acoustics::gpu::{ClearRect, GpuEmitter, GpuPalette, SimParams, pack_cell};
use pinger_acoustics::listener::{GpuListener, ListenerStep, MAX_LISTENERS};
use pinger_acoustics::phosphor::{PhosphorParams, PhosphorTuning};
use pinger_core::{Cell, CellCoord, MaterialPalette};
use pinger_trench::window::CellRect;

use super::WaveTickInput;
use super::window::{StreamedMaterial, WaveWorldSource};
use crate::trench::GhostSlices;

/// One fixed tick, ready for the GPU.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuTick {
    /// Fixed tick this came from.
    pub tick: u64,
    /// Window side `n`.
    pub grid_size: u32,
    /// Window origin after this tick's move.
    pub window_origin: CellCoord,
    /// Absolute index of this tick's first substep.
    pub first_substep: u64,
    /// Rectangles that entered the window this tick: clear and refill first.
    pub entered: Vec<ClearRect>,
    /// Material streamed by the trench ([`WaveTickInput::streamed`]): the
    /// entered strips come from it instead of the world source, and a
    /// resample uploads the whole window and runs `zero_solid`. Its ghost
    /// slices' changed rectangles are uploaded before the phosphor update.
    pub streamed: Option<StreamedMaterial>,
    /// The `SimParams` the `zero_solid` dispatch of a resample reads
    /// (`grid_size`, `solid_density_min`): substep 0's, without emitters.
    pub base_params: SimParams,
    /// One `SimParams` per substep; `substep` is the row within [`Self::emitters`].
    pub sim_params: Vec<SimParams>,
    /// Emitters per substep row.
    pub emitter_width: u32,
    /// `[substep][emitter]` samples, `sim_params.len() * emitter_width`.
    pub emitters: Vec<GpuEmitter>,
    /// Material palette for this tick's Courant number.
    pub palette: GpuPalette,
    /// The phosphor update after this tick's substeps.
    pub phosphor: PhosphorParams,
    /// Listener sites sampled after each substep (P3-02,
    /// [`WaveTickInput::listeners`]); empty: no sampling.
    pub listeners: Vec<GpuListener>,
}

impl GpuTick {
    /// Build the GPU form of `input` with the tunables in force.
    pub fn build(
        input: &WaveTickInput,
        fdtd: &FdtdParams,
        materials: &MaterialPalette,
        phosphor: &PhosphorTuning,
    ) -> Self {
        let sim_params = (0..input.substeps)
            .map(|i| input.sim_params(fdtd, i))
            .collect();
        Self {
            tick: input.tick,
            grid_size: input.grid_size,
            window_origin: input.window_origin,
            first_substep: input.first_substep,
            entered: input.entered.clone(),
            streamed: input.streamed.clone(),
            base_params: SimParams {
                emitter_count: 0,
                ..input.sim_params(fdtd, 0)
            },
            sim_params,
            emitter_width: input.emitter_width,
            emitters: input.emitters.clone(),
            palette: GpuPalette::build(
                materials,
                input.timing.courant,
                fdtd.wall_ref_wavelength_cells,
            ),
            phosphor: input.phosphor_params(phosphor, materials),
            listeners: input.listeners.clone(),
        }
    }

    /// A whole-window refill at this tick's origin, replacing its strips (used
    /// when earlier ticks had to be dropped), and a whole upload of its ghost
    /// slices (the dropped ticks' changes are lost).
    pub fn refill_whole_window(&mut self) {
        self.entered = vec![ClearRect {
            origin: self.window_origin.0,
            size: bevy::math::UVec2::splat(self.grid_size),
            grid_size: self.grid_size,
            _pad: [0; 3],
        }];
        if let Some(g) = self.streamed.as_mut().and_then(|s| s.ghosts.as_mut()) {
            g.changed = vec![CellRect::window(g.origin, g.size)];
        }
    }
}

/// A contiguous run of cells copied from a staging buffer into the material
/// (or ghost) buffer (both in cells, i.e. `u32`s).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterialCopy {
    /// First cell in [`PackedFrame::material`].
    pub src: u32,
    /// First storage index in the material buffer.
    pub dst: u32,
    /// Cells.
    pub len: u32,
}

/// One step of a frame's GPU work, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveOp {
    /// Copy `count` [`MaterialCopy`]s starting at `first` (outside a compute pass).
    CopyMaterial {
        /// First entry of [`PackedFrame::material_copies`].
        first: u32,
        /// Number of entries.
        count: u32,
    },
    /// Copy `count` ghost-slice runs starting at `first` from the ghost
    /// staging buffer into the ghost buffer (outside a compute pass, P2-10).
    CopyGhost {
        /// First entry of [`PackedFrame::ghost_copies`].
        first: u32,
        /// Number of entries.
        count: u32,
    },
    /// FDTD `clear_rect` of rectangle `rect`, through the bind group whose
    /// `state_out` is state buffer `current`.
    ClearField {
        /// Index into [`PackedFrame::rects`] (its uniform slot).
        rect: u32,
        /// State buffer holding the current field (0 or 1).
        current: u8,
    },
    /// Phosphor `clear_rect` of rectangle `rect`.
    ClearPhosphor {
        /// Index into [`PackedFrame::rects`].
        rect: u32,
    },
    /// `zero_solid` after an in-place material resample (P2-09): the
    /// field of every solid cell is zeroed, through the bind group whose
    /// `state_out` is state buffer `current`.
    ZeroSolid {
        /// Index into [`PackedFrame::sim_params`] (a slot of its own, with
        /// an all-inactive emitter row).
        slot: u32,
        /// State buffer holding the current field (0 or 1).
        current: u8,
    },
    /// Zero the envelope buffer (outside a compute pass).
    ClearEnvelope,
    /// One FDTD substep with `SimParams` slot `slot`, reading state buffer
    /// `src` and writing the other.
    Step {
        /// Index into [`PackedFrame::sim_params`].
        slot: u32,
        /// State buffer read (0 or 1).
        src: u8,
    },
    /// One phosphor update with `PhosphorParams` slot `slot`.
    Phosphor {
        /// Index into [`PackedFrame::phosphor`].
        slot: u32,
    },
    /// Zero the listener bank (outside a compute pass): before the frame's
    /// first [`WaveOp::SampleListeners`], so the bank read back after the
    /// frame holds the frame's peaks (P3-02).
    ClearListeners,
    /// `sample_listeners` after a substep, with `ListenerStep` slot `slot`,
    /// reading state buffer `field` (the one the substep wrote).
    SampleListeners {
        /// Index into [`PackedFrame::listener_steps`].
        slot: u32,
        /// State buffer holding the field after the substep (0 or 1).
        field: u8,
    },
}

/// The ticks of one rendered frame, flattened for upload.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PackedFrame {
    /// Window side `n` (0 for an empty frame).
    pub grid_size: u32,
    /// Palette of the frame's last tick.
    pub palette: GpuPalette,
    /// Every substep's uniform, frame-global `substep` index (plus one slot
    /// per [`WaveOp::ZeroSolid`]).
    pub sim_params: Vec<SimParams>,
    /// Emitters per row for the whole frame (the widest tick's).
    pub emitter_width: u32,
    /// `sim_params.len() * emitter_width` samples, `[substep][emitter]`.
    pub emitters: Vec<GpuEmitter>,
    /// Every clear rectangle, one uniform slot each.
    pub rects: Vec<ClearRect>,
    /// Packed cells (`gpu::pack_cell`) of every rectangle, rectangle by
    /// rectangle, row-major within each.
    pub material: Vec<u32>,
    /// Where each run of [`Self::material`] goes.
    pub material_copies: Vec<MaterialCopy>,
    /// Packed ghost cells (`ghost::pack_ghost`) of every changed ghost
    /// rectangle, row-major within each (P2-10).
    pub ghost: Vec<u32>,
    /// Where each run of [`Self::ghost`] goes in the ghost buffer
    /// (`ghost_size²` cells, toroidal order on ghost coordinates).
    pub ghost_copies: Vec<MaterialCopy>,
    /// One phosphor uniform per tick.
    pub phosphor: Vec<PhosphorParams>,
    /// Every tick's listener sites, tick after tick (P3-02).
    pub listeners: Vec<GpuListener>,
    /// One listener uniform per sampled substep.
    pub listener_steps: Vec<ListenerStep>,
    /// The work, in order.
    pub ops: Vec<WaveOp>,
}

impl PackedFrame {
    /// Flatten `ticks` (in tick order). `current` is the state buffer that
    /// holds the field before the frame; the returned frame leaves it in
    /// [`PackedFrame::current_after`]'s buffer.
    pub fn pack(ticks: &[GpuTick], source: &WaveWorldSource, current: u8) -> (Self, u8) {
        let Some(last) = ticks.last() else {
            return (Self::default(), current);
        };
        let n = last.grid_size;
        let width = ticks.iter().map(|t| t.emitter_width).max().unwrap_or(0);
        let mut frame = Self {
            grid_size: n,
            palette: last.palette,
            emitter_width: width,
            ..Default::default()
        };
        let mut current = current;
        // The bank holds the frame's peaks: cleared once, before the first sample.
        if ticks
            .iter()
            .any(|t| !t.listeners.is_empty() && !t.sim_params.is_empty())
        {
            frame.ops.push(WaveOp::ClearListeners);
        }
        for tick in ticks {
            debug_assert_eq!(tick.grid_size, n, "grid size changed within a frame");
            // Scrolled-in strips: new material, field at rest, phosphor dark.
            // A streamed resample replaces the whole window's material, the
            // strips' included.
            let first_copy = frame.material_copies.len() as u32;
            let first_rect = frame.rects.len() as u32;
            let resample = tick.streamed.as_ref().filter(|s| s.resampled);
            for rect in &tick.entered {
                match (&tick.streamed, resample) {
                    (_, Some(_)) => {}
                    (Some(s), None) => frame.push_material(rect, |c| s.cell(c, n)),
                    (None, None) => frame.push_material(rect, |c| source.cell(c)),
                }
                frame.rects.push(*rect);
            }
            if let Some(s) = resample {
                frame.push_window(&s.window);
            } else if let Some(s) = &tick.streamed {
                // Overlay patches (P3-06a): material only, the field kept.
                for rect in &s.patched {
                    frame.push_patch(rect, s, n);
                }
            }
            let copies = frame.material_copies.len() as u32 - first_copy;
            if copies > 0 {
                frame.ops.push(WaveOp::CopyMaterial {
                    first: first_copy,
                    count: copies,
                });
            }
            if let Some(g) = tick.streamed.as_ref().and_then(|s| s.ghosts.as_ref()) {
                let first = frame.ghost_copies.len() as u32;
                for rect in &g.changed {
                    frame.push_ghost(rect, g);
                }
                let count = frame.ghost_copies.len() as u32 - first;
                if count > 0 {
                    frame.ops.push(WaveOp::CopyGhost { first, count });
                }
            }
            for rect in first_rect..frame.rects.len() as u32 {
                frame.ops.push(WaveOp::ClearField { rect, current });
                frame.ops.push(WaveOp::ClearPhosphor { rect });
            }
            if resample.is_some() {
                let slot = frame.push_params(tick.base_params, width);
                frame.ops.push(WaveOp::ZeroSolid { slot, current });
            }
            frame.ops.push(WaveOp::ClearEnvelope);
            let first_listener = frame.listeners.len() as u32;
            let listeners = tick.listeners.len().min(MAX_LISTENERS);
            frame
                .listeners
                .extend_from_slice(&tick.listeners[..listeners]);
            // Substeps, ping-ponging the state buffers.
            let w = tick.emitter_width as usize;
            for (i, params) in tick.sim_params.iter().enumerate() {
                let slot = frame.sim_params.len() as u32;
                frame.sim_params.push(SimParams {
                    substep: slot,
                    emitter_count: width,
                    ..*params
                });
                let row = &tick.emitters[i * w..(i + 1) * w];
                frame.emitters.extend_from_slice(row);
                frame.emitters.extend(std::iter::repeat_n(
                    GpuEmitter::default(),
                    (width as usize) - w,
                ));
                frame.ops.push(WaveOp::Step { slot, src: current });
                current ^= 1;
                if listeners > 0 {
                    let slot = frame.listener_steps.len() as u32;
                    frame.listener_steps.push(ListenerStep::new(
                        first_listener,
                        listeners as u32,
                        tick.first_substep + i as u64,
                        tick.tick,
                    ));
                    frame.ops.push(WaveOp::SampleListeners {
                        slot,
                        field: current,
                    });
                }
            }
            let slot = frame.phosphor.len() as u32;
            frame.phosphor.push(tick.phosphor);
            frame.ops.push(WaveOp::Phosphor { slot });
        }
        (frame, current)
    }

    /// A `SimParams` slot of its own (not a substep) with an all-inactive
    /// emitter row, so slot and emitter row indices stay equal.
    fn push_params(&mut self, params: SimParams, width: u32) -> u32 {
        let slot = self.sim_params.len() as u32;
        self.sim_params.push(SimParams {
            substep: slot,
            emitter_count: width,
            ..params
        });
        self.emitters
            .extend(std::iter::repeat_n(GpuEmitter::default(), width as usize));
        slot
    }

    /// The whole window's material, already in toroidal storage order: one copy.
    fn push_window(&mut self, window: &[Cell]) {
        let src = self.material.len() as u32;
        self.material.extend(window.iter().map(|&c| pack_cell(c)));
        push_copy(&mut self.material_copies, src, 0, window.len() as u32);
    }

    fn push_material(&mut self, rect: &ClearRect, cell: impl Fn(CellCoord) -> Cell) {
        push_rect(
            &mut self.material,
            &mut self.material_copies,
            CellRect::new(CellCoord(rect.origin), rect.size.x, rect.size.y),
            rect.grid_size,
            |c| pack_cell(cell(c)),
        );
    }

    /// The cells of an overlay patch (world coordinates, inside the window).
    fn push_patch(&mut self, rect: &CellRect, s: &StreamedMaterial, n: u32) {
        push_rect(
            &mut self.material,
            &mut self.material_copies,
            *rect,
            n,
            |c| pack_cell(s.cell(c, n)),
        );
    }

    /// The ghost cells of `rect` (ghost coordinates, inside the window).
    fn push_ghost(&mut self, rect: &CellRect, g: &GhostSlices) {
        push_rect(
            &mut self.ghost,
            &mut self.ghost_copies,
            *rect,
            g.size,
            |c| {
                let i = c.toroidal_index(g.size);
                pack_ghost(g.above[i], g.below[i])
            },
        );
    }

    /// Whether the frame has nothing to do.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

/// Stage the cells of `rect` (row-major) into `staging` and the copies that
/// put each row at its toroidal storage indices of an `n x n` buffer.
fn push_rect(
    staging: &mut Vec<u32>,
    copies: &mut Vec<MaterialCopy>,
    rect: CellRect,
    n: u32,
    cell: impl Fn(CellCoord) -> u32,
) {
    let n = n as i32;
    let (w, h) = (rect.width as i32, rect.height as i32);
    let o = rect.min.0;
    for y in 0..h {
        let wy = o.y + y;
        let src_row = staging.len() as u32;
        staging.extend((0..w).map(|x| cell(CellCoord::new(o.x + x, wy))));
        let sy = wy.rem_euclid(n);
        let sx = o.x.rem_euclid(n);
        let first = w.min(n - sx);
        push_copy(copies, src_row, (sy * n + sx) as u32, first as u32);
        if first < w {
            push_copy(
                copies,
                src_row + first as u32,
                (sy * n) as u32,
                (w - first) as u32,
            );
        }
    }
}

/// Append a copy, merging it into the previous one when both runs continue.
fn push_copy(copies: &mut Vec<MaterialCopy>, src: u32, dst: u32, len: u32) {
    if let Some(last) = copies.last_mut()
        && last.src + last.len == src
        && last.dst + last.len == dst
    {
        last.len += len;
        return;
    }
    copies.push(MaterialCopy { src, dst, len });
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{IVec2, UVec2};
    use pinger_core::Cell;

    fn rect(origin: IVec2, size: UVec2, n: u32) -> ClearRect {
        ClearRect {
            origin,
            size,
            grid_size: n,
            _pad: [0; 3],
        }
    }

    /// A world whose packed cell encodes its coordinates, so copies can be checked.
    fn coded_world() -> WaveWorldSource {
        WaveWorldSource::new(|c: CellCoord| Cell {
            material: (c.0.x.rem_euclid(251)) as u8,
            density: (c.0.y.rem_euclid(241)) as u8,
        })
    }

    fn tick(n: u32, substeps: u32, width: u32, entered: Vec<ClearRect>) -> GpuTick {
        GpuTick {
            tick: 1,
            grid_size: n,
            window_origin: CellCoord::new(0, 0),
            first_substep: 0,
            entered,
            streamed: None,
            base_params: SimParams {
                grid_size: n,
                solid_density_min: 128,
                ..Default::default()
            },
            sim_params: (0..substeps)
                .map(|i| SimParams {
                    substep: i,
                    emitter_count: width,
                    grid_size: n,
                    ..Default::default()
                })
                .collect(),
            emitter_width: width,
            emitters: (0..substeps * width)
                .map(|i| GpuEmitter {
                    amplitude: i as f32 + 1.0,
                    radius: 1.0,
                    ..Default::default()
                })
                .collect(),
            palette: GpuPalette::default(),
            phosphor: PhosphorParams::default(),
            listeners: Vec::new(),
        }
    }

    /// Applying the copies to a material buffer gives exactly the world's
    /// cells inside every rectangle (toroidally addressed), and touches nothing else.
    #[test]
    fn material_copies_land_at_toroidal_indices() {
        let n = 16u32;
        let world = coded_world();
        for (origin, size) in [
            (IVec2::new(0, 0), UVec2::splat(n)),
            (IVec2::new(-5, 7), UVec2::splat(n)),
            (IVec2::new(13, -2), UVec2::new(5, n)),
            (IVec2::new(-20, 30), UVec2::new(n, 3)),
        ] {
            let r = rect(origin, size, n);
            let (frame, _) = PackedFrame::pack(&[tick(n, 0, 0, vec![r])], &world, 0);
            let mut buf = vec![u32::MAX; (n * n) as usize];
            for c in &frame.material_copies {
                let src = &frame.material[c.src as usize..(c.src + c.len) as usize];
                buf[c.dst as usize..(c.dst + c.len) as usize].copy_from_slice(src);
                assert!(c.dst + c.len <= n * n);
            }
            let mut expect = vec![u32::MAX; (n * n) as usize];
            for y in 0..size.y as i32 {
                for x in 0..size.x as i32 {
                    let at = CellCoord::new(origin.x + x, origin.y + y);
                    expect[at.toroidal_index(n)] = pack_cell(world.cell(at));
                }
            }
            assert_eq!(buf, expect, "rect at {origin} size {size}");
        }
        // A window at a multiple of n is one contiguous copy.
        let (frame, _) = PackedFrame::pack(
            &[tick(n, 0, 0, vec![rect(IVec2::ZERO, UVec2::splat(n), n)])],
            &world,
            0,
        );
        assert_eq!(frame.material_copies.len(), 1);
    }

    #[test]
    fn ops_order_and_ping_pong() {
        let n = 16;
        let strip = rect(IVec2::new(16, 0), UVec2::new(1, n), n);
        let ticks = [tick(n, 3, 2, vec![strip]), tick(n, 2, 1, vec![])];
        let (frame, after) = PackedFrame::pack(&ticks, &coded_world(), 1);
        use WaveOp::*;
        assert_eq!(
            frame.ops,
            vec![
                // A one-column strip is one copy per row.
                CopyMaterial {
                    first: 0,
                    count: 16
                },
                ClearField {
                    rect: 0,
                    current: 1
                },
                ClearPhosphor { rect: 0 },
                ClearEnvelope,
                Step { slot: 0, src: 1 },
                Step { slot: 1, src: 0 },
                Step { slot: 2, src: 1 },
                Phosphor { slot: 0 },
                ClearEnvelope,
                Step { slot: 3, src: 0 },
                Step { slot: 4, src: 1 },
                Phosphor { slot: 1 },
            ]
        );
        // Five substeps from buffer 1 leave the field in buffer 0.
        assert_eq!(after, 0);
        // Frame-global substep rows, padded to the widest tick.
        assert_eq!(frame.emitter_width, 2);
        assert_eq!(frame.emitters.len(), 5 * 2);
        for (i, p) in frame.sim_params.iter().enumerate() {
            assert_eq!(p.substep, i as u32);
            assert_eq!(p.emitter_count, 2);
        }
        // Tick 2's single emitter per row comes first, then padding.
        assert_eq!(frame.emitters[6].amplitude, 1.0);
        assert!(!frame.emitters[7].is_active());
        assert_eq!(frame.emitters[8].amplitude, 2.0);
        // Tick 1's rows are copied unchanged.
        assert_eq!(frame.emitters[..6], ticks[0].emitters[..]);
    }

    /// Apply a frame's material copies to `buf` (what `dispatch_wave` does).
    fn apply_copies(frame: &PackedFrame, buf: &mut [u32]) {
        for c in &frame.material_copies {
            let src = &frame.material[c.src as usize..(c.src + c.len) as usize];
            buf[c.dst as usize..(c.dst + c.len) as usize].copy_from_slice(src);
        }
    }

    /// Streamed ticks (P2-09) take their strips from the snapshot, not the
    /// world source; a resample uploads the whole snapshot in one copy and
    /// zeroes solid cells in a slot of its own, keeping emitter rows aligned.
    #[test]
    fn streamed_strips_and_resamples() {
        use std::sync::Arc;
        let n = 16u32;
        let origin = CellCoord::new(3, -2);
        // A snapshot that differs from the coded world everywhere.
        let snapshot: Vec<Cell> = (0..(n * n) as usize)
            .map(|i| Cell {
                material: 3,
                density: (i % 256) as u8,
            })
            .collect();
        let streamed = |resampled| StreamedMaterial {
            window: Arc::new(snapshot.clone()),
            resampled,
            patched: Vec::new(),
            ghosts: None,
        };
        // A scroll strip from the snapshot.
        let strip = rect(IVec2::new(origin.0.x + 15, origin.0.y), UVec2::new(1, n), n);
        let mut t = tick(n, 2, 1, vec![strip]);
        t.window_origin = origin;
        t.streamed = Some(streamed(false));
        let (frame, _) = PackedFrame::pack(&[t.clone()], &coded_world(), 0);
        let mut buf = vec![u32::MAX; (n * n) as usize];
        apply_copies(&frame, &mut buf);
        for y in 0..n as i32 {
            let at = CellCoord::new(origin.0.x + 15, origin.0.y + y);
            let i = at.toroidal_index(n);
            assert_eq!(buf[i], pack_cell(snapshot[i]));
        }
        assert_eq!(buf.iter().filter(|&&v| v != u32::MAX).count(), n as usize);
        assert!(
            !frame
                .ops
                .iter()
                .any(|o| matches!(o, WaveOp::ZeroSolid { .. }))
        );

        // A resample with the same strip: one whole-window copy, the strip
        // still cleared, then `zero_solid` on the current buffer.
        t.streamed = Some(streamed(true));
        let (frame, after) = PackedFrame::pack(&[t.clone()], &coded_world(), 1);
        assert_eq!(
            frame.material_copies,
            vec![MaterialCopy {
                src: 0,
                dst: 0,
                len: n * n
            }]
        );
        let mut buf = vec![u32::MAX; (n * n) as usize];
        apply_copies(&frame, &mut buf);
        let want: Vec<u32> = snapshot.iter().map(|&c| pack_cell(c)).collect();
        assert_eq!(buf, want);
        use WaveOp::*;
        assert_eq!(
            frame.ops,
            vec![
                CopyMaterial { first: 0, count: 1 },
                ClearField {
                    rect: 0,
                    current: 1
                },
                ClearPhosphor { rect: 0 },
                ZeroSolid {
                    slot: 0,
                    current: 1
                },
                ClearEnvelope,
                Step { slot: 1, src: 1 },
                Step { slot: 2, src: 0 },
                Phosphor { slot: 0 },
            ]
        );
        // The zero slot carries the base params and an inactive emitter row;
        // the substeps' rows follow it.
        assert_eq!(after, 1);
        assert_eq!(frame.sim_params.len(), 3);
        assert_eq!(frame.sim_params[0].solid_density_min, 128);
        assert_eq!(frame.sim_params[0].grid_size, n);
        for (i, p) in frame.sim_params.iter().enumerate() {
            assert_eq!(p.substep, i as u32);
        }
        assert_eq!(frame.emitters.len(), 3);
        assert!(!frame.emitters[0].is_active());
        assert_eq!(frame.emitters[1..], t.emitters[..]);
    }

    /// Overlay patches (P3-06a): the patched rectangle's material lands at
    /// its toroidal indices (wrapping the storage edge), with no clear of the
    /// field or the phosphor and no `zero_solid`; a resample ignores them.
    #[test]
    fn overlay_patches_copy_material_in_place() {
        use std::sync::Arc;
        let n = 16u32;
        let origin = CellCoord::new(3, -2);
        let snapshot: Vec<Cell> = (0..(n * n) as usize)
            .map(|i| Cell {
                material: 5,
                density: (i % 100) as u8,
            })
            .collect();
        // 4 x 3 cells across the storage edge in x (world x 14..18, storage 14, 15, 0, 1).
        let patch = CellRect::new(CellCoord::new(14, 1), 4, 3);
        let mut t = tick(n, 1, 1, Vec::new());
        t.window_origin = origin;
        t.streamed = Some(StreamedMaterial {
            window: Arc::new(snapshot.clone()),
            resampled: false,
            patched: vec![patch],
            ghosts: None,
        });
        let (frame, _) = PackedFrame::pack(&[t.clone()], &coded_world(), 0);
        let mut buf = vec![u32::MAX; (n * n) as usize];
        apply_copies(&frame, &mut buf);
        for y in 1..4 {
            for x in 14..18 {
                let i = CellCoord::new(x, y).toroidal_index(n);
                assert_eq!(buf[i], pack_cell(snapshot[i]), "({x}, {y})");
            }
        }
        assert_eq!(buf.iter().filter(|&&v| v != u32::MAX).count(), 12);
        use WaveOp::*;
        assert_eq!(
            frame.ops,
            vec![
                CopyMaterial { first: 0, count: 6 },
                ClearEnvelope,
                Step { slot: 0, src: 0 },
                Phosphor { slot: 0 },
            ]
        );
        // With a resample the whole window goes up once; the patch is moot.
        if let Some(s) = t.streamed.as_mut() {
            s.resampled = true;
        }
        let (frame, _) = PackedFrame::pack(&[t], &coded_world(), 0);
        assert_eq!(frame.material_copies.len(), 1);
        assert_eq!(frame.material.len(), (n * n) as usize);
    }

    /// Ghost slices (P2-10): only the changed rectangles are uploaded, each
    /// cell at its toroidal ghost index as `pack_ghost(above, below)`, before
    /// the tick's phosphor update; a refill after dropped ticks uploads all.
    #[test]
    fn ghost_rects_land_at_toroidal_ghost_indices() {
        use std::sync::Arc;
        let n = 16u32;
        let m = n / 2;
        let g0 = CellCoord::new(-3, 5);
        let cell = |i: usize, salt: u8| Cell {
            material: (i % 5) as u8,
            density: (i as u8).wrapping_mul(7).wrapping_add(salt),
        };
        let above: Vec<Cell> = (0..(m * m) as usize).map(|i| cell(i, 0)).collect();
        let below: Vec<Cell> = (0..(m * m) as usize).map(|i| cell(i, 101)).collect();
        // A scroll's strips: one column wrapping the storage edge, one row.
        let changed = vec![
            CellRect::new(CellCoord::new(g0.0.x + 7, g0.0.y), 1, m),
            CellRect::new(CellCoord::new(g0.0.x, g0.0.y + 2), m, 1),
        ];
        let ghosts = GhostSlices {
            size: m,
            origin: g0,
            depth: 3080.0,
            above: Arc::new(above.clone()),
            below: Arc::new(below.clone()),
            changed: changed.clone(),
            generation: 4,
        };
        let mut t = tick(n, 1, 0, vec![]);
        t.streamed = Some(StreamedMaterial {
            window: Arc::new(vec![Cell::WATER; (n * n) as usize]),
            resampled: false,
            patched: Vec::new(),
            ghosts: Some(ghosts),
        });
        let apply = |frame: &PackedFrame| {
            let mut buf = vec![u32::MAX; (m * m) as usize];
            for c in &frame.ghost_copies {
                let src = &frame.ghost[c.src as usize..(c.src + c.len) as usize];
                buf[c.dst as usize..(c.dst + c.len) as usize].copy_from_slice(src);
            }
            buf
        };
        let (frame, _) = PackedFrame::pack(std::slice::from_ref(&t), &coded_world(), 0);
        let buf = apply(&frame);
        let mut want = vec![u32::MAX; (m * m) as usize];
        for r in &changed {
            for y in 0..r.height as i32 {
                for x in 0..r.width as i32 {
                    let i = CellCoord::new(r.min.0.x + x, r.min.0.y + y).toroidal_index(m);
                    want[i] = pack_ghost(above[i], below[i]);
                }
            }
        }
        assert_eq!(buf, want);
        use WaveOp::*;
        assert_eq!(
            frame.ops,
            vec![
                CopyGhost {
                    first: 0,
                    count: frame.ghost_copies.len() as u32
                },
                ClearEnvelope,
                Step { slot: 0, src: 0 },
                Phosphor { slot: 0 },
            ]
        );
        // Dropped ticks: the refill uploads the whole ghost window.
        t.refill_whole_window();
        let (frame, _) = PackedFrame::pack(std::slice::from_ref(&t), &coded_world(), 0);
        let all: Vec<u32> = above
            .iter()
            .zip(&below)
            .map(|(&a, &b)| pack_ghost(a, b))
            .collect();
        assert_eq!(apply(&frame), all);
        // Nothing changed: nothing uploaded.
        if let Some(g) = t.streamed.as_mut().and_then(|s| s.ghosts.as_mut()) {
            g.changed.clear();
        }
        t.entered.clear();
        let (frame, _) = PackedFrame::pack(std::slice::from_ref(&t), &coded_world(), 0);
        assert!(frame.ghost_copies.is_empty() && frame.ghost.is_empty());
    }

    /// Listener sampling (P3-02): the bank is cleared once, before the
    /// frame's first substep; every substep of a tick with listeners is
    /// followed by a sample of the buffer it wrote, with that tick's sites
    /// and absolute substep; ticks without listeners sample nothing.
    #[test]
    fn listener_samples_follow_every_substep() {
        let n = 16;
        let sites = |ids: &[u32]| -> Vec<GpuListener> {
            ids.iter()
                .map(|&id| {
                    GpuListener::resolve(
                        id,
                        bevy::math::Vec2::splat(4.0),
                        CellCoord::new(0, 0),
                        n,
                        0,
                    )
                })
                .collect()
        };
        let mut a = tick(n, 2, 1, vec![]);
        a.tick = 7;
        a.first_substep = 40;
        a.listeners = sites(&[3, 5]);
        let mut b = tick(n, 1, 1, vec![]);
        b.tick = 8;
        b.first_substep = 42;
        let mut c = tick(n, 2, 1, vec![]);
        c.tick = 9;
        c.first_substep = 43;
        c.listeners = sites(&[5]);
        let (frame, after) = PackedFrame::pack(&[a, b, c], &coded_world(), 0);
        use WaveOp::*;
        assert_eq!(
            frame.ops,
            vec![
                ClearListeners,
                ClearEnvelope,
                Step { slot: 0, src: 0 },
                SampleListeners { slot: 0, field: 1 },
                Step { slot: 1, src: 1 },
                SampleListeners { slot: 1, field: 0 },
                Phosphor { slot: 0 },
                ClearEnvelope,
                Step { slot: 2, src: 0 },
                Phosphor { slot: 1 },
                ClearEnvelope,
                Step { slot: 3, src: 1 },
                SampleListeners { slot: 2, field: 0 },
                Step { slot: 4, src: 0 },
                SampleListeners { slot: 3, field: 1 },
                Phosphor { slot: 2 },
            ]
        );
        assert_eq!(after, 1);
        assert_eq!(
            frame.listeners.iter().map(|l| l.id).collect::<Vec<_>>(),
            [3, 5, 5]
        );
        let steps: Vec<(u32, u32, u64, u64)> = frame
            .listener_steps
            .iter()
            .map(|s| (s.first, s.count, s.substep(), s.tick()))
            .collect();
        assert_eq!(
            steps,
            [(0, 2, 40, 7), (0, 2, 41, 7), (2, 1, 43, 9), (2, 1, 44, 9)]
        );
        // No listeners, or only paused ticks: no clear, no samples.
        let (frame, _) = PackedFrame::pack(&[tick(n, 2, 0, vec![])], &coded_world(), 0);
        assert!(
            !frame
                .ops
                .iter()
                .any(|o| matches!(o, ClearListeners | SampleListeners { .. }))
        );
        let mut paused = tick(n, 0, 0, vec![]);
        paused.listeners = sites(&[1]);
        let (frame, _) = PackedFrame::pack(&[paused], &coded_world(), 0);
        assert!(!frame.ops.contains(&ClearListeners));
    }

    #[test]
    fn empty_and_paused_frames() {
        let (frame, after) = PackedFrame::pack(&[], &coded_world(), 1);
        assert!(frame.is_empty());
        assert_eq!(after, 1);
        // A paused tick still clears the envelope and runs the phosphor (with dt 0).
        let (frame, after) = PackedFrame::pack(&[tick(16, 0, 0, vec![])], &coded_world(), 0);
        assert_eq!(
            frame.ops,
            vec![WaveOp::ClearEnvelope, WaveOp::Phosphor { slot: 0 }]
        );
        assert_eq!(after, 0);
    }
}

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
//! refilled, the envelope is zeroed, the tick's substeps run, and the
//! phosphor runs **once per tick** with the tick's simulated seconds. So the
//! display does not depend on the render frame rate, and it matches what the
//! CPU backend (P1-12) computes per tick.

use pinger_acoustics::fdtd::FdtdParams;
use pinger_acoustics::gpu::{ClearRect, GpuEmitter, GpuPalette, SimParams, pack_cell};
use pinger_acoustics::phosphor::{PhosphorParams, PhosphorTuning};
use pinger_core::{CellCoord, MaterialPalette};

use super::WaveTickInput;
use super::window::WaveWorldSource;

/// One fixed tick, ready for the GPU.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuTick {
    /// Fixed tick this came from.
    pub tick: u64,
    /// Window side `n`.
    pub grid_size: u32,
    /// Window origin after this tick's move.
    pub window_origin: CellCoord,
    /// Rectangles that entered the window this tick: clear and refill first.
    pub entered: Vec<ClearRect>,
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
            entered: input.entered.clone(),
            sim_params,
            emitter_width: input.emitter_width,
            emitters: input.emitters.clone(),
            palette: GpuPalette::build(
                materials,
                input.timing.courant,
                fdtd.wall_ref_wavelength_cells,
            ),
            phosphor: PhosphorParams::build(
                phosphor,
                materials,
                &input.timing,
                input.sim_dt,
                input.listener_pos,
                input.window_origin,
                input.grid_size,
            ),
        }
    }

    /// A whole-window refill at this tick's origin, replacing its strips (used
    /// when earlier ticks had to be dropped).
    pub fn refill_whole_window(&mut self) {
        self.entered = vec![ClearRect {
            origin: self.window_origin.0,
            size: bevy::math::UVec2::splat(self.grid_size),
            grid_size: self.grid_size,
            _pad: [0; 3],
        }];
    }
}

/// A contiguous run of cells copied from the material staging buffer into
/// the material buffer (both in cells, i.e. `u32`s).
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
}

/// The ticks of one rendered frame, flattened for upload.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PackedFrame {
    /// Window side `n` (0 for an empty frame).
    pub grid_size: u32,
    /// Palette of the frame's last tick.
    pub palette: GpuPalette,
    /// Every substep's uniform, frame-global `substep` index.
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
    /// One phosphor uniform per tick.
    pub phosphor: Vec<PhosphorParams>,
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
        for tick in ticks {
            debug_assert_eq!(tick.grid_size, n, "grid size changed within a frame");
            // Scrolled-in strips: new material, field at rest, phosphor dark.
            let first_copy = frame.material_copies.len() as u32;
            let first_rect = frame.rects.len() as u32;
            for rect in &tick.entered {
                frame.push_material(rect, source);
                frame.rects.push(*rect);
            }
            let copies = frame.material_copies.len() as u32 - first_copy;
            if copies > 0 {
                frame.ops.push(WaveOp::CopyMaterial {
                    first: first_copy,
                    count: copies,
                });
            }
            for rect in first_rect..frame.rects.len() as u32 {
                frame.ops.push(WaveOp::ClearField { rect, current });
                frame.ops.push(WaveOp::ClearPhosphor { rect });
            }
            frame.ops.push(WaveOp::ClearEnvelope);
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
            }
            let slot = frame.phosphor.len() as u32;
            frame.phosphor.push(tick.phosphor);
            frame.ops.push(WaveOp::Phosphor { slot });
        }
        (frame, current)
    }

    fn push_material(&mut self, rect: &ClearRect, source: &WaveWorldSource) {
        let n = rect.grid_size as i32;
        let (w, h) = (rect.size.x as i32, rect.size.y as i32);
        for y in 0..h {
            let wy = rect.origin.y + y;
            let src_row = self.material.len() as u32;
            self.material.extend(
                (0..w).map(|x| pack_cell(source.cell(CellCoord::new(rect.origin.x + x, wy)))),
            );
            let sy = wy.rem_euclid(n);
            let sx = rect.origin.x.rem_euclid(n);
            let first = w.min(n - sx);
            self.push_copy(src_row, (sy * n + sx) as u32, first as u32);
            if first < w {
                self.push_copy(src_row + first as u32, (sy * n) as u32, (w - first) as u32);
            }
        }
    }

    /// Append a copy, merging it into the previous one when both runs continue.
    fn push_copy(&mut self, src: u32, dst: u32, len: u32) {
        if let Some(last) = self.material_copies.last_mut()
            && last.src + last.len == src
            && last.dst + last.len == dst
        {
            last.len += len;
            return;
        }
        self.material_copies.push(MaterialCopy { src, dst, len });
    }

    /// Whether the frame has nothing to do.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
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
            entered,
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

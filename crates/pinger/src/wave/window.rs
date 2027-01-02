//! The toroidal wave window (ADR 0003): where it is, what it follows, and
//! which world it is filled from.

use std::sync::Arc;

use bevy::prelude::*;
use pinger_acoustics::fdtd::WaveGrid;
use pinger_acoustics::fixtures::test_cavern;
use pinger_acoustics::ghost::{GhostInput, GhostWindow};
use pinger_acoustics::gpu::{ClearRect, is_solid, solid_density_min};
use pinger_core::{Cell, CellCoord, StableHasher};
use pinger_trench::window::CellRect;

use super::WaveSimSettings;
use crate::trench::GhostSlices;

/// The entity the wave window centres on and pings fire from: the sub (phase 2),
/// or the sandbox camera (P1-08b). At most one should exist.
///
/// Authoritative data, not a `Transform` (`docs/architecture.md`): its owner
/// updates it in `FixedUpdate` before [`super::WaveSystems::Window`].
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct WaveFocus {
    /// Position in world metres (`x` east, `y` north).
    pub pos: Vec2,
    /// Facing (any non-zero vector; normalised where used). A Sweep fires
    /// along it, turned by the command's `aim_deg`.
    pub heading: Vec2,
    /// Depth in metres, positive down: the trench slice the window shows
    /// (P2-09 resamples it as this changes). The phase-1 sandbox is flat and
    /// leaves it at 0.
    pub depth: f32,
}

impl WaveFocus {
    /// A focus at `pos` facing east (`+x`).
    pub fn at(pos: Vec2) -> Self {
        Self {
            pos,
            heading: Vec2::X,
            depth: 0.0,
        }
    }
}

/// Where the wave window is, and which strips entered it this tick.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct WaveWindow {
    /// World cell of the window's logical `(0, 0)` corner.
    pub origin: CellCoord,
    /// Rectangles of world cells that entered the window this tick (to be
    /// cleared and refilled from [`WaveWorldSource`]). On the first tick, and
    /// after the world source changes, this is the whole window.
    pub entered: Vec<ClearRect>,
    /// [`WaveWorldSource::generation`] the window was last filled from
    /// (`None` before the first tick).
    pub filled_from: Option<u64>,
}

impl Default for WaveWindow {
    fn default() -> Self {
        Self {
            // The test cavern fits a window at the origin exactly.
            origin: pinger_acoustics::fixtures::TestCavern::WINDOW_ORIGIN,
            entered: Vec::new(),
            filled_from: None,
        }
    }
}

impl WaveWindow {
    /// Window origin that centres an `n`-cell window on world point `pos`.
    pub fn origin_for(pos: Vec2, n: u32) -> CellCoord {
        let half = (n / 2) as i32;
        let c = CellCoord::from_world(pos);
        CellCoord::new(c.0.x - half, c.0.y - half)
    }

    /// World-metre centre of the window.
    pub fn centre(&self, n: u32) -> Vec2 {
        let half = (n / 2) as i32;
        CellCoord::new(self.origin.0.x + half, self.origin.0.y + half)
            .0
            .as_vec2()
            * pinger_core::units::CELL_SIZE_M
    }

    /// Move to `new` for a world of generation `generation`, recording the
    /// strips that entered.
    pub fn move_to(&mut self, new: CellCoord, generation: u64, n: u32) {
        self.entered = if self.filled_from == Some(generation) {
            ClearRect::scroll_strips(self.origin, new, n)
        } else {
            vec![ClearRect {
                origin: new.0,
                size: UVec2::splat(n),
                grid_size: n,
                _pad: [0; 3],
            }]
        };
        self.origin = new;
        self.filled_from = Some(generation);
    }

    /// Feed the window's state into a determinism checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_i64(i64::from(self.origin.0.x))
            .write_i64(i64::from(self.origin.0.y))
            .write_u64(self.filled_from.unwrap_or(u64::MAX));
    }
}

/// A world as a function of the cell: what fills the window's material.
pub type CellFn = dyn Fn(CellCoord) -> Cell + Send + Sync;

/// The world the wave window is filled from.
///
/// Phase 1 uses `fixtures::test_cavern()`; the trench (P2-09) replaces it.
/// Replace it with [`WaveWorldSource::set`], which bumps the generation so the
/// whole window is refilled on the next tick. The function must be
/// deterministic: both backends call it, at different times.
#[derive(Resource, Clone)]
pub struct WaveWorldSource {
    cell: Arc<CellFn>,
    generation: u64,
}

impl std::fmt::Debug for WaveWorldSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaveWorldSource")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl Default for WaveWorldSource {
    fn default() -> Self {
        Self::new(test_cavern())
    }
}

impl WaveWorldSource {
    /// A source for `cell`, generation 0.
    pub fn new(cell: impl Fn(CellCoord) -> Cell + Send + Sync + 'static) -> Self {
        Self {
            cell: Arc::new(cell),
            generation: 0,
        }
    }

    /// Replace the world; the whole window is refilled on the next tick.
    pub fn set(&mut self, cell: impl Fn(CellCoord) -> Cell + Send + Sync + 'static) {
        self.cell = Arc::new(cell);
        self.generation += 1;
    }

    /// The cell at world cell `at`.
    pub fn cell(&self, at: CellCoord) -> Cell {
        (self.cell)(at)
    }

    /// The world function itself (for `WaveGrid::scroll_to` in the CPU backend).
    pub fn cell_fn(&self) -> &Arc<CellFn> {
        &self.cell
    }

    /// Bumped by every [`WaveWorldSource::set`] and [`WaveWorldSource::invalidate`].
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Refill the whole window on the next tick without replacing the cell
    /// function: the world the window shows changed some other way (a
    /// [`StreamedMaterial`] attached or detached).
    pub fn invalidate(&mut self) {
        self.generation += 1;
    }
}

/// Window material supplied by a streaming world (the trench, P2-09) instead
/// of [`WaveWorldSource`].
///
/// While this resource exists, [`super::WaveTickInput::streamed`] carries it
/// and both backends take **all** window material from `window`: the strips
/// that entered (cleared and refilled as usual) and, when `resampled`, the
/// whole window in place, **without clearing the field** (a depth change:
/// pings in flight keep propagating; cells that turn solid lose their wave
/// state, `WaveGrid::set_material` on the CPU, the `zero_solid` kernel on the
/// GPU). Whoever inserts or removes it must call
/// [`WaveWorldSource::invalidate`] in the same tick, before
/// [`super::WaveSystems::Window`], so the whole window is refilled.
///
/// It also carries the tick's ghost slices (P2-10): the CPU phosphor reads
/// them whole, the GPU uploads only their [`GhostSlices::changed`] rectangles.
///
/// **Overlays** (the Listener's body, P3-06a, [`crate::ai::listener_body`])
/// are written into this snapshot after the trench sampled it, never into
/// the trench or the [`SliceStream`](crate::trench::SliceStream): `window` is
/// the sampled slice with the overlay on top, and the rectangles where the
/// overlay moved this tick are in [`Self::patched`]. Both backends rewrite
/// those cells' material in place, keeping the field ([`Self::apply_patches`]
/// on the CPU, material copies on the GPU). A patch may only replace
/// water with water (non-solid cells with non-solid cells), so it never
/// needs the `zero_solid` pass a resample runs. An overlay whose solid cells
/// come or go (a Siltback lying on its bed, Q356) sets `resampled` instead.
#[derive(Resource, Clone, PartialEq)]
pub struct StreamedMaterial {
    /// The material of the whole window at this tick's origin, `n * n`, in
    /// toroidal order (slot of world cell `c` is `c.toroidal_index(n)`).
    /// Shared: a tick queued for the GPU keeps the snapshot it was built with.
    pub window: Arc<Vec<Cell>>,
    /// The material changed in place this tick (beyond the entered strips):
    /// the depth moved, or an overlay's solid cells did.
    pub resampled: bool,
    /// World-cell rectangles (inside the window) whose material an overlay
    /// changed in place this tick, beyond the entered strips: rewrite them
    /// from `window`, keeping the field. Never solid on either side of the
    /// change. Empty without overlays.
    pub patched: Vec<CellRect>,
    /// The ghost slices above and below for the ghost contours (P2-10), as
    /// sampled this tick (`None`: no contours).
    pub ghosts: Option<GhostSlices>,
}

impl std::fmt::Debug for StreamedMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamedMaterial")
            .field("cells", &self.window.len())
            .field("resampled", &self.resampled)
            .field("patched", &self.patched.len())
            .field(
                "ghosts",
                &self
                    .ghosts
                    .as_ref()
                    .map(|g| (g.origin, g.size, g.generation)),
            )
            .finish()
    }
}

impl StreamedMaterial {
    /// The cell at world cell `at`, which must lie inside the window of side
    /// `n` this material was sampled for.
    pub fn cell(&self, at: CellCoord, n: u32) -> Cell {
        self.window[at.toroidal_index(n)]
    }

    /// Rewrite the [`Self::patched`] cells of `grid` (the CPU field of this
    /// tick's window) from [`Self::window`] in place, keeping the field
    /// (`WaveGrid::set_cell` on every cell that differs). Returns the number
    /// of cells changed. What the GPU's material copies of the same
    /// rectangles do.
    pub fn apply_patches(&self, grid: &mut WaveGrid) -> usize {
        let n = grid.n();
        let solid_min = solid_density_min();
        let mut changed = 0;
        for rect in &self.patched {
            for y in 0..rect.height as i32 {
                for x in 0..rect.width as i32 {
                    let c = CellCoord::new(rect.min.0.x + x, rect.min.0.y + y);
                    let Some(old) = grid.cell(c) else {
                        continue;
                    };
                    let new = self.cell(c, n);
                    if old != new {
                        debug_assert!(
                            !is_solid(old, solid_min) && !is_solid(new, solid_min),
                            "an overlay patch changed a solid cell at {c:?}"
                        );
                        grid.set_cell(c, new);
                        changed += 1;
                    }
                }
            }
        }
        changed
    }

    /// Where the ghost slices are, for the phosphor parameters.
    pub fn ghost_window(&self) -> Option<GhostWindow> {
        self.ghosts.as_ref().map(|g| GhostWindow {
            origin: g.origin,
            size: g.size,
        })
    }

    /// The ghost slices as the CPU phosphor reads them.
    pub fn ghost_input(&self) -> Option<GhostInput<'_>> {
        self.ghosts.as_ref().map(|g| GhostInput {
            above: &g.above,
            below: &g.below,
        })
    }
}

/// `FixedUpdate`: centre the window on the [`WaveFocus`] (or keep it where it
/// is without one) and record the strips that entered.
pub(super) fn follow_focus(
    settings: Res<WaveSimSettings>,
    focus: Query<&WaveFocus>,
    source: Res<WaveWorldSource>,
    mut window: ResMut<WaveWindow>,
) {
    let n = settings.grid_size;
    let target = match focus.single() {
        Ok(f) => WaveWindow::origin_for(f.pos, n),
        Err(_) => window.origin,
    };
    window.move_to(target, source.generation(), n);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_move_fills_the_whole_window_then_scrolls() {
        let n = 64;
        let mut w = WaveWindow::default();
        w.move_to(CellCoord::new(3, -2), 0, n);
        assert_eq!(w.entered.len(), 1);
        assert_eq!(w.entered[0].origin, IVec2::new(3, -2));
        assert_eq!(w.entered[0].size, UVec2::splat(n));
        w.move_to(CellCoord::new(3, -2), 0, n);
        assert!(w.entered.is_empty());
        w.move_to(CellCoord::new(5, -3), 0, n);
        assert_eq!(
            w.entered,
            ClearRect::scroll_strips(CellCoord::new(3, -2), CellCoord::new(5, -3), n)
        );
        // A new world refills everything even without moving.
        w.move_to(CellCoord::new(5, -3), 1, n);
        assert_eq!(w.entered.len(), 1);
        assert_eq!(w.entered[0].size, UVec2::splat(n));
    }

    #[test]
    fn origin_centres_the_window() {
        assert_eq!(
            WaveWindow::origin_for(Vec2::new(256.5, 256.5), 512),
            CellCoord::new(0, 0)
        );
        assert_eq!(
            WaveWindow::origin_for(Vec2::new(-0.5, 10.0), 512),
            CellCoord::new(-257, -246)
        );
        let w = WaveWindow::default();
        assert_eq!(w.centre(512), Vec2::new(256.0, 256.0));
    }
}

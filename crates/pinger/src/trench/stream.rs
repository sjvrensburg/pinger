//! Slice-window streaming (P2-09): the trench sector sampled at the sub's
//! depth into the wave window's material and the two ghost slices.
//!
//! # Flow (every fixed tick while a [`CurrentSector`] exists)
//!
//! | Set (`FixedUpdate`) | System | Does |
//! |---|---|---|
//! | [`TrenchSystems::Attach`] (before [`WaveSystems::Window`]) | `attach_sector` / `detach_sector` | a new sector (or none) starts (or stops) a [`SliceStream`] and calls [`WaveWorldSource::invalidate`], so the window refills whole this tick |
//! | [`WaveSystems::Window`] | `follow_focus` | the window follows the [`WaveFocus`] (unchanged) |
//! | [`TrenchSystems::Stream`] (before [`WaveSystems::Emit`]) | `stream_slices` | updates the active window and the ghost slices ([`SliceStream::advance`]) and publishes [`StreamedMaterial`] for the backends |
//! | `FixedLast`, [`DeterminismSystems::Contribute`] | `hash_slices` | sampled depth, origin, counters and a digest of every sampled cell |
//!
//! The active window always equals [`pinger_trench::sample_window`] at the
//! window origin and the **sampled depth** [`SliceStream::depth`]:
//!
//! * A whole-window refill (first tick of a dive, a teleport, a new sector)
//!   samples everything at the focus depth. The backends clear the field.
//! * When the origin moves, only the cells that entered are sampled
//!   ([`exposed_rects`]), at the sampled depth, so the window stays one
//!   consistent slice. The backends clear and refill those strips as usual.
//! * When the focus depth is more than [`SLICE_RESAMPLE_EPSILON_M`] from the
//!   sampled depth, the whole window is resampled at the focus depth and
//!   [`StreamedMaterial::resampled`] is set: the backends replace the
//!   material **in place, keeping the field**, so pings in flight survive a
//!   depth change. Water cells that become solid lose their wave state
//!   (`WaveGrid::set_material` on the CPU, `zero_solid` on the GPU).
//!
//! The ghost slices ([`GhostSlices`], `n / 2` cells, i.e.
//! [`GHOST_WINDOW_CELLS`](pinger_core::units::GHOST_WINDOW_CELLS) for the
//! default window) follow the same triggers in ghost coordinates
//! ([`ghost_coord`]). They travel with the tick in
//! [`StreamedMaterial::ghosts`]: the CPU phosphor reads them whole, and the
//! GPU backend uploads only [`GhostSlices::changed`] (ghost contours, P2-10,
//! `pinger_acoustics::ghost`).
//!
//! # Determinism and cost
//!
//! Sampling is synchronous, inside the tick, so the material a backend sees
//! at tick N depends only on the sector, the window origin and the focus
//! depth of tick N, on every run and on both backends (each tick carries an
//! `Arc` snapshot of the window it was built with; the GPU uploads from that
//! snapshot, never from a live source). The full samples use rayon rows
//! (`window_par`, bit-identical to serial) unless `--wave-threads 1` asks for
//! one thread. Measured (`perf_slice_streaming`, `--release`, 512² window,
//! sinking and drifting at 3 m/s): 0.04 ms per tick on average; a resample
//! (active window and both ghosts) 0.18 ms median, 0.6-1.2 ms worst with
//! rayon, 0.9 ms median serial; a scroll tick (strips plus the snapshot's
//! copy-on-write) about 0.1 ms. The typical cost is far under the plan's 1 ms, so the
//! `AsyncComputeTaskPool` path it allows for slower sampling is not used.

use std::sync::Arc;

use bevy::prelude::*;
use pinger_core::units::SLICE_RESAMPLE_EPSILON_M;
use pinger_core::{Cell, CellCoord, StableHasher};
use pinger_trench::TrenchSectorVolume;
use pinger_trench::window::{CellRect, GhostLayer, SliceSampler, exposed_rects, ghost_coord};

use super::CurrentSector;
use crate::determinism::{DeterminismSystems, StateHash};
use crate::wave::cpu::digest;
use crate::wave::{
    CpuWaveSettings, StreamedMaterial, WaveFocus, WaveSimSettings, WaveSystems, WaveWindow,
    WaveWorldSource,
};

/// Slice streaming systems in `FixedUpdate` (see the [module docs](self)).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum TrenchSystems {
    /// Start or stop streaming when the [`CurrentSector`] appears, changes or
    /// goes. Before [`WaveSystems::Window`].
    Attach,
    /// Sample the slices for this tick. After [`WaveSystems::Window`],
    /// before [`WaveSystems::Emit`].
    Stream,
}

/// What [`SliceStream::advance`] did this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamStep {
    /// Nothing moved and the depth stayed within the epsilon.
    Unchanged,
    /// The origin moved: the strips that entered were sampled.
    Scrolled,
    /// The depth moved past the epsilon: the whole window was resampled in
    /// place (the field is kept).
    Resampled,
    /// The whole window was sampled for a refill (the field is cleared).
    Filled,
}

/// Counters of what the stream did (diagnostics and tests; hashed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SliceStreamStats {
    /// Whole-window samples for a refill ([`StreamStep::Filled`]).
    pub fills: u64,
    /// In-place depth resamples ([`StreamStep::Resampled`]).
    pub resamples: u64,
    /// Ticks whose origin moved ([`StreamStep::Scrolled`]).
    pub scrolls: u64,
    /// Active cells sampled by those scrolls.
    pub strip_cells: u64,
}

/// The two ghost slices around the active one, for the ghost contours (P2-10).
///
/// Each is an `size x size` window of **ghost cells** (2 x 2 world-cell
/// blocks, the densest wins; `pinger_trench::window` docs) with lowest ghost
/// cell `origin = ghost_coord(active origin)`, in toroidal order on ghost
/// coordinates (slot of ghost cell `k` is `k.toroidal_index(size)`), so a
/// world feature keeps its slot while the sub moves.
#[derive(Debug, Clone, PartialEq)]
pub struct GhostSlices {
    /// Side in ghost cells (`n / 2`).
    pub size: u32,
    /// Lowest ghost cell of the window.
    pub origin: CellCoord,
    /// The active depth they were sampled for (the slices are at
    /// `depth ∓ GHOST_OFFSET_M`, [`GhostLayer::depth`]).
    pub depth: f32,
    /// [`GhostLayer::Above`] (shallower).
    pub above: Arc<Vec<Cell>>,
    /// [`GhostLayer::Below`] (deeper).
    pub below: Arc<Vec<Cell>>,
    /// Ghost-cell rectangles whose cells changed this tick (both layers):
    /// the whole window after a fill or resample, the entered strips after a
    /// scroll, nothing otherwise.
    pub changed: Vec<CellRect>,
    /// Bumped every tick `changed` is not empty.
    pub generation: u64,
}

impl GhostSlices {
    /// The cells of `layer`.
    pub fn layer(&self, layer: GhostLayer) -> &[Cell] {
        match layer {
            GhostLayer::Above => &self.above,
            GhostLayer::Below => &self.below,
        }
    }

    /// The ghost cell `at` (ghost coordinates, inside the window) of `layer`.
    pub fn cell(&self, layer: GhostLayer, at: CellCoord) -> Cell {
        self.layer(layer)[at.toroidal_index(self.size)]
    }

    fn sample(
        sector: &TrenchSectorVolume,
        origin: CellCoord,
        size: u32,
        depth: f32,
        par: bool,
    ) -> [Vec<Cell>; 2] {
        GhostLayer::BOTH.map(|layer| {
            let s = SliceSampler::ghost(sector, depth, layer);
            if par {
                s.window_par(origin, size)
            } else {
                s.window(origin, size)
            }
        })
    }

    fn filled(
        sector: &TrenchSectorVolume,
        origin: CellCoord,
        size: u32,
        depth: f32,
        par: bool,
        generation: u64,
    ) -> Self {
        let [above, below] = Self::sample(sector, origin, size, depth, par);
        Self {
            size,
            origin,
            depth,
            above: Arc::new(above),
            below: Arc::new(below),
            changed: vec![CellRect::window(origin, size)],
            generation,
        }
    }
}

/// The slice-streaming state; exists while a [`CurrentSector`] does.
#[derive(Resource, Debug, Clone)]
pub struct SliceStream {
    sector: Arc<TrenchSectorVolume>,
    n: u32,
    origin: CellCoord,
    /// The depth the active window (and the ghosts) were sampled at.
    depth: f32,
    /// The active window, `n * n`, toroidal order (`None` before the first tick).
    active: Option<Arc<Vec<Cell>>>,
    ghosts: Option<GhostSlices>,
    stats: SliceStreamStats,
}

impl SliceStream {
    /// A stream of `sector`; the first [`Self::advance`] fills everything.
    pub fn new(sector: Arc<TrenchSectorVolume>) -> Self {
        let depth = sector.z_origin();
        Self {
            sector,
            n: 0,
            origin: CellCoord::new(0, 0),
            depth,
            active: None,
            ghosts: None,
            stats: SliceStreamStats::default(),
        }
    }

    /// The sector being streamed.
    pub fn sector(&self) -> &Arc<TrenchSectorVolume> {
        &self.sector
    }

    /// The depth the current windows were sampled at (metres, positive down).
    pub fn depth(&self) -> f32 {
        self.depth
    }

    /// The window origin the active window was sampled for.
    pub fn origin(&self) -> CellCoord {
        self.origin
    }

    /// The active window (`n * n`, toroidal order), after the first tick.
    pub fn active(&self) -> Option<&Arc<Vec<Cell>>> {
        self.active.as_ref()
    }

    /// The ghost slices, after the first tick.
    pub fn ghosts(&self) -> Option<&GhostSlices> {
        self.ghosts.as_ref()
    }

    /// What the stream has done so far.
    pub fn stats(&self) -> SliceStreamStats {
        self.stats
    }

    /// Bring the windows to `origin` and `depth` for an `n`-cell window.
    /// `refill` forces a whole-window sample (the window was refilled). Rayon
    /// rows when `parallel` (identical output).
    pub fn advance(
        &mut self,
        origin: CellCoord,
        depth: f32,
        n: u32,
        refill: bool,
        parallel: bool,
    ) -> StreamStep {
        let sector = self.sector.clone();
        let m = n / 2;
        let generation = self.ghosts.as_ref().map_or(0, |g| g.generation) + 1;
        let refill = refill || self.n != n || self.active.is_none() || self.ghosts.is_none();
        let resample = (depth - self.depth).abs() > SLICE_RESAMPLE_EPSILON_M;
        if refill || resample {
            // Not quantised: the sampler itself works in 1/256 of a slice.
            self.depth = depth;
            self.origin = origin;
            self.n = n;
            let s = SliceSampler::active(&sector, depth);
            self.active = Some(Arc::new(if parallel {
                s.window_par(origin, n)
            } else {
                s.window(origin, n)
            }));
            self.ghosts = Some(GhostSlices::filled(
                &sector,
                ghost_coord(origin),
                m,
                depth,
                parallel,
                generation,
            ));
            return if refill {
                self.stats.fills += 1;
                StreamStep::Filled
            } else {
                self.stats.resamples += 1;
                StreamStep::Resampled
            };
        }
        let ghosts = self
            .ghosts
            .as_mut()
            .expect("ghosts sampled on the first tick");
        ghosts.changed.clear();
        if origin == self.origin {
            return StreamStep::Unchanged;
        }
        let active = Arc::make_mut(
            self.active
                .as_mut()
                .expect("active sampled on the first tick"),
        );
        let s = SliceSampler::active(&sector, self.depth);
        for rect in exposed_rects(self.origin, origin, n) {
            self.stats.strip_cells += rect.area() as u64;
            s.write_rect(rect, n, active);
        }
        let (old_g, new_g) = (ghost_coord(self.origin), ghost_coord(origin));
        if old_g != new_g {
            for layer in GhostLayer::BOTH {
                let cells = match layer {
                    GhostLayer::Above => Arc::make_mut(&mut ghosts.above),
                    GhostLayer::Below => Arc::make_mut(&mut ghosts.below),
                };
                SliceSampler::ghost(&sector, self.depth, layer).scroll(cells, old_g, new_g, m);
            }
            ghosts.changed.extend(exposed_rects(old_g, new_g, m));
            ghosts.origin = new_g;
            ghosts.generation = generation;
        }
        self.origin = origin;
        self.stats.scrolls += 1;
        StreamStep::Scrolled
    }

    /// Feed the stream's state into a determinism checksum: the sampled
    /// depth and origin, the counters, and a digest of every sampled cell.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(u64::from(self.n))
            .write_i64(i64::from(self.origin.0.x))
            .write_i64(i64::from(self.origin.0.y))
            .write_f32(self.depth)
            .write_u64(self.stats.fills)
            .write_u64(self.stats.resamples)
            .write_u64(self.stats.scrolls)
            .write_u64(self.stats.strip_cells);
        if let Some(a) = &self.active {
            h.write_u64(cells_digest(a));
        }
        if let Some(g) = &self.ghosts {
            h.write_u64(g.generation)
                .write_u64(cells_digest(&g.above))
                .write_u64(cells_digest(&g.below));
        }
    }
}

/// [`digest`] of cells, two per word.
fn cells_digest(cells: &[Cell]) -> u64 {
    let word = |a: Cell, b: Cell| {
        u32::from(a.material)
            | u32::from(a.density) << 8
            | u32::from(b.material) << 16
            | u32::from(b.density) << 24
    };
    let (pairs, rest) = cells.as_chunks::<2>();
    let mut words: Vec<u32> = pairs.iter().map(|p| word(p[0], p[1])).collect();
    words.extend(rest.iter().map(|&c| word(c, Cell::default())));
    digest(&words)
}

pub(super) fn build(app: &mut App) {
    app.configure_sets(
        FixedUpdate,
        (
            TrenchSystems::Attach.before(WaveSystems::Window),
            TrenchSystems::Stream
                .after(WaveSystems::Window)
                .before(WaveSystems::Emit),
        ),
    )
    .add_systems(
        FixedUpdate,
        (
            attach_sector.run_if(resource_exists::<CurrentSector>),
            detach_sector
                .run_if(not(resource_exists::<CurrentSector>))
                .run_if(resource_exists::<SliceStream>),
        )
            .chain()
            .in_set(TrenchSystems::Attach),
    )
    .add_systems(
        FixedUpdate,
        stream_slices
            .in_set(TrenchSystems::Stream)
            .run_if(resource_exists::<CurrentSector>)
            .run_if(resource_exists::<SliceStream>),
    )
    .add_systems(
        FixedLast,
        hash_slices
            .run_if(resource_exists::<SliceStream>)
            .in_set(DeterminismSystems::Contribute),
    );
}

/// A new (or first) sector starts a fresh stream and refills the window.
fn attach_sector(
    mut commands: Commands,
    sector: Res<CurrentSector>,
    stream: Option<Res<SliceStream>>,
    mut source: ResMut<WaveWorldSource>,
) {
    if stream.is_some_and(|s| Arc::ptr_eq(&s.sector, &sector.volume)) {
        return;
    }
    commands.insert_resource(SliceStream::new(sector.volume.clone()));
    source.invalidate();
}

/// The sector went: stop streaming; the window refills from the world source.
fn detach_sector(mut commands: Commands, mut source: ResMut<WaveWorldSource>) {
    commands.remove_resource::<SliceStream>();
    commands.remove_resource::<StreamedMaterial>();
    source.invalidate();
}

/// Sample this tick's slices and hand the active window to the backends.
fn stream_slices(
    mut commands: Commands,
    settings: Res<WaveSimSettings>,
    cpu: Option<Res<CpuWaveSettings>>,
    window: Res<WaveWindow>,
    focus: Query<&WaveFocus>,
    mut stream: ResMut<SliceStream>,
    streamed: Option<ResMut<StreamedMaterial>>,
) {
    let n = settings.grid_size;
    let parallel = cpu.is_none_or(|c| c.threads != 1);
    let depth = focus.single().map_or(stream.depth, |f| f.depth);
    let whole = UVec2::splat(n);
    let refill = window.entered.iter().any(|r| r.size == whole);
    let step = stream.advance(window.origin, depth, n, refill, parallel);
    let material = StreamedMaterial {
        window: stream
            .active
            .clone()
            .expect("advance samples the active window"),
        resampled: step == StreamStep::Resampled,
        patched: Vec::new(),
        ghosts: stream.ghosts.clone(),
    };
    match streamed {
        Some(mut s) => *s = material,
        None => commands.insert_resource(material),
    }
}

/// Checksum contribution of the slice stream.
fn hash_slices(stream: Res<SliceStream>, mut hash: ResMut<StateHash>) {
    hash.add("trench.slices", |h| stream.hash_into(h));
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_trench::fixtures::shared_test_sector;
    use pinger_trench::window::{sample_ghost_window, sample_window};

    fn stream() -> SliceStream {
        SliceStream::new(Arc::new(shared_test_sector().volume.clone()))
    }

    fn check(s: &SliceStream, n: u32) {
        let v = s.sector();
        let active = s.active().expect("active");
        assert_eq!(**active, sample_window(v, s.origin(), n, s.depth()));
        let g = s.ghosts().expect("ghosts");
        assert_eq!(g.origin, ghost_coord(s.origin()));
        for layer in GhostLayer::BOTH {
            assert_eq!(
                g.layer(layer),
                sample_ghost_window(v, g.origin, n / 2, s.depth(), layer),
                "{layer:?}"
            );
        }
    }

    /// The windows always equal a fresh sample at the stream's origin and
    /// sampled depth, which trails the focus depth by at most the epsilon.
    #[test]
    fn windows_match_fresh_samples_through_scrolls_and_depth_changes() {
        let n = 64;
        let mut s = stream();
        let spawn = shared_test_sector().spawn;
        let mut origin = CellCoord::new(spawn.x as i32 - 32, spawn.y as i32 - 32);
        let mut depth = spawn.z;
        assert_eq!(s.advance(origin, depth, n, true, false), StreamStep::Filled);
        check(&s, n);
        assert_eq!(
            s.ghosts().expect("ghosts").changed,
            vec![CellRect::window(ghost_coord(origin), 32)]
        );
        assert_eq!(
            s.advance(origin, depth + 0.2, n, false, true),
            StreamStep::Unchanged
        );
        assert!(s.ghosts().expect("ghosts").changed.is_empty());
        assert_eq!(s.depth(), depth);
        let mut resamples = 0;
        for i in 0..200 {
            // A wobbling diagonal drift while sinking 0.1 m per tick.
            origin = CellCoord::new(
                origin.0.x + [1, 0, -1, 2][i % 4],
                origin.0.y + [0, 1, 1, -1][i % 4],
            );
            depth += 0.1;
            let step = s.advance(origin, depth, n, false, i % 2 == 0);
            if step == StreamStep::Resampled {
                resamples += 1;
            }
            assert!((s.depth() - depth).abs() <= SLICE_RESAMPLE_EPSILON_M + 1e-3);
            check(&s, n);
        }
        // 20 m in 0.1 m steps: one resample per 0.3 m.
        assert!((60..=70).contains(&resamples), "{resamples} resamples");
        assert_eq!(s.stats().resamples, resamples);
        // A teleport refills.
        assert_eq!(
            s.advance(CellCoord::new(300, 300), depth, n, true, true),
            StreamStep::Filled
        );
        check(&s, n);
    }

    #[test]
    fn serial_and_parallel_streams_hash_alike() {
        let run = |parallel: bool| {
            let mut s = stream();
            let mut h = StableHasher::new();
            for i in 0..40 {
                s.advance(
                    CellCoord::new(50 + i, 200 - i),
                    3040.0 + 0.2 * i as f32,
                    64,
                    i == 0,
                    parallel,
                );
                s.hash_into(&mut h);
            }
            h.finish()
        };
        assert_eq!(run(false), run(true));
    }
}

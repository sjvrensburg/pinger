//! The 2.5D trench data model (GDD section 9, ADR 0005).
//!
//! A sector is a stack of horizontal slices every 5 m. Modules:
//!
//! * [`volume`]: [`TrenchSectorVolume`], tiled storage of
//!   [`pinger_core::Cell`] with uniform and palette tiles.
//! * [`window`]: sample an interpolated slice window around the sub in
//!   toroidal order (512 x 512 active slice, 256 x 256 ghost slices at
//!   z +/- 15 m), whole or as the strips a scroll exposes.
//! * [`column`](mod@column): fathometer column queries ([`ColumnProfile`], distance to
//!   ceiling and floor) and the volume's trilinear [`pinger_core::DensityField`].
//! * [`survey`]: the charted rooms and passages and their low-poly
//!   [`Wireframe`] (the briefing's map).
//! * [`fixtures`]: hand-built test sectors ([`test_sector`]), the regression
//!   fixtures that stay after procgen lands.

pub mod column;
pub mod fixtures;
pub mod survey;
pub mod thermocline;
pub mod volume;
pub mod window;

pub use column::{ColumnProfile, column};
pub use fixtures::{
    Chamber, Feature, Passage, TestSector, WALL_LEVELS, WALL_RAMP_M, shared_test_sector,
    test_sector, wall_cell, wall_level,
};
pub use survey::{Shell, Survey, SurveyPassage, SurveyRoom, WireDetail, Wireframe};
pub use thermocline::Thermocline;
pub use volume::{
    OutOfBounds, PALETTE_MAX, PaletteTile, TILE_CELLS, TILE_SIZE, Tile, TileStats,
    TrenchSectorVolume,
};
pub use window::{
    CellRect, GhostLayer, SliceSampler, exposed_rects, ghost_coord, lerp_cell, sample_ghost_window,
    sample_ghost_window_par, sample_strip, sample_window, sample_window_par,
};

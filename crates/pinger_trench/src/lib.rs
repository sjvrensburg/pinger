//! The 2.5D trench data model (GDD section 9, ADR 0005).
//!
//! A sector is a stack of horizontal slices every 5 m. Modules (planned ones in italics):
//!
//! * [`volume`]: [`TrenchSectorVolume`], tiled storage of
//!   [`pinger_core::Cell`] with uniform and palette tiles.
//! * `window` *(P2-02)*: sample an interpolated slice window around the sub
//!   (512 x 512 active slice, 256 x 256 ghost slices at z +/- 15 m).
//! * [`column`](mod@column): fathometer column queries ([`ColumnProfile`], distance to
//!   ceiling and floor) and the volume's trilinear [`pinger_core::DensityField`].
//! * `fixtures` *(P2-04)*: hand-built test sectors until procgen lands.

pub mod column;
pub mod thermocline;
pub mod volume;

pub use column::{ColumnProfile, column};
pub use thermocline::Thermocline;
pub use volume::{
    OutOfBounds, PALETTE_MAX, PaletteTile, TILE_CELLS, TILE_SIZE, Tile, TileStats,
    TrenchSectorVolume,
};

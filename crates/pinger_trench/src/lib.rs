//! The 2.5D trench data model (GDD section 9, ADR 0005).
//!
//! A sector is a stack of horizontal slices every 5 m. Modules (planned ones in italics):
//!
//! * [`volume`]: [`TrenchSectorVolume`], tiled storage of
//!   [`pinger_core::Cell`] with uniform and palette tiles.
//! * `window` *(P2-02)*: sample an interpolated slice window around the sub
//!   (512 x 512 active slice, 256 x 256 ghost slices at z +/- 15 m).
//! * `column` *(P2-03)*: fathometer column queries, distance to ceiling/seabed.
//! * `fixtures` *(P2-04)*: hand-built test sectors until procgen lands.

pub mod thermocline;
pub mod volume;

pub use thermocline::Thermocline;
pub use volume::{
    OutOfBounds, PALETTE_MAX, PaletteTile, TILE_CELLS, TILE_SIZE, Tile, TileStats,
    TrenchSectorVolume,
};

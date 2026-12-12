//! Shared, engine-free foundation types for PINGER.
//!
//! Everything here is plain Rust so it can be unit-tested in milliseconds and
//! shared by the CPU reference simulation, the procedural generator, the
//! vessel model and the Bevy game crate alike.
//!
//! See `docs/architecture.md` for the conventions these types encode
//! (units, axes, depth sign, slice indexing).

pub mod coords;
pub mod emission;
pub mod hash;
pub mod material;
pub mod seed;
pub mod terrain;
pub mod units;

pub use coords::{CellCoord, SliceSample, TrenchPos};
pub use emission::{Band, Cone, Emission, EmissionKind, PingKind};
pub use hash::StableHasher;
pub use material::{Cell, MaterialId, MaterialPalette, MaterialParams};
pub use seed::Seed;
pub use terrain::DensityField;

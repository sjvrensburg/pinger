//! The trench sector the sub is diving in (phase 2).
//!
//! [`CurrentSector`] holds the stored 3D sector. The vessel (P2-08) collides
//! against it through [`pinger_core::DensityField`]; slice-window streaming
//! (P2-09) samples it at the [`crate::wave::WaveFocus`] depth into the wave
//! window and the ghost slices.

use std::sync::Arc;

use bevy::prelude::*;
use pinger_trench::TrenchSectorVolume;

/// The sector being dived. Absent outside a dive (title, sandbox).
///
/// Shared and immutable while diving: replace the whole resource to change
/// sectors, never mutate the volume in place.
#[derive(Resource, Debug, Clone)]
pub struct CurrentSector {
    /// The stored sector (ADR 0005).
    pub volume: Arc<TrenchSectorVolume>,
}

impl CurrentSector {
    /// Wrap a sector volume.
    pub fn new(volume: TrenchSectorVolume) -> Self {
        Self {
            volume: Arc::new(volume),
        }
    }
}

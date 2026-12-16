//! Creature brains for PINGER (P3-04, plus the pure math of P3-03). No
//! engine dependency.
//!
//! Creatures hear the sub through the same emissions the player makes, and
//! only through them (ADR 0006, ADR 0008 R2). The pipeline, per creature and
//! tick:
//!
//! 1. The game crate runs the acoustic ledger (`pinger_acoustics::ledger`)
//!    with the creature as a listener and passes each audible reception to
//!    [`perception::perceive`], which returns a [`Heard`]: the sound's kind,
//!    level and SNR, and a **noisy estimate** of its origin.
//! 2. [`Brain::tick`] takes those `Heard`s, the time and the creature's own
//!    state ([`BrainInputs`]: there is no field for the sub's position) and
//!    returns an [`Intent`].
//! 3. The game crate steers toward the intent's waypoint and carries out its
//!    actions (P3-05, P3-06).
//!
//! Modules:
//! * [`perception`]: [`Heard`] and origin uncertainty (`σ = k / snr_linear`).
//! * [`memory`]: [`Memory`]: interest, silence timer, fused origin track, territory.
//! * [`brain`]: the FSM ([`transition`]), the [`Brain`] trait and
//!   [`CreatureBrain`], configured per species by [`BrainTuning`].
//! * [`prey`]: [`PreyBrain`], the Chatterer swarm that grazes, clicks and
//!   flees (P6-12); hunters choose between it and the sub
//!   ([`Quarry`], [`Memory::choose`]).
//! * [`nav`]: [`NavGraph`] (chambers, passage waypoints, depth bands,
//!   A*) and [`Navigator`].
//! * [`test_sector`]: the hand-built graph of `test_sector` (no D–A ramp).
//! * [`tuning`]: [`FaunaTuning`] (`assets/tuning/fauna.ron`).
//!
//! # Determinism
//! Every random draw comes from a [`ChaCha8Rng`] the caller passes in; use
//! [`creature_rng`] to derive one per creature, tick and purpose from the run
//! seed. Brains and memory hash themselves ([`Brain::hash_into`]) for the
//! determinism checksum (floats by bit pattern). Nothing iterates a hash map.

pub mod brain;
pub mod memory;
pub mod nav;
pub mod perception;
pub mod prey;
pub mod test_sector;
pub mod tuning;

pub use brain::{
    Actions, Brain, BrainInputs, BrainState, BrainTuning, ContactMode, CreatureBrain, Intent,
    OwnState, Stimulus, TargetTuning, Touch, transition,
};
pub use memory::{Channel, INTEREST_MAX, Memory, Quarry, Territory, Track};
pub use nav::{DepthBand, EdgeKind, NavEdge, NavGraph, NavNode, NavPath, Navigator, NodeId, Steer};
pub use perception::{Heard, PerceptionTuning, perceive, snr_linear};
pub use prey::{PreyBrain, PreyBrainTuning, PreyInputs, PreyState};
pub use test_sector::test_sector_nav;
pub use tuning::{FaunaTuning, ListenerTier, PreySpeciesTuning, SpeciesTuning};

use pinger_core::Seed;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::SeedableRng;

/// Seed stream for [`perceive`] (origin noise).
pub const PERCEPTION_STREAM: &str = "fauna/perception";

/// Seed stream for [`Brain::tick`].
pub const BRAIN_STREAM: &str = "fauna/brain";

/// Seed stream for a prey swarm's [`perceive`] (its own ids, P6-12).
pub const PREY_PERCEPTION_STREAM: &str = "fauna/prey/perception";

/// Seed stream for [`PreyBrain::tick`].
pub const PREY_BRAIN_STREAM: &str = "fauna/prey/brain";

/// The RNG for one creature's `stream` (e.g. [`PERCEPTION_STREAM`]) on one
/// tick: `seed.derive(stream).derive_index(creature).derive_index(tick)`.
/// Independent of how many other creatures exist or what they drew.
pub fn creature_rng(seed: Seed, stream: &str, creature: u64, tick: u64) -> ChaCha8Rng {
    ChaCha8Rng::seed_from_u64(
        seed.derive(stream)
            .derive_index(creature)
            .derive_index(tick)
            .0,
    )
}

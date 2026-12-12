//! The emission stream (ADR 0006): every [`Emission`] made in the world, as a
//! Bevy message.
//!
//! Producers write [`SoundEmitted`] in `FixedUpdate` on the tick the sound
//! starts: the vessel ([`crate::vessel`], P2-08) after its step; creatures
//! later (phase 3). Consumers read it in the same tick, after the producers:
//!
//! * the wave simulation turns the in-slice pings into wave pings
//!   ([`crate::wave::emission`], [`IN_SLICE_TOLERANCE_M`](crate::wave::IN_SLICE_TOLERANCE_M));
//! * the acoustic ledger (P3-01) and the audio engine (phase 5) will read all of them.
//!
//! The messages are transient: the state that made them (vessel, noise timers)
//! is what goes into the determinism checksum.

use bevy::prelude::*;
use pinger_core::Emission;

/// One sound, with its true origin (ADR 0006). Units and conventions are
/// [`pinger_core::emission`]'s.
#[derive(Message, Debug, Clone, Copy, PartialEq, Deref)]
pub struct SoundEmitted(pub Emission);

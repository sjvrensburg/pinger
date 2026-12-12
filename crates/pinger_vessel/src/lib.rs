//! The submersible as a pure, fixed-step model (GDD section 5).
//!
//! The Bevy crate owns input and presentation; this crate owns the rules, so
//! they can be tested deterministically. Planned modules:
//!
//! * `motion` *(P2-05)*: heading, throttle, drag, cavitation, ballast and buoyancy.
//! * `resources` *(P2-06)*: battery, O2, CO2, hull integrity, heater, depth rating.
//! * `noise` *(P2-07)*: per-system emissions (source level in dB) from the vessel state.

pub mod systems;

pub use systems::{SystemSwitches, TrimState};

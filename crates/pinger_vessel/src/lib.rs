//! The submersible as a pure, fixed-step model (GDD section 5).
//!
//! The Bevy crate owns input and presentation; this crate owns the rules, so
//! they can be tested deterministically.
//!
//! * [`motion`] *(P2-05)*: heading, throttle, drag, cavitation, ballast,
//!   buoyancy and hull collisions against any terrain
//!   [`DensityField`](pinger_core::DensityField). Entry point: [`step`].
//! * [`tuning`] *(P2-05)*: [`MotionTuning`], every constant of the motion
//!   model (serde, `#[serde(default)]`, [`MotionTuning::validate`]).
//! * [`resources`] *(P2-06)*: battery, O2, CO2, cabin temperature (heater),
//!   hull integrity and the depth rating, with edge-triggered threshold
//!   alarms and a data-only [`ResourceReadout`] for the HUD and agents. It
//!   owns the hull temperature and feeds [`MotionInput::cold_factor`]
//!   through [`MotionTuning::cold_factor`]. Entry point: [`resources::step`];
//!   constants in [`ResourceTuning`].
//! * [`systems`]: the switches and trim lever the pilot controls.
//! * [`noise`] *(P2-07)*: the noise signature, the [`Emission`](pinger_core::Emission)s
//!   the sub makes each tick from its state, switches, [`StepEvents`], pings
//!   and over-depth (hull creaks). Entry point: [`emissions`]; constants in
//!   [`NoiseTuning`] (serde, `#[serde(default)]`, [`NoiseTuning::validate`]).
//! * [`sonar`] *(P2-17)*: the sonar capacitor. Pings spend charge, the
//!   charge comes back from the battery at a seed-jittered rate, and the
//!   pilot sees only an approximate gauge (lit segments, ready lamps).
//!   Entry point: [`sonar::step`]; constants in [`SonarTuning`].

pub mod faults;
pub mod motion;
pub mod noise;
pub mod resources;
pub mod sonar;
pub mod systems;
pub mod tuning;

pub use faults::{FaultKind, Faults};
pub use motion::{Impact, MotionInput, StepEvents, VesselState, effective_throttle, step};
pub use noise::{
    ContinuousSpec, ImpulseSpec, NoiseInput, NoiseState, NoiseTuning, PingFired, emissions,
};
pub use resources::{
    ActiveAlarm, AlarmLatch, PingCounts, ResourceEvent, ResourceInput, ResourceKind,
    ResourceReadout, ResourceState, ResourceTuning, Severity, Thresholds,
};
pub use sonar::{SONAR_STREAM, SonarOracle, SonarOutcome, SonarState, SonarTuning};
pub use systems::{SystemSwitches, TrimState};
pub use tuning::MotionTuning;

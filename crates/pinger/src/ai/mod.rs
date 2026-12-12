//! Creatures in the game (phase 3).
//!
//! * [`listener_body`]: the Listener's body effects (P3-06a): its acoustic
//!   absence in the wave window, its ghost presence above and below, the
//!   fathometer echo it makes, and its contact with the hull. Its brain and
//!   movement are wired on top (P3-06).

pub mod listener_body;

pub use listener_body::{
    BodyPresence, Footprint, ListenerBody, ListenerBodyPlugin, ListenerBodySystems,
    ListenerBodyTuning, ListenerContact, ListenerOverlay, OverlayInput, OverlayStats,
};

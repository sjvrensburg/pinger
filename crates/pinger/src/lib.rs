//! PINGER game crate: Bevy integration of the engine-free `pinger_*` crates.
//!
//! Plugins are split so that game logic can run headless in tests:
//!
//! * [`PingerCorePlugin`]: states and game rules. Needs only `MinimalPlugins`
//!   + `StatesPlugin`; safe for headless integration tests.
//! * [`PingerPresentationPlugin`]: cameras, rendering, UI. Needs `DefaultPlugins`.
//!
//! * [`wave::WavePlugin`] (part of the core plugin): the fixed-tick wave clock,
//!   pings and window in every mode, plus the GPU backend when the runtime renders.
//!
//! * [`crt::CrtPlugin`] (part of the presentation plugin): the CRT composite
//!   that draws the phosphor display texture as a PPI scope.
//!
//! * [`perception::PerceptionPlugin`] (part of the core plugin): what the
//!   player perceives, as data (the scope observation, P1-13).
//!
//! * [`trench`]: the [`trench::CurrentSector`] being dived (P2-09 adds slice streaming).
//!
//! * [`acoustics::AcousticsPlugin`] (part of the core plugin): the sounds in
//!   flight, delivered to each listener (the sub's hydrophone, creatures)
//!   when their front arrives, through the acoustic ledger (P3-10).
//!
//! * [`vessel::VesselPlugin`] (part of the core plugin): entering a dive and
//!   the sub's fixed-tick model (P2-08); its sounds go into the
//!   [`emission::SoundEmitted`] stream.
//!
//! * [`console::ConsolePlugin`] (part of the presentation plugin, windowed
//!   or a replay export): the cockpit console (Q270), its readouts drawn
//!   from [`perception::HudState`].
//!
//! * [`input`]: keyboard and gamepad → commands (`bevy_enhanced_input`,
//!   P2-08), only where a human can press keys.
//!
//! * [`haptics::HapticsPlugin`] (with the human input only): gamepad rumble
//!   on impacts, blows and the Listener's heard presence (P5-07).
//!
//! * [`fathometer::FathometerRenderPlugin`] (part of the presentation
//!   plugin): draws the fathometer strip from
//!   [`perception::FathometerState`] (P2-11).
//!
//! * [`agent`]: the in-process agent session API (P2-14): a headless game
//!   driven through commands and observed as protocol data.
//!
//! * [`viewer`]: the replay viewer (P2-19): `pinger --replay FILE` in a
//!   window (scope + spectator map), or `--export-frames` offscreen. Only
//!   replay runs build it; its spectator map is oracle presentation for
//!   humans and never reaches an agent.
//!
//! * [`telemetry`]: local playtest telemetry (P6-05): the windowed game's
//!   opt-in `.pingrec` recording (`--record-dir`), and the JSON summary
//!   derived offline from any recording (`--summary`). Oracle data, never
//!   observed; nothing leaves the machine.
//!
//! * [`ai`]: creatures (phase 3). So far [`ai::ListenerBodyPlugin`] (part
//!   of the core plugin): the Listener's body effects on the wave window,
//!   the ghost slices, the fathometer and the hull (P3-06a).
//! * [`ai::AiPlugin`] (part of the core plugin): creatures (phase 3): their
//!   hearing through the sounds in flight, `pinger_fauna` brains, kinematic
//!   bodies, and the Latcher (P3-05).
//!
//!
//! * [`audio::PingerAudioPlugin`] (windowed only, not `--no-audio`): the
//!   `bevy_seedling` hull and hydrophone buses into a master, and the
//!   placeholder sound bank (P5-01, P5-09). Presentation only.
//!
//! * [`flow::FlowPlugin`] and [`recorders::RecorderPlugin`] (part of the
//!   core plugin): the dive flow's screens and fail states (P6-01), the
//!   recorders, the manipulator arm and the extraction buoy (P6-02).

pub mod acoustics;
pub mod agent;
pub mod ai;
pub mod audio;
pub mod campaign;
pub mod cli;
pub mod command;
pub mod console;
pub mod crt;
pub mod determinism;
pub mod drone;
pub mod emission;
pub mod fathometer;
pub mod flow;
pub mod guidance;
pub mod haptics;
pub mod hud;
pub mod input;
pub mod palette;
pub mod perception;
pub mod perf;
pub mod presentation;
pub mod recorders;
pub mod runtime;
pub mod sandbox;
pub mod scope_marks;
pub mod settings;
pub mod sim;
pub mod squeeze;
pub mod state;
pub mod telemetry;
pub mod testing;
pub mod trench;
pub mod tuning;
pub mod vessel;
pub mod viewer;
pub mod waterfall;
pub mod wave;

/// The AI debug overlay (P3-08): dev tooling, compiled with `dev` (and in tests).
#[cfg(any(feature = "dev", test))]
pub mod ai_overlay;
#[cfg(feature = "dev")]
pub mod dev;

pub use cli::LaunchOptions;
pub use presentation::PingerPresentationPlugin;
pub use runtime::{RuntimeMode, build_app};
pub use sim::SimTick;
pub use state::{AppState, PingerCorePlugin};

/// Build the full windowed game.
pub fn app() -> bevy::app::App {
    build_app(&LaunchOptions::default())
}

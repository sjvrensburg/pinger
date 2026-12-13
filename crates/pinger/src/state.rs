//! Top-level application states and the headless-safe core plugin.

use bevy::prelude::*;

/// Top-level flow. Phase 6 (P6-01) fills in Briefing/Extraction/Debrief and
/// failure states; phase 7 adds the Ostrander hub.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppState {
    /// Load tuning assets and shaders (P0-05).
    #[default]
    Boot,
    /// Title / placeholder screen.
    Title,
    /// On the support vessel between dives (phase 7).
    Surface,
    /// Underwater (phases 1-6): the sub in a trench sector
    /// ([`crate::vessel`], P2-08). Entered with `--dive`, `Enter` on the
    /// title screen, or `UiCommand::Select { id: "dive" }` there.
    Dive,
    /// The phase-1 wave/phosphor sandbox: a developer scene in the test
    /// cavern (P1-08b, [`crate::sandbox`]). Entered with `--sandbox`, `F5` on
    /// the title screen, or `UiCommand::Select { id: "sandbox" }` there.
    Sandbox,
}

/// Game rules and state machine. Must not require rendering, windowing or audio.
pub struct PingerCorePlugin;

impl Plugin for PingerCorePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            crate::sim::SimClockPlugin,
            crate::command::CommandPlugin,
            crate::settings::SettingsPlugin,
            crate::determinism::DeterminismPlugin,
            crate::tuning::GameTunablesPlugin,
            crate::wave::WavePlugin,
            crate::trench::TrenchPlugin,
            crate::sandbox::SandboxPlugin,
            crate::vessel::VesselPlugin,
            crate::acoustics::AcousticsPlugin,
            crate::perception::PerceptionPlugin,
            crate::ai::ListenerBodyPlugin,
            crate::ai::AiPlugin,
        ))
        .init_state::<AppState>()
        .add_systems(
            FixedFirst,
            apply_state_transitions.before(crate::sim::advance_tick),
        )
        .add_systems(Update, finish_boot.run_if(in_state(AppState::Boot)));
        if crate::input::human_input_available(app) {
            app.add_plugins(crate::input::HumanInputPlugin);
        }
    }
}

/// `FixedFirst`, before the tick counter advances: apply state changes the
/// previous tick asked for (a `UiCommand::Select` entering the dive) before
/// this tick runs, as Bevy's per-frame `StateTransition` does when one
/// update runs one tick. So an update that runs many fixed ticks (the
/// windowed game, the replay viewer at speed) changes state at the same tick
/// as a headless run, and replays stay bit-exact (P2-19). With nothing
/// pending it does nothing.
fn apply_state_transitions(world: &mut World) {
    let _ = world.try_run_schedule(bevy::state::state::StateTransition);
}

/// Placeholder: nothing to load yet, so leave Boot immediately.
fn finish_boot(mut next: ResMut<NextState<AppState>>) {
    next.set(AppState::Title);
}

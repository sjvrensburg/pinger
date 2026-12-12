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
            crate::determinism::DeterminismPlugin,
            crate::tuning::GameTunablesPlugin,
            crate::wave::WavePlugin,
            crate::trench::TrenchPlugin,
            crate::sandbox::SandboxPlugin,
            crate::vessel::VesselPlugin,
            crate::perception::PerceptionPlugin,
        ))
        .init_state::<AppState>()
        .add_systems(Update, finish_boot.run_if(in_state(AppState::Boot)));
        if crate::input::human_input_available(app) {
            app.add_plugins(crate::input::HumanInputPlugin);
        }
    }
}

/// Placeholder: nothing to load yet, so leave Boot immediately.
fn finish_boot(mut next: ResMut<NextState<AppState>>) {
    next.set(AppState::Title);
}

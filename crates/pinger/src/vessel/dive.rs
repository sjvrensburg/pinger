//! Entering and leaving [`AppState::Dive`]. See the [`vessel`](super) module docs.

use std::sync::Arc;

use bevy::prelude::*;
use pinger_agent_protocol::UiCommand;
use pinger_trench::shared_test_sector;
use pinger_vessel::{MotionTuning, ResourceTuning, SonarState, SonarTuning};

use super::Vessel;
use crate::command::{CurrentCommands, PendingCommands};
use crate::runtime::RunSeed;
use crate::state::AppState;
use crate::trench::CurrentSector;
use crate::tuning::Tuned;

/// The title-screen item id that starts a dive.
pub const DIVE_SELECT_ID: &str = "dive";

/// The sub's heading at the spawn point, compass radians (north).
pub const SPAWN_HEADING_RAD: f32 = 0.0;

/// Present when the app was launched with `--dive`: on reaching the title,
/// push `Select { id: "dive" }` once (then this is removed).
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct EnterDiveOnTitle;

/// `OnEnter(Title)`: `--dive` selects the dive through the command stream.
pub(super) fn push_launch_select(
    mut commands: Commands,
    launch: Option<Res<EnterDiveOnTitle>>,
    mut pending: ResMut<PendingCommands>,
) {
    if launch.is_some() {
        pending.push_ui(UiCommand::Select {
            id: DIVE_SELECT_ID.into(),
        });
        commands.remove_resource::<EnterDiveOnTitle>();
    }
}

/// `FixedUpdate` (title): `Select { id: "dive" }` starts a dive.
pub(super) fn select_from_title(cmds: Res<CurrentCommands>, mut next: ResMut<NextState<AppState>>) {
    if cmds
        .ui
        .iter()
        .any(|c| matches!(c, UiCommand::Select { id } if id == DIVE_SELECT_ID))
    {
        next.set(AppState::Dive);
    }
}

/// `OnEnter(Dive)`: insert the sector and spawn the sub at its spawn point,
/// its sonar capacitor full and seeded from the run seed.
pub(super) fn enter_dive(
    mut commands: Commands,
    motion: Res<Tuned<MotionTuning>>,
    resources: Res<Tuned<ResourceTuning>>,
    sonar: Res<Tuned<SonarTuning>>,
    seed: Option<Res<RunSeed>>,
) {
    // The P2-04 fixture until procgen (phase 4) picks the sector.
    let sector = shared_test_sector();
    commands.insert_resource(CurrentSector {
        volume: Arc::new(sector.volume.clone()),
    });
    let run = seed.map_or(pinger_core::Seed(0), |s| s.0);
    let vessel = Vessel::new(sector.spawn, SPAWN_HEADING_RAD, &motion, &resources)
        .with_sonar(SonarState::new(run, &sonar));
    info!("dive: entered the test sector at {:?}", sector.spawn);
    commands.spawn((
        Name::new("sub"),
        vessel.focus(),
        vessel,
        DespawnOnExit(AppState::Dive),
    ));
}

/// `OnExit(Dive)`: the sector goes with the sub (the sub despawns itself).
pub(super) fn leave_dive(mut commands: Commands) {
    commands.remove_resource::<CurrentSector>();
}

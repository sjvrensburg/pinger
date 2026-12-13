//! Entering and leaving [`AppState::Dive`]. See the [`vessel`](super) module docs.

use bevy::prelude::*;
use pinger_agent_protocol::UiCommand;
use pinger_core::TrenchPos;
use pinger_vessel::{MotionTuning, ResourceTuning, SonarState, SonarTuning};
use serde::{Deserialize, Serialize};

use super::Vessel;
use crate::command::{CurrentCommands, PendingCommands};
use crate::runtime::RunSeed;
use crate::state::AppState;
use crate::trench::sector::hold_dive_for_generation;
use crate::trench::{SectorChoice, SectorLayout};
use crate::tuning::Tuned;

/// The title-screen item id that starts a dive at once, skipping the
/// briefing (the quick dive; `--dive`, the bots; P6-01, open question Q107).
pub const DIVE_SELECT_ID: &str = "dive";

/// The sub's heading at the spawn point, compass radians (north).
pub const SPAWN_HEADING_RAD: f32 = 0.0;

/// Where and how a dive starts (`assets/tuning/dive.ron`; P3-12, open
/// question Q61; P4-10). Recorded with the other tunables, so a scripted
/// encounter (the sub placed somewhere other than the spawn) and a generated
/// sector replay from their `.pingrec`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiveTuning {
    /// Where the sub starts; `None`: the sector's spawn (chamber A's centre
    /// in `test_sector`, facing north; a generated sector's entry chamber,
    /// facing its first tunnel).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<DiveStart>,
    /// Which sector: `Test` (default) or `Generated(..)`
    /// ([`crate::trench::sector`], P4-10).
    pub sector: SectorChoice,
}

/// Most retries of a rejected generated sector `dive.ron` may ask for.
pub const MAX_RETRIES: u32 = 64;

/// A start pose for the sub.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DiveStart {
    /// Position, metres (`z` depth, positive down); must be open water.
    pub at: TrenchPos,
    /// Compass heading, degrees (0 north, clockwise).
    #[serde(default)]
    pub heading_deg: f32,
}

impl DiveTuning {
    /// Reject values the game cannot start a dive with.
    pub fn validate(&self) -> Result<(), String> {
        if let SectorChoice::Generated { retries, .. } = self.sector
            && retries > MAX_RETRIES
        {
            return Err(format!("sector retries {retries} > {MAX_RETRIES}"));
        }
        match self.start {
            Some(s)
                if ![s.at.x, s.at.y, s.at.z, s.heading_deg]
                    .iter()
                    .all(|v| v.is_finite()) =>
            {
                Err(format!("start {s:?} must be finite"))
            }
            _ => Ok(()),
        }
    }

    /// The start position and compass heading (radians) in a sector whose
    /// spawn is `spawn`, facing `spawn_heading` (compass radians).
    pub fn pose(&self, spawn: TrenchPos, spawn_heading: f32) -> (TrenchPos, f32) {
        match self.start {
            Some(s) => (
                s.at,
                s.heading_deg.to_radians().rem_euclid(std::f32::consts::TAU),
            ),
            None => (spawn, spawn_heading),
        }
    }
}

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

/// `FixedUpdate` (title): `Select { id: "dive" }` starts a dive: on the
/// next tick, or (windowed, generated sector) once the sector is generated,
/// with the fixed clock held meanwhile ([`crate::trench::sector`]).
pub(super) fn select_from_title(world: &mut World) {
    let selected = world
        .resource::<CurrentCommands>()
        .ui
        .iter()
        .any(|c| matches!(c, UiCommand::Select { id } if id == DIVE_SELECT_ID));
    if selected && !hold_dive_for_generation(world) {
        world
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Dive);
    }
}

/// `OnEnter(Dive)`, after [`SectorSystems::Setup`](crate::trench::SectorSystems::Setup)
/// inserted the sector: spawn the sub at its start ([`DiveTuning`]: the
/// sector's spawn by default), its sonar capacitor full and seeded from the
/// run seed.
pub(super) fn enter_dive(
    mut commands: Commands,
    dive: Res<Tuned<DiveTuning>>,
    layout: Res<SectorLayout>,
    motion: Res<Tuned<MotionTuning>>,
    resources: Res<Tuned<ResourceTuning>>,
    sonar: Res<Tuned<SonarTuning>>,
    seed: Option<Res<RunSeed>>,
) {
    let run = seed.map_or(pinger_core::Seed(0), |s| s.0);
    let (at, heading) = dive.pose(layout.spawn, layout.spawn_heading);
    let vessel =
        Vessel::new(at, heading, &motion, &resources).with_sonar(SonarState::new(run, &sonar));
    info!(
        "dive: entered {} at {at:?}, heading {heading:.2} rad",
        layout.source.describe()
    );
    commands.spawn((
        Name::new("sub"),
        vessel.focus(),
        vessel,
        DespawnOnExit(AppState::Dive),
    ));
}

/// `OnExit(Dive)`: the sector goes with the sub (the sub despawns itself).
pub(super) fn leave_dive(mut commands: Commands) {
    commands.remove_resource::<crate::trench::CurrentSector>();
}

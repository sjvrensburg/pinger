//! The Bevy vessel bridge (P2-08): the pure `pinger_vessel` model run once
//! per fixed tick from [`CurrentCommands`], in a dive.
//!
//! # Entering a dive ([`dive`])
//! [`AppState::Dive`] is entered from the title screen by
//! `UiCommand::Select { id: "dive" }` ([`DIVE_SELECT_ID`]); `--dive`
//! ([`EnterDiveOnTitle`]) pushes that command on reaching the title, and
//! humans press `Enter` / gamepad `Start` there ([`crate::input`]). So the
//! entry is in the command log and a `.pingrec` of a dive replays without a
//! flag. On entry the sector is inserted as [`CurrentSector`] (the P2-04
//! `test_sector()` until procgen) and the sub is spawned at its `spawn`
//! point, facing north, with a [`Vessel`] and a [`WaveFocus`]. On exit both
//! are removed.
//!
//! # Per tick (`FixedUpdate`, [`VesselSystems::Step`])
//! After the command latch and before [`WaveSystems::Commands`] (so before
//! the wave window moves and before this tick's pings fire), in the order
//! `pinger_vessel::resources` documents:
//!
//! 1. Levers and actions of [`CurrentCommands`] (and nothing else) become a
//!    [`MotionInput`]: the switches gated by
//!    [`ResourceState::powered_switches`] (a flat battery stops the
//!    thrusters), the cold factor from the cabin temperature,
//!    `PilotAction::{Retrim, Blow, Flood}` as one-shots.
//! 2. [`pinger_vessel::step`] against the [`CurrentSector`] volume.
//! 3. [`pinger_vessel::resources::step`] with
//!    [`ResourceInput::from_motion`], this tick's pings and the manipulator.
//!    Ping costs are charged from the battery for now (P2-17 moves them to
//!    the sonar capacitor and may refuse a ping).
//! 4. [`pinger_vessel::emissions`] with the powered switches → one
//!    [`SoundEmitted`] message per sound; the alarms → one [`ResourceAlarm`]
//!    each.
//! 5. An impact in the step also becomes a [`HullImpact`] message (P2-13,
//!    [`impact`]): its speed, the hull it cost, the contact point and normal.
//! 6. The sub's [`WaveFocus`] follows: position, heading as a unit vector
//!    (`(sin h, cos h)`: north `+y`, clockwise), depth `z`.
//!
//! The wave fires the sub's pings from its ping emissions
//! ([`crate::wave::PingRequest`]): in a dive, `PilotAction::Ping` never
//! reaches the wave directly.
//!
//! Time: the tick's sounds start at `t = (tick − 1) / FIXED_TICK_HZ` seconds,
//! and every step is `1 / FIXED_TICK_HZ` long.
//!
//! The whole [`Vessel`] is hashed into the determinism checksum.

pub mod dive;
pub mod impact;

use bevy::prelude::*;
use pinger_agent_protocol::{PilotAction, PilotCommand, TrimSetting};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{PingKind, StableHasher};
use pinger_vessel::{
    MotionInput, MotionTuning, NoiseInput, NoiseState, NoiseTuning, PingFired, ResourceEvent,
    ResourceInput, ResourceState, ResourceTuning, StepEvents, SystemSwitches, TrimState,
    VesselState,
};

pub use dive::{DIVE_SELECT_ID, EnterDiveOnTitle, SPAWN_HEADING_RAD};
pub use impact::{HullImpact, ImpactTuning};

use crate::command::{CommandSystems, CurrentCommands};
use crate::determinism::{DeterminismSystems, StateHash};
use crate::emission::SoundEmitted;
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::CurrentSector;
use crate::tuning::Tuned;
use crate::wave::{WaveFocus, WaveSystems};

/// The sub: everything the pure vessel model owns, on the entity that also
/// carries the sub's [`WaveFocus`]. Exactly one exists during a dive.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Vessel {
    /// Position, velocity, heading, ballast (P2-05).
    pub state: VesselState,
    /// Battery, air, temperature, hull (P2-06).
    pub resources: ResourceState,
    /// The noise model's creak timer (P2-07).
    pub noise: NoiseState,
    /// The pilot's switches as last commanded (before power gating).
    pub switches: SystemSwitches,
    /// What the last step reported (blow, flood, pumping, impact). The
    /// impact also goes out as a [`HullImpact`].
    pub last_events: StepEvents,
}

impl Vessel {
    /// A fresh sub at rest at `pos`, facing `heading` (compass radians),
    /// trimmed neutral, with full resources and default switches.
    pub fn new(
        pos: pinger_core::TrenchPos,
        heading: f32,
        motion: &MotionTuning,
        resources: &ResourceTuning,
    ) -> Self {
        Self {
            state: VesselState::new(pos, heading, motion),
            resources: ResourceState::new(resources),
            noise: NoiseState::default(),
            switches: SystemSwitches::default(),
            last_events: StepEvents::default(),
        }
    }

    /// The [`WaveFocus`] of a sub in this state: the window centres on it
    /// and shows its depth's slice.
    pub fn focus(&self) -> WaveFocus {
        WaveFocus {
            pos: Vec2::new(self.state.pos.x, self.state.pos.y),
            heading: self.state.forward(),
            depth: self.state.pos.z,
        }
    }

    /// Feed every field into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        let s = &self.state;
        h.write_f32s(&[
            s.pos.x,
            s.pos.y,
            s.pos.z,
            s.vel.x,
            s.vel.y,
            s.vel.z,
            s.heading,
            s.yaw_rate,
            s.throttle,
            s.ballast,
            s.neutral_trim,
            s.pump_flow,
        ])
        .write_bool(s.cavitating)
        .write_bool(s.in_contact)
        .write_u64(trim_code(s.trim));
        self.resources.hash_into(h);
        self.noise.hash_into(h);
        h.write_bool(self.switches.scrubber)
            .write_bool(self.switches.heater)
            .write_bool(self.switches.thrusters);
        let e = &self.last_events;
        h.write_f32s(&[e.blow.unwrap_or(-1.0), e.flood.unwrap_or(-1.0), e.pumped])
            .write_u64(u64::from(e.substeps));
        match e.impact {
            Some(i) => h.write_bool(true).write_f32s(&[
                i.speed, i.normal.x, i.normal.y, i.normal.z, i.point.x, i.point.y, i.point.z,
            ]),
            None => h.write_bool(false),
        };
    }
}

fn trim_code(t: TrimState) -> u64 {
    match t {
        TrimState::Positive => 0,
        TrimState::Neutral => 1,
        TrimState::Negative => 2,
    }
}

/// A resource alarm crossed this tick (edge-triggered, P2-06). The HUD
/// (P2-12) and agent observations read it.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq, Deref)]
pub struct ResourceAlarm(pub ResourceEvent);

/// The vessel's per-tick systems in `FixedUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum VesselSystems {
    /// Commands → motion, resources, sounds, focus. Before
    /// [`WaveSystems::Commands`].
    Step,
}

/// The vessel bridge. Part of [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct VesselPlugin;

impl Plugin for VesselPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<SoundEmitted>()
            .add_message::<ResourceAlarm>()
            .add_message::<HullImpact>()
            .configure_sets(
                FixedUpdate,
                VesselSystems::Step
                    .after(CommandSystems::Latch)
                    .before(WaveSystems::Commands),
            )
            .add_systems(OnEnter(AppState::Title), dive::push_launch_select)
            .add_systems(OnEnter(AppState::Dive), dive::enter_dive)
            .add_systems(OnExit(AppState::Dive), dive::leave_dive)
            .add_systems(
                FixedUpdate,
                (
                    dive::select_from_title.run_if(in_state(AppState::Title)),
                    step_vessel
                        .in_set(VesselSystems::Step)
                        .run_if(in_state(AppState::Dive))
                        .run_if(resource_exists::<CurrentSector>),
                ),
            )
            .add_systems(
                FixedLast,
                hash_vessel.in_set(DeterminismSystems::Contribute),
            );
    }
}

/// The protocol's trim lever as the vessel model's.
pub fn trim_state(t: TrimSetting) -> TrimState {
    match t {
        TrimSetting::Positive => TrimState::Positive,
        TrimSetting::Neutral => TrimState::Neutral,
        TrimSetting::Negative => TrimState::Negative,
    }
}

/// The protocol's ping kind as the model's.
pub fn ping_kind(kind: pinger_agent_protocol::PingKind) -> PingKind {
    match kind {
        pinger_agent_protocol::PingKind::Tick => PingKind::Tick,
        pinger_agent_protocol::PingKind::Sweep => PingKind::Sweep,
        pinger_agent_protocol::PingKind::Pulse => PingKind::Pulse,
    }
}

/// The pilot's switches in a command.
pub fn commanded_switches(cmd: &PilotCommand) -> SystemSwitches {
    SystemSwitches {
        scrubber: cmd.scrubber,
        heater: cmd.heater,
        thrusters: cmd.thrusters,
    }
}

/// The pings a command fires, in issue order (aim `None` = straight ahead).
pub fn commanded_pings(cmd: &PilotCommand) -> Vec<PingFired> {
    cmd.actions
        .iter()
        .filter_map(|a| match *a {
            PilotAction::Ping { kind, aim_deg } => Some(PingFired {
                kind: ping_kind(kind),
                aim_deg: aim_deg.unwrap_or(0.0),
            }),
            _ => None,
        })
        .collect()
}

/// One fixed tick of the vessel. Pure apart from the tunables: `cmd` is this
/// tick's (sanitised) pilot command, `tick` the 1-based [`SimTick`].
/// Returns the tick's sounds and alarms. See the [module docs](self).
#[allow(clippy::too_many_arguments)]
pub fn tick_vessel(
    vessel: &mut Vessel,
    cmd: &PilotCommand,
    tick: u64,
    field: &dyn pinger_core::DensityField,
    motion: &MotionTuning,
    resources: &ResourceTuning,
    noise: &NoiseTuning,
) -> (Vec<pinger_core::Emission>, Vec<ResourceEvent>) {
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let has = |want: PilotAction| cmd.actions.contains(&want);

    vessel.switches = commanded_switches(cmd);
    let powered = vessel.resources.powered_switches(vessel.switches);
    let input = MotionInput {
        throttle: cmd.throttle,
        yaw: cmd.yaw,
        trim: trim_state(cmd.trim),
        retrim: has(PilotAction::Retrim),
        blow: has(PilotAction::Blow),
        flood: has(PilotAction::Flood),
        silent_running: cmd.silent_running,
        thrusters: powered.thrusters,
        cold_factor: vessel.resources.cold_factor(motion),
    };
    let events = pinger_vessel::step(&mut vessel.state, &input, field, motion, dt);
    vessel.last_events = events;

    let pings = commanded_pings(cmd);
    let manipulator = has(PilotAction::Manipulator);
    let res_input = ResourceInput {
        pings: pings.iter().map(|p| p.kind).collect(),
        manipulator,
        ..ResourceInput::from_motion(&vessel.state, &events, vessel.switches)
    };
    let alarms = pinger_vessel::resources::step(&mut vessel.resources, &res_input, resources, dt);

    let noise_input = NoiseInput {
        t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
        dt,
        over_depth: resources.over_depth(vessel.state.pos.z),
        manipulator,
        pings: &pings,
    };
    let sounds = pinger_vessel::emissions(
        &vessel.state,
        &powered,
        &events,
        &noise_input,
        &mut vessel.noise,
        noise,
    );
    (sounds, alarms)
}

/// `FixedUpdate` ([`VesselSystems::Step`], in a dive): run [`tick_vessel`]
/// for the sub, send its sounds, alarms and impact, move its focus.
#[allow(clippy::too_many_arguments)]
fn step_vessel(
    cmds: Res<CurrentCommands>,
    tick: Res<SimTick>,
    sector: Res<CurrentSector>,
    motion: Res<Tuned<MotionTuning>>,
    resources: Res<Tuned<ResourceTuning>>,
    noise: Res<Tuned<NoiseTuning>>,
    mut subs: Query<(&mut Vessel, &mut WaveFocus)>,
    mut sounds: MessageWriter<SoundEmitted>,
    mut alarms: MessageWriter<ResourceAlarm>,
    mut impacts: MessageWriter<HullImpact>,
) {
    for (mut vessel, mut focus) in &mut subs {
        let hull_before = vessel.resources.hull_pct;
        let (emitted, fired) = tick_vessel(
            &mut vessel,
            &cmds.pilot,
            tick.0,
            &*sector.volume,
            &motion,
            &resources,
            &noise,
        );
        sounds.write_batch(emitted.into_iter().map(SoundEmitted));
        alarms.write_batch(fired.into_iter().map(ResourceAlarm));
        if let Some(hit) = vessel.last_events.impact {
            impacts.write(HullImpact::new(tick.0, &hit, hull_before, &resources));
        }
        *focus = vessel.focus();
    }
}

/// Checksum contribution: every [`Vessel`] (at most one; sorted by bit
/// pattern of the hash for a stable order).
fn hash_vessel(subs: Query<&Vessel>, mut hash: ResMut<StateHash>) {
    let mut all: Vec<u64> = subs
        .iter()
        .map(|v| {
            let mut h = StableHasher::new();
            v.hash_into(&mut h);
            h.finish()
        })
        .collect();
    if all.is_empty() {
        return;
    }
    all.sort_unstable();
    hash.add("vessel", |h| {
        h.write_u64(all.len() as u64);
        for v in &all {
            h.write_u64(*v);
        }
    });
}

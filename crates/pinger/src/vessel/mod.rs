//! The Bevy vessel bridge (P2-08): the pure `pinger_vessel` model run once
//! per fixed tick from [`CurrentCommands`], in a dive.
//!
//! # Entering a dive ([`dive`])
//! [`AppState::Dive`] is entered from the briefing by `UiCommand::Select {
//! id: "start_dive" }` ([`crate::flow`], P6-01), or straight from the title
//! by its quick dive, `UiCommand::Select { id: "dive" }`
//! ([`DIVE_SELECT_ID`]); `--dive` ([`EnterDiveOnTitle`]) pushes the latter
//! on reaching the title, and humans pick either from the menus
//! ([`crate::input`]). So the entry is in the command log and a `.pingrec`
//! of a dive replays without a flag. How a dive ends: [`dive_end`].
//!
//! On entry the sector is inserted as [`CurrentSector`] (the P2-04
//! `test_sector()`, or a generated one: [`crate::trench::sector`], P4-10)
//! and the sub is spawned at its `spawn` point, facing its spawn heading
//! (north in the test sector), with a [`Vessel`] and a [`WaveFocus`]. On
//! exit both are removed.
//!
//! # Per tick (`FixedUpdate`, [`VesselSystems::Step`])
//! After the command latch and before [`WaveSystems::Commands`] (so before
//! the wave window moves and before this tick's pings fire), in the order
//! `pinger_vessel::resources` documents:
//!
//! 1. Levers and actions of [`CurrentCommands`] (and nothing else) become a
//!    [`MotionInput`]: the switches gated by
//!    [`ResourceState::powered_switches`] (a flat battery stops the
//!    thrusters),
//!    `PilotAction::{Retrim, Blow, Flood}` as one-shots.
//! 2. [`pinger_vessel::step`] against the [`CurrentSector`] volume.
//! 3. The sonar capacitor (P2-17, [`pinger_vessel::sonar::step`]):
//!    recharge from the battery, then this tick's pings in issue order. A
//!    ping without enough charge is **refused**: it makes no emission (so it
//!    never reaches the wave), and becomes a [`DryClick`] message (the soft
//!    click of an empty sonar, for audio, P5) and a refusal in the fair
//!    [`SonarObservation`](crate::perception::SonarObservation).
//! 4. [`pinger_vessel::resources::step`] with
//!    [`ResourceInput::from_motion`], the *accepted* pings and the
//!    manipulator arm while it works (ping battery costs default to 0: the
//!    capacitor pays). The arm works when the recorder rules say so
//!    ([`crate::recorders`], P6-02, before this step), not on a bare
//!    `PilotAction::Manipulator`.
//! 5. [`pinger_vessel::emissions`] with the powered switches and the
//!    accepted pings → one [`SoundEmitted`] message per sound; the alarms →
//!    one [`ResourceAlarm`] each.
//! 6. An impact in the step also becomes a [`HullImpact`] message (P2-13,
//!    [`impact`]): its speed, the hull it cost, the contact point and normal.
//! 7. The sub's [`WaveFocus`] follows: position, heading as a unit vector
//!    (`(sin h, cos h)`: north `+y`, clockwise), depth `z`.
//!
//! The clatter charges (P3-07, [`clatter`]) run after this step: a
//! `PilotAction::Decoy` throws one.
//!
//! The wave fires the sub's pings from its ping emissions
//! ([`crate::wave::PingRequest`]): in a dive, `PilotAction::Ping` never
//! reaches the wave directly.
//!
//! Time: the tick's sounds start at `t = (tick − 1) / FIXED_TICK_HZ` seconds,
//! and every step is `1 / FIXED_TICK_HZ` long.
//!
//! The whole [`Vessel`] (the capacitor included: charge, cycle factor, jitter
//! stream position, gauge) is hashed into the determinism checksum. The
//! capacitor's jitter stream is the run seed's `"vessel/sonar"`
//! ([`pinger_vessel::SONAR_STREAM`]), seeded on entering the dive.

pub mod clatter;
pub mod dive;
pub mod dive_end;
pub mod impact;

use bevy::prelude::*;
use pinger_agent_protocol::{PilotAction, PilotCommand, TrimSetting};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{PingKind, StableHasher};
use pinger_vessel::{
    FaultKind, Faults, MotionInput, MotionTuning, NoiseInput, NoiseState, NoiseTuning, PingFired,
    ResourceEvent, ResourceInput, ResourceKind, ResourceState, ResourceTuning, SonarState,
    SonarTuning, StepEvents, SystemSwitches, TrimState, VesselState,
};

pub use clatter::{ClatterCharge, ClatterPlugin, ClatterState, ClatterSystems, ClatterTuning};
pub use dive::{DIVE_SELECT_ID, DiveStart, DiveTuning, EnterDiveOnTitle, SPAWN_HEADING_RAD};
pub use dive_end::{DiveEnded, HullBlame};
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
    /// Battery, air, hull (P2-06).
    pub resources: ResourceState,
    /// The noise model's creak timer (P2-07).
    pub noise: NoiseState,
    /// The sonar capacitor (P2-17). Its exact charge is hidden state: the
    /// pilot sees only [`HudState::sonar`](crate::perception::HudState::sonar).
    pub sonar: SonarState,
    /// The pilot's switches as last commanded (before power gating).
    pub switches: SystemSwitches,
    /// What the last step reported (blow, flood, pumping, impact). The
    /// impact also goes out as a [`HullImpact`].
    pub last_events: StepEvents,
    /// System faults from hard knocks (Q286): which systems are out and for
    /// how long.
    pub faults: Faults,
}

impl Vessel {
    /// A fresh sub at rest at `pos`, facing `heading` (compass radians),
    /// trimmed neutral, with full resources and default switches. Its sonar
    /// capacitor is full, with the jitter stream of seed 0: a dive seeds it
    /// from the run seed ([`Vessel::with_sonar`]).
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
            sonar: SonarState::default(),
            switches: SystemSwitches::default(),
            last_events: StepEvents::default(),
            faults: Faults::new(),
        }
    }

    /// This sub with the sonar capacitor `sonar` (e.g. seeded from the run).
    pub fn with_sonar(mut self, sonar: SonarState) -> Self {
        self.sonar = sonar;
        self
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
        .write_bool(s.depth_hold)
        .write_u64(trim_code(s.trim));
        self.resources.hash_into(h);
        self.noise.hash_into(h);
        self.sonar.hash_into(h);
        self.faults.hash_into(h);
        h.write_bool(self.switches.scrubber)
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

/// A ping refused for lack of capacitor charge (P2-17): the sonar's soft
/// "dry click". For the audio (P5); the fair observation carries the
/// refusal through [`SonarObservation`](crate::perception::SonarObservation).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DryClick {
    /// The fixed tick of the refusal.
    pub tick: u64,
    /// The ping kind that was refused.
    pub kind: PingKind,
}

/// What one [`tick_vessel`] produced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VesselTick {
    /// The tick's sounds (accepted pings included, refused ones not).
    pub sounds: Vec<pinger_core::Emission>,
    /// Resource alarms that fired.
    pub alarms: Vec<ResourceEvent>,
    /// Pings the capacitor refused, in issue order.
    pub refused: Vec<PingKind>,
}

/// The tunables [`tick_vessel`] reads.
#[derive(Debug, Clone, Copy)]
pub struct VesselTunings<'a> {
    /// Motion model.
    pub motion: &'a MotionTuning,
    /// Resources.
    pub resources: &'a ResourceTuning,
    /// Noise signature.
    pub noise: &'a NoiseTuning,
    /// Sonar capacitor.
    pub sonar: &'a SonarTuning,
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
        app.add_plugins(ClatterPlugin)
            .add_message::<SoundEmitted>()
            .add_message::<ResourceAlarm>()
            .add_message::<HullImpact>()
            .add_message::<DryClick>()
            .configure_sets(
                FixedUpdate,
                VesselSystems::Step
                    .after(CommandSystems::Latch)
                    .before(WaveSystems::Commands),
            )
            .add_systems(OnEnter(AppState::Title), dive::push_launch_select)
            .add_systems(
                OnEnter(AppState::Dive),
                (
                    dive::enter_dive.after(crate::trench::SectorSystems::Setup),
                    dive_end::clear_dive_end,
                ),
            )
            .add_systems(
                OnExit(AppState::Dive),
                (dive::leave_dive, dive_end::clear_blame),
            )
            .add_systems(
                FixedUpdate,
                (
                    // On the title nothing else of a dive runs.
                    dive::select_from_title
                        .before(crate::flow::FlowSystems::Rules)
                        .ambiguous_with_all()
                        .run_if(in_state(AppState::Title)),
                    step_vessel
                        .in_set(VesselSystems::Step)
                        .run_if(in_state(AppState::Dive))
                        .run_if(resource_exists::<CurrentSector>),
                    dive_end::record_listener_hits
                        .after(crate::ai::ListenerBodySystems::Contact)
                        .run_if(in_state(AppState::Dive)),
                ),
            )
            .add_systems(
                FixedLast,
                (hash_vessel, dive_end::hash_dive_end).in_set(DeterminismSystems::Contribute),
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
    }
}

/// The pilot's switches in a command.
pub fn commanded_switches(cmd: &PilotCommand) -> SystemSwitches {
    SystemSwitches {
        scrubber: cmd.scrubber,
        thrusters: cmd.thrusters,
    }
}

/// The model's ping kind as the protocol's.
pub fn wire_ping_kind(kind: PingKind) -> pinger_agent_protocol::PingKind {
    match kind {
        PingKind::Tick => pinger_agent_protocol::PingKind::Tick,
        PingKind::Sweep => pinger_agent_protocol::PingKind::Sweep,
    }
}

/// The pings a command asks for (before the capacitor), in issue order (aim `None` = straight ahead).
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
/// tick's (sanitised) pilot command, `arm_working` whether the manipulator
/// arm works this tick (the recorder rules decide, P6-02: it whines and
/// draws power), `tick` the 1-based [`SimTick`]. Returns the tick's sounds,
/// alarms and refused pings. See the [module docs](self).
pub fn tick_vessel(
    vessel: &mut Vessel,
    cmd: &PilotCommand,
    arm_working: bool,
    tick: u64,
    field: &dyn pinger_core::DensityField,
    tunings: VesselTunings<'_>,
) -> VesselTick {
    let VesselTunings {
        motion,
        resources,
        noise,
        sonar,
    } = tunings;
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let has = |want: PilotAction| cmd.actions.contains(&want);

    // Step faults: reduce remaining time.
    vessel.faults.step(dt);

    vessel.switches = commanded_switches(cmd);
    let powered = vessel.resources.powered_switches(vessel.switches);

    // Faulted thrusters: no thrust or yaw.
    let thrusters_out = vessel.faults.is_out(FaultKind::Thrusters);
    let (throttle, yaw) = if thrusters_out {
        (0.0, 0.0)
    } else {
        (cmd.throttle, cmd.yaw)
    };

    let input = MotionInput {
        throttle,
        yaw,
        trim: trim_state(cmd.trim),
        retrim: has(PilotAction::Retrim),
        blow: has(PilotAction::Blow),
        flood: has(PilotAction::Flood),
        silent_running: cmd.silent_running,
        thrusters: powered.thrusters && !thrusters_out,
    };
    let events = pinger_vessel::step(&mut vessel.state, &input, field, motion, dt);
    vessel.last_events = events;

    // Faulted sonar: all pings are refused.
    let sonar_out = if vessel.faults.is_out(FaultKind::Sonar) {
        pinger_vessel::sonar::SonarOutcome {
            fired: Vec::new(),
            refused: commanded_pings(cmd).iter().map(|p| p.kind).collect(),
            drawn_wh: 0.0,
        }
    } else {
        pinger_vessel::sonar::step(
            &mut vessel.sonar,
            &mut vessel.resources,
            &commanded_pings(cmd),
            cmd.silent_running,
            sonar,
            dt,
        )
    };
    let pings = sonar_out.fired;
    let manipulator = arm_working;

    // Faulted scrubber: the switch is forced off for the resource step.
    let res_switches = if vessel.faults.is_out(FaultKind::Scrubber) {
        SystemSwitches {
            scrubber: false,
            ..vessel.switches
        }
    } else {
        vessel.switches
    };
    let res_input = ResourceInput {
        pings: pings.iter().map(|p| p.kind).collect(),
        manipulator,
        ..ResourceInput::from_motion(&vessel.state, &events, res_switches)
    };
    let alarms = pinger_vessel::resources::step(&mut vessel.resources, &res_input, resources, dt);

    // A hard impact may knock out a system (after the hull damage is charged).
    if let Some(hit) = events.impact {
        vessel.faults.knock(
            hit.speed,
            hit.point,
            vessel.state.pos,
            vessel.state.forward(),
            resources,
        );
    }

    let noise_input = NoiseInput {
        t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
        dt,
        over_depth: resources.over_depth(vessel.state.pos.z),
        hull_lost_pct: (100.0 - vessel.resources.hull_pct) as f32,
        manipulator,
        silent_running: cmd.silent_running,
        pings: &pings,
    };
    // Faulted systems are quiet: their switches are forced off for noise too.
    let noise_switches = if vessel.faults.is_out(FaultKind::Scrubber) {
        SystemSwitches {
            scrubber: false,
            ..powered
        }
    } else {
        powered
    };
    let noise_switches = if thrusters_out {
        SystemSwitches {
            thrusters: false,
            ..noise_switches
        }
    } else {
        noise_switches
    };
    let sounds = pinger_vessel::emissions(
        &vessel.state,
        &noise_switches,
        &events,
        &noise_input,
        &mut vessel.noise,
        noise,
    );
    VesselTick {
        sounds,
        alarms,
        refused: sonar_out.refused,
    }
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
    sonar: Res<Tuned<SonarTuning>>,
    mut subs: Query<(&mut Vessel, &mut WaveFocus)>,
    mut sounds: MessageWriter<SoundEmitted>,
    mut alarms: MessageWriter<ResourceAlarm>,
    mut impacts: MessageWriter<HullImpact>,
    mut clicks: MessageWriter<DryClick>,
    (mut commands, ended, blame, flow, arm): (
        Commands,
        Option<Res<DiveEnded>>,
        Option<Res<dive_end::HullBlame>>,
        Res<Tuned<crate::flow::FlowTuning>>,
        Option<Res<crate::recorders::RecorderState>>,
    ),
) {
    for (mut vessel, mut focus) in &mut subs {
        let hull_before = vessel.resources.hull_pct;
        // A dive that has ended takes no more commands (`dive_end`).
        let dead = ended.as_ref().map(|_| dive_end::dead_command(&vessel));
        let out = tick_vessel(
            &mut vessel,
            dead.as_ref().unwrap_or(&cmds.pilot),
            arm.as_ref().is_some_and(|a| a.worked),
            tick.0,
            &*sector.volume,
            VesselTunings {
                motion: &motion,
                resources: &resources,
                noise: &noise,
                sonar: &sonar,
            },
        );
        let listener = blame
            .as_ref()
            .is_some_and(|b| b.listener_at(tick.0, flow.listener_blame_ticks()));
        if ended.is_none()
            && let Some(cause) = dive_end::dive_ends(
                &out.alarms,
                listener,
                vessel.resources.latch(ResourceKind::Oxygen).failure,
                arm.as_ref().is_some_and(|a| a.air_held()),
            )
        {
            info!("tick {}: the dive is over ({cause:?})", tick.0);
            commands.insert_resource(DiveEnded {
                cause,
                tick: tick.0,
            });
        }
        sounds.write_batch(out.sounds.into_iter().map(SoundEmitted));
        alarms.write_batch(out.alarms.into_iter().map(ResourceAlarm));
        clicks.write_batch(
            out.refused
                .into_iter()
                .map(|kind| DryClick { tick: tick.0, kind }),
        );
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

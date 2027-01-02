//! Creatures in the game (phase 3): the runtime that gives the pure brains
//! of `pinger_fauna` (P3-04) ears and a body (P3-03 glue), and the Latcher
//! (P3-05).
//!
//! # Pieces
//! * [`creature`]: [`Creature`] (the component: [`CreatureId`],
//!   [`Species`], [`Body`], the `CreatureBrain`, its [`Ear`](crate::acoustics::Ear),
//!   an [`Attachment`]), kinematic steering ([`creature::steer`]) and
//!   motion that never enters rock ([`creature::move_body`]).
//! * [`perception`]: what a creature hears this tick, through the sounds
//!   in flight and the acoustic ledger, as `Heard`s with noisy origins.
//! * [`latcher`]: the Latcher's attach, scrape and detach rules.
//! * [`siltback`]: the Siltback (Q356): a lump of silt until a loud sub is
//!   close above it, then a rush and a hold that drains the hull.
//! * [`listener_body`]: the Listener's body effects (P3-06a): its acoustic
//!   absence in the wave window, its ghost presence above and below, the
//!   fathometer echo it makes, and its contact with the hull. Its brain and
//!   movement are the runtime's (P3-06, [below](#the-listener-p3-06)).
//! * [`prey`]: the Chatterer swarms (P6-12), the Listener's prey: their
//!   own entities ([`Prey`], ids apart from the creatures'), spawned,
//!   moved, heard, caught ([`PreyCaught`]: the Listener feeds, the pilot
//!   hears `listener.kill`) and hashed after the creatures each tick.
//! * [`CreatureTuning`] (`assets/tuning/creatures.ron`): whether and where
//!   creatures spawn, their bodies, the Latcher's rules, the debug deterrent
//!   gate. Read every tick. The brains' tunables are `fauna.ron`
//!   (`pinger_fauna::FaunaTuning`), also read every tick.
//!
//! # Life cycle
//! On entering a dive ([`spawn_creatures`]) the sector's nav graph
//! ([`CreatureNav`]: `test_sector_nav`, or a generated sector's Listener
//! graph, P4-10) is inserted and, if `spawn` is on, one entity per
//! [`SpawnPoint`] (a generated sector's placements, else `spawns`) in order, with
//! [`CreatureId`] 1, 2, … in that order, at rest at its point (its home)
//! with a fresh brain and ear (a Listener also gets its [`ListenerBody`]).
//! They despawn on leaving the dive. The default `test_sector` list: the
//! Latcher in C's silt bed, and a Listener patrolling the deep side (D, the
//! C–D tunnel, C and the chimney up to just under the thermocline; Q53).
//!
//! # Per tick (`FixedUpdate`, in a dive, every creature in [`CreatureId`] order)
//! 1. [`AiSystems::Move`] (after `VesselSystems::Step`): [`clear_own_sounds`]
//!    empties every creature's `own_sounds` for the tick, then every body
//!    moves on the intent its brain gave last tick. Attached, it rides the
//!    hull at its attach point; free, [`creature::steer`] toward the
//!    intent's waypoint and depth at the intent's speed, or straight at the
//!    brain's goal (its target, or home; moved a body's radius off rock when
//!    it lies on a floor or wall, [`creature::clear_goal`]) when there is
//!    room for its body all the way to it ([`creature::local_shortcut`]): the
//!    nav graph is for getting round rock, not for crossing a chamber. A
//!    corner in the way is gone round ([`creature::detour`], Q354), and the
//!    point it swims for is looked at four times a second
//!    ([`creature::Course`]). Then
//!    [`sync_listener_bodies`]: a Listener's [`ListenerBody`] (on the same
//!    entity) takes its creature's position and heading, before
//!    [`ListenerBodySystems::Contact`] and [`ListenerBodySystems::Overlay`],
//!    so the void, the ghost outline, the sounder echo and the contact all
//!    use this tick's position (open question Q50).
//! 2. [`ListenerBodySystems::Contact`]: a Listener's footprint over the
//!    hull is a hit ([`ListenerContact`]), and its impact thud is the
//!    Listener's own sound (Q224: it goes into `Creature::own_sounds`). Then
//!    [`AiSystems::Emit`] (before the passive sweep and
//!    `AcousticsSystems::Record`, so both see this tick's sounds whatever
//!    the executor does): creatures write their sounds (`SoundEmitted`): the
//!    Latcher's and the Siltback's scrape, a swimming Siltback's rush, a moving Listener's presence ([`PresenceTuning`],
//!    Q60). Each adds what it wrote to `Creature::own_sounds`.
//! 3. `AcousticsSystems::Record`: the store records the tick's sounds.
//! 4. [`AiSystems::Think`] (after it):
//!    1. **Hear** ([`perception::hear`]): own sounds skipped, arrivals through the ledger,
//!       `perceive` with the creature's `fauna/perception` stream.
//!    2. **Touch**: the Listener touches the sub **only** through a
//!       [`ListenerContact`] its body dealt this tick (one contact rule, Q51).
//!       Others: attached, [`latcher::detach_check`] (dark and still,
//!       a damaging scrape on rock, the deterrent) may say `Dislodged`; free
//!       and homing on a sound (investigating or hunting), and not within
//!       `regrip_after_s` of letting go, `Contact` when its body is within
//!       `contact_gap_m` of the hull
//!       ([`creature::hull_gap_m`]).
//!    3. **Brain**: `Brain::tick` with `BrainInputs` (no ground truth: what
//!       it heard, its touch, its own position, the nav graph) and its
//!       `fauna/brain` stream; the species' `fauna.ron` section read this tick.
//!    4. **Act**: `attach` pins the body to the hull point nearest it,
//!       `release` lets go and recoils, `strike` (the Listener) is a
//!       [`CreatureEvent`] notification (the hit was the `ListenerContact`).
//!       Every action is a [`CreatureEvent`].
//!    5. **Drain** ([`siltback::drain_hull`]): a Siltback holding on takes
//!       its share of the hull.
//!
//! # The Listener (P3-06)
//! One entity: a [`Creature`] of [`Species::Listener`] (brain, ears, a
//! movement sphere of `radius_m` 6 m, half its footprint's width, so it fits
//! the 18–20 m tunnels and the chimney; open question Q50) and a
//! [`ListenerBody`] (the 30 × 12 m footprint and its effects) with the same
//! id. It moves on the chamber/chimney nav graph (no D–A ramp), so it
//! changes depth band only through the chimney. It hurts the hull in one
//! way: its footprint overlapping the hull while it investigates or hunts
//! ([`ListenerBodySystems::Contact`]: 50 %, then a 5 s cooldown); the hit
//! makes its brain strike (Attack, held `attack_hold_s`), then recoil
//! (LoseInterest ignores contact), so one strike is one hit (Q51). A hull
//! at 0 % ends the dive ([`crate::vessel::DiveEnded`], Q52).
//!
//! Rules read only commands (the deterrent is a `UiCommand`) and world
//! state; nothing here reads input devices.
//!
//! # Fairness (ADR 0008)
//! Nothing a creature is, does or knows reaches the fair observation: the
//! pilot perceives creatures only through the existing channels (the
//! hydrophone's cues, e.g. `latcher.scrape` and `listener.presence`; the scope; impacts). The
//! replay viewer's spectator map draws them (oracle presentation,
//! [`crate::viewer`]).
//!
//! # Determinism
//! Every creature (id, species, body, brain, ear, attachment, this tick's
//! own sounds, last intent) is hashed in `DeterminismSystems::Contribute`,
//! sorted by [`CreatureId`]. RNG: `pinger_fauna::creature_rng` per
//! creature, stream and tick. Nothing iterates in `Entity` order.
//!
//! # Cost
//! Measured in release (`perf_latcher` in `tests/ai_latcher.rs`):
//! see `docs/perf.md` and open question Q44.

pub mod creature;
pub mod latcher;
pub mod listener_body;
pub mod perception;
pub mod prey;
pub mod siltback;

pub use listener_body::{
    BodyPresence, EchoTuning, Footprint, ListenerBody, ListenerBodyPlugin, ListenerBodySystems,
    ListenerBodyTuning, ListenerContact, ListenerOverlay, OverlayInput, OverlayStats,
};

use std::borrow::Cow;

use bevy::prelude::*;
use pinger_acoustics::ledger::{Ledger, LedgerTuning};
use pinger_acoustics::timing::WaveTiming;
use pinger_agent_protocol::UiCommand;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind, Seed, StableHasher, TrenchPos};
use pinger_fauna::{
    BRAIN_STREAM, Brain, BrainInputs, BrainTuning, CreatureBrain, FaunaTuning, NavGraph, OwnState,
    SpeciesTuning, Territory, Touch, brain::patrol_by_name, creature_rng, test_sector_nav,
};
use pinger_trench::shared_test_sector;
use pinger_vessel::MotionTuning;
use serde::{Deserialize, Serialize};

pub use creature::{Attachment, Body, BodyTuning, Creature, CreatureId, Hull, Species};
pub use latcher::LatcherTuning;
pub use prey::{ChattererTuning, Prey, PreyCaught, PreyId, PreySound, SwarmSpawn};
pub use siltback::SiltbackTuning;

use crate::acoustics::{AcousticsSystems, SoundsInFlight, acoustic_env};
use crate::command::CurrentCommands;
use crate::determinism::{DeterminismSystems, StateHash};
use crate::emission::SoundEmitted;
use crate::perception::PerceptionSystems;
use crate::runtime::RunSeed;
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::{CurrentSector, SectorLayout};
use crate::tuning::{Tunable, Tuned, apply_tunable_text};
use crate::vessel::{HullImpact, Vessel, VesselSystems};

/// The `UiCommand::Select` id of the debug deterrent (P3-05 detach path
/// (c)), honoured only with `debug_deterrent: true` in `creatures.ron`.
pub const DETERRENT_SELECT_ID: &str = "debug.deterrent";

/// Where one creature starts (and rests: its home).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpawnPoint {
    /// What it is.
    pub species: Species,
    /// Its home, metres (`z` depth, positive down); must be open water.
    pub at: TrenchPos,
    /// Nav graph node names it patrols in a loop (empty: it rests at home).
    #[serde(default)]
    pub patrol: Vec<String>,
}

/// The creature runtime's tunables (`assets/tuning/creatures.ron`). See
/// the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CreatureTuning {
    /// Spawn creatures on entering a dive (off: a creature-free dive, for
    /// tests and bots that need one).
    pub spawn: bool,
    /// Who spawns where, in [`CreatureId`] order (the `test_sector` list
    /// until procgen places creatures).
    pub spawns: Vec<SpawnPoint>,
    /// Honour the debug deterrent command ([`DETERRENT_SELECT_ID`]).
    pub debug_deterrent: bool,
    /// The Latcher's body and rules.
    pub latcher: LatcherTuning,
    /// The Siltback's body and rules (Q356).
    pub siltback: SiltbackTuning,
    /// The Listener's movement body (its footprint and effects are
    /// `listener_body.ron`).
    pub listener: BodyTuning,
    /// The sound of the Listener moving (P3-12, open question Q60).
    pub listener_presence: PresenceTuning,
    /// The Listener's warning call while it is wary of the sub (Q240).
    pub listener_warning: WarningTuning,
    /// The Chatterer swarms, the Listener's prey (P6-12, [`prey`]).
    pub chatterer: ChattererTuning,
}

/// The Listener's presence (`creatures.ron` `listener_presence`; P3-12,
/// open question Q60): the low wash of its body moving through the water,
/// "a sub-bass presence felt more than heard, rising when near" (P5-05).
/// One continuous [`EmissionKind::ListenerPresence`] per tick at its body's
/// centre while it moves at least `min_speed_mps`, at
/// `level_db + db_per_doubling · log2(speed / ref_speed_mps)`: silent at
/// rest, quiet on patrol, loudest hunting. The pilot hears it as the
/// `listener.presence` cue; the Listener never hears its own.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresenceTuning {
    /// Source level at `ref_speed_mps`, dB at 1 m.
    pub level_db: f32,
    /// The speed `level_db` is for, m/s (> 0).
    pub ref_speed_mps: f32,
    /// Level change per doubling of speed, dB (>= 0).
    pub db_per_doubling: f32,
    /// Silent below this speed, m/s (>= 0).
    pub min_speed_mps: f32,
    /// Its band.
    pub band: Band,
}

impl Default for PresenceTuning {
    fn default() -> Self {
        Self {
            level_db: 110.0,
            ref_speed_mps: 3.5,
            db_per_doubling: 12.0,
            min_speed_mps: 0.25,
            band: Band::Low,
        }
    }
}

impl PresenceTuning {
    /// Reject values the runtime cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let finite = [
            self.level_db,
            self.ref_speed_mps,
            self.db_per_doubling,
            self.min_speed_mps,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite
            || self.ref_speed_mps <= 0.0
            || self.db_per_doubling < 0.0
            || self.min_speed_mps < 0.0
        {
            return Err(format!(
                "presence {self:?}: finite, ref_speed_mps > 0, the rest >= 0"
            ));
        }
        Ok(())
    }

    /// The presence of a Listener at `pos` moving at `speed_mps` on tick
    /// `tick` (1-based): one tick of a continuous source, or `None` below
    /// `min_speed_mps`.
    pub fn emission(&self, pos: TrenchPos, speed_mps: f32, tick: u64) -> Option<Emission> {
        if !(speed_mps >= self.min_speed_mps && speed_mps > 0.0) {
            return None;
        }
        let level = self.level_db + self.db_per_doubling * (speed_mps / self.ref_speed_mps).log2();
        Some(Emission {
            kind: EmissionKind::ListenerPresence,
            pos,
            t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
            source_level_db: level,
            band: self.band,
            duration_s: (1.0 / FIXED_TICK_HZ) as f32,
            directivity: None,
        })
    }
}

/// The Listener's warning call (`creatures.ron` `listener_warning`; open
/// question Q240): while its brain is wary of the sub, after a strike or
/// before one (`fauna.ron` `post_strike_warning_s`, Q238, Q316) it calls from its body's
/// centre, first on the tick the warning starts and then every `period_s`
/// until the warning ends (or a ping ends it). One
/// [`EmissionKind::ListenerWarning`] impulse per call; the pilot hears one
/// ongoing `listener.warning` cue that stops when the warning does. The
/// Listener never hears its own.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WarningTuning {
    /// Source level, dB at 1 m.
    pub level_db: f32,
    /// Its band.
    pub band: Band,
    /// How long one call lasts, seconds (> 0).
    pub duration_s: f32,
    /// Seconds from one call to the next (> 0). Keep it under the
    /// hydrophone's `periodic_hold_s` so the calls read as one cue.
    pub period_s: f32,
}

impl Default for WarningTuning {
    fn default() -> Self {
        Self {
            level_db: 120.0,
            band: Band::Low,
            duration_s: 1.2,
            period_s: 3.0,
        }
    }
}

impl WarningTuning {
    /// Reject values the runtime cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let finite = [self.level_db, self.duration_s, self.period_s]
            .iter()
            .all(|v| v.is_finite());
        if !finite || self.duration_s <= 0.0 || self.period_s <= 0.0 {
            return Err(format!(
                "warning {self:?}: finite, duration_s and period_s > 0"
            ));
        }
        Ok(())
    }

    /// The call due on tick `tick` (1-based) from a Listener at `pos` that
    /// is `warning_s` seconds into a warning (`None`: not warning), if one
    /// is: the first call on the warning's first tick, then one each
    /// `period_s` of it.
    pub fn emission(&self, pos: TrenchPos, warning_s: Option<f32>, tick: u64) -> Option<Emission> {
        let into_s = warning_s?;
        let dt = (1.0 / FIXED_TICK_HZ) as f32;
        // Whole ticks into the warning (0 on its first tick).
        let ticks_in = (into_s / dt).round().max(0.0) as u64;
        let period = ((self.period_s / dt).round() as u64).max(1);
        if !ticks_in.is_multiple_of(period) {
            return None;
        }
        Some(Emission {
            kind: EmissionKind::ListenerWarning,
            pos,
            t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
            source_level_db: self.level_db,
            band: self.band,
            duration_s: self.duration_s,
            directivity: None,
        })
    }
}

/// The default Latcher home: chamber C's silt bed, west of the centre,
/// 2 m above the silt (3152 m), away from both passage mouths.
pub const TEST_SECTOR_LATCHER_HOME: TrenchPos = TrenchPos {
    x: 292.0,
    y: 305.0,
    z: 3150.0,
};

/// The default Listener home: chamber D's centre (the wreck hall, 3165 m),
/// on the deep side of the thermocline, far from the spawn in A.
pub const TEST_SECTOR_LISTENER_HOME: TrenchPos = TrenchPos {
    x: 390.0,
    y: 130.0,
    z: 3165.0,
};

/// The default Listener's patrol: D's centre and the middle of the B–C
/// chimney, so it loops D → the C–D tunnel → C → up the chimney (to just
/// under the thermocline) and back, on the deep side (open question Q53).
pub const TEST_SECTOR_LISTENER_PATROL: [&str; 2] = ["D wreck hall", "chimney B-C mid"];

impl Default for CreatureTuning {
    fn default() -> Self {
        Self {
            spawn: true,
            spawns: vec![
                SpawnPoint {
                    species: Species::Latcher,
                    at: TEST_SECTOR_LATCHER_HOME,
                    patrol: Vec::new(),
                },
                SpawnPoint {
                    species: Species::Listener,
                    at: TEST_SECTOR_LISTENER_HOME,
                    patrol: TEST_SECTOR_LISTENER_PATROL
                        .iter()
                        .map(|s| (*s).to_owned())
                        .collect(),
                },
            ],
            debug_deterrent: false,
            latcher: LatcherTuning::default(),
            siltback: SiltbackTuning::default(),
            listener: BodyTuning {
                radius_m: 6.0,
                half_height_m: Some(3.0),
                accel_mps2: 1.0,
                contact_gap_m: 1.0,
            },
            listener_presence: PresenceTuning::default(),
            listener_warning: WarningTuning::default(),
            chatterer: ChattererTuning::default(),
        }
    }
}

impl CreatureTuning {
    /// No creatures (everything else default).
    pub fn none() -> Self {
        Self {
            spawn: false,
            ..Self::default()
        }
    }

    /// The same without prey swarms (`chatterer.swarms` 0): for scenarios
    /// that place their own creatures.
    pub fn no_prey(mut self) -> Self {
        self.chatterer.swarms = 0;
        self
    }

    /// The body of `species`.
    pub fn body(&self, species: Species) -> &BodyTuning {
        match species {
            Species::Latcher => &self.latcher.body,
            Species::Listener => &self.listener,
            Species::Siltback => &self.siltback.body,
        }
    }

    /// Reject values the runtime cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        self.latcher
            .validate()
            .map_err(|e| format!("latcher.{e}"))?;
        self.siltback
            .validate()
            .map_err(|e| format!("siltback.{e}"))?;
        self.listener
            .validate()
            .map_err(|e| format!("listener.{e}"))?;
        self.listener_presence
            .validate()
            .map_err(|e| format!("listener_{e}"))?;
        self.listener_warning
            .validate()
            .map_err(|e| format!("listener_{e}"))?;
        self.chatterer
            .validate()
            .map_err(|e| format!("chatterer.{e}"))?;
        for (i, s) in self.spawns.iter().enumerate() {
            if !(s.at.x.is_finite() && s.at.y.is_finite() && s.at.z.is_finite()) {
                return Err(format!("spawns[{i}].at {:?} must be finite", s.at));
            }
        }
        Ok(())
    }
}

/// Put `tuning` in force as `creatures.ron` (replay-safe: it goes into
/// [`TunablesInForce`](crate::tuning::TunablesInForce), so a recording carries it). For tests and bots.
pub fn set_creature_tuning(world: &mut World, tuning: &CreatureTuning) -> Result<(), String> {
    let text = ron::ser::to_string_pretty(tuning, ron::ser::PrettyConfig::default())
        .map_err(|e| e.to_string())?;
    apply_tunable_text(world, CreatureTuning::NAME, &text)
}

/// The brain constants of `species` in the dive's sector (`layout`): the
/// Listener's change with progress (`fauna.ron` `listener_later_sectors`,
/// Q246), and with `listener_first_sector_keeps_distance` a first generated
/// sector's is heard, never met (Q322; off since Q325).
pub fn brain_tuning<'a>(
    fauna: &'a FaunaTuning,
    species: Species,
    layout: Option<&SectorLayout>,
) -> Cow<'a, BrainTuning> {
    match species {
        Species::Latcher => Cow::Borrowed(&fauna.latcher.brain),
        Species::Siltback => Cow::Borrowed(&fauna.siltback.brain),
        Species::Listener => {
            fauna.listener_brain_in(sector_index(layout), first_generated_sector(layout))
        }
    }
}

/// The dive is in a generated sector of index 0: a campaign's first (not
/// the test sector).
pub fn first_generated_sector(layout: Option<&SectorLayout>) -> bool {
    layout.is_some_and(|l| {
        l.source.sector_index() == 0 && l.source != crate::trench::SectorSource::Test
    })
}

/// The sector index of the dive under way (no sector: 0).
pub fn sector_index(layout: Option<&SectorLayout>) -> u32 {
    layout.map_or(0, |l| l.source.sector_index())
}

/// The species' section of `fauna.ron`.
pub fn species_tuning(fauna: &FaunaTuning, species: Species) -> &SpeciesTuning {
    match species {
        Species::Latcher => &fauna.latcher,
        Species::Listener => &fauna.listener,
        Species::Siltback => &fauna.siltback,
    }
}

/// The dive's navigation graph (public map data creatures route on).
#[derive(Resource, Debug, Clone)]
pub struct CreatureNav(pub NavGraph);

/// Something a creature did (game-internal, oracle-grade: it names the
/// creature). Written in [`AiSystems::Think`].
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct CreatureEvent {
    /// The fixed tick.
    pub tick: u64,
    /// Who.
    pub id: CreatureId,
    /// What it is.
    pub species: Species,
    /// What happened.
    pub kind: CreatureEventKind,
}

/// What a [`CreatureEvent`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatureEventKind {
    /// It took hold of the hull.
    Attached,
    /// It let go (dislodged, or the sub went quiet).
    Released,
    /// It struck the hull (the Listener): a notification. The hit itself is
    /// the [`ListenerContact`] that made the brain strike, the same tick.
    Struck,
    /// It caught prey (the Listener, P6-12): a [`PreyCaught`] reached it
    /// this tick, and it feeds.
    Caught,
}

/// The creature systems in `FixedUpdate`. See the [module docs](self).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum AiSystems {
    /// Bodies move (the last tick's intent; attached ones ride the hull)
    /// and the Listener's [`ListenerBody`] follows its creature: after the
    /// vessel step, before [`ListenerBodySystems::Contact`] and
    /// [`ListenerBodySystems::Overlay`], so the body effects use this
    /// tick's position.
    Move,
    /// Creatures' sounds, after the vessel step and the Listener's contact,
    /// before the passive sweep and the sounds in flight record the tick.
    Emit,
    /// Hear, feel, think, act, move: after the store recorded the tick.
    Think,
}

/// The creature runtime. Part of [`PingerCorePlugin`](crate::PingerCorePlugin);
/// headless-safe.
pub struct AiPlugin;

impl Plugin for AiPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<CreatureEvent>()
            .add_message::<SoundEmitted>()
            .add_message::<HullImpact>()
            .add_message::<ListenerContact>()
            .add_message::<PreyCaught>()
            .configure_sets(
                FixedUpdate,
                (
                    AiSystems::Move
                        .after(VesselSystems::Step)
                        .before(AiSystems::Emit)
                        .before(ListenerBodySystems::Contact)
                        .before(ListenerBodySystems::Overlay),
                    AiSystems::Emit
                        .after(VesselSystems::Step)
                        .after(ListenerBodySystems::Contact)
                        .before(PerceptionSystems::Passive)
                        .before(AcousticsSystems::Record),
                    AiSystems::Think
                        .after(AcousticsSystems::Record)
                        .after(ListenerBodySystems::Contact),
                ),
            )
            .add_systems(
                OnEnter(AppState::Dive),
                (spawn_creatures, prey::spawn_prey)
                    .chain()
                    .after(crate::trench::SectorSystems::Setup),
            )
            .add_systems(OnExit(AppState::Dive), forget_nav)
            .add_systems(
                FixedUpdate,
                (
                    (
                        clear_own_sounds,
                        move_creatures,
                        prey::move_prey,
                        sync_listener_bodies,
                        prey::catch_prey,
                    )
                        .chain()
                        .in_set(AiSystems::Move),
                    (emit_creature_sounds, prey::emit_prey_sounds)
                        .chain()
                        .in_set(AiSystems::Emit),
                    (think, siltback::drain_hull, prey::think_prey)
                        .chain()
                        .in_set(AiSystems::Think),
                )
                    .run_if(in_state(AppState::Dive))
                    .run_if(resource_exists::<CurrentSector>)
                    .run_if(resource_exists::<CreatureNav>),
            )
            .add_systems(
                FixedLast,
                (hash_creatures, prey::hash_prey).in_set(DeterminismSystems::Contribute),
            );
    }
}

/// `OnEnter(Dive)`, after the sector is set up: its nav graph, and if
/// `spawn` is on its spawn list (a generated sector's placements, else
/// `creatures.ron` `spawns`).
pub fn spawn_creatures(
    mut commands: Commands,
    tuning: Res<Tuned<CreatureTuning>>,
    body_t: Res<Tuned<ListenerBodyTuning>>,
    layout: Option<Res<SectorLayout>>,
) {
    let (nav, spawns) = match layout.as_deref() {
        Some(l) => (
            l.nav.clone(),
            l.creatures.as_deref().unwrap_or(&tuning.spawns),
        ),
        None => (test_sector_nav(shared_test_sector()), &tuning.spawns[..]),
    };
    if tuning.spawn {
        for (i, s) in spawns.iter().enumerate() {
            let id = CreatureId(i as u32 + 1);
            let names: Vec<&str> = s.patrol.iter().map(String::as_str).collect();
            let territory = Territory {
                home: s.at,
                patrol: patrol_by_name(&nav, &names),
            };
            info!("dive: {} #{} at {:?}", s.species.label(), id.0, s.at);
            let creature = Creature::new(id, s.species, s.at, CreatureBrain::new(territory));
            let mut e = commands.spawn((
                Name::new(format!("{} #{}", s.species.label(), id.0)),
                DespawnOnExit(AppState::Dive),
            ));
            // One Listener, one entity: its body effects ride on the same
            // entity, with the creature's id (P3-06).
            if s.species == Species::Listener {
                e.insert(ListenerBody::new(
                    id.0,
                    s.at,
                    creature.body.heading,
                    &body_t,
                ));
            }
            e.insert(creature);
        }
    }
    commands.insert_resource(CreatureNav(nav));
}

fn forget_nav(mut commands: Commands) {
    commands.remove_resource::<CreatureNav>();
}

/// The sub's hull frame now.
fn hull_of(sub: &Vessel, motion: &MotionTuning) -> Hull {
    Hull {
        pos: sub.state.pos,
        heading: sub.state.heading,
        half: 0.5
            * Vec3::new(
                motion.hull_length_m,
                motion.hull_beam_m,
                motion.hull_height_m,
            ),
    }
}

/// Every creature, `&mut`, in [`CreatureId`] order.
fn in_id_order<'a>(q: impl Iterator<Item = Mut<'a, Creature>>) -> Vec<Mut<'a, Creature>> {
    let mut v: Vec<Mut<Creature>> = q.collect();
    v.sort_by_key(|c| c.id);
    v
}

/// `FixedUpdate` ([`AiSystems::Move`]): attached creatures ride the hull at
/// their attach point; free ones steer toward their last intent's waypoint
/// (or straight at the brain's goal across open water,
/// [`creature::local_shortcut`], looked at four times a second) and move without entering rock.
pub fn move_creatures(
    tuning: Res<Tuned<CreatureTuning>>,
    motion: Res<Tuned<MotionTuning>>,
    sector: Res<CurrentSector>,
    subs: Query<&Vessel>,
    mut creatures: Query<&mut Creature>,
) {
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let sub = subs.single().ok();
    for mut c in in_id_order(creatures.iter_mut()) {
        let body_t = *tuning.body(c.species);
        let c = &mut *c;
        match (c.attached, sub) {
            (Some(att), Some(s)) => {
                c.body.pos = att.world_pos(&hull_of(s, &motion));
                c.body.vel = s.state.vel;
            }
            _ => {
                let intent = c.course.follow(
                    &c.intent,
                    creature::brain_goal(&c.brain),
                    c.body.pos,
                    body_t.extent(),
                    &*sector.volume,
                );
                creature::steer(&mut c.body, &intent, &body_t, &*sector.volume, dt);
            }
        }
    }
}

/// `FixedUpdate` ([`AiSystems::Move`], after [`move_creatures`]): a
/// [`ListenerBody`] on a creature's entity takes the creature's position and
/// heading, and its size from `listener_body.ron` (read every tick), so the
/// void, the ghost outline, the sounder echo and the contact of this tick
/// are where the creature is now.
pub fn sync_listener_bodies(
    body_t: Res<Tuned<ListenerBodyTuning>>,
    mut q: Query<(&Creature, &mut ListenerBody)>,
) {
    for (c, mut b) in &mut q {
        b.pos = c.body.pos;
        b.heading = c.body.heading;
        b.length_m = body_t.length_m;
        b.width_m = body_t.width_m;
        b.height_m = body_t.height_m;
    }
}

/// `FixedUpdate` ([`AiSystems::Move`], before contact and emit): a
/// creature's `own_sounds` starts empty for the tick; [`listener_contact`]
/// (a strike's thud, Q224) and [`emit_creature_sounds`] (its scrape /
/// presence) then add what it itself made, so its ear skips those
/// ([`perception::mark_own_sounds`]).
pub fn clear_own_sounds(mut creatures: Query<&mut Creature>) {
    for mut c in &mut creatures {
        c.own_sounds.clear();
    }
}

/// `FixedUpdate` ([`AiSystems::Emit`]): attached creatures scrape the hull,
/// a swimming Siltback rushes ([`siltback::rush`]),
/// a moving Listener makes its presence ([`PresenceTuning`]) and a wary one
/// its warning call ([`WarningTuning`]); each adds its
/// sound to `own_sounds`, which [`clear_own_sounds`] emptied this tick.
pub fn emit_creature_sounds(
    tick: Res<SimTick>,
    tuning: Res<Tuned<CreatureTuning>>,
    mut creatures: Query<&mut Creature>,
    mut out: MessageWriter<SoundEmitted>,
) {
    for mut c in in_id_order(creatures.iter_mut()) {
        // A wary Listener calls its warning (Q240).
        if c.species == Species::Listener {
            let call = tuning
                .listener_warning
                .emission(c.body.pos, c.brain.warning_s(), tick.0);
            if let Some(e) = call {
                c.own_sounds.push(e);
                out.write(SoundEmitted(e));
            }
        }
        let sound = match (c.species, c.attached.is_some()) {
            (Species::Latcher | Species::Siltback, true) => {
                Some(latcher::scrape(c.body.pos, tick.0, &tuning.latcher))
            }
            (Species::Latcher, false) => None,
            (Species::Siltback, false) => {
                siltback::rush(c.body.pos, c.body.speed(), tick.0, &tuning.siltback)
            }
            (Species::Listener, _) => {
                tuning
                    .listener_presence
                    .emission(c.body.pos, c.body.speed(), tick.0)
            }
        };
        if let Some(e) = sound {
            c.own_sounds.push(e);
            out.write(SoundEmitted(e));
        }
    }
}

/// `FixedUpdate` ([`AiSystems::Think`]): hear, feel, think, act, move, for
/// every creature in id order. See the [module docs](self).
#[allow(clippy::too_many_arguments)]
pub fn think(
    tick: Res<SimTick>,
    seed: Option<Res<RunSeed>>,
    cmds: Res<CurrentCommands>,
    tuning: Res<Tuned<CreatureTuning>>,
    fauna: Res<Tuned<FaunaTuning>>,
    ledger_t: Res<Tuned<LedgerTuning>>,
    timing: Res<Tuned<WaveTiming>>,
    motion: Res<Tuned<MotionTuning>>,
    (sector, layout): (Res<CurrentSector>, Option<Res<SectorLayout>>),
    nav: Res<CreatureNav>,
    sounds: Res<SoundsInFlight>,
    subs: Query<&Vessel>,
    (mut impacts, mut contacts, mut catches): (
        MessageReader<HullImpact>,
        MessageReader<ListenerContact>,
        MessageReader<PreyCaught>,
    ),
    mut creatures: Query<&mut Creature>,
    mut events: MessageWriter<CreatureEvent>,
    mut scratch: Local<(Vec<crate::acoustics::Arrival>, Vec<pinger_fauna::Heard>)>,
) {
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let now_s = tick.0.saturating_sub(1) as f64 / FIXED_TICK_HZ;
    let run = seed.map_or(Seed(0), |s| s.0);
    let hits: Vec<HullImpact> = impacts
        .read()
        .filter(|h| h.tick == tick.0)
        .copied()
        .collect();
    // The Listener's hits this tick (`ListenerBodySystems::Contact`, which
    // runs before this): its body ids are its creatures' ids.
    let struck: Vec<u32> = contacts
        .read()
        .filter(|c| c.tick == tick.0)
        .map(|c| c.body)
        .collect();
    // The Listeners' catches this tick (`prey::catch_prey`, in Move).
    let caught: Vec<CreatureId> = catches
        .read()
        .filter(|c| c.tick == tick.0)
        .map(|c| c.hunter)
        .collect();
    let sub = subs.single().ok();
    let deterrent = tuning.debug_deterrent
        && cmds
            .ui
            .iter()
            .any(|c| matches!(c, UiCommand::Select { id } if id == DETERRENT_SELECT_ID));
    let feel = sub.map(|s| {
        let powered = s.resources.powered_switches(s.switches);
        let vel = s.state.vel;
        latcher::SubFeel {
            hull: hull_of(s, &motion),
            vel,
            dark: !powered.scrubber && !powered.thrusters && s.state.pump_flow.abs() < 1e-6,
            impact: hits
                .iter()
                .max_by(|a, b| a.speed.total_cmp(&b.speed))
                .map(|h| (h.damage_pct, latcher::tangential_speed(vel, h.normal))),
            deterrent,
        }
    });
    let ledger = Ledger::new(&ledger_t);
    let env = acoustic_env(Some(&sector), timing.0);
    let ctx = perception::HearingContext {
        tick: tick.0,
        seed: run,
        sounds: &sounds,
        env: &env,
        ledger: &ledger,
        default_listener: &ledger_t.default_listener,
    };
    let (arrivals, heard) = &mut *scratch;
    for mut c in in_id_order(creatures.iter_mut()) {
        let species = species_tuning(&fauna, c.species);
        let brain_t = brain_tuning(&fauna, c.species, layout.as_deref());
        let body_t = *tuning.body(c.species);
        let c = &mut *c;
        let (id, kind_of) = (c.id, c.species);

        c.regrip_s = (c.regrip_s - dt).max(0.0);

        // 1. Hear.
        perception::hear(c, species, &ctx, arrivals, heard);
        if kind_of == Species::Siltback {
            siltback::mind_the_bed(c, &tuning.siltback);
            if c.going_home {
                heard.clear();
            }
        }
        c.heard_last_tick = heard.len() as u32;

        // 2. Touch.
        let touch = match (&mut c.attached, feel.as_ref()) {
            // The Listener touches the sub only through its body's footprint:
            // a hit `ListenerContact` dealt this tick (one contact rule, open
            // question Q51).
            _ if c.species == Species::Listener => {
                if struck.contains(&c.id.0) {
                    Touch::Contact
                } else if caught.contains(&c.id) {
                    Touch::Caught
                } else {
                    Touch::None
                }
            }
            (Some(att), Some(f)) => latcher::detach_check(att, f, &tuning.latcher, dt),
            // Contact counts only while it is homing on a sound: a creature
            // resting, going home or recoiling does not grab a hull that
            // drifts into it (open question Q40).
            (None, Some(f)) => {
                if c.brain.state().engaged()
                    && c.regrip_s <= 0.0
                    && !c.going_home
                    && creature::hull_gap_m(&f.hull, c.body.pos, body_t.radius_m)
                        <= body_t.contact_gap_m
                {
                    Touch::Contact
                } else {
                    Touch::None
                }
            }
            (_, None) => Touch::None,
        };

        // 3. Brain.
        let mut rng = creature_rng(run, BRAIN_STREAM, u64::from(c.id.0), tick.0);
        let intent = c.brain.tick(
            &BrainInputs {
                time_s: now_s,
                own: OwnState { pos: c.body.pos },
                heard,
                touch,
                nav: &nav.0,
                tuning: &brain_t,
            },
            dt,
            &mut rng,
        );
        c.intent = intent;

        // 4. Act.
        let mut event = |kind| {
            events.write(CreatureEvent {
                tick: tick.0,
                id,
                species: kind_of,
                kind,
            });
        };
        if intent.actions.release {
            if let (Some(_), Some(f)) = (c.attached.take(), feel.as_ref()) {
                let away = Vec3::new(
                    c.body.pos.x - f.hull.pos.x,
                    c.body.pos.y - f.hull.pos.y,
                    c.body.pos.z - f.hull.pos.z,
                )
                .try_normalize()
                .unwrap_or(Vec3::NEG_Z);
                let (recoil, regrip) = match c.species {
                    Species::Latcher => (
                        tuning.latcher.recoil_speed_mps,
                        tuning.latcher.regrip_after_s,
                    ),
                    Species::Siltback => (
                        tuning.latcher.recoil_speed_mps,
                        tuning.siltback.regrip_after_s,
                    ),
                    Species::Listener => (0.0, 0.0),
                };
                c.body.vel = f.vel + away * recoil;
                c.regrip_s = regrip;
                c.going_home = c.species == Species::Siltback;
            }
            debug!("tick {}: {} #{} lets go", tick.0, c.species.label(), c.id.0);
            event(CreatureEventKind::Released);
        }
        if intent.actions.attach
            && let Some(f) = feel.as_ref()
        {
            let att = Attachment::at(&f.hull, c.body.pos);
            c.body.pos = att.world_pos(&f.hull);
            c.body.vel = f.vel;
            c.attached = Some(att);
            debug!(
                "tick {}: {} #{} attached",
                tick.0,
                c.species.label(),
                c.id.0
            );
            event(CreatureEventKind::Attached);
        }
        if touch == Touch::Caught {
            event(CreatureEventKind::Caught);
        }
        if intent.actions.strike {
            // A notification: the hit itself was the `ListenerContact` that
            // made this touch.
            event(CreatureEventKind::Struck);
        }
        // 5. Move: next tick, in `AiSystems::Move`, with `c.intent`.
    }
}

/// Checksum contribution: every creature, in [`CreatureId`] order.
pub fn hash_creatures(creatures: Query<&Creature>, mut hash: ResMut<StateHash>) {
    let mut all: Vec<&Creature> = creatures.iter().collect();
    if all.is_empty() {
        return;
    }
    all.sort_by_key(|c| c.id);
    hash.add("creatures", |h: &mut StableHasher| {
        h.write_u64(all.len() as u64);
        for c in &all {
            c.hash_into(h);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_fauna::Brain;

    #[test]
    fn default_spawns_are_in_open_water_and_valid() {
        let t = CreatureTuning::default();
        assert!(t.validate().is_ok());
        let s = shared_test_sector();
        for sp in &t.spawns {
            let body = t.body(sp.species);
            assert!(
                creature::obstruction(&s.volume, sp.at, body.extent()).is_none(),
                "{sp:?} is clear"
            );
        }
        // The Latcher rests in chamber C's silt bed.
        let latcher = &t.spawns[0];
        assert_eq!(latcher.species, Species::Latcher);
        let c = &s.chambers[2];
        assert_eq!(c.name, "C silt basin");
        let d = (latcher.at.x - c.centre.x).hypot(latcher.at.y - c.centre.y);
        assert!(d < c.radius_m && latcher.at.z > c.floor_m - 3.0, "{d}");
        // The Listener rests in D and patrols to the chimney (Q53).
        let listener = &t.spawns[1];
        assert_eq!(listener.species, Species::Listener);
        let d = &s.chambers[3];
        assert_eq!(d.name, "D wreck hall");
        assert!((listener.at.x - d.centre.x).hypot(listener.at.y - d.centre.y) < d.radius_m);
        assert!((d.ceiling_m..=d.floor_m).contains(&listener.at.z));
        let names: Vec<&str> = listener.patrol.iter().map(String::as_str).collect();
        let nav = test_sector_nav(s);
        assert_eq!(patrol_by_name(&nav, &names).len(), 2, "{names:?}");
        let ron =
            ron::ser::to_string_pretty(&t, ron::ser::PrettyConfig::default()).expect("serialise");
        let back: CreatureTuning = ron::from_str(&ron).expect("parse");
        assert_eq!(back, t);
    }

    #[test]
    fn the_shipped_file_parses_and_matches_the_defaults() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/tuning/creatures.ron"
        ))
        .expect("creatures.ron");
        let t: CreatureTuning = crate::tuning::parse_tunable(&text).expect("valid");
        assert_eq!(t, CreatureTuning::default());
    }

    #[test]
    fn a_latcher_brain_starts_idle_at_home() {
        let c = Creature::new(
            CreatureId(1),
            Species::Latcher,
            TEST_SECTOR_LATCHER_HOME,
            CreatureBrain::new(Territory::home(TEST_SECTOR_LATCHER_HOME)),
        );
        assert_eq!(c.brain.state(), pinger_fauna::BrainState::Idle);
        assert_eq!(c.state_label(), "idle");
    }

    #[test]
    fn the_hash_sees_every_part() {
        let base = Creature::new(
            CreatureId(1),
            Species::Latcher,
            TEST_SECTOR_LATCHER_HOME,
            CreatureBrain::new(Territory::home(TEST_SECTOR_LATCHER_HOME)),
        );
        let hash = |c: &Creature| {
            let mut h = StableHasher::new();
            c.hash_into(&mut h);
            h.finish()
        };
        let mut moved = base.clone();
        moved.body.pos.x += 0.001;
        let mut on = base.clone();
        on.attached = Some(Attachment {
            offset: Vec3::X,
            still_dark_s: 0.0,
        });
        let mut other = base.clone();
        other.id = CreatureId(2);
        let mut ear = base.clone();
        ear.ear.mark(crate::acoustics::SoundId(4));
        for changed in [moved, on, other, ear] {
            assert_ne!(hash(&base), hash(&changed));
        }
        assert_eq!(hash(&base), hash(&base.clone()));
    }
}

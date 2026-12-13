//! Headless creature scenarios (P3-05; the base of the P3-09 suite):
//! the full game (`build_app`, `headless-cpu`, the ledger only, no GPU) in
//! a dive of `test_sector`, driven by scripted `PilotCommand`s, with the
//! creatures read straight from the world (the test is the oracle).
//!
//! * [`Scenario::new`] builds the app with a `creatures.ron` put in force
//!   through the tunables (so a recording carries it and a replay spawns the
//!   same creatures) and enters the dive.
//! * [`latcher_at`] / [`latcher_near_spawn`]: one Latcher, the deterrent
//!   enabled; [`CreatureTuning::none`] for a creature-free dive.
//! * [`Scenario::pilot`] sets the levers (they persist), [`Scenario::act`]
//!   adds one-tick actions, [`Scenario::ui`] a one-tick UI command.
//! * [`Scenario::place_sub`] moves the sub (test setup only: it is not a
//!   command, so a replay of that run does not reproduce it).
//! * [`Scenario::events`]: every `CreatureEvent` so far.
//! * [`Scenario::hear`]: put a made-up [`Heard`] straight into a creature's
//!   brain (setup only, like `place_sub`: a sound at a chosen estimate, e.g.
//!   one inside rock, without the ledger's noise).
//!
//! Include it with `#[path = "support/ai_scenario.rs"] mod ai_scenario;`.
#![allow(dead_code)]

use bevy::prelude::*;
use pinger::AppState;
use pinger::LaunchOptions;
use pinger::ai::{
    AiSystems, Creature, CreatureEvent, CreatureId, CreatureNav, CreatureTuning, ListenerBody,
    ListenerContact, SpawnPoint, Species, set_creature_tuning, species_tuning,
};
use pinger::command::PendingCommands;
use pinger::determinism::WorldChecksum;
use pinger::runtime::RuntimeMode;
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::tuning::Tuned;
use pinger::vessel::Vessel;
use pinger_agent_protocol::{Checkpoint, PilotAction, PilotCommand, UiCommand};
use pinger_core::{Seed, TrenchPos};
use pinger_fauna::{Brain, BrainInputs, FaunaTuning, Heard, OwnState, Touch, creature_rng};
use pinger_trench::shared_test_sector;

/// Every creature event so far.
#[derive(Resource, Default, Debug, Clone)]
pub struct EventLog(pub Vec<CreatureEvent>);

/// Every Listener hit on the hull so far (P3-06).
#[derive(Resource, Default, Debug, Clone)]
pub struct ContactLog(pub Vec<ListenerContact>);

fn log_events(mut r: MessageReader<CreatureEvent>, mut log: ResMut<EventLog>) {
    log.0.extend(r.read().copied());
}

fn log_contacts(mut r: MessageReader<ListenerContact>, mut log: ResMut<ContactLog>) {
    log.0.extend(r.read().copied());
}

/// One running scenario.
pub struct Scenario {
    pub app: App,
}

/// The sub idling: scrubber, heater and thrusters on, throttle 0.
pub fn idle() -> PilotCommand {
    PilotCommand::default()
}

/// The sub dark: everything off.
pub fn dark() -> PilotCommand {
    PilotCommand {
        scrubber: false,
        heater: false,
        thrusters: false,
        ..PilotCommand::default()
    }
}

/// One Latcher resting at `at`, the debug deterrent honoured.
pub fn latcher_at(at: TrenchPos) -> CreatureTuning {
    CreatureTuning {
        spawn: true,
        spawns: vec![SpawnPoint {
            species: Species::Latcher,
            at,
            patrol: Vec::new(),
        }],
        debug_deterrent: true,
        ..CreatureTuning::default().no_prey()
    }
}

/// One Listener resting at `at` (patrolling `patrol`, nav node names, if
/// any), and nothing else.
pub fn listener_at(at: TrenchPos, patrol: &[&str]) -> CreatureTuning {
    CreatureTuning {
        spawn: true,
        spawns: vec![SpawnPoint {
            species: Species::Listener,
            at,
            patrol: patrol.iter().map(|s| (*s).to_owned()).collect(),
        }],
        ..CreatureTuning::default().no_prey()
    }
}

/// The sub's spawn (chamber A's centre, 3040 m).
pub fn spawn() -> TrenchPos {
    shared_test_sector().spawn
}

/// A Latcher `(east, north, down)` metres from the sub's spawn.
pub fn latcher_near_spawn(east: f32, north: f32, down: f32) -> CreatureTuning {
    let s = spawn();
    latcher_at(TrenchPos::new(s.x + east, s.y + north, s.z + down))
}

fn in_dive(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Dive
}

impl Scenario {
    /// A dive of `test_sector` with run seed `seed` and `creatures` in
    /// force, one tick in (the creatures spawned, the sub at the spawn).
    pub fn new(seed: u64, creatures: &CreatureTuning) -> Self {
        Self::new_with(seed, creatures, idle())
    }

    /// [`new`](Self::new) with the levers at `start` from the first tick.
    pub fn new_with(seed: u64, creatures: &CreatureTuning, start: PilotCommand) -> Self {
        let mut app = headless_app_with(&LaunchOptions {
            mode: RuntimeMode::HeadlessCpu,
            seed,
            dive: true,
            ..Default::default()
        });
        Self::prepare(&mut app, creatures);
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .set_pilot(start);
        run_until(&mut app, in_dive, 10).expect("dive entered");
        step_fixed(&mut app, 1);
        Self { app }
    }

    /// Put `creatures` in force and log creature events (before the dive).
    pub fn prepare(app: &mut App, creatures: &CreatureTuning) {
        set_creature_tuning(app.world_mut(), creatures).expect("creatures.ron");
        app.init_resource::<EventLog>()
            .init_resource::<ContactLog>()
            .add_systems(
                FixedUpdate,
                (log_events, log_contacts).after(AiSystems::Think),
            );
    }

    /// The current fixed tick.
    pub fn tick(&self) -> u64 {
        sim_tick(&self.app)
    }

    /// Set the levers (they stay until changed).
    pub fn pilot(&mut self, cmd: PilotCommand) {
        self.app
            .world_mut()
            .resource_mut::<PendingCommands>()
            .set_pilot(cmd);
    }

    /// One-tick action on the next tick.
    pub fn act(&mut self, action: PilotAction) {
        self.app
            .world_mut()
            .resource_mut::<PendingCommands>()
            .push_action(action);
    }

    /// One-tick UI command on the next tick.
    pub fn ui(&mut self, cmd: UiCommand) {
        self.app
            .world_mut()
            .resource_mut::<PendingCommands>()
            .push_ui(cmd);
    }

    /// Run `n` ticks.
    pub fn step(&mut self, n: u64) {
        step_fixed(&mut self.app, n);
    }

    /// Run until `pred` holds (checked before each tick), at most `max`
    /// ticks; the ticks it took.
    pub fn run_until(&mut self, mut pred: impl FnMut(&Self) -> bool, max: u64) -> Option<u64> {
        for n in 0..=max {
            if pred(self) {
                return Some(n);
            }
            if n < max {
                self.step(1);
            }
        }
        None
    }

    /// The creature with id `id`.
    pub fn creature(&self, id: u32) -> Creature {
        self.creatures()
            .into_iter()
            .find(|c| c.id == CreatureId(id))
            .expect("no such creature")
    }

    /// Every creature, in id order.
    pub fn creatures(&self) -> Vec<Creature> {
        let w = self.app.world();
        let mut q = w.try_query::<&Creature>().expect("creature query");
        let mut v: Vec<Creature> = q.iter(w).cloned().collect();
        v.sort_by_key(|c| c.id);
        v
    }

    /// The sub.
    pub fn sub(&self) -> Vessel {
        let w = self.app.world();
        let mut q = w.try_query::<&Vessel>().expect("vessel query");
        q.single(w).expect("one sub").clone()
    }

    /// Distance from creature `id` to the sub's centre, metres.
    pub fn range(&self, id: u32) -> f32 {
        let (c, s) = (self.creature(id).body.pos, self.sub().state.pos);
        ((c.x - s.x).powi(2) + (c.y - s.y).powi(2) + (c.z - s.z).powi(2)).sqrt()
    }

    /// Move the sub to `pos` at rest and re-trim it there on the next tick
    /// (setup only; not replayable).
    pub fn place_sub(&mut self, pos: TrenchPos) {
        {
            let w = self.app.world_mut();
            let mut q = w.query::<&mut Vessel>();
            let mut v = q.single_mut(w).expect("one sub");
            v.state.pos = pos;
            v.state.vel = Vec3::ZERO;
        }
        self.act(PilotAction::Retrim);
    }

    /// Creature `id` hears `heard` now: one extra brain tick of zero
    /// length with only that sound (setup only; not replayable). Its
    /// `t_arrival_s` is set to now.
    pub fn hear(&mut self, id: u32, mut heard: Heard) {
        let now_s = self.tick().saturating_sub(1) as f64 / 60.0;
        heard.t_arrival_s = now_s;
        let w = self.app.world_mut();
        let nav = w.resource::<CreatureNav>().0.clone();
        let fauna = w.resource::<Tuned<FaunaTuning>>().0.clone();
        let mut q = w.query::<&mut Creature>();
        let mut c = q
            .iter_mut(w)
            .find(|c| c.id == CreatureId(id))
            .expect("no such creature");
        let pos = c.body.pos;
        let tuning = &species_tuning(&fauna, c.species).brain;
        let mut rng = creature_rng(Seed(0), "test/hear", u64::from(id), 0);
        c.brain.tick(
            &BrainInputs {
                time_s: now_s,
                own: OwnState { pos },
                heard: &[heard],
                touch: Touch::None,
                nav: &nav,
                tuning,
            },
            0.0,
            &mut rng,
        );
    }

    /// Every creature event so far.
    pub fn events(&self) -> Vec<CreatureEvent> {
        self.app.world().resource::<EventLog>().0.clone()
    }

    /// Every Listener hit so far.
    pub fn contacts(&self) -> Vec<ListenerContact> {
        self.app.world().resource::<ContactLog>().0.clone()
    }

    /// Every Listener body, in id order.
    pub fn listener_bodies(&self) -> Vec<ListenerBody> {
        let w = self.app.world();
        let mut q = w.try_query::<&ListenerBody>().expect("body query");
        let mut v: Vec<ListenerBody> = q.iter(w).copied().collect();
        v.sort_by_key(|b| b.id);
        v
    }

    /// The checksum history.
    pub fn checksums(&self) -> Vec<Checkpoint> {
        self.app
            .world()
            .resource::<WorldChecksum>()
            .history()
            .to_vec()
    }
}

//! Prey in the game (P6-12): Chatterer swarms, the Listener's food.
//!
//! A swarm (GDD section 7's Chatterers: small clicking crustaceans, open
//! question Q210) is **one entity** with a [`Prey`] component: a small body
//! (`creatures.ron` `chatterer.body`, 2 m: neither the 0.6 m Latcher nor the
//! 30 × 12 m Listener), a member count, the pure
//! [`PreyBrain`](pinger_fauna::PreyBrain) (`fauna.ron` `chatterer`) and its
//! own ear. It is not a [`Creature`]: it has no hunter's brain, never
//! touches the sub, and the oracle lists it apart (`OracleObservation.prey`).
//!
//! # Life cycle
//! On entering a dive ([`spawn_prey`], after the creatures) the first
//! `chatterer.swarms` entries of the sector's swarm list (a generated
//! sector's placements, else `chatterer.spawns`) spawn with [`PreyId`]
//! 1, 2, … in that order, each at its home with `members` members.
//!
//! # Per tick (`FixedUpdate`, in a dive, every swarm in [`PreyId`] order)
//! 1. [`AiSystems::Move`]: living swarms steer toward their last intent
//!    ([`creature::steer`], never into rock). Then [`catch_prey`]: a
//!    Listener that is investigating or hunting **prey**
//!    ([`Quarry::Prey`]) and whose movement sphere comes within
//!    `catch_reach_m` of a living swarm's body catches it (one swarm per
//!    Listener per tick, the nearest, lowest id on a tie, Q213):
//!    `eaten_per_catch` members die, the survivors scatter (the swarm's
//!    brain is struck from the Listener's position), the kill sound is
//!    queued, and a [`PreyCaught`] tells the Listener's brain
//!    (`Touch::Caught`: it feeds). A swarm with no members left is gone
//!    until `respawn_s` later, when it regrows at its home.
//! 2. [`AiSystems::Emit`]: the kill (`listener.kill`, an impulse at the
//!    swarm) and, while the brain grazes, a click (`chatterer.click`) every
//!    `click_period_s · (1 ± click_jitter)` at `click.level_db + 10 ·
//!    log10(members / full)`: fewer members, quieter.
//! 3. [`AiSystems::Think`]: hear (the ledger, the swarm's own sounds
//!    skipped, `fauna/prey/perception` stream), brain tick
//!    (`fauna/prey/brain`), respawn.
//!
//! # Fairness (ADR 0008)
//! The pilot perceives swarms as hydrophone cues (`chatterer.click`,
//! `listener.kill`) and, since Q253, as a cloud of specks on the scope where
//! a ping's front passes a shoal in the sub's slice
//! (`listener_body::shoal_cells`); nothing shows between pings. The oracle
//! and the replay viewer's spectator map show them always.
//!
//! # Determinism
//! Every swarm is hashed in `DeterminismSystems::Contribute` ("prey"),
//! sorted by [`PreyId`]; RNG streams are per swarm, purpose and tick.

use bevy::prelude::*;
use pinger_acoustics::ledger::{Ledger, LedgerTuning};
use pinger_acoustics::timing::WaveTiming;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind, Seed, StableHasher, TrenchPos};
use pinger_fauna::{
    Brain, FaunaTuning, PREY_BRAIN_STREAM, PREY_PERCEPTION_STREAM, PreyBrain, PreyInputs, Quarry,
    Territory, brain::patrol_by_name, creature_rng,
};
use rand_chacha::rand_core::Rng;
use serde::{Deserialize, Serialize};

use super::creature::{self, Body, BodyTuning, Creature, CreatureId, Species};
use super::perception::{self, HearingContext};
use super::{CreatureNav, CreatureTuning};
use crate::acoustics::{Ear, SoundsInFlight, acoustic_env};
use crate::determinism::StateHash;
use crate::emission::SoundEmitted;
use crate::runtime::RunSeed;
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::{CurrentSector, SectorLayout};
use crate::tuning::Tuned;

/// Seed stream of a swarm's click timing.
pub const CLICK_STREAM: &str = "fauna/prey/click";

/// A swarm's stable id in a dive: its index in the swarm list, from 1.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub struct PreyId(pub u32);

/// Where one swarm lives: its home (open water) and the nav nodes it drifts
/// between (empty: it grazes at home).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmSpawn {
    /// Its home, metres (`z` depth, positive down).
    pub at: TrenchPos,
    /// Nav graph node names it grazes in a loop.
    #[serde(default)]
    pub route: Vec<String>,
}

/// A sound a swarm makes (`creatures.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PreySound {
    /// Source level, dB at 1 m.
    pub level_db: f32,
    /// Its band.
    pub band: Band,
    /// How long it lasts, seconds (> 0).
    pub duration_s: f32,
}

impl PreySound {
    fn validate(&self, name: &str) -> Result<(), String> {
        if !(self.level_db.is_finite() && self.duration_s.is_finite() && self.duration_s > 0.0) {
            return Err(format!("{name} {self:?}: finite, duration_s > 0"));
        }
        Ok(())
    }

    fn emission(&self, kind: EmissionKind, pos: TrenchPos, tick: u64, level_db: f32) -> Emission {
        Emission {
            kind,
            pos,
            t: tick.saturating_sub(1) as f64 / FIXED_TICK_HZ,
            source_level_db: level_db,
            band: self.band,
            duration_s: self.duration_s,
            directivity: None,
        }
    }
}

/// The Chatterer swarms' runtime (`creatures.ron` `chatterer`; P6-12, open
/// questions Q210, Q213, Q215). Their brain is `fauna.ron` `chatterer`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChattererTuning {
    /// Most swarms that spawn: the first this many of the sector's list
    /// (0: no prey).
    pub swarms: u32,
    /// The test sector's swarms (a generated sector places its own).
    pub spawns: Vec<SwarmSpawn>,
    /// The swarm's body (radius, agility; it never touches the sub).
    pub body: BodyTuning,
    /// Members of a full swarm (> 0).
    pub members: u32,
    /// Members one catch kills (> 0).
    pub eaten_per_catch: u32,
    /// A swarm eaten out regrows at home this long after, seconds (>= 0).
    pub respawn_s: f32,
    /// One burst of clicks (a full swarm's level).
    pub click: PreySound,
    /// Seconds between bursts while it grazes (> 0) ...
    pub click_period_s: f32,
    /// ... times `1 ± click_jitter`, `[0, 1)`.
    pub click_jitter: f32,
    /// The kill: the Listener's strike into the swarm.
    pub kill: PreySound,
    /// A Listener's movement sphere within this of a swarm's body catches
    /// it, metres (>= 0).
    pub catch_reach_m: f32,
}

/// The default test sector swarms: on the deep side, where the Listener
/// patrols, off the B–C chimney the sub comes down (open question Q215).
pub const TEST_SECTOR_SWARMS: [(TrenchPos, [&str; 2]); 3] = [
    // Chamber D, east of the wreck; grazes D and the D end of the C-D tunnel.
    (
        TrenchPos {
            x: 410.0,
            y: 150.0,
            z: 3160.0,
        },
        ["D wreck hall", "tunnel C-D b"],
    ),
    // Chamber C, east, away from the Latcher's bed; grazes C and the C end
    // of the C-D tunnel.
    (
        TrenchPos {
            x: 345.0,
            y: 320.0,
            z: 3138.0,
        },
        ["C silt basin", "tunnel C-D a"],
    ),
    // The C-D tunnel's middle; grazes it and D.
    (
        TrenchPos {
            x: 355.0,
            y: 220.0,
            z: 3152.5,
        },
        ["tunnel C-D mid", "D wreck hall"],
    ),
];

impl Default for ChattererTuning {
    fn default() -> Self {
        Self {
            swarms: 3,
            spawns: TEST_SECTOR_SWARMS
                .iter()
                .map(|(at, route)| SwarmSpawn {
                    at: *at,
                    route: route.iter().map(|s| (*s).to_owned()).collect(),
                })
                .collect(),
            body: BodyTuning {
                radius_m: 2.0,
                half_height_m: None,
                accel_mps2: 2.0,
                contact_gap_m: 0.0,
            },
            members: 24,
            eaten_per_catch: 8,
            respawn_s: 120.0,
            click: PreySound {
                level_db: 105.0,
                band: Band::Mid,
                duration_s: 0.25,
            },
            click_period_s: 1.5,
            click_jitter: 0.4,
            kill: PreySound {
                level_db: 125.0,
                band: Band::Mid,
                duration_s: 0.6,
            },
            catch_reach_m: 2.0,
        }
    }
}

impl ChattererTuning {
    /// Reject values the runtime cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        self.body.validate().map_err(|e| format!("body.{e}"))?;
        self.click.validate("click")?;
        self.kill.validate("kill")?;
        let finite = [
            self.respawn_s,
            self.click_period_s,
            self.click_jitter,
            self.catch_reach_m,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite
            || self.members == 0
            || self.eaten_per_catch == 0
            || self.respawn_s < 0.0
            || self.click_period_s <= 0.0
            || !(0.0..1.0).contains(&self.click_jitter)
            || self.catch_reach_m < 0.0
        {
            return Err(format!(
                "need members, eaten_per_catch > 0, respawn_s >= 0, click_period_s > 0, \
                 0 <= click_jitter < 1, catch_reach_m >= 0: {self:?}"
            ));
        }
        for (i, s) in self.spawns.iter().enumerate() {
            if !(s.at.x.is_finite() && s.at.y.is_finite() && s.at.z.is_finite()) {
                return Err(format!("spawns[{i}].at {:?} must be finite", s.at));
            }
        }
        Ok(())
    }

    /// The level of one burst of a swarm of `members`, dB.
    pub fn click_level_db(&self, members: u32) -> f32 {
        self.click.level_db + 10.0 * (members.max(1) as f32 / self.members.max(1) as f32).log10()
    }
}

/// One Chatterer swarm. Everything here is gameplay state and hashed.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Prey {
    /// Stable id (update order, RNG streams, checksum order).
    pub id: PreyId,
    /// Where it regrows.
    pub home: TrenchPos,
    /// Where it is and how it moves.
    pub body: Body,
    /// What it thinks.
    pub brain: PreyBrain,
    /// Which sounds in flight it has been given.
    pub ear: Ear,
    /// Members alive (0: eaten out, regrowing).
    pub members: u32,
    /// Seconds until it regrows (while `members` is 0).
    pub respawn_in_s: f32,
    /// Seconds until its next burst of clicks.
    pub next_click_s: f32,
    /// The sounds it made this tick (its ear skips them).
    pub own_sounds: Vec<Emission>,
    /// The brain's last intent.
    pub intent: pinger_fauna::Intent,
    /// Struck this tick, from here (the catching Listener's position).
    pub struck_from: Option<TrenchPos>,
    /// A kill to sound this tick, here.
    pub kill_at: Option<TrenchPos>,
    /// Times caught this dive.
    pub caught: u32,
    /// How many threats it perceived on its last tick.
    pub heard_last_tick: u32,
}

impl Prey {
    /// A full swarm of `members` at rest at `home`, grazing `territory`.
    pub fn new(id: PreyId, home: TrenchPos, territory: Territory, members: u32) -> Self {
        Self {
            id,
            home,
            body: Body::at(home),
            brain: PreyBrain::new(territory),
            ear: Ear::new(),
            members,
            respawn_in_s: 0.0,
            next_click_s: 0.0,
            own_sounds: Vec::new(),
            intent: pinger_fauna::Intent::HOLD,
            struck_from: None,
            kill_at: None,
            caught: 0,
            heard_last_tick: 0,
        }
    }

    /// Whether any members are alive.
    pub fn alive(&self) -> bool {
        self.members > 0
    }

    /// Short state label: the brain's, or `gone` while eaten out.
    pub fn state_label(&self) -> &'static str {
        if self.alive() {
            self.brain.state().label()
        } else {
            "gone"
        }
    }

    /// Feed the whole swarm into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(u64::from(self.id.0))
            .write_f32s(&[self.home.x, self.home.y, self.home.z]);
        let b = &self.body;
        h.write_f32s(&[
            b.pos.x, b.pos.y, b.pos.z, b.vel.x, b.vel.y, b.vel.z, b.heading,
        ]);
        self.brain.hash_into(h);
        self.ear.hash_into(h);
        h.write_u64(u64::from(self.members))
            .write_f32s(&[self.respawn_in_s, self.next_click_s]);
        h.write_u64(self.own_sounds.len() as u64);
        for e in &self.own_sounds {
            e.hash_into(h);
        }
        self.intent.hash_into(h);
        for p in [self.struck_from, self.kill_at] {
            match p {
                Some(p) => h.write_bool(true).write_f32s(&[p.x, p.y, p.z]),
                None => h.write_bool(false),
            };
        }
        h.write_u64(u64::from(self.caught))
            .write_u64(u64::from(self.heard_last_tick));
    }
}

/// A Listener caught a swarm this tick (game-internal, oracle-grade).
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct PreyCaught {
    /// The fixed tick.
    pub tick: u64,
    /// The Listener.
    pub hunter: CreatureId,
    /// The swarm.
    pub prey: PreyId,
    /// Where (the swarm's centre).
    pub pos: TrenchPos,
    /// Members it killed.
    pub killed: u32,
}

/// `OnEnter(Dive)`, after the creatures: the first `chatterer.swarms` of
/// the sector's swarm list (a generated sector's, else `chatterer.spawns`).
pub fn spawn_prey(
    mut commands: Commands,
    tuning: Res<Tuned<CreatureTuning>>,
    layout: Option<Res<SectorLayout>>,
) {
    let t = &tuning.chatterer;
    if !tuning.spawn || t.swarms == 0 {
        return;
    }
    // The graph `spawn_creatures` inserts (its command may not have run yet).
    let test_nav;
    let nav = match layout.as_deref() {
        Some(l) => &l.nav,
        None => {
            test_nav = pinger_fauna::test_sector_nav(pinger_trench::shared_test_sector());
            &test_nav
        }
    };
    let list = layout
        .as_deref()
        .and_then(|l| l.prey.as_deref())
        .unwrap_or(&t.spawns);
    for (i, s) in list.iter().take(t.swarms as usize).enumerate() {
        let id = PreyId(i as u32 + 1);
        let names: Vec<&str> = s.route.iter().map(String::as_str).collect();
        let territory = Territory {
            home: s.at,
            patrol: patrol_by_name(nav, &names),
        };
        info!("dive: chatterer swarm #{} at {:?}", id.0, s.at);
        commands.spawn((
            Name::new(format!("chatterer #{}", id.0)),
            DespawnOnExit(AppState::Dive),
            Prey::new(id, s.at, territory, t.members),
        ));
    }
}

fn in_id_order<'a>(q: impl Iterator<Item = Mut<'a, Prey>>) -> Vec<Mut<'a, Prey>> {
    let mut v: Vec<Mut<Prey>> = q.collect();
    v.sort_by_key(|p| p.id);
    v
}

/// `FixedUpdate` ([`AiSystems::Move`](super::AiSystems::Move)): living
/// swarms steer toward their last intent.
pub fn move_prey(
    tuning: Res<Tuned<CreatureTuning>>,
    sector: Res<CurrentSector>,
    mut prey: Query<&mut Prey>,
) {
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let body_t = tuning.chatterer.body;
    for mut p in in_id_order(prey.iter_mut()) {
        if !p.alive() {
            continue;
        }
        let p = &mut *p;
        creature::steer(&mut p.body, &p.intent, &body_t, &*sector.volume, dt);
    }
}

/// `FixedUpdate` ([`AiSystems::Move`](super::AiSystems::Move), after the
/// bodies moved): Listeners hunting prey catch the swarms they reach. See
/// the [module docs](self).
pub fn catch_prey(
    tick: Res<SimTick>,
    tuning: Res<Tuned<CreatureTuning>>,
    creatures: Query<&Creature>,
    mut prey: Query<&mut Prey>,
    mut out: MessageWriter<PreyCaught>,
) {
    let t = &tuning.chatterer;
    let mut hunters: Vec<&Creature> = creatures
        .iter()
        .filter(|c| {
            c.species == Species::Listener
                && c.brain.state().engaged()
                && c.brain.quarry() == Quarry::Prey
        })
        .collect();
    if hunters.is_empty() {
        return;
    }
    hunters.sort_by_key(|c| c.id);
    let mut swarms = in_id_order(prey.iter_mut());
    let reach = tuning.listener.radius_m + t.body.radius_m + t.catch_reach_m;
    for h in hunters {
        let near = swarms
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alive() && p.struck_from.is_none())
            .map(|(i, p)| (i, pinger_fauna::nav::distance(p.body.pos, h.body.pos)))
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        let Some((i, _)) = near else {
            continue;
        };
        let p = &mut swarms[i];
        let killed = t.eaten_per_catch.min(p.members);
        p.members -= killed;
        p.caught += 1;
        p.struck_from = Some(h.body.pos);
        p.kill_at = Some(p.body.pos);
        if !p.alive() {
            p.respawn_in_s = t.respawn_s;
            p.body.vel = Vec3::ZERO;
        }
        debug!(
            "tick {}: listener #{} caught swarm #{} ({killed} killed, {} left)",
            tick.0, h.id.0, p.id.0, p.members
        );
        out.write(PreyCaught {
            tick: tick.0,
            hunter: h.id,
            prey: p.id,
            pos: p.body.pos,
            killed,
        });
    }
}

/// `FixedUpdate` ([`AiSystems::Emit`](super::AiSystems::Emit)): the kills
/// of this tick, and the clicks of grazing swarms.
pub fn emit_prey_sounds(
    tick: Res<SimTick>,
    seed: Option<Res<RunSeed>>,
    tuning: Res<Tuned<CreatureTuning>>,
    fauna: Res<Tuned<FaunaTuning>>,
    mut prey: Query<&mut Prey>,
    mut out: MessageWriter<SoundEmitted>,
) {
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let t = &tuning.chatterer;
    let brain_t = &fauna.chatterer.brain;
    let run = seed.map_or(Seed(0), |s| s.0);
    for mut p in in_id_order(prey.iter_mut()) {
        let p = &mut *p;
        p.own_sounds.clear();
        if let Some(at) = p.kill_at.take() {
            let e = t
                .kill
                .emission(EmissionKind::ListenerKill, at, tick.0, t.kill.level_db);
            p.own_sounds.push(e);
            out.write(SoundEmitted(e));
        }
        if !p.alive() {
            continue;
        }
        p.next_click_s -= dt;
        if !p.brain.vocal(brain_t) || p.next_click_s > 0.0 {
            continue;
        }
        let e = t.click.emission(
            EmissionKind::ChattererClick,
            p.body.pos,
            tick.0,
            t.click_level_db(p.members),
        );
        p.own_sounds.push(e);
        out.write(SoundEmitted(e));
        let mut rng = creature_rng(run, CLICK_STREAM, u64::from(p.id.0), tick.0);
        let u = (rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
        p.next_click_s = t.click_period_s * (1.0 + t.click_jitter * (2.0 * u - 1.0));
    }
}

/// `FixedUpdate` ([`AiSystems::Think`](super::AiSystems::Think)): hear,
/// think, regrow, for every swarm in id order.
#[allow(clippy::too_many_arguments)]
pub fn think_prey(
    tick: Res<SimTick>,
    seed: Option<Res<RunSeed>>,
    tuning: Res<Tuned<CreatureTuning>>,
    fauna: Res<Tuned<FaunaTuning>>,
    ledger_t: Res<Tuned<LedgerTuning>>,
    timing: Res<Tuned<WaveTiming>>,
    sector: Res<CurrentSector>,
    nav: Res<CreatureNav>,
    sounds: Res<SoundsInFlight>,
    mut prey: Query<&mut Prey>,
    mut scratch: Local<(Vec<crate::acoustics::Arrival>, Vec<pinger_fauna::Heard>)>,
) {
    let dt = (1.0 / FIXED_TICK_HZ) as f32;
    let now_s = tick.0.saturating_sub(1) as f64 / FIXED_TICK_HZ;
    let run = seed.map_or(Seed(0), |s| s.0);
    let species = &fauna.chatterer;
    let ledger = Ledger::new(&ledger_t);
    let env = acoustic_env(Some(&sector), timing.0);
    let ctx = HearingContext {
        tick: tick.0,
        seed: run,
        sounds: &sounds,
        env: &env,
        ledger: &ledger,
        default_listener: &ledger_t.default_listener,
    };
    let (arrivals, heard) = &mut *scratch;
    for mut p in in_id_order(prey.iter_mut()) {
        let p = &mut *p;
        if !p.alive() {
            p.respawn_in_s -= dt;
            if p.respawn_in_s <= 0.0 {
                let territory = p.brain.territory().clone();
                *p = Prey {
                    caught: p.caught,
                    ..Prey::new(p.id, p.home, territory, tuning.chatterer.members)
                };
                debug!("tick {}: swarm #{} regrew at home", tick.0, p.id.0);
            }
            continue;
        }
        perception::hear_at(
            perception::Ears {
                ear: &mut p.ear,
                own: &p.own_sounds,
                pos: p.body.pos,
                id: u64::from(p.id.0),
                stream: PREY_PERCEPTION_STREAM,
            },
            species.hearing.as_ref(),
            &species.perception,
            &ctx,
            arrivals,
            heard,
        );
        p.heard_last_tick = heard.len() as u32;
        let mut rng = creature_rng(run, PREY_BRAIN_STREAM, u64::from(p.id.0), tick.0);
        p.intent = p.brain.tick(
            &PreyInputs {
                time_s: now_s,
                pos: p.body.pos,
                heard,
                struck_from: p.struck_from.take(),
                nav: &nav.0,
                tuning: &species.brain,
            },
            dt,
            &mut rng,
        );
    }
}

/// Checksum contribution: every swarm, in [`PreyId`] order.
pub fn hash_prey(prey: Query<&Prey>, mut hash: ResMut<StateHash>) {
    let mut all: Vec<&Prey> = prey.iter().collect();
    if all.is_empty() {
        return;
    }
    all.sort_by_key(|p| p.id);
    hash.add("prey", |h: &mut StableHasher| {
        h.write_u64(all.len() as u64);
        for p in &all {
            p.hash_into(h);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_trench::shared_test_sector;

    #[test]
    fn default_swarms_are_in_open_water_on_the_nav_graph() {
        let t = ChattererTuning::default();
        assert!(t.validate().is_ok());
        let s = shared_test_sector();
        let nav = pinger_fauna::test_sector_nav(s);
        assert_eq!(t.spawns.len(), t.swarms as usize);
        for sp in &t.spawns {
            assert!(
                creature::obstruction(&s.volume, sp.at, t.body.extent()).is_none(),
                "{sp:?} is clear"
            );
            let names: Vec<&str> = sp.route.iter().map(String::as_str).collect();
            assert_eq!(patrol_by_name(&nav, &names).len(), names.len(), "{names:?}");
        }
    }

    #[test]
    fn fewer_members_click_quieter() {
        let t = ChattererTuning::default();
        assert_eq!(t.click_level_db(t.members), t.click.level_db);
        let half = t.click_level_db(t.members / 2);
        assert!((half - (t.click.level_db - 3.0103)).abs() < 1e-3, "{half}");
    }

    #[test]
    fn the_hash_sees_every_part() {
        let base = Prey::new(
            PreyId(1),
            TrenchPos::new(1.0, 2.0, 3000.0),
            Territory::home(TrenchPos::new(1.0, 2.0, 3000.0)),
            24,
        );
        let hash = |p: &Prey| {
            let mut h = StableHasher::new();
            p.hash_into(&mut h);
            h.finish()
        };
        let mut a = base.clone();
        a.members = 23;
        let mut b = base.clone();
        b.body.pos.y += 0.001;
        let mut c = base.clone();
        c.kill_at = Some(TrenchPos::new(0.0, 0.0, 0.0));
        let mut d = base.clone();
        d.next_click_s = 0.5;
        for changed in [a, b, c, d] {
            assert_ne!(hash(&base), hash(&changed));
        }
        assert_eq!(hash(&base), hash(&base.clone()));
    }
}

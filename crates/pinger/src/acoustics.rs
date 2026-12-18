//! Sounds in flight (P3-10, shared with creature hearing, P3-03): every
//! [`SoundEmitted`] kept with its emission tick until its front can no longer
//! reach any listener, delivered to each listener exactly once, on the tick
//! the front reaches it, through the acoustic ledger
//! ([`pinger_acoustics::ledger`], ADR 0006).
//!
//! # Pieces
//! * [`SoundsInFlight`] (resource): the store. [`record_sounds`] appends this
//!   tick's [`SoundEmitted`] ([`AcousticsSystems::Record`], after
//!   [`VesselSystems::Step`]; every other producer must run before it) and
//!   drops the sounds no listener can hear any more. Ordered by
//!   [`SoundId`] (the order they were recorded), so iteration is stable.
//! * [`Ear`] (component or field): one listener's delivery state, the ids of
//!   the sounds in flight it has already been given. A listener is anything
//!   with a position and a [`Listener`] (masking constants): the sub's
//!   hydrophone ([`crate::perception::hearing`]) now, creatures (P3-03)
//!   later. Nothing here knows which.
//! * [`SoundsInFlight::arrivals`] / [`SoundsInFlight::hear`]: the sounds
//!   whose front reached a listener this tick, and what the ledger says it
//!   hears of each (an [`Arrival`]).
//! * [`acoustic_env`]: the ledger's [`AcousticEnv`] this tick: the
//!   [`CurrentSector`] volume as the occlusion field with its thermoclines,
//!   or [`OpenWater`] without thermoclines outside a dive (the sandbox).
//!
//! # Arrival rule
//! Tick `N` (1-based [`SimTick`]) covers game time `((N − 1)/60, N/60]`
//! seconds. A sound emitted at `t` reaches a listener at distance `r` at
//! `a = t + r / c` (`c` the sound speed in force **this tick**, never
//! cached, ADR 0004), and is delivered on tick
//!
//! ```text
//! max(emission tick, ceil(a · 60 − 0.001))
//! ```
//!
//! i.e. the first tick whose end time is at or past the arrival (within a
//! thousandth of a tick, [`TICK_SLACK`], so `f32` rounding of `r / c` never
//! moves an arrival exactly on a tick boundary to the next tick), and never
//! before the tick the sound was emitted on (a sound at the listener is
//! heard on its own tick). `r` is the straight-line distance from the true
//! origin to the listener's position **at evaluation time**: a moving
//! listener hears a sound on the first tick its current position is inside
//! the expanding front. Each (sound, listener) pair is delivered **exactly
//! once** (the [`Ear`] remembers it), whether the ledger then finds it
//! audible or not. An ear evaluated for the first time (a new listener)
//! skips the fronts that already passed it before it existed.
//!
//! # Retention
//! A sound stays in flight while its front could still reach someone who
//! can hear it: its **reach** is the ledger's open-water bound
//! ([`Ledger::reach_m`]: spreading and absorption only, cylindrical if the
//! environment has SOFAR channels) down to `floor_db`, capped at
//! `max_range_m` ([`InFlightTuning`], `assets/tuning/in_flight.ron`). It is
//! dropped once `ceil((t + reach / c) · 60)` is before this tick. A 190 dB
//! sound reaches the 2.5 km cap: about 28 s in flight at 90 m/s; the
//! sub's continuous sources (one emission per tick each) reach 80–700 m, so
//! a sub at full throttle keeps about 860 sounds in flight, idle about 250.
//! Listeners whose threshold is below `floor_db` may
//! miss faint sounds near the edge of the reach; keep every threshold at or
//! above it (defaults: floor 50 dB, hydrophone 55 dB, creatures 60 dB).
//!
//! # Cost
//! [`SoundsInFlight::arrivals`] walks the store once per listener per tick
//! (one distance per sound, a merge with the ear's sorted ids, no
//! allocation beyond the ear's list), and the ledger runs once per delivered
//! pair: the sub's hydrophone with 50 world sounds plus its own 250–860 in
//! flight costs 2.6–6 µs per tick in release
//! ([`crate::perception::hearing`]), so 64 creature listeners stay well under
//! a millisecond.
//!
//! # Determinism
//! The store and every ear are hashed ([`hash_sounds`]; ears by their
//! owners). The store lives in every state; it is emptied on entering and
//! leaving a dive.

use bevy::prelude::*;
use pinger_acoustics::ledger::{
    AcousticEnv, Ledger, LedgerTuning, Listener, OcclusionField, OpenWater, Reception,
};
use pinger_acoustics::timing::WaveTiming;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Emission, StableHasher, TrenchPos};
use serde::{Deserialize, Serialize};

use crate::determinism::{DeterminismSystems, StateHash};
use crate::emission::SoundEmitted;
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::CurrentSector;
use crate::tuning::Tuned;
use crate::vessel::VesselSystems;

/// Largest [`InFlightTuning::max_range_m`], metres.
pub const MAX_RANGE_LIMIT_M: f32 = 20_000.0;

/// How long sounds stay in flight (`assets/tuning/in_flight.ron`). See the
/// [module docs](self#retention).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InFlightTuning {
    /// No sound is kept beyond this range, metres (`(0, 20000]`). A
    /// 150 dB ping would be heard about 2.2 km away (open question Q31).
    pub max_range_m: f32,
    /// A sound is kept while it could still be at least this loud, dB. At
    /// or below every listener's threshold.
    pub floor_db: f32,
}

impl Default for InFlightTuning {
    fn default() -> Self {
        Self {
            max_range_m: 2500.0,
            floor_db: 50.0,
        }
    }
}

impl InFlightTuning {
    /// Reject values the store cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        if !(self.max_range_m > 0.0 && self.max_range_m <= MAX_RANGE_LIMIT_M) {
            return Err(format!(
                "max_range_m {} outside (0, {MAX_RANGE_LIMIT_M}]",
                self.max_range_m
            ));
        }
        if !self.floor_db.is_finite() {
            return Err(format!("floor_db {} must be finite", self.floor_db));
        }
        Ok(())
    }
}

/// A sound's place in the store: increasing in the order sounds were
/// recorded (within a dive; the store restarts at 0 on each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SoundId(pub u64);

/// One sound in flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoundInFlight {
    /// Its id.
    pub id: SoundId,
    /// The fixed tick it was emitted (recorded) on.
    pub tick: u64,
    /// The sound, with its true origin.
    pub emission: Emission,
    /// How far it can still be heard at all, metres ([`Ledger::reach_m`]
    /// at the time it was recorded).
    pub reach_m: f32,
}

/// Every sound whose front may still reach a listener. See the
/// [module docs](self).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct SoundsInFlight {
    next_id: u64,
    sounds: Vec<SoundInFlight>,
}

/// Slack when turning a time into a tick, ticks: a time within a
/// thousandth of a tick past a tick's end still counts as that tick, so
/// `f32` rounding of travel times and durations never pushes an exact
/// boundary into the next tick.
pub const TICK_SLACK: f64 = 1e-3;

/// The fixed tick whose end time is the first at or past `t_s` seconds:
/// `ceil(t_s · 60 − TICK_SLACK)`.
pub fn tick_at_or_after(t_s: f64) -> u64 {
    (t_s * FIXED_TICK_HZ - TICK_SLACK).ceil().max(0.0) as u64
}

/// Straight-line distance from `a` (emitter) to `b` (listener), metres, in
/// the ledger's order of operations (so arrival times agree bit for bit).
fn distance(a: TrenchPos, b: TrenchPos) -> f32 {
    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

impl SoundsInFlight {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add `emission`, made on fixed tick `tick`, that can be heard up to
    /// `reach_m` metres away. Returns its id.
    pub fn record(&mut self, tick: u64, emission: Emission, reach_m: f32) -> SoundId {
        let id = SoundId(self.next_id);
        self.next_id += 1;
        self.sounds.push(SoundInFlight {
            id,
            tick,
            emission,
            reach_m,
        });
        id
    }

    /// Drop the sounds whose front has passed their reach before fixed tick
    /// `tick` at the sound speed of `timing`.
    pub fn prune(&mut self, tick: u64, timing: &WaveTiming) {
        self.sounds.retain(|s| {
            let gone = s.emission.t + f64::from(timing.travel_time(s.reach_m));
            tick_at_or_after(gone).max(s.tick) >= tick
        });
    }

    /// Empty the store (a new dive); ids restart at 0.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Every sound in flight, oldest id first.
    pub fn iter(&self) -> impl Iterator<Item = &SoundInFlight> {
        self.sounds.iter()
    }

    /// Every sound in flight, oldest first (the order of [`iter`](Self::iter)).
    pub fn sounds(&self) -> &[SoundInFlight] {
        &self.sounds
    }

    /// The sounds recorded on fixed tick `tick`, in order.
    pub fn emitted_on(&self, tick: u64) -> impl Iterator<Item = &SoundInFlight> {
        let from = self.sounds.partition_point(|s| s.tick < tick);
        self.sounds[from..]
            .iter()
            .take_while(move |s| s.tick == tick)
    }

    /// Sounds in flight.
    pub fn len(&self) -> usize {
        self.sounds.len()
    }

    /// Nothing in flight.
    pub fn is_empty(&self) -> bool {
        self.sounds.is_empty()
    }

    /// The sounds whose front reaches a listener at `pos` on fixed tick
    /// `tick` and that `ear` has not been given yet (see the
    /// [arrival rule](self#arrival-rule)), as indices into
    /// [`iter`](Self::iter) order, into `out` (cleared first). Marks them
    /// delivered in `ear`, which also forgets sounds no longer in flight.
    pub fn arrivals(
        &self,
        ear: &mut Ear,
        pos: TrenchPos,
        tick: u64,
        timing: &WaveTiming,
        out: &mut Vec<usize>,
    ) {
        out.clear();
        let first = ear.last_tick.is_none();
        let mut kept = Vec::with_capacity(ear.delivered.len() + 8);
        let mut old = ear.delivered.iter().copied().peekable();
        for (i, s) in self.sounds.iter().enumerate() {
            while old.next_if(|&d| d < s.id.0).is_some() {}
            if old.next_if_eq(&s.id.0).is_some() {
                kept.push(s.id.0);
                continue;
            }
            let r = distance(s.emission.pos, pos);
            let at = tick_at_or_after(s.emission.t + f64::from(timing.travel_time(r))).max(s.tick);
            if at > tick {
                continue;
            }
            kept.push(s.id.0);
            if !(first && at < tick) {
                out.push(i);
            }
        }
        ear.delivered = kept;
        ear.last_tick = Some(tick);
    }

    /// [`arrivals`](Self::arrivals) for `listener` (its position and
    /// masking), each run through the ledger, into `out` (cleared first), in
    /// store order.
    pub fn hear(
        &self,
        ear: &mut Ear,
        listener: &Listener,
        tick: u64,
        env: &AcousticEnv,
        ledger: &Ledger,
        out: &mut Vec<Arrival>,
    ) {
        out.clear();
        let mut idx = Vec::new();
        self.arrivals(ear, listener.pos, tick, &env.timing, &mut idx);
        out.extend(idx.into_iter().map(|i| {
            let sound = self.sounds[i];
            Arrival {
                sound,
                reception: ledger.hear(&sound.emission, listener, env),
            }
        }));
    }

    /// Feed the whole store into a checksum (floats by bit pattern).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.next_id)
            .write_u64(self.sounds.len() as u64);
        for s in &self.sounds {
            h.write_u64(s.id.0).write_u64(s.tick).write_f32(s.reach_m);
            s.emission.hash_into(h);
        }
    }
}

/// One sound reaching one listener this tick, and what the ledger says it
/// hears of it. The sound carries its **true origin**: consumers must turn
/// it into fair perception (quantised cues, estimates) before anyone sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrival {
    /// The sound.
    pub sound: SoundInFlight,
    /// The ledger's verdict (level, masking, audibility).
    pub reception: Reception,
}

/// One listener's delivery state: which sounds in flight it has been given.
/// See the [module docs](self#arrival-rule). A creature carries one as a
/// component; the sub's hydrophone keeps one in its
/// [`HearingState`](crate::perception::hearing::HearingState).
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
pub struct Ear {
    /// Delivered ids still in flight, ascending.
    delivered: Vec<u64>,
    /// The last tick it was evaluated on (`None`: never).
    last_tick: Option<u64>,
}

impl Ear {
    /// A new ear (never evaluated).
    pub fn new() -> Self {
        Self::default()
    }

    /// Count sound `id` as delivered without hearing it (e.g. the
    /// listener's own sounds, heard another way).
    pub fn mark(&mut self, id: SoundId) {
        if let Err(at) = self.delivered.binary_search(&id.0) {
            self.delivered.insert(at, id.0);
        }
    }

    /// Whether sound `id` has been delivered.
    pub fn has(&self, id: SoundId) -> bool {
        self.delivered.binary_search(&id.0).is_ok()
    }

    /// Delivered ids still remembered.
    pub fn delivered(&self) -> usize {
        self.delivered.len()
    }

    /// Feed the state into a checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.last_tick.unwrap_or(u64::MAX))
            .write_u64(self.delivered.len() as u64);
        for &d in &self.delivered {
            h.write_u64(d);
        }
    }
}

/// The ledger's environment this tick: the dive's sector volume (occlusion)
/// and thermoclines, or open water without thermoclines when there is no
/// [`CurrentSector`] (outside a dive, the sandbox). No SOFAR channels yet
/// (P4-05).
pub fn acoustic_env(sector: Option<&CurrentSector>, timing: WaveTiming) -> AcousticEnv<'_> {
    static OPEN: OpenWater = OpenWater;
    match sector {
        Some(s) => AcousticEnv {
            field: &*s.volume as &dyn OcclusionField,
            thermoclines: s.volume.thermoclines(),
            sofar: &[],
            timing,
        },
        None => AcousticEnv {
            field: &OPEN,
            thermoclines: &[],
            sofar: &[],
            timing,
        },
    }
}

/// Systems of the sounds-in-flight store, in `FixedUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum AcousticsSystems {
    /// [`record_sounds`]: this tick's [`SoundEmitted`] into
    /// [`SoundsInFlight`], after [`VesselSystems::Step`]. Every producer of
    /// sounds runs before it; every listener after it.
    Record,
}

/// The sounds-in-flight store. Part of
/// [`PingerCorePlugin`](crate::PingerCorePlugin); headless-safe.
pub struct AcousticsPlugin;

impl Plugin for AcousticsPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<SoundEmitted>()
            .init_resource::<SoundsInFlight>()
            .configure_sets(
                FixedUpdate,
                AcousticsSystems::Record.after(VesselSystems::Step),
            )
            .add_systems(OnEnter(AppState::Dive), clear_sounds)
            .add_systems(OnExit(AppState::Dive), clear_sounds)
            .add_systems(FixedUpdate, record_sounds.in_set(AcousticsSystems::Record))
            .add_systems(
                FixedLast,
                hash_sounds.in_set(DeterminismSystems::Contribute),
            );
    }
}

fn clear_sounds(mut sounds: ResMut<SoundsInFlight>) {
    sounds.clear();
}

/// `FixedUpdate` ([`AcousticsSystems::Record`]): drop the sounds no one can
/// hear any more, then record this tick's (those starting this tick or
/// later; a stale message is ignored).
pub fn record_sounds(
    tick: Res<SimTick>,
    mut reader: MessageReader<SoundEmitted>,
    ledger: Res<Tuned<LedgerTuning>>,
    tuning: Res<Tuned<InFlightTuning>>,
    timing: Res<Tuned<WaveTiming>>,
    sector: Option<Res<CurrentSector>>,
    mut sounds: ResMut<SoundsInFlight>,
) {
    let now_s = tick.0.saturating_sub(1) as f64 / FIXED_TICK_HZ;
    sounds.prune(tick.0, &timing);
    let ledger = Ledger::new(&ledger);
    let env = acoustic_env(sector.as_deref(), timing.0);
    let cylindrical = !env.sofar.is_empty();
    // Several systems write sounds in the same tick, in whatever order the
    // executor ran them: sort by content so the ids (and everything that
    // iterates the store) do not depend on that order.
    let mut new: Vec<Emission> = reader
        .read()
        .map(|s| s.0)
        .filter(|e| e.t >= now_s)
        .collect();
    new.sort_by_cached_key(|e| {
        let mut h = StableHasher::new();
        e.hash_into(&mut h);
        h.finish()
    });
    for e in new {
        let reach = ledger.reach_m(
            e.source_level_db,
            e.band,
            tuning.floor_db,
            cylindrical,
            tuning.max_range_m,
        );
        sounds.record(tick.0, e, reach);
    }
}

/// Checksum contribution: the store.
pub fn hash_sounds(sounds: Res<SoundsInFlight>, mut hash: ResMut<StateHash>) {
    hash.add("sounds_in_flight", |h| sounds.hash_into(h));
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::{Band, EmissionKind, PingKind};

    fn impulse(pos: TrenchPos, t: f64) -> Emission {
        Emission {
            kind: EmissionKind::Impact,
            pos,
            t,
            source_level_db: 120.0,
            band: Band::Low,
            duration_s: 0.3,
            directivity: None,
        }
    }

    fn t_of(tick: u64) -> f64 {
        (tick - 1) as f64 / FIXED_TICK_HZ
    }

    #[test]
    fn a_sound_arrives_once_on_the_tick_its_front_reaches_the_listener() {
        for speed in [60.0, 90.0, 150.0] {
            let timing = WaveTiming {
                sound_speed_mps: speed,
                ..WaveTiming::default()
            };
            let mut store = SoundsInFlight::new();
            let origin = TrenchPos::new(0.0, 0.0, 3040.0);
            store.record(10, impulse(origin, t_of(10)), 1000.0);
            let listener = TrenchPos::new(0.0, 100.0, 3040.0);
            let want = tick_at_or_after(t_of(10) + 100.0 / f64::from(speed));
            assert_eq!(
                want,
                ((t_of(10) + 100.0 / f64::from(speed)) * FIXED_TICK_HZ).ceil() as u64,
                "the exact ceil((t + r / c) · 60)"
            );
            let mut ear = Ear::new();
            let mut out = Vec::new();
            let mut got = Vec::new();
            for tick in 10..400 {
                store.arrivals(&mut ear, listener, tick, &timing, &mut out);
                if !out.is_empty() {
                    got.push(tick);
                }
            }
            assert_eq!(got, [want], "{speed} m/s");
            // 100 m at 90 m/s: 1.11 s, 67 ticks after the emission.
            if speed == 90.0 {
                assert_eq!(want, 10 + 66);
            }
        }
    }

    #[test]
    fn a_sound_at_the_listener_is_heard_on_its_own_tick() {
        let timing = WaveTiming::default();
        let mut store = SoundsInFlight::new();
        let p = TrenchPos::new(5.0, 5.0, 3040.0);
        store.record(7, impulse(p, t_of(7)), 100.0);
        let mut ear = Ear::new();
        let mut out = Vec::new();
        store.arrivals(&mut ear, p, 6, &timing, &mut out);
        assert!(out.is_empty(), "not before it was made");
        store.arrivals(&mut ear, p, 7, &timing, &mut out);
        assert_eq!(out, [0]);
        store.arrivals(&mut ear, p, 8, &timing, &mut out);
        assert!(out.is_empty(), "exactly once");
    }

    #[test]
    fn marked_sounds_are_never_delivered_and_ears_are_independent() {
        let timing = WaveTiming::default();
        let mut store = SoundsInFlight::new();
        let p = TrenchPos::new(0.0, 0.0, 3040.0);
        let own = store.record(1, impulse(p, t_of(1)), 100.0);
        store.record(1, impulse(TrenchPos::new(1.0, 0.0, 3040.0), t_of(1)), 100.0);
        let mut sub = Ear::new();
        sub.mark(own);
        let mut creature = Ear::new();
        let mut out = Vec::new();
        store.arrivals(&mut sub, p, 1, &timing, &mut out);
        assert_eq!(out, [1]);
        store.arrivals(&mut creature, p, 1, &timing, &mut out);
        assert_eq!(out, [0, 1]);
        assert!(sub.has(own) && creature.has(own));
    }

    #[test]
    fn a_new_ear_skips_fronts_that_already_passed_it() {
        let timing = WaveTiming::default();
        let mut store = SoundsInFlight::new();
        store.record(
            1,
            impulse(TrenchPos::new(0.0, 0.0, 3040.0), t_of(1)),
            1000.0,
        );
        // 9 m: arrives on tick 7 (0.1 s); a far listener at 180 m on tick 121.
        let mut late = Ear::new();
        let mut out = Vec::new();
        store.arrivals(
            &mut late,
            TrenchPos::new(9.0, 0.0, 3040.0),
            30,
            &timing,
            &mut out,
        );
        assert!(out.is_empty(), "already passed when the ear was made");
        let mut far = Ear::new();
        store.arrivals(
            &mut far,
            TrenchPos::new(180.0, 0.0, 3040.0),
            30,
            &timing,
            &mut out,
        );
        assert!(out.is_empty());
        store.arrivals(
            &mut far,
            TrenchPos::new(180.0, 0.0, 3040.0),
            121,
            &timing,
            &mut out,
        );
        assert_eq!(out, [0]);
    }

    #[test]
    fn a_moving_listener_hears_on_the_first_tick_its_position_is_inside_the_front() {
        let timing = WaveTiming::default();
        let mut store = SoundsInFlight::new();
        store.record(
            1,
            impulse(TrenchPos::new(0.0, 0.0, 3040.0), t_of(1)),
            1000.0,
        );
        let mut ear = Ear::new();
        let mut out = Vec::new();
        // Running toward the sound at 1 m per tick (60 m/s) from 300 m.
        let x_at = |tick: u64| 300.0 - (tick - 1) as f32;
        let due = |tick: u64| tick_at_or_after(t_of(1) + f64::from(timing.travel_time(x_at(tick))));
        let mut heard = None;
        for tick in 1..400u64 {
            store.arrivals(
                &mut ear,
                TrenchPos::new(x_at(tick), 0.0, 3040.0),
                tick,
                &timing,
                &mut out,
            );
            if !out.is_empty() {
                heard = Some(tick);
                break;
            }
        }
        // The front (1.5 m per tick) meets it after about 120 ticks: the
        // first tick its position then is inside the front.
        let tick = heard.expect("heard");
        assert!((119..=122).contains(&tick), "{tick}");
        assert!(due(tick) <= tick);
        assert!(due(tick - 1) > tick - 1);
    }

    #[test]
    fn sounds_are_dropped_once_their_front_passes_their_reach() {
        let mut timing = WaveTiming::default();
        let mut store = SoundsInFlight::new();
        // 90 m reach at 90 m/s: the front passes 90 m at the end of tick 60.
        store.record(1, impulse(TrenchPos::new(0.0, 0.0, 3040.0), t_of(1)), 90.0);
        store.prune(60, &timing);
        assert_eq!(store.len(), 1);
        store.prune(61, &timing);
        assert!(store.is_empty());
        // At a slower speed the same sound lives longer (read every tick).
        store.record(1, impulse(TrenchPos::new(0.0, 0.0, 3040.0), t_of(1)), 90.0);
        timing.sound_speed_mps = 45.0;
        store.prune(100, &timing);
        assert_eq!(store.len(), 1);
        store.prune(121, &timing);
        assert!(store.is_empty());
        // An ear forgets ids no longer in flight.
        let id = store.record(
            200,
            impulse(TrenchPos::new(0.0, 0.0, 3040.0), t_of(200)),
            0.0,
        );
        let mut ear = Ear::new();
        ear.mark(id);
        store.prune(300, &timing);
        let mut out = Vec::new();
        store.arrivals(
            &mut ear,
            TrenchPos::new(0.0, 0.0, 3040.0),
            300,
            &timing,
            &mut out,
        );
        assert_eq!(ear.delivered(), 0);
    }

    #[test]
    fn emitted_on_and_hash() {
        let mut store = SoundsInFlight::new();
        let p = TrenchPos::new(0.0, 0.0, 3040.0);
        store.record(3, impulse(p, t_of(3)), 10.0);
        store.record(4, impulse(p, t_of(4)), 10.0);
        let mut ping = impulse(p, t_of(4));
        ping.kind = EmissionKind::Ping(PingKind::Tick);
        store.record(4, ping, 10.0);
        let ids: Vec<u64> = store.emitted_on(4).map(|s| s.id.0).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(store.emitted_on(5).count(), 0);
        let hash = |s: &SoundsInFlight| {
            let mut h = StableHasher::new();
            s.hash_into(&mut h);
            h.finish()
        };
        let mut other = store.clone();
        assert_eq!(hash(&store), hash(&other));
        other.record(4, ping, 10.0);
        assert_ne!(hash(&store), hash(&other));
    }

    #[test]
    fn open_water_outside_a_dive() {
        let env = acoustic_env(None, WaveTiming::default());
        assert!(env.thermoclines.is_empty());
        assert_eq!(env.field.solid_fraction(TrenchPos::new(1.0, 2.0, 3.0)), 0.0);
        let sector = CurrentSector::new(pinger_trench::fixtures::test_sector().volume);
        let env = acoustic_env(Some(&sector), WaveTiming::default());
        assert_eq!(env.thermoclines.len(), 1);
    }

    #[test]
    fn validate_rejects_bad_values() {
        assert!(InFlightTuning::default().validate().is_ok());
        for bad in [
            InFlightTuning {
                max_range_m: 0.0,
                ..Default::default()
            },
            InFlightTuning {
                max_range_m: 1e9,
                ..Default::default()
            },
            InFlightTuning {
                floor_db: f32::NAN,
                ..Default::default()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}

//! Creature hearing in the game (the glue half of P3-03): the sounds in
//! flight that reach a creature this tick, through the acoustic ledger, as
//! [`Heard`]s with noisy origins.
//!
//! Per creature and tick ([`hear`]), after the store recorded this tick's
//! sounds ([`AcousticsSystems::Record`](crate::acoustics::AcousticsSystems::Record)):
//!
//! 1. **Its own sounds** made this tick (`Creature::own_sounds`, e.g. an
//!    attached Latcher's scrape) are marked delivered in its [`Ear`] without
//!    being heard: the sub's hydrophone does the same with the sub's sounds.
//!    A sound is the creature's own when its emission is exactly one it
//!    wrote this tick (emissions carry no source id; two creatures making
//!    the identical sound on the same tick each skip both, which is harmless).
//! 2. **Arrivals**: [`SoundsInFlight::hear`] hands it every sound whose front
//!    reaches its body's position this tick (the
//!    [arrival rule](crate::acoustics#arrival-rule)), each through the
//!    ledger with the species' masking constants
//!    ([`SpeciesTuning::hearing`], or the ledger's `default_listener`).
//! 3. **Perception**: [`perceive`] keeps what the species hears (kinds,
//!    range) and replaces the true origin by an estimate with
//!    `σ = k / snr_linear`, drawing from the creature's own stream
//!    ([`creature_rng`]`(seed, PERCEPTION_STREAM, id, tick)`), in store order.
//!
//! The ledger is the only input (open question Q30): GPU listener readbacks
//! never reach a creature. The [`Heard`]s go to the brain the same tick.

use pinger_acoustics::ledger::{AcousticEnv, HearingSpec, Ledger, Listener};
use pinger_core::Seed;
use pinger_fauna::{
    Heard, PERCEPTION_STREAM, PerceptionTuning, SpeciesTuning, creature_rng, perceive,
};

use super::creature::Creature;
use crate::acoustics::{Arrival, Ear, SoundsInFlight};

/// What every creature's hearing needs from the world this tick.
pub struct HearingContext<'a> {
    /// This fixed tick (1-based).
    pub tick: u64,
    /// The run seed.
    pub seed: Seed,
    /// The sounds in flight (this tick's recorded).
    pub sounds: &'a SoundsInFlight,
    /// The ledger's environment.
    pub env: &'a AcousticEnv<'a>,
    /// The ledger.
    pub ledger: &'a Ledger<'a>,
    /// Masking for species without their own (`acoustics.ron`).
    pub default_listener: &'a HearingSpec,
}

/// The ledger listener of a creature of `species` at its body.
pub fn listener(creature: &Creature, species: &SpeciesTuning, default: &HearingSpec) -> Listener {
    Listener::new(
        creature.body.pos,
        species.hearing.as_ref().unwrap_or(default),
    )
}

/// Mark the creature's own sounds of this tick delivered in its ear.
pub fn mark_own_sounds(ear: &mut Ear, own: &[pinger_core::Emission], ctx: &HearingContext) {
    if own.is_empty() {
        return;
    }
    for s in ctx.sounds.emitted_on(ctx.tick) {
        if own.contains(&s.emission) {
            ear.mark(s.id);
        }
    }
}

/// One tick of hearing for `creature`: its own sounds skipped, the
/// arrivals through the ledger, what it perceives of them into `out`
/// (cleared first), in store order. `arrivals` is scratch space. See the
/// [module docs](self).
pub fn hear(
    creature: &mut Creature,
    species: &SpeciesTuning,
    ctx: &HearingContext,
    arrivals: &mut Vec<Arrival>,
    out: &mut Vec<Heard>,
) {
    hear_at(
        Ears {
            ear: &mut creature.ear,
            own: &creature.own_sounds,
            pos: creature.body.pos,
            id: u64::from(creature.id.0),
            stream: PERCEPTION_STREAM,
        },
        species.hearing.as_ref(),
        &species.perception,
        ctx,
        arrivals,
        out,
    );
}

/// Whose ears: what [`hear_at`] needs of a listener (a creature, or a prey
/// swarm, P6-12).
pub struct Ears<'a> {
    /// Its ear (which sounds it was given).
    pub ear: &'a mut Ear,
    /// The sounds it made this tick.
    pub own: &'a [pinger_core::Emission],
    /// Where it hears, metres.
    pub pos: pinger_core::TrenchPos,
    /// Its id, for its RNG stream.
    pub id: u64,
    /// The seed stream of its origin estimates.
    pub stream: &'static str,
}

/// [`hear`] for any listener: its own sounds skipped, the arrivals of kinds
/// its `perception` hears through the ledger (with `hearing`, or the
/// default listener), what it perceives of them into `out` (cleared
/// first), in store order, drawing from `creature_rng(seed, stream, id,
/// tick)`. Kinds it never hears are delivered to its ear without a ledger
/// call (they would perceive as nothing and draw nothing).
pub fn hear_at(
    ears: Ears,
    hearing: Option<&HearingSpec>,
    perception: &PerceptionTuning,
    ctx: &HearingContext,
    arrivals: &mut Vec<Arrival>,
    out: &mut Vec<Heard>,
) {
    out.clear();
    arrivals.clear();
    mark_own_sounds(ears.ear, ears.own, ctx);
    let listener = Listener::new(ears.pos, hearing.unwrap_or(ctx.default_listener));
    let mut idx = Vec::new();
    ctx.sounds
        .arrivals(ears.ear, ears.pos, ctx.tick, &ctx.env.timing, &mut idx);
    let all = ctx.sounds.sounds();
    arrivals.extend(
        idx.into_iter()
            .map(|i| all[i])
            .filter(|s| perception.hears_kind(s.emission.kind))
            .map(|sound| Arrival {
                sound,
                reception: ctx.ledger.hear(&sound.emission, &listener, ctx.env),
            }),
    );
    if arrivals.is_empty() {
        return;
    }
    let mut rng = creature_rng(ctx.seed, ears.stream, ears.id, ctx.tick);
    out.extend(
        arrivals
            .iter()
            .filter_map(|a| perceive(&a.reception, &a.sound.emission, perception, &mut rng)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acoustics::acoustic_env;
    use crate::ai::creature::{CreatureId, Species};
    use pinger_acoustics::ledger::LedgerTuning;
    use pinger_acoustics::timing::WaveTiming;
    use pinger_core::units::FIXED_TICK_HZ;
    use pinger_core::{Band, Emission, EmissionKind, TrenchPos};
    use pinger_fauna::{CreatureBrain, FaunaTuning, Territory};

    const Z: f32 = 3040.0;

    fn hum(kind: EmissionKind, level: f32, pos: TrenchPos, tick: u64) -> Emission {
        Emission {
            kind,
            pos,
            t: (tick - 1) as f64 / FIXED_TICK_HZ,
            source_level_db: level,
            band: Band::Low,
            duration_s: 1.0 / 60.0,
            directivity: None,
        }
    }

    fn latcher(pos: TrenchPos) -> Creature {
        Creature::new(
            CreatureId(1),
            Species::Latcher,
            pos,
            CreatureBrain::new(Territory::home(pos)),
        )
    }

    /// Run `ticks` ticks of a sub at `sub` running `kinds` at `level`, plus
    /// the creature's own `scrape` if given; what the creature heard.
    fn listen(
        c: &mut Creature,
        sub: TrenchPos,
        kinds: &[EmissionKind],
        level: f32,
        scrape: bool,
        ticks: u64,
    ) -> Vec<Heard> {
        let fauna = FaunaTuning::default();
        let ledger_t = LedgerTuning::default();
        let ledger = Ledger::new(&ledger_t);
        let env = acoustic_env(None, WaveTiming::default());
        let mut sounds = SoundsInFlight::new();
        let mut all = Vec::new();
        let mut arrivals = Vec::new();
        let mut out = Vec::new();
        for tick in 1..=ticks {
            c.own_sounds.clear();
            for &k in kinds {
                sounds.record(tick, hum(k, level, sub, tick), 2000.0);
            }
            if scrape {
                let e = hum(EmissionKind::LatcherScrape, 115.0, c.body.pos, tick);
                c.own_sounds.push(e);
                sounds.record(tick, e, 2000.0);
            }
            let ctx = HearingContext {
                tick,
                seed: Seed(3),
                sounds: &sounds,
                env: &env,
                ledger: &ledger,
                default_listener: &ledger_t.default_listener,
            };
            hear(c, &fauna.latcher, &ctx, &mut arrivals, &mut out);
            all.extend_from_slice(&out);
        }
        all
    }

    #[test]
    fn a_latcher_hears_hull_vibration_nearby_with_a_noisy_origin() {
        let sub = TrenchPos::new(0.0, 20.0, Z);
        let mut c = latcher(TrenchPos::new(0.0, 0.0, Z));
        let heard = listen(&mut c, sub, &[EmissionKind::Thrusters], 100.0, false, 60);
        // 20 m at 90 m/s: arrives after 13-14 ticks, then once a tick.
        assert!((45..=48).contains(&heard.len()), "{}", heard.len());
        assert!(
            heard
                .iter()
                .all(|h| h.emission_kind == EmissionKind::Thrusters)
        );
        let off = heard
            .iter()
            .map(|h| (h.origin_estimate.y - sub.y).abs())
            .fold(0.0f32, f32::max);
        assert!(off > 0.5, "estimates are noisy: {off}");
    }

    #[test]
    fn a_latcher_does_not_hear_pings_far_sources_or_its_own_scrape() {
        let mut c = latcher(TrenchPos::new(0.0, 0.0, Z));
        let ping = EmissionKind::Ping(pinger_core::PingKind::Sweep);
        assert!(
            listen(
                &mut c,
                TrenchPos::new(0.0, 20.0, Z),
                &[ping],
                190.0,
                false,
                60
            )
            .is_empty()
        );
        let mut c = latcher(TrenchPos::new(0.0, 0.0, Z));
        let far = TrenchPos::new(0.0, 70.0, Z);
        assert!(
            listen(&mut c, far, &[EmissionKind::Thrusters], 125.0, false, 120).is_empty(),
            "beyond 60 m"
        );
        let mut c = latcher(TrenchPos::new(0.0, 0.0, Z));
        let heard = listen(&mut c, far, &[], 0.0, true, 30);
        assert!(heard.is_empty());
        assert_eq!(c.ear.delivered(), 30, "its own scrape is marked, not heard");
    }

    #[test]
    fn the_listener_species_hears_the_scrape() {
        let fauna = FaunaTuning::default();
        let mut c = Creature::new(
            CreatureId(2),
            Species::Listener,
            TrenchPos::new(0.0, 0.0, Z),
            CreatureBrain::new(Territory::home(TrenchPos::new(0.0, 0.0, Z))),
        );
        let ledger_t = LedgerTuning::default();
        let ledger = Ledger::new(&ledger_t);
        let env = acoustic_env(None, WaveTiming::default());
        let mut sounds = SoundsInFlight::new();
        let scrape = hum(
            EmissionKind::LatcherScrape,
            115.0,
            TrenchPos::new(0.0, 100.0, Z),
            1,
        );
        sounds.record(1, scrape, 2000.0);
        let mut heard = Vec::new();
        let (mut arrivals, mut out) = (Vec::new(), Vec::new());
        for tick in 1..=120 {
            let ctx = HearingContext {
                tick,
                seed: Seed(3),
                sounds: &sounds,
                env: &env,
                ledger: &ledger,
                default_listener: &ledger_t.default_listener,
            };
            hear(&mut c, &fauna.listener, &ctx, &mut arrivals, &mut out);
            heard.extend_from_slice(&out);
        }
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0].emission_kind, EmissionKind::LatcherScrape);
    }
}

//! The acoustic ledger (P3-01, ADR 0006): who hears which [`Emission`], how
//! loud, and when.
//!
//! The FDTD runs on one horizontal slice, so hearing across slices, across
//! thermoclines, in SOFAR channels and outside the simulation window has to be
//! analytic. The ledger is that model. It is **authoritative** for whether and
//! when a listener hears a sound (the GPU readback only modulates its level for
//! listeners near the active slice, P3-03) and it knows the true origin. Both
//! creature hearing (P3-03) and the sub's hydrophone (P3-10) call it.
//!
//! # Model
//! Levels are in dB on the project's fixed scale (`docs/architecture.md`),
//! distances in metres. For an emission with source level `SL` (dB at 1 m) and
//! a listener at straight-line (3D) distance `r`:
//!
//! ```text
//! RL = SL − TL
//! TL = spreading + absorption + thermocline + occlusion + cone   (summed in this order)
//! spreading   = 20·log10(max(r, 1))     spherical
//!             = 10·log10(max(r, 1))     cylindrical, when both ends lie in the same SOFAR channel
//! absorption  = α(band) · r             (High absorbs more than Low)
//! thermocline = Σ loss of every thermocline plane between the two depths
//! occlusion   = min(k · rock_m, occlusion_max_db)
//! cone        = 0 inside a directional emission's cone, rolling off to cone_off_axis_db
//! ```
//!
//! * **Thermoclines** use each layer's own strength
//!   ([`Thermocline::transmission_loss_db`], from its `energy_loss`: 0.95 is
//!   13.0 dB, 0.98 is 17.0 dB). A layer counts when the emitter and the
//!   listener are on different sides of its depth. This is what makes the
//!   thermocline drop work (P3-06).
//! * **Occlusion is deliberately coarse.** The straight line from emitter to
//!   listener is cut into `n = ceil(r / occlusion_step_m)` equal segments and
//!   the terrain's solid fraction ([`OcclusionField`]: for the sector volume,
//!   the density of the cell containing the point, linear between slices) is
//!   sampled at each segment's midpoint. `rock_m` is the sum of
//!   `solid fraction × segment length` (wall ramps count partly). Sound in the game diffracts round corners and
//!   through passages, which a straight line does not see; the cap
//!   `occlusion_max_db` stands in for "it gets round somehow", and keeps a big
//!   rock mass from sending the level to −∞. The march stops as soon as the
//!   cap is reached. Directly in the slice, the GPU readback refines this (ADR 0006).
//! * **Cone gain** (the Sweep): the off-axis angle `θ` is measured in the
//!   horizontal plane ([`Cone::off_axis`]), from the source toward the
//!   listener. The loss is 0 within `half_angle`, then rises **linearly in
//!   angle** to `cone_off_axis_db` over `cone_rolloff_deg`, and stays there
//!   (a smooth, continuous roll-off; `cone_rolloff_deg = 0` makes it a step).
//!   The default 15 dB matches the front/back ratio the wave simulation
//!   measures for the Sweep (open question Q13).
//! * **SOFAR channels** ([`SofarChannel`]): when both ends are inside the same
//!   channel (edges included), spreading is cylindrical. The switch is literal
//!   (plan P3-01), so the level jumps as an end crosses a channel edge.
//!   `test_sector` has none; procgen adds them (P4-05).
//! * **Arrival time** `= t_emit + r / c`, with `c` from the [`WaveTiming`] in
//!   the environment (ADR 0004: the speed is a playtest dial, so the ledger
//!   never stores it).
//! * **Reach** ([`Ledger::reach_m`]): how far a sound can still be at or
//!   above a floor level in open water (spreading and absorption only), an
//!   upper bound on where anyone can hear it. The game keeps a sound in
//!   flight only that far (P3-10).
//!
//! # Masking
//! A [`Listener`] has a hearing threshold, a minimum SNR and a noise level per
//! [`Band`] (ambient, plus self-noise for the sub's hydrophone; vents will add
//! more later). The sound is **audible** when
//! `RL > max(threshold, noise(band) + snr_min)` (strictly).
//! `snr_db = RL − noise(band)`.
//!
//! # Cost
//! [`Ledger::hear`] does not allocate. It computes the unoccluded level
//! first and **does not march** when that is already inaudible, and **stops
//! marching** as soon as the rock met so far pushes the level under the
//! required one (occlusion only ever lowers it). Such receptions are
//! [`OcclusionStatus::Skipped`]: inaudible, reported with no occlusion, so
//! their level is an upper bound. [`Ledger::transmission`] always marches.
//! [`Ledger::hear_all`] runs many emissions × listeners (aim: ≤ 64
//! listeners) into a reusable buffer and shares one march between
//! consecutive emissions at the same position (the sub's continuous sources
//! all come from one point).
//!
//! Measured (release, `perf_ledger`, `test_sector`): a 200 m path marched
//! in full (100 samples) costs about 1.5 µs; 50 emissions from 46 positions
//! × 64 listeners spread over the four chambers about 0.8 ms per tick.
//!
//! # Determinism
//! Pure functions of their inputs, in a fixed order of `f32` operations: the
//! same inputs give bit-identical [`Reception`]s, whether through
//! [`Ledger::hear`] or [`Ledger::hear_all`].

use pinger_core::units::{CELL_SIZE_M, SLICE_SPACING_M};
use pinger_core::{Band, Cone, DensityField, Emission, TrenchPos};
use pinger_trench::{Thermocline, TrenchSectorVolume};
use serde::{Deserialize, Serialize};

use crate::timing::WaveTiming;

/// Smallest [`LedgerTuning::occlusion_step_m`], metres (bounds the march cost).
pub const MIN_OCCLUSION_STEP_M: f32 = 0.25;

/// One value per [`Band`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PerBand {
    /// Hums, thuds, groans.
    pub low: f32,
    /// Whines, rushing water.
    pub mid: f32,
    /// Clicks, hisses, crackle.
    pub high: f32,
}

impl PerBand {
    /// The same value in every band.
    pub const fn splat(v: f32) -> Self {
        Self {
            low: v,
            mid: v,
            high: v,
        }
    }

    /// The value for `band`.
    pub fn get(&self, band: Band) -> f32 {
        match band {
            Band::Low => self.low,
            Band::Mid => self.mid,
            Band::High => self.high,
        }
    }

    /// Apply `f` to each band.
    pub fn map(self, f: impl Fn(f32) -> f32) -> Self {
        Self {
            low: f(self.low),
            mid: f(self.mid),
            high: f(self.high),
        }
    }

    /// Per-band power sum with `other`, dB (e.g. ambient plus self-noise).
    pub fn power_add(self, other: Self) -> Self {
        Self {
            low: power_sum_db(&[self.low, other.low]),
            mid: power_sum_db(&[self.mid, other.mid]),
            high: power_sum_db(&[self.high, other.high]),
        }
    }

    fn values(&self) -> [f32; 3] {
        [self.low, self.mid, self.high]
    }
}

/// Power sum of levels in dB (`10·log10 Σ 10^(L/10)`), `-inf` for none.
/// Summed in `f64` in the given order.
pub fn power_sum_db(levels: &[f32]) -> f32 {
    let sum: f64 = levels
        .iter()
        .map(|&l| 10f64.powf(f64::from(l) / 10.0))
        .sum();
    if sum > 0.0 {
        (10.0 * sum.log10()) as f32
    } else {
        f32::NEG_INFINITY
    }
}

/// How well something hears: the per-listener masking constants.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HearingSpec {
    /// Quietest level it hears at all, dB.
    pub threshold_db: f32,
    /// How far above the noise a sound must be to stand out, dB.
    pub snr_min_db: f32,
    /// Ambient noise at the listener per band, dB.
    pub ambient_db: PerBand,
}

/// All constants of the ledger (`assets/tuning/acoustics.ron`). See the
/// [module docs](self) for the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LedgerTuning {
    /// Absorption per band, dB per metre (>= 0).
    pub absorption_db_per_m: PerBand,
    /// Loss per metre of solid rock on the straight path, dB/m (>= 0).
    pub occlusion_db_per_m: f32,
    /// Step of the occlusion march, metres (>= [`MIN_OCCLUSION_STEP_M`]).
    pub occlusion_step_m: f32,
    /// Most occlusion one path can charge, dB (>= 0).
    pub occlusion_max_db: f32,
    /// Loss of a directional emission outside its cone, dB (>= 0).
    pub cone_off_axis_db: f32,
    /// Angle past the cone's half-angle over which the loss rises linearly
    /// to `cone_off_axis_db`, degrees (`[0, 180]`; 0 = a step).
    pub cone_rolloff_deg: f32,
    /// The default creature listener (P3-03 overrides it per species).
    pub default_listener: HearingSpec,
}

impl Default for LedgerTuning {
    fn default() -> Self {
        // Chosen so the P3-01 acceptance cases hold with margin (all Low band,
        // required level 68 dB for the default listener):
        //   scrubber 95 dB @ 100 m      -> 52.5 dB (15.5 below)
        //   full thrust 125 dB @ 100 m  -> 82.5 dB (14.5 above)
        //   Pulse 190 dB @ 2 km         -> 74.0 dB (6.0 above); one 0.95 thermocline -> 61.0 (7.0 below)
        Self {
            absorption_db_per_m: PerBand {
                low: 0.025,
                mid: 0.04,
                high: 0.08,
            },
            occlusion_db_per_m: 1.5,
            occlusion_step_m: 2.0,
            occlusion_max_db: 30.0,
            cone_off_axis_db: 15.0,
            cone_rolloff_deg: 15.0,
            default_listener: HearingSpec {
                threshold_db: 60.0,
                snr_min_db: 6.0,
                ambient_db: PerBand {
                    low: 62.0,
                    mid: 56.0,
                    high: 50.0,
                },
            },
        }
    }
}

impl LedgerTuning {
    /// Reject values the ledger cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let l = &self.default_listener;
        let mut finite = vec![
            ("occlusion_db_per_m", self.occlusion_db_per_m),
            ("occlusion_step_m", self.occlusion_step_m),
            ("occlusion_max_db", self.occlusion_max_db),
            ("cone_off_axis_db", self.cone_off_axis_db),
            ("cone_rolloff_deg", self.cone_rolloff_deg),
            ("default_listener.threshold_db", l.threshold_db),
            ("default_listener.snr_min_db", l.snr_min_db),
        ];
        for v in self.absorption_db_per_m.values() {
            finite.push(("absorption_db_per_m", v));
        }
        for v in l.ambient_db.values() {
            finite.push(("default_listener.ambient_db", v));
        }
        for (name, v) in finite {
            if !v.is_finite() {
                return Err(format!("{name} {v} must be finite"));
            }
        }
        if self.absorption_db_per_m.values().iter().any(|&a| a < 0.0) {
            return Err(format!(
                "absorption_db_per_m {:?} must be >= 0",
                self.absorption_db_per_m
            ));
        }
        for (name, v) in [
            ("occlusion_db_per_m", self.occlusion_db_per_m),
            ("occlusion_max_db", self.occlusion_max_db),
            ("cone_off_axis_db", self.cone_off_axis_db),
        ] {
            if v < 0.0 {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if self.occlusion_step_m < MIN_OCCLUSION_STEP_M {
            return Err(format!(
                "occlusion_step_m {} must be >= {MIN_OCCLUSION_STEP_M}",
                self.occlusion_step_m
            ));
        }
        if !(0.0..=180.0).contains(&self.cone_rolloff_deg) {
            return Err(format!(
                "cone_rolloff_deg {} outside [0, 180]",
                self.cone_rolloff_deg
            ));
        }
        Ok(())
    }
}

/// A depth band where sound is trapped between two thermoclines (GDD 6):
/// inside it spreading is cylindrical. Depths in metres, positive down.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SofarChannel {
    /// Shallowest depth of the channel.
    pub top_m: f32,
    /// Deepest depth of the channel (>= `top_m`).
    pub bottom_m: f32,
}

impl SofarChannel {
    /// Whether depth `z` lies in the channel (edges included).
    pub fn contains(&self, z: f32) -> bool {
        (self.top_m..=self.bottom_m).contains(&z)
    }
}

/// Solid fraction along a sound path, sampled by the occlusion march.
///
/// The march only needs "how much rock is here", so this is cheaper than
/// [`DensityField`] (no gradient, no trilinear filter where a coarse
/// lookup will do):
///
/// * [`TrenchSectorVolume`] reads the **cell containing the point**
///   horizontally and interpolates linearly between the two slices around its
///   depth (2 cell reads; rock outside the sector). Its value is the cell
///   density, so it agrees with the volume's `DensityField` at cell centres.
/// * [`OpenWater`]: no rock anywhere.
/// * [`Smooth`] wraps any [`DensityField`] (analytic test shapes, or the
///   volume's full trilinear field at about 8× the cost).
pub trait OcclusionField: Sync {
    /// Solid fraction at `p`, in `[0, 1]` (0 open water, 1 rock).
    fn solid_fraction(&self, p: TrenchPos) -> f32;
}

/// Terrain with no rock anywhere (open water): for tests and for listeners
/// where occlusion does not apply.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenWater;

impl OcclusionField for OpenWater {
    fn solid_fraction(&self, _p: TrenchPos) -> f32 {
        0.0
    }
}

impl DensityField for OpenWater {
    fn density(&self, _p: TrenchPos) -> f32 {
        0.0
    }

    fn gradient(&self, _p: TrenchPos) -> glam::Vec3 {
        glam::Vec3::ZERO
    }
}

/// Any [`DensityField`] as an [`OcclusionField`] (its `density`).
#[derive(Clone, Copy)]
pub struct Smooth<'a>(pub &'a dyn DensityField);

impl std::fmt::Debug for Smooth<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Smooth(..)")
    }
}

impl OcclusionField for Smooth<'_> {
    fn solid_fraction(&self, p: TrenchPos) -> f32 {
        self.0.density(p)
    }
}

impl OcclusionField for TrenchSectorVolume {
    fn solid_fraction(&self, p: TrenchPos) -> f32 {
        // `as i32` saturates, and every read outside the sector is rock.
        let x = (p.x / CELL_SIZE_M).floor() as i32;
        let y = (p.y / CELL_SIZE_M).floor() as i32;
        let f = ((p.z - self.z_origin()) / SLICE_SPACING_M)
            .clamp(-2.0, self.slice_count() as f32 + 1.0);
        let s0 = f.floor();
        let t = f - s0;
        let s0 = s0 as i32;
        let d0 = self.get(x, y, s0).density_f32();
        let d1 = self.get(x, y, s0 + 1).density_f32();
        d0 + t * (d1 - d0)
    }
}

/// The world the sound travels through, borrowed for one tick.
#[derive(Clone, Copy)]
pub struct AcousticEnv<'a> {
    /// Rock along the path (occlusion): the sector's [`TrenchSectorVolume`],
    /// [`OpenWater`], or any [`DensityField`] through [`Smooth`].
    pub field: &'a dyn OcclusionField,
    /// The sector's thermoclines (`TrenchSectorVolume::thermoclines`), any order.
    pub thermoclines: &'a [Thermocline],
    /// SOFAR channels, if any.
    pub sofar: &'a [SofarChannel],
    /// The sound speed in force this tick (read every tick, ADR 0004).
    pub timing: WaveTiming,
}

impl std::fmt::Debug for AcousticEnv<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcousticEnv")
            .field("thermoclines", &self.thermoclines)
            .field("sofar", &self.sofar)
            .field("timing", &self.timing)
            .finish_non_exhaustive()
    }
}

/// Something that hears: a creature (P3-03) or the sub's hydrophone (P3-10).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listener {
    /// Where it listens, metres (`z` depth, positive down).
    pub pos: TrenchPos,
    /// Quietest level it hears at all, dB.
    pub threshold_db: f32,
    /// How far above the noise a sound must be to stand out, dB.
    pub snr_min_db: f32,
    /// Noise at the listener per band, dB: ambient, plus self-noise for the
    /// sub (combine with [`PerBand::power_add`]).
    pub noise_db: PerBand,
}

impl Listener {
    /// A listener at `pos` with the masking constants of `spec` (its
    /// ambient as the noise).
    pub fn new(pos: TrenchPos, spec: &HearingSpec) -> Self {
        Self {
            pos,
            threshold_db: spec.threshold_db,
            snr_min_db: spec.snr_min_db,
            noise_db: spec.ambient_db,
        }
    }

    /// The level a sound in `band` must exceed to be heard, dB:
    /// `max(threshold, noise + snr_min)`.
    pub fn required_db(&self, band: Band) -> f32 {
        self.threshold_db
            .max(self.noise_db.get(band) + self.snr_min_db)
    }
}

/// Transmission loss from a source to a listener, by cause. All terms are
/// losses in dB (>= 0, except `spreading_db` inside 1 m, which is 0).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TransmissionLoss {
    /// Straight-line (3D) distance, metres.
    pub distance_m: f32,
    /// Geometric spreading (spherical, or cylindrical in a SOFAR channel).
    pub spreading_db: f32,
    /// Whether both ends were in the same SOFAR channel.
    pub cylindrical: bool,
    /// Band absorption, `α · r`.
    pub absorption_db: f32,
    /// Thermocline crossings.
    pub thermocline_db: f32,
    /// How many thermocline planes lie between the two depths.
    pub thermocline_crossings: u32,
    /// Rock on the straight path (capped). 0 when the march was skipped.
    pub occlusion_db: f32,
    /// Off-axis loss of a directional emission.
    pub cone_db: f32,
}

impl TransmissionLoss {
    /// Total loss, dB (the terms summed in declaration order).
    pub fn total_db(&self) -> f32 {
        self.spreading_db
            + self.absorption_db
            + self.thermocline_db
            + self.occlusion_db
            + self.cone_db
    }
}

/// Whether the occlusion march finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcclusionStatus {
    /// Marched to the end (or the cap): the level is exact.
    Marched,
    /// Inaudible before the march finished: either already without
    /// occlusion (no march), or the rock met so far already pushed it below
    /// the required level (march stopped). `occlusion_db` is reported as 0,
    /// so the level is the **unoccluded upper bound**; `audible` is false.
    Skipped,
}

/// What one listener receives of one emission.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reception {
    /// Received level, dB (`SL − TL`).
    pub received_level_db: f32,
    /// The loss and its breakdown.
    pub loss: TransmissionLoss,
    /// When the sound reaches the listener, simulation seconds
    /// (`t_emit + r / c`).
    pub arrival_time_s: f64,
    /// The listener's noise in the emission's band, dB.
    pub noise_db: f32,
    /// `received_level_db − noise_db`.
    pub snr_db: f32,
    /// The level it had to exceed ([`Listener::required_db`]).
    pub required_db: f32,
    /// Heard: `received_level_db > required_db` (never when `Skipped`).
    pub audible: bool,
    /// Whether occlusion was marched.
    pub occlusion: OcclusionStatus,
}

impl Reception {
    /// How far above (positive) or below the required level, dB.
    pub fn margin_db(&self) -> f32 {
        self.received_level_db - self.required_db
    }
}

/// The ledger with the tunables in force (build one per tick from
/// `Res<Tuned<LedgerTuning>>`; it holds nothing else).
#[derive(Debug, Clone, Copy)]
pub struct Ledger<'t> {
    /// The constants.
    pub tuning: &'t LedgerTuning,
}

impl<'t> Ledger<'t> {
    /// A ledger over `tuning`.
    pub fn new(tuning: &'t LedgerTuning) -> Self {
        Self { tuning }
    }

    /// The full transmission loss from `emission` to `listener_pos`,
    /// occlusion always marched.
    pub fn transmission(
        &self,
        emission: &Emission,
        listener_pos: TrenchPos,
        env: &AcousticEnv,
    ) -> TransmissionLoss {
        let mut loss = self.unoccluded(emission, listener_pos, env);
        loss.occlusion_db = self.occlusion_db(emission.pos, listener_pos, env.field);
        loss
    }

    /// What `listener` hears of `emission`. Allocation-free. Does not march
    /// (or stops marching) once the sound is certainly inaudible
    /// ([`OcclusionStatus::Skipped`]).
    pub fn hear(&self, emission: &Emission, listener: &Listener, env: &AcousticEnv) -> Reception {
        self.hear_cached(emission, listener, env, &mut None)
    }

    /// [`hear`](Self::hear) every emission with every listener, into `out`
    /// (cleared first; reuse it across ticks so this does not allocate after
    /// the first call). Layout: **listener-major**, the reception of
    /// `emissions[e]` by `listeners[l]` is `out[l * emissions.len() + e]`.
    /// Consecutive emissions at the same position share one march, so pass
    /// the emissions grouped by source. Bit-identical to calling `hear`.
    pub fn hear_all(
        &self,
        emissions: &[Emission],
        listeners: &[Listener],
        env: &AcousticEnv,
        out: &mut Vec<Reception>,
    ) {
        out.clear();
        out.reserve(emissions.len() * listeners.len());
        for listener in listeners {
            // The march of the last emitter position, for the next emission there.
            let mut cache: Option<(TrenchPos, Option<March>)> = None;
            for e in emissions {
                let mut march = match cache {
                    Some((pos, m)) if pos == e.pos => m,
                    _ => None,
                };
                out.push(self.hear_cached(e, listener, env, &mut march));
                cache = Some((e.pos, march));
            }
        }
    }

    /// `hear`, continuing `march` (the occlusion march of this emitter /
    /// listener pair so far, shared by emissions from one position).
    ///
    /// The outcome does not depend on how far `march` had already got: a
    /// march only ever adds the same terms in the same order, `Marched` needs
    /// it finished below the margin, and `Skipped` reports no occlusion.
    fn hear_cached(
        &self,
        emission: &Emission,
        listener: &Listener,
        env: &AcousticEnv,
        march: &mut Option<March>,
    ) -> Reception {
        let mut loss = self.unoccluded(emission, listener.pos, env);
        let noise_db = listener.noise_db.get(emission.band);
        let required_db = listener.required_db(emission.band);
        // How much occlusion the sound can take and still be heard.
        let margin = emission.source_level_db - loss.total_db() - required_db;
        let status = if margin > 0.0 {
            let m = march.get_or_insert_with(March::default);
            self.advance(emission.pos, listener.pos, env.field, m, margin);
            if m.done && m.db < margin {
                loss.occlusion_db = m.db;
                OcclusionStatus::Marched
            } else {
                OcclusionStatus::Skipped
            }
        } else {
            OcclusionStatus::Skipped
        };
        let received_level_db = emission.source_level_db - loss.total_db();
        Reception {
            received_level_db,
            loss,
            arrival_time_s: emission.t + f64::from(env.timing.travel_time(loss.distance_m)),
            noise_db,
            snr_db: received_level_db - noise_db,
            required_db,
            audible: status == OcclusionStatus::Marched && received_level_db > required_db,
            occlusion: status,
        }
    }

    /// Every term but occlusion.
    fn unoccluded(
        &self,
        emission: &Emission,
        listener_pos: TrenchPos,
        env: &AcousticEnv,
    ) -> TransmissionLoss {
        let (a, b) = (emission.pos, listener_pos);
        let r = distance(a, b);
        let cylindrical = env.sofar.iter().any(|c| c.contains(a.z) && c.contains(b.z));
        let spread_k = if cylindrical { 10.0 } else { 20.0 };
        let mut thermocline_db = 0.0;
        let mut thermocline_crossings = 0;
        for layer in env.thermoclines.iter().filter(|t| t.separates(a.z, b.z)) {
            thermocline_db += layer.transmission_loss_db();
            thermocline_crossings += 1;
        }
        TransmissionLoss {
            distance_m: r,
            spreading_db: spread_k * r.max(1.0).log10(),
            cylindrical,
            absorption_db: self.tuning.absorption_db_per_m.get(emission.band) * r,
            thermocline_db,
            thermocline_crossings,
            occlusion_db: 0.0,
            cone_db: emission
                .directivity
                .map_or(0.0, |cone| self.cone_loss_db(&cone, b.xy() - a.xy())),
        }
    }

    /// How far a sound of `source_level_db` in `band` can still be at or
    /// above `floor_db`, metres, at most `cap_m`: the largest `r` with
    /// `SL − spreading(r) − α(band)·r ≥ floor_db` (spherical spreading, or
    /// cylindrical with `cylindrical`), found by bisection to about 1 cm.
    ///
    /// An **upper bound** on the distance at which any listener whose
    /// required level is at least `floor_db` can hear it (thermoclines,
    /// occlusion and the cone only lower the level further). The game's
    /// sounds-in-flight store (P3-10) keeps a sound only while its front is
    /// within this reach. 0 when the sound is below the floor even at the
    /// source; `cap_m` for a NaN level.
    pub fn reach_m(
        &self,
        source_level_db: f32,
        band: Band,
        floor_db: f32,
        cylindrical: bool,
        cap_m: f32,
    ) -> f32 {
        let cap = cap_m.max(0.0);
        if source_level_db.is_nan() || floor_db.is_nan() {
            return cap;
        }
        let alpha = self.tuning.absorption_db_per_m.get(band);
        let k = if cylindrical { 10.0 } else { 20.0 };
        let budget = source_level_db - floor_db;
        let loss = |r: f32| k * r.max(1.0).log10() + alpha * r;
        if budget < 0.0 {
            return 0.0;
        }
        if loss(cap) <= budget {
            return cap;
        }
        // loss(lo) <= budget < loss(hi); loss is increasing in r.
        let (mut lo, mut hi) = (0.0f32, cap);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if loss(mid) <= budget {
                lo = mid;
            } else {
                hi = mid;
            }
            if hi - lo < 0.01 {
                break;
            }
        }
        lo
    }

    /// Off-axis loss of `cone` toward horizontal direction `dir`, dB.
    pub fn cone_loss_db(&self, cone: &Cone, dir: glam::Vec2) -> f32 {
        let beyond = cone.off_axis(dir) - cone.half_angle;
        if beyond <= 0.0 {
            return 0.0;
        }
        let full = self.tuning.cone_off_axis_db;
        let rolloff = self.tuning.cone_rolloff_deg.to_radians();
        if beyond >= rolloff {
            full
        } else {
            full * (beyond / rolloff)
        }
    }

    /// Occlusion between `a` and `b`, dB: `k` × metres of rock on the
    /// straight path, sampled at segment midpoints, capped (the march stops
    /// at the cap).
    pub fn occlusion_db(&self, a: TrenchPos, b: TrenchPos, field: &dyn OcclusionField) -> f32 {
        let mut m = March::default();
        self.advance(a, b, field, &mut m, f32::INFINITY);
        m.db
    }

    /// Continue `m` from `a` to `b` until it is done (every sample taken, or
    /// the cap reached) or its charge reaches `give_up_db`.
    fn advance(
        &self,
        a: TrenchPos,
        b: TrenchPos,
        field: &dyn OcclusionField,
        m: &mut March,
        give_up_db: f32,
    ) {
        let t = self.tuning;
        let k = t.occlusion_db_per_m;
        let cap = t.occlusion_max_db;
        let r = distance(a, b);
        if k <= 0.0 || cap <= 0.0 || r <= 0.0 {
            m.done = true;
            return;
        }
        let n = (r / t.occlusion_step_m.max(MIN_OCCLUSION_STEP_M))
            .ceil()
            .max(1.0) as u32;
        let seg = r / n as f32;
        let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
        while !m.done && m.db < give_up_db {
            let s = (m.next as f32 + 0.5) / n as f32;
            let p = TrenchPos::new(a.x + dx * s, a.y + dy * s, a.z + dz * s);
            m.db += k * field.solid_fraction(p).clamp(0.0, 1.0) * seg;
            m.next += 1;
            if m.db >= cap {
                m.db = cap;
                m.done = true;
            } else if m.next >= n {
                m.done = true;
            }
        }
    }
}

/// An occlusion march in progress: samples taken, charge so far.
#[derive(Debug, Clone, Copy, Default)]
struct March {
    next: u32,
    db: f32,
    done: bool,
}

/// Straight-line distance, metres.
fn distance(a: TrenchPos, b: TrenchPos) -> f32 {
    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[cfg(test)]
mod tests;

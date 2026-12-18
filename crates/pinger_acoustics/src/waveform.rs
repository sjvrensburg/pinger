//! Ping waveforms: band-limited Ricker sources and the per-substep emitter
//! samples the solver (and later the GPU) consumes.
//!
//! # What a ping is
//!
//! A ping is one [`PingSchedule`]: a [`PingKind`], a firing position and
//! heading, and the substep it starts on. The CPU evaluates the waveform and
//! hands out one [`GpuEmitter`] per element per substep
//! ([`PingSchedule::emitters_at`]); neither the CPU solver nor the GPU kernel
//! ever evaluates a waveform itself (plan P1-01).
//!
//! # Ricker wavelets
//!
//! Every element radiates a Ricker wavelet (the negative second derivative of
//! a Gaussian), [`ricker`]: `(1 - 2a) exp(-a)` with `a = (pi f (t - delay))^2`.
//! Its amplitude spectrum `(f/f_p)^2 exp(-(f/f_p)^2)` peaks at `f_p` and has no
//! DC, so it suits the wave solver, which needs zero-mean sources (a source
//! with a non-zero sum leaves a permanent pressure offset, see
//! [`crate::fdtd::WaveGrid::is_quiet`]).
//!
//! * **Frequency.** Kinds are tuned by **wavelength in cells**, which is
//!   independent of the sound speed. The peak frequency in cycles per substep
//!   is `f_p = C / wavelength`, where `C` is the Courant number read from
//!   [`WaveTiming`] at evaluation time (ADR 0004: nothing derived from the
//!   timing is cached). Wavelengths below [`MIN_WAVELENGTH_CELLS`] are
//!   rejected because the grid disperses them (slows them down).
//! * **Support.** A wavelet lasts `±RICKER_HALF_WIDTH_SIGMAS` (4.5) standard
//!   deviations `sigma = 1 / (sqrt(2) pi f_p)` of its Gaussian around its
//!   centre. The plan said ±3 sigma, but there the wavelet is still −8.9 % of
//!   its peak, so the cut is a click whose short-wavelength content trails the
//!   wavefront as dispersive ripple; at 4.5 sigma the cut is about 0.1 %.
//! * **Exact zero sum.** Truncation and sampling at integer substeps leave a
//!   small residual sum (and first moment). [`RickerPulse`] removes both by
//!   subtracting a smooth correction `(a + b (t - centre)) g(t)`, where `g` is
//!   the wavelet's Gaussian envelope, so the samples sum to zero up to `f64`
//!   rounding and leave no DC offset behind in the solver (in the lossless
//!   scheme a source's sum sets the final drift of the mean pressure and its
//!   first moment sets the final offset). The correction is about 1e-3 of the
//!   peak, so the wavelet keeps its shape and spectrum.
//! * **Platform-independent bits.** `exp` and `cos` are evaluated by series
//!   that use only `+ - * /` in `f64` (correctly rounded in IEEE 754), not
//!   by the platform's libm, so a schedule has the same bits on every machine
//!   (replays, determinism checksums).
//!
//! # Kinds
//!
//! [`PingKind`] is `pinger_core::PingKind`, re-exported (it moved there in
//! P2-07 so the vessel noise model shares it). `pinger_agent_protocol` has a
//! `PingKind` with the same variants for commands; this crate must not depend
//! on the protocol crate, so the game crate maps one onto the other.
//!
//! * **Tick** is a single omnidirectional source.
//!
//! The GDD's third ping, the long-range omni Pulse, was dropped by Q258. Its
//! wavelet lives on as [`PingSpec::SURVEY`]: the sector generator's
//! readability check and the phosphor acceptance tests fire it as an omni
//! ping through [`PingTuning::with_omni`]. The sub cannot.
//! * **Sweep** is an *end-fire array* of [`PingTuning::sweep_elements`] point
//!   sources spaced [`PingTuning::sweep_spacing_wavelengths`] (λ/4) along the
//!   heading, centred on the firing position. The rearmost element fires first
//!   and each next one is delayed by `beta * spacing / C` substeps, so the
//!   wavelets add up in phase going forward and cancel going backward.
//!   Element amplitudes are `amplitude / K`, so straight ahead the Sweep is
//!   about as loud as an omni source of the same `amplitude`.
//!
//! ## What `sweep_half_angle_deg` controls
//!
//! A plain end-fire array (`beta = 1`) of 4 elements at λ/4 has a −6 dB
//! half-angle near 68° at its peak frequency and is wider for the broadband
//! Ricker. The delay factor `beta >= 1` (a Hansen–Woodyard-style over-delay)
//! narrows the beam. [`sweep_delay_factor`] picks the `beta` for which the
//! array factor *at the peak frequency* is −6 dB at `sweep_half_angle_deg`,
//! clamped to `1 ..= 1 + 1 / (2 K s)` (the Hansen–Woodyard limit; `s` is the
//! spacing in wavelengths). So the tunable is the narrowband design angle; the
//! envelope the solver produces is about 10° wider, because the Ricker's low
//! frequencies radiate more widely.
//!
//! Measured on the 9-point solver at the default Courant number 0.8 (P1-17;
//! open water, envelope on a ring at r = 100 cells, λ = 8;
//! `report_ping_measurements` test). The beam is the same on every heading
//! (the 5-point solver narrowed it by ~10° on diagonals). At Courant 0.5
//! (P1-15) every beam measured ~5° wider (35° / K 8: 45.5° / 45.1°), because
//! the grid disperses the wavelet more there:
//!
//! | design angle | K | beta  | half-angle, axis heading | diagonal heading | front/back energy |
//! |--------------|---|-------|--------------------------|------------------|-------------------|
//! | 45° | 6 | 1.128 | 51.2° | 51.5° | 14.1 / 14.5 dB |
//! | 45° | 8 | 1.011 | 49.5° | 49.6° | 17.4 / 16.7 dB |
//! | 40° | 8 | 1.076 | 45.1° | 44.4° | 16.7 / 16.0 dB |
//! | 35° | 4 | 1.500 | 51.4° | 50.3° | 6.5 / 6.3 dB  |
//! | 35° | 6 | 1.295 | 42.7° | 42.9° | 10.9 / 11.2 dB |
//! | 35° | 8 | 1.147 | 40.5° | 40.2° | 15.3 / 14.7 dB |
//!
//! The plan's K = 4 keeps little front/back margin (beta is at its
//! Hansen–Woodyard limit). The defaults are **8 elements at a 35° design
//! angle**, which measure 40° on every heading at Courant 0.8 (45° at 0.5; a
//! 40° design angle gives 45° at 0.8) (tunable, `2 ..= 8` elements).
//!
//! # Ranges
//!
//! How far a ping reveals the world is set by its `amplitude` against
//! [`PingTuning::range_threshold`], the envelope level counted as visible, and by
//! water absorption ([`pinger_core::MaterialPalette`]). The defaults put the
//! open-water reach along a grid axis at 30 / 99 / 131 m for Tick / Sweep /
//! the survey wavelet, and along a diagonal at 30 / 92 / 130 m. (The plan
//! aimed at ~60 / 150 / 250 m, and the M1 playtest, P1-11, cut the then Pulse
//! to ~205 m at Courant
//! 0.5. P1-17: the project lead chose the shorter, dimmer look of the same
//! numbers run at 90 m/s and Courant 0.8, where a ping radiates (0.5 / 0.8)^2
//! of the field and water absorbs 5/8 as much per metre. Don't let realism get
//! in the way of a good game; the Courant invariance below keeps that look if
//! the Courant number changes.) The omni envelope at r = 100 is 0.997
//! (λ 6), 1.013 (λ 8), 0.986 (λ 12) times as bright on the diagonals as on the
//! axes (9-point Laplacian; 1.005 / 1.005 / 1.002 at Courant 0.5, P1-15; the
//! 5-point stencil gave 1.64 / 1.46 / 1.12, and ranges of 93 / 192 / 298 m
//! along a diagonal).
//!
//! **Courant invariance (P1-17).** Absorption and the sponge are rescaled per
//! substep ([`crate::timing::damping_per_substep`]) and every emitter sample by
//! [`source_scale`], so the field a ping radiates does not depend on the
//! Courant number: 20 m out, the envelope at Courant 0.5 is within 11 % (Tick),
//! 2 % (Sweep) and 1 % (survey) of the one at 0.8. Grid dispersion is larger at
//! 0.5 and still spreads the short wavelets as they travel, so the reach there
//! is 24 / 81 / 118 m (20 / 18 / 10 % short of the default's).

use glam::Vec2;
use pinger_core::units::CELL_SIZE_M;
use serde::{Deserialize, Serialize};

use crate::gpu::GpuEmitter;
use crate::timing::{REFERENCE_COURANT, WaveTiming};

/// Factor on every emitter sample that keeps the radiated field independent of
/// the Courant number (P1-17). A soft source adds its sample once per substep,
/// and the field it radiates scales with `1 / courant^2` (measured: Courant 0.8
/// gave 0.39 = (0.5 / 0.8)^2 of the field at 0.5), so the amplitudes (tuned at
/// [`REFERENCE_COURANT`]) are multiplied by `(C / C_ref)^2`. Evaluated
/// in `f64`; a constant per ping, so the zero sum of each wavelet is kept.
pub fn source_scale(timing: &WaveTiming) -> f64 {
    let r = f64::from(timing.courant) / f64::from(REFERENCE_COURANT);
    r * r
}

#[cfg(test)]
mod tests;

/// Shortest wavelength, in cells, a ping may use: shorter waves disperse on
/// the grid (plan P1-03, measured in P1-02: at 6 cells a pulse already
/// arrives ~7 % late).
pub const MIN_WAVELENGTH_CELLS: f32 = 6.0;

/// Half-length of a wavelet's support, in standard deviations of its Gaussian
/// (see the [module docs](self)).
pub const RICKER_HALF_WIDTH_SIGMAS: f64 = 4.5;

/// Most elements a Sweep array may have (keeps the emitter upload small).
pub const MAX_SWEEP_ELEMENTS: u32 = 8;

/// The engine-side ping kind lives in `pinger_core` (P2-07) so the vessel
/// noise model can name it too; re-exported here under its old path.
pub use pinger_core::PingKind;

/// Tunables of one ping kind.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PingSpec {
    /// Peak wavelength in cells (at least [`MIN_WAVELENGTH_CELLS`]).
    pub wavelength_cells: f32,
    /// Peak pressure the source adds at its centre per substep (solver units).
    /// For a Sweep this is the whole array; each element gets `amplitude / K`.
    pub amplitude: f32,
    /// Radius of each element's cone footprint in metres (see
    /// [`GpuEmitter::radius`]); at most half a wavelength.
    pub source_radius_m: f32,
    /// Game-side source level in dB (project reference, `docs/architecture.md`)
    /// for the analytic hearing ledger (P3-01). Not used by the wave solver;
    /// placeholder values until P3-01 calibrates them.
    pub source_level_db: f32,
}

impl PingSpec {
    /// Peak frequency in cycles per substep for the Courant number in `timing`.
    pub fn f_peak(&self, timing: &WaveTiming) -> f32 {
        timing.courant / self.wavelength_cells
    }

    fn validate(&self, name: &str) -> Result<(), String> {
        let finite = [
            self.wavelength_cells,
            self.amplitude,
            self.source_radius_m,
            self.source_level_db,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite {
            return Err(format!("{name}: non-finite value in {self:?}"));
        }
        if self.wavelength_cells < MIN_WAVELENGTH_CELLS {
            return Err(format!(
                "{name}: wavelength_cells {} below the minimum {MIN_WAVELENGTH_CELLS} (grid dispersion)",
                self.wavelength_cells
            ));
        }
        if self.amplitude <= 0.0 {
            return Err(format!("{name}: amplitude {} must be > 0", self.amplitude));
        }
        let max_radius = 0.5 * self.wavelength_cells * CELL_SIZE_M;
        if !(self.source_radius_m > 0.0 && self.source_radius_m <= max_radius) {
            return Err(format!(
                "{name}: source_radius_m {} must be in (0, {max_radius}] (half a wavelength)",
                self.source_radius_m
            ));
        }
        Ok(())
    }
}

impl PingSpec {
    /// The long-range omni wavelet (~130 m in open water at Courant 0.8): the
    /// GDD's Pulse, which the sub lost with Q258. Kept for the generator's
    /// readability check (so generated sectors did not change) and the
    /// phosphor acceptance tests; see [`PingTuning::with_omni`].
    pub const SURVEY: PingSpec = PingSpec {
        wavelength_cells: 12.0,
        amplitude: 0.75,
        source_radius_m: 1.5,
        source_level_db: 100.0,
    };
}

/// Ping tunables (`assets/tuning/pings.ron`). Ranges are in cells / metres and
/// loudness in dB, never in seconds or substeps (ADR 0004).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PingTuning {
    /// Short-range omni ping.
    pub tick: PingSpec,
    /// Forward cone.
    pub sweep: PingSpec,
    /// Number of point sources in the Sweep's end-fire array (`2 ..= 8`).
    pub sweep_elements: u32,
    /// Element spacing along the heading, in wavelengths (plan: 0.25).
    pub sweep_spacing_wavelengths: f32,
    /// Target −6 dB half-angle of the Sweep at its peak frequency, in degrees.
    /// Sets the array's delay factor ([`sweep_delay_factor`]); the broadband
    /// beam comes out about 5° wider at Courant 0.8 (10° at 0.5; module docs).
    pub sweep_half_angle_deg: f32,
    /// Envelope level (solver pressure units) counted as visible when
    /// measuring how far a ping reaches; the amplitudes are tuned against it.
    pub range_threshold: f32,
}

impl Default for PingTuning {
    fn default() -> Self {
        // Amplitudes per substep at Courant 0.8 = REFERENCE_COURANT (P1-17).
        // In open water (default palette, 9-point solver) the envelope stays
        // above `range_threshold` to ~30 / 100 / 130 m (tests; about the same
        // along a diagonal). Source levels are placeholders until the ledger (P3-01).
        Self {
            tick: PingSpec {
                wavelength_cells: 6.0,
                amplitude: 0.48,
                source_radius_m: 1.5,
                source_level_db: 70.0,
            },
            sweep: PingSpec {
                wavelength_cells: 8.0,
                amplitude: 0.98,
                source_radius_m: 1.5,
                source_level_db: 85.0,
            },
            sweep_elements: 8,
            sweep_spacing_wavelengths: 0.25,
            sweep_half_angle_deg: 35.0,
            range_threshold: 0.05,
        }
    }
}

impl PingTuning {
    /// The spec of `kind`.
    pub fn spec(&self, kind: PingKind) -> &PingSpec {
        match kind {
            PingKind::Tick => &self.tick,
            PingKind::Sweep => &self.sweep,
        }
    }

    /// This tuning with `spec` as its omni ping: a [`PingKind::Tick`] fired
    /// with it radiates `spec`. For checks that need an omni wavelet the sub
    /// does not have ([`PingSpec::SURVEY`]).
    pub fn with_omni(&self, spec: PingSpec) -> Self {
        Self {
            tick: spec,
            ..self.clone()
        }
    }

    /// Reject values the solver or the array design cannot use.
    pub fn validate(&self) -> Result<(), String> {
        self.tick.validate("tick")?;
        self.sweep.validate("sweep")?;
        if !(2..=MAX_SWEEP_ELEMENTS).contains(&self.sweep_elements) {
            return Err(format!(
                "sweep_elements {} outside 2..={MAX_SWEEP_ELEMENTS}",
                self.sweep_elements
            ));
        }
        if !(self.sweep_spacing_wavelengths > 0.0 && self.sweep_spacing_wavelengths <= 0.5) {
            return Err(format!(
                "sweep_spacing_wavelengths {} outside (0, 0.5]",
                self.sweep_spacing_wavelengths
            ));
        }
        if !(self.sweep_half_angle_deg > 0.0 && self.sweep_half_angle_deg < 90.0) {
            return Err(format!(
                "sweep_half_angle_deg {} outside (0, 90)",
                self.sweep_half_angle_deg
            ));
        }
        if !(self.range_threshold > 0.0 && self.range_threshold.is_finite()) {
            return Err(format!(
                "range_threshold {} must be > 0",
                self.range_threshold
            ));
        }
        Ok(())
    }
}

/// Ricker wavelet sample at substep `t_steps`: peak frequency
/// `f_peak_cycles_per_step`, centred on substep `delay`, peak value 1.
///
/// Evaluated in `f64` with a libm-free `exp`, so the bits are the same on
/// every platform. Not truncated and not zero-sum corrected: use
/// [`RickerPulse`] for source samples.
pub fn ricker(t_steps: f32, f_peak_cycles_per_step: f32, delay: f32) -> f32 {
    ricker_f64(
        f64::from(t_steps),
        f64::from(f_peak_cycles_per_step),
        f64::from(delay),
    ) as f32
}

fn ricker_f64(t: f64, f_peak: f64, delay: f64) -> f64 {
    let a = std::f64::consts::PI * f_peak * (t - delay);
    let a = a * a;
    (1.0 - 2.0 * a) * exp_neg(a)
}

/// Standard deviation, in substeps, of the Gaussian behind a Ricker wavelet
/// with peak frequency `f_peak` (cycles per substep).
pub fn ricker_sigma(f_peak: f64) -> f64 {
    1.0 / (std::f64::consts::SQRT_2 * std::f64::consts::PI * f_peak)
}

/// One truncated, exactly zero-sum Ricker wavelet sampled at integer substeps.
///
/// Built per evaluation (cheap: one pass over the support), never stored
/// across frames, because it depends on the Courant number (ADR 0004).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RickerPulse {
    f_peak: f64,
    centre: f64,
    first: i64,
    last: i64,
    /// Multiples of the Gaussian envelope `g` and of `(t - centre) g`
    /// subtracted to zero the sum and the first moment.
    correction: [f64; 2],
}

impl RickerPulse {
    /// A wavelet with peak frequency `f_peak` (cycles per substep, `> 0`) whose
    /// centre lies `extra_delay` (`>= 0`) substeps after the earliest
    /// possible one. Its support is every integer substep within
    /// `±RICKER_HALF_WIDTH_SIGMAS` sigma of the centre, starting at substep 0
    /// when `extra_delay` is 0.
    pub fn new(f_peak: f64, extra_delay: f64) -> Self {
        let half = RICKER_HALF_WIDTH_SIGMAS * ricker_sigma(f_peak);
        let centre = half + extra_delay.max(0.0);
        let first = (centre - half).ceil() as i64;
        let last = (centre + half).floor() as i64;
        let mut pulse = Self {
            f_peak,
            centre,
            first,
            last,
            correction: [0.0; 2],
        };
        // Least change spanned by g and (t - c) g that zeroes both moments:
        // [G0 G1; G1 G2] [a; b] = [R0; R1], Gk = sum (t-c)^k g, Rk = sum (t-c)^k raw.
        let (mut r0, mut r1, mut g0, mut g1, mut g2) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for t in first..=last {
            let (raw, g, u) = (pulse.raw(t), pulse.envelope(t), t as f64 - centre);
            r0 += raw;
            r1 += u * raw;
            g0 += g;
            g1 += u * g;
            g2 += u * u * g;
        }
        let det = g0 * g2 - g1 * g1;
        if det > 0.0 {
            pulse.correction = [(r0 * g2 - r1 * g1) / det, (g0 * r1 - g1 * r0) / det];
        }
        pulse
    }

    /// Centre of the wavelet, in substeps.
    pub fn centre(&self) -> f64 {
        self.centre
    }

    /// First and last substep with a sample (inclusive).
    pub fn support(&self) -> (i64, i64) {
        (self.first, self.last)
    }

    /// Sample at substep `t` (zero outside the support), peak about 1.
    pub fn sample(&self, t: i64) -> f64 {
        if t < self.first || t > self.last {
            return 0.0;
        }
        let u = t as f64 - self.centre;
        self.raw(t) - (self.correction[0] + self.correction[1] * u) * self.envelope(t)
    }

    fn raw(&self, t: i64) -> f64 {
        ricker_f64(t as f64, self.f_peak, self.centre)
    }

    fn envelope(&self, t: i64) -> f64 {
        let a = std::f64::consts::PI * self.f_peak * (t as f64 - self.centre);
        exp_neg(a * a)
    }
}

/// Delay factor `beta` of an end-fire array of `elements` sources spaced
/// `spacing_wavelengths` apart such that, at the peak frequency, the array
/// factor is −6 dB (half amplitude) at `half_angle_deg` off the heading.
///
/// `beta = 1` is the plain end-fire delay (`spacing / C`). The result is clamped
/// to `1 ..= 1 + 1 / (2 K s)` (Hansen–Woodyard): a wider target than the plain
/// array gives 1, a narrower one than the limit gives the limit. Deterministic
/// (bisection with series `cos`).
pub fn sweep_delay_factor(elements: u32, spacing_wavelengths: f32, half_angle_deg: f32) -> f32 {
    let k = elements.max(1);
    let s = f64::from(spacing_wavelengths);
    let cos_target = cos_det(f64::from(half_angle_deg).to_radians());
    let hi = 1.0 + 1.0 / (2.0 * f64::from(k) * s);
    // Relative array factor at the target angle minus one half; decreasing in beta.
    let g = |beta: f64| {
        let at = |cos_theta: f64| array_factor(k, std::f64::consts::TAU * s * (cos_theta - beta));
        at(cos_target) / at(1.0) - 0.5
    };
    if g(1.0) <= 0.0 {
        return 1.0;
    }
    if g(hi) >= 0.0 {
        return hi as f32;
    }
    let (mut lo, mut up) = (1.0f64, hi);
    for _ in 0..60 {
        let mid = 0.5 * (lo + up);
        if g(mid) > 0.0 {
            lo = mid;
        } else {
            up = mid;
        }
    }
    (0.5 * (lo + up)) as f32
}

/// `|sum_{m<K} exp(i m psi)|` via `K + 2 sum (K - m) cos(m psi)` and the
/// Chebyshev recurrence for `cos(m psi)`.
fn array_factor(k: u32, psi: f64) -> f64 {
    let c1 = cos_det(psi);
    let (mut prev, mut cur) = (1.0f64, c1);
    let mut sq = f64::from(k);
    for m in 1..k {
        sq += 2.0 * f64::from(k - m) * cur;
        let next = 2.0 * c1 * cur - prev;
        prev = cur;
        cur = next;
    }
    sq.max(0.0).sqrt()
}

/// A scheduled ping: evaluates its emitter samples substep by substep.
///
/// Holds the tunables in force when it fired (so a hot reload mid-ping cannot
/// break the zero sum), but nothing derived from [`WaveTiming`]: every query
/// takes the timing and recomputes (ADR 0004). The number of emitters is the
/// same on every substep of the ping, so a `[substep][emitter]` upload is
/// rectangular; elements outside their own support get amplitude 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PingSchedule {
    kind: PingKind,
    spec: PingSpec,
    origin: Vec2,
    heading: Vec2,
    start_substep: u64,
    elements: u32,
    spacing_wavelengths: f32,
    delay_factor: f32,
}

impl PingSchedule {
    /// A `kind` ping fired at `origin` (world metres) towards `heading` (any
    /// non-zero vector; zero means north, `+y`; only the Sweep uses it),
    /// starting on absolute substep `start_substep`.
    pub fn new(
        tuning: &PingTuning,
        kind: PingKind,
        origin: Vec2,
        heading: Vec2,
        start_substep: u64,
    ) -> Self {
        let (elements, spacing, beta) = match kind {
            PingKind::Sweep => (
                tuning.sweep_elements.clamp(1, MAX_SWEEP_ELEMENTS),
                tuning.sweep_spacing_wavelengths,
                sweep_delay_factor(
                    tuning.sweep_elements,
                    tuning.sweep_spacing_wavelengths,
                    tuning.sweep_half_angle_deg,
                ),
            ),
            PingKind::Tick => (1, 0.0, 1.0),
        };
        Self {
            kind,
            spec: *tuning.spec(kind),
            origin,
            heading: heading.try_normalize().unwrap_or(Vec2::Y),
            start_substep,
            elements,
            spacing_wavelengths: spacing,
            delay_factor: beta,
        }
    }

    /// Kind of this ping.
    pub fn kind(&self) -> PingKind {
        self.kind
    }

    /// Tunables the ping was fired with.
    pub fn spec(&self) -> &PingSpec {
        &self.spec
    }

    /// Absolute substep of the first sample.
    pub fn start_substep(&self) -> u64 {
        self.start_substep
    }

    /// Firing position, world metres.
    pub fn origin(&self) -> Vec2 {
        self.origin
    }

    /// Unit heading.
    pub fn heading(&self) -> Vec2 {
        self.heading
    }

    /// Emitters per substep (1, or the Sweep's element count).
    pub fn emitter_count(&self) -> usize {
        self.elements as usize
    }

    /// The Sweep's delay factor `beta` ([`sweep_delay_factor`]); 1 otherwise.
    pub fn delay_factor(&self) -> f32 {
        self.delay_factor
    }

    /// Element spacing in metres (0 for single-source kinds).
    pub fn spacing_m(&self) -> f32 {
        self.spacing_wavelengths * self.spec.wavelength_cells * CELL_SIZE_M
    }

    /// Absolute substep of the ping's emission centre: the centre of its first
    /// (for a Sweep, rearmost) wavelet. The phosphor measures how far the
    /// ping's front has travelled from here (P1-16). Depends on the Courant
    /// number, so call it every frame (ADR 0004).
    pub fn centre_substep(&self, timing: &WaveTiming) -> f64 {
        let first = self.pulses(timing).next().map_or(0.0, |p| p.centre());
        self.start_substep as f64 + first
    }

    /// Absolute substep after the last sample (exclusive end).
    pub fn end_substep(&self, timing: &WaveTiming) -> u64 {
        let last = self
            .pulses(timing)
            .map(|p| p.support().1)
            .max()
            .unwrap_or(0);
        self.start_substep + last.max(0) as u64 + 1
    }

    /// Whether every sample lies before `substep`.
    pub fn is_finished(&self, substep: u64, timing: &WaveTiming) -> bool {
        substep >= self.end_substep(timing)
    }

    /// Emitter samples for absolute substep `substep`: [`Self::emitter_count`]
    /// emitters inside the ping's span, none outside it.
    pub fn emitters_at(&self, substep: u64, timing: &WaveTiming) -> Vec<GpuEmitter> {
        if substep < self.start_substep || self.is_finished(substep, timing) {
            return Vec::new();
        }
        let t = (substep - self.start_substep) as i64;
        let elements: Vec<RickerPulse> = self.pulses(timing).collect();
        elements
            .iter()
            .enumerate()
            .map(|(k, pulse)| self.emitter(k as u32, pulse.sample(t) * source_scale(timing)))
            .collect()
    }

    /// Every `(substep, emitters)` sample of the ping, in order.
    pub fn samples(&self, timing: &WaveTiming) -> Vec<(u64, Vec<GpuEmitter>)> {
        let pulses: Vec<RickerPulse> = self.pulses(timing).collect();
        let end = self.end_substep(timing);
        (self.start_substep..end)
            .map(|s| {
                let t = (s - self.start_substep) as i64;
                let row = pulses
                    .iter()
                    .enumerate()
                    .map(|(k, p)| self.emitter(k as u32, p.sample(t) * source_scale(timing)))
                    .collect();
                (s, row)
            })
            .collect()
    }

    /// Element wavelets: element `k` (rearmost first) is delayed by
    /// `k * beta * spacing_cells / C` substeps.
    fn pulses(&self, timing: &WaveTiming) -> impl Iterator<Item = RickerPulse> + '_ {
        let courant = f64::from(timing.courant);
        let f_peak = courant / f64::from(self.spec.wavelength_cells);
        let spacing_cells = f64::from(self.spacing_m()) / f64::from(CELL_SIZE_M);
        let step = f64::from(self.delay_factor) * spacing_cells / courant;
        (0..self.elements).map(move |k| RickerPulse::new(f_peak, f64::from(k) * step))
    }

    fn emitter(&self, k: u32, sample: f64) -> GpuEmitter {
        let offset = (k as f32 - 0.5 * (self.elements as f32 - 1.0)) * self.spacing_m();
        GpuEmitter {
            pos: self.origin + self.heading * offset,
            amplitude: (sample * f64::from(self.spec.amplitude) / f64::from(self.elements)) as f32,
            radius: self.spec.source_radius_m,
        }
    }
}

/// `exp(-x)` for `x >= 0` using only `+ - * /` (platform-independent bits).
/// Range reduction by `ln 2`, then a Taylor series on `[0, ln 2)`.
fn exp_neg(x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 {
        return if x.is_nan() { f64::NAN } else { 1.0 };
    }
    if x > 745.0 {
        return 0.0;
    }
    let n = (x / std::f64::consts::LN_2).floor();
    let r = x - n * std::f64::consts::LN_2;
    // e^{-r}, |r| < ln 2: 20 terms reach f64 precision.
    let mut term = 1.0f64;
    let mut sum = 1.0f64;
    for k in 1..=20 {
        term *= -r / f64::from(k);
        sum += term;
    }
    for _ in 0..n as u32 {
        sum *= 0.5;
    }
    sum
}

/// `cos(x)` using only `+ - * /` and `round` (platform-independent bits):
/// reduce to `[-pi, pi]`, then a Taylor series.
fn cos_det(x: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let r = x - (x / tau).round() * tau;
    let r2 = r * r;
    let mut term = 1.0f64;
    let mut sum = 1.0f64;
    for k in 1..=20 {
        let k = f64::from(k);
        term *= -r2 / ((2.0 * k - 1.0) * (2.0 * k));
        sum += term;
    }
    sum
}

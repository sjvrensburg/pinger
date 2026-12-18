use super::*;
use crate::fdtd::{FdtdParams, WaveGrid};
use crate::fixtures::{self, TestCavern};
use pinger_core::{CellCoord, MaterialPalette};
use proptest::prelude::*;

fn timing() -> WaveTiming {
    WaveTiming::default()
}

/// Open-water reach per kind along an axis at the defaults, metres. The plan
/// (P1-03) aimed at ~60 / 150 / 250 m; since P1-17 the defaults are the
/// shorter, dimmer look the project lead chose at 90 m/s and Courant 0.8
/// (measured 30 / 99 / 131 m).
const TARGET_RANGE_M: [(Shot, f32); 3] = [
    (Shot::Tick, 30.0),
    (Shot::Sweep, 100.0),
    (Shot::Survey, 130.0),
];

/// What a test fires: the sub's two pings, or the long-range omni survey
/// wavelet ([`PingSpec::SURVEY`], the Pulse before Q258) as an omni ping.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shot {
    Tick,
    Sweep,
    Survey,
}

impl Shot {
    /// The kind to fire and the tuning to fire it with.
    fn of(self, tuning: &PingTuning) -> (PingKind, PingTuning) {
        match self {
            Shot::Tick => (PingKind::Tick, tuning.clone()),
            Shot::Sweep => (PingKind::Sweep, tuning.clone()),
            Shot::Survey => (PingKind::Tick, tuning.with_omni(PingSpec::SURVEY)),
        }
    }
}

// ---------------------------------------------------------------------------
// Solver harness
// ---------------------------------------------------------------------------

/// Run `ping` on `grid` for `steps` substeps from its start, calling `each`
/// after every step.
fn run_ping(grid: &mut WaveGrid, ping: &PingSchedule, steps: u64, each: impl FnMut(&WaveGrid)) {
    run_ping_at(&timing(), grid, ping, steps, each);
}

/// [`run_ping`] at the timing `t`.
fn run_ping_at(
    t: &WaveTiming,
    grid: &mut WaveGrid,
    ping: &PingSchedule,
    steps: u64,
    mut each: impl FnMut(&WaveGrid),
) {
    for s in ping.start_substep()..ping.start_substep() + steps {
        let em = ping.emitters_at(s, t);
        grid.step_par(t, &em);
        each(grid);
    }
}

/// Substeps a wavefront needs to travel `cells` at the timing `t`.
fn substeps_for(t: &WaveTiming, cells: f32) -> u64 {
    (cells / t.courant).ceil() as u64
}

fn open_water_grid(n: u32) -> WaveGrid {
    WaveGrid::with_world(
        n,
        CellCoord::new(0, 0),
        &MaterialPalette::default(),
        FdtdParams::default(),
        &fixtures::open_water(),
    )
}

/// Envelope of a `kind` ping in open water along a ray from the source, one
/// value per cell step: along `+x` (`diagonal == false`, 1 m per step) or
/// along `(1, 1)` (`sqrt 2` m per step). Returns (envelope, metres per step).
fn open_water_ray(kind: PingKind, tuning: &PingTuning, diagonal: bool) -> (Vec<f32>, f32) {
    open_water_ray_at(&timing(), kind, tuning, diagonal)
}

/// [`open_water_ray`] at the timing `t`.
fn open_water_ray_at(
    t: &WaveTiming,
    kind: PingKind,
    tuning: &PingTuning,
    diagonal: bool,
) -> (Vec<f32>, f32) {
    let n = 384u32;
    let src = if diagonal {
        CellCoord::new(40, 40)
    } else {
        CellCoord::new(40, 192)
    };
    let dir = if diagonal { Vec2::ONE } else { Vec2::X };
    let mut g = open_water_grid(n);
    let ping = PingSchedule::new(tuning, kind, src.center(), dir, 0);
    let last = n as i32 - 24 - src.0.x;
    let per_step = if diagonal {
        std::f32::consts::SQRT_2
    } else {
        1.0
    };
    // Long enough for the wavefront to reach the end of the ray.
    let steps = ping.end_substep(t) + substeps_for(t, last as f32 * per_step);
    run_ping_at(t, &mut g, &ping, steps, |_| {});
    let ray = (0..last)
        .map(|i| {
            let dy = if diagonal { i } else { 0 };
            g.envelope_at(CellCoord::new(src.0.x + i, src.0.y + dy))
        })
        .collect();
    (ray, per_step * CELL_SIZE_M)
}

/// Farthest distance along the ray whose envelope is at least `threshold`.
fn reach(ray: &[f32], metres_per_step: f32, threshold: f32) -> f32 {
    ray.iter()
        .rposition(|&e| e >= threshold)
        .map_or(0.0, |r| r as f32 * metres_per_step)
}

/// Sweep (or any `kind`) on a ring of radius `r` cells around the firing
/// point in open water: (envelope per degree 0..=180 off the heading,
/// energy straight ahead, energy straight behind).
fn ring_pattern(
    tuning: &PingTuning,
    kind: PingKind,
    heading: Vec2,
    r: f32,
) -> (Vec<f32>, f64, f64) {
    let centre = CellCoord::new(144, 144);
    let mut g = open_water_grid(288);
    let h = heading.normalize();
    let origin = centre.center();
    let ping = PingSchedule::new(tuning, kind, origin, h, 0);
    let at = |v: Vec2| CellCoord::from_world(origin + v * r * CELL_SIZE_M);
    let (front, back) = (at(h), at(-h));
    let (mut ef, mut eb) = (0.0f64, 0.0f64);
    let steps = ping.end_substep(&timing()) + substeps_for(&timing(), r + 30.0);
    run_ping(&mut g, &ping, steps, |g| {
        ef += f64::from(g.pressure(front)).powi(2);
        eb += f64::from(g.pressure(back)).powi(2);
    });
    let env = (0..=180)
        .map(|d| {
            let a = (d as f32).to_radians();
            let (s, c) = a.sin_cos();
            g.envelope_at(at(Vec2::new(h.x * c - h.y * s, h.x * s + h.y * c)))
        })
        .collect();
    (env, ef, eb)
}

/// First angle (degrees, linearly interpolated) where `env` drops below half
/// its value at 0 degrees (the −6 dB half-angle).
fn half_angle(env: &[f32]) -> f32 {
    let half = 0.5 * env[0];
    for d in 1..env.len() {
        if env[d] < half {
            let (a, b) = (env[d - 1], env[d]);
            return (d - 1) as f32 + (a - half) / (a - b);
        }
    }
    180.0
}

// ---------------------------------------------------------------------------
// Deterministic maths
// ---------------------------------------------------------------------------

#[test]
fn series_exp_and_cos_match_libm() {
    for i in 0..=4000 {
        let x = f64::from(i) * 0.01;
        let (a, b) = (exp_neg(x), (-x).exp());
        assert!((a - b).abs() <= 1e-14 * b, "exp(-{x}): {a} vs {b}");
    }
    assert_eq!(exp_neg(0.0), 1.0);
    assert_eq!(exp_neg(1000.0), 0.0);
    for i in -2000..=2000 {
        let x = f64::from(i) * 0.01;
        assert!((cos_det(x) - x.cos()).abs() < 1e-14, "cos({x})");
    }
}

// ---------------------------------------------------------------------------
// Ricker wavelet
// ---------------------------------------------------------------------------

#[test]
fn ricker_peaks_at_delay_and_is_symmetric() {
    let (fp, d) = (0.05f32, 30.0f32);
    assert_eq!(ricker(d, fp, d), 1.0);
    for k in 1..20 {
        let k = k as f32;
        assert_eq!(ricker(d - k, fp, d), ricker(d + k, fp, d));
        assert!(ricker(d + k, fp, d) < 1.0);
    }
}

/// Every kind's wavelet, at two Courant numbers and several fractional delays,
/// sums to zero within 1e-3 of its peak, as the `f32` samples the solver adds.
#[test]
fn ricker_pulses_sum_to_zero() {
    let tuning = PingTuning::default();
    for courant in [0.5f64, 0.3] {
        for kind in PingKind::ALL {
            let fp = courant / f64::from(tuning.spec(kind).wavelength_cells);
            for extra in [0.0, 0.25, 0.5, 3.7, 11.1] {
                let p = RickerPulse::new(fp, extra);
                let (a, b) = p.support();
                let samples: Vec<f32> = (a..=b).map(|t| p.sample(t) as f32).collect();
                let sum: f64 = samples.iter().map(|&v| f64::from(v)).sum();
                let peak = samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                assert!(
                    sum.abs() < 1e-3 * f64::from(peak),
                    "{kind:?} C={courant} extra={extra}: sum {sum}, peak {peak}"
                );
                // Corrected far below the requirement: only rounding remains.
                assert!(sum.abs() < 1e-5, "{kind:?}: {sum}");
                // The first moment about the centre is zero too (no DC left behind).
                let m1: f64 = (a..=b).map(|t| (t as f64 - p.centre()) * p.sample(t)).sum();
                assert!(m1.abs() < 1e-4, "{kind:?}: first moment {m1}");
            }
        }
    }
}

proptest! {
    /// Any band-legal frequency and delay gives a zero-sum, peak-normalised pulse.
    #[test]
    fn ricker_zero_sum_for_any_frequency(lambda in 6.0f64..40.0, courant in 0.2f64..0.7, extra in 0.0f64..50.0) {
        let p = RickerPulse::new(courant / lambda, extra);
        let (a, b) = p.support();
        prop_assert_eq!(a, extra.ceil() as i64);
        let sum: f64 = (a..=b).map(|t| p.sample(t)).sum();
        let peak = (a..=b).map(|t| p.sample(t).abs()).fold(0.0f64, f64::max);
        // Coarse sampling may miss the exact centre by up to half a substep.
        prop_assert!(peak > 0.9 && peak < 1.01, "peak {}", peak);
        prop_assert!(sum.abs() < 1e-9, "sum {}", sum);
        let m1: f64 = (a..=b).map(|t| (t as f64 - p.centre()) * p.sample(t)).sum();
        prop_assert!(m1.abs() < 1e-8, "first moment {}", m1);
    }
}

#[test]
fn ricker_support_is_half_width_sigmas_and_ends_quietly() {
    let fp = 0.5 / 8.0;
    let p = RickerPulse::new(fp, 0.0);
    let (a, b) = p.support();
    let half = RICKER_HALF_WIDTH_SIGMAS * ricker_sigma(fp);
    assert_eq!(a, 0);
    assert_eq!(b, (2.0 * half).floor() as i64);
    assert!((p.centre() - half).abs() < 1e-12);
    // The cut is about 0.1 % of the peak (a ±3 sigma cut would be 8.9 %).
    for t in [a, b] {
        assert!(p.sample(t).abs() < 2e-3, "{t}: {}", p.sample(t));
    }
    assert_eq!(p.sample(a - 1), 0.0);
    assert_eq!(p.sample(b + 1), 0.0);
}

/// The amplitude spectrum of each kind's samples peaks at `C / wavelength`
/// within 5 %.
#[test]
fn ricker_spectrum_peaks_at_requested_frequency() {
    let tuning = PingTuning::default();
    let t = timing();
    for kind in PingKind::ALL {
        let fp = f64::from(tuning.spec(kind).f_peak(&t));
        let p = RickerPulse::new(fp, 0.37);
        let (a, b) = p.support();
        // Direct DFT on a fine frequency grid (zero padding in effect).
        let mag = |f: f64| {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for n in a..=b {
                let w = std::f64::consts::TAU * f * n as f64;
                let s = f64::from(p.sample(n) as f32);
                re += s * w.cos();
                im -= s * w.sin();
            }
            re.hypot(im)
        };
        let (best, _) = (1..=5000)
            .map(|i| f64::from(i) * 0.5 / 5000.0)
            .map(|f| (f, mag(f)))
            .fold((0.0, 0.0), |m, x| if x.1 > m.1 { x } else { m });
        let err = (best - fp).abs() / fp;
        println!(
            "{kind:?}: spectrum peak {best:.5} vs {fp:.5} ({:.2} %)",
            err * 100.0
        );
        assert!(err < 0.05, "{kind:?}: peak {best} vs {fp}");
    }
}

// ---------------------------------------------------------------------------
// Tunables
// ---------------------------------------------------------------------------

#[test]
fn default_tuning_is_valid_and_follows_the_plan() {
    let t = PingTuning::default();
    t.validate().expect("defaults are valid");
    assert_eq!(t.tick.wavelength_cells, 6.0);
    assert_eq!(t.sweep.wavelength_cells, 8.0);
    assert_eq!(PingSpec::SURVEY.wavelength_cells, 12.0);
    PingSpec::SURVEY
        .validate("survey")
        .expect("the survey wavelet is valid");
    assert_eq!(t.with_omni(PingSpec::SURVEY).tick, PingSpec::SURVEY);
    assert_eq!(t.sweep_spacing_wavelengths, 0.25);
    // Design angle 35°: the broadband beam then measures ~40° at Courant 0.8
    // (~45° at 0.5; P1-15, P1-17, module docs).
    assert_eq!(t.sweep_half_angle_deg, 35.0);
    for kind in PingKind::ALL {
        assert!(t.spec(kind).wavelength_cells >= MIN_WAVELENGTH_CELLS);
    }
    // Louder kinds are louder in the ledger too.
    assert!(t.tick.source_level_db < t.sweep.source_level_db);
    assert!(t.sweep.source_level_db < PingSpec::SURVEY.source_level_db);
}

#[test]
fn validation_rejects_unusable_values() {
    let bad: [fn(&mut PingTuning); 8] = [
        |t| t.tick.wavelength_cells = 5.0,
        |t| t.sweep.amplitude = 0.0,
        |t| t.sweep.source_radius_m = 0.0,
        |t| t.tick.source_radius_m = 3.5, // > half of 6 cells
        |t| t.tick.source_level_db = f32::NAN,
        |t| t.sweep_elements = 1,
        |t| t.sweep_half_angle_deg = 90.0,
        |t| t.range_threshold = 0.0,
    ];
    for (i, f) in bad.iter().enumerate() {
        let mut t = PingTuning::default();
        f(&mut t);
        assert!(t.validate().is_err(), "case {i}: {t:?}");
    }
}

#[test]
fn tuning_round_trips_through_ron_and_fills_missing_fields() {
    let t = PingTuning::default();
    let text = ron::ser::to_string_pretty(&t, ron::ser::PrettyConfig::default()).expect("ser");
    assert_eq!(ron::from_str::<PingTuning>(&text).expect("de"), t);
    let partial: PingTuning = ron::from_str("(sweep_half_angle_deg: 60.0)").expect("partial");
    assert_eq!(partial.sweep_half_angle_deg, 60.0);
    assert_eq!(partial.sweep, t.sweep);
}

// ---------------------------------------------------------------------------
// Sweep array design
// ---------------------------------------------------------------------------

#[test]
fn sweep_delay_factor_hits_half_amplitude_at_target() {
    for (k, s, ang) in [
        (4u32, 0.25f32, 45.0f32),
        (6, 0.25, 45.0),
        (6, 0.25, 50.0),
        (5, 0.3, 40.0),
    ] {
        let beta = f64::from(sweep_delay_factor(k, s, ang));
        assert!(beta > 1.0 && beta < 1.0 + 1.0 / (2.0 * f64::from(k) * f64::from(s)));
        // Narrowband array factor with libm, independently of the recurrence.
        let af = |theta: f64| {
            let psi = std::f64::consts::TAU * f64::from(s) * (theta.cos() - beta);
            let (re, im) = (0..k).fold((0.0, 0.0), |(re, im), m| {
                (
                    re + (f64::from(m) * psi).cos(),
                    im + (f64::from(m) * psi).sin(),
                )
            });
            re.hypot(im)
        };
        let ratio = af(f64::from(ang).to_radians()) / af(0.0);
        assert!((ratio - 0.5).abs() < 1e-5, "K={k} s={s} {ang}: {ratio}");
    }
    // K = 4 at lambda/4 needs a strong over-delay for 45 degrees.
    assert!((sweep_delay_factor(4, 0.25, 45.0) - 1.415).abs() < 0.005);
    // Wider than the plain end-fire array: beta = 1. Narrower than the limit: the limit.
    assert_eq!(sweep_delay_factor(6, 0.25, 85.0), 1.0);
    assert_eq!(sweep_delay_factor(4, 0.25, 5.0), 1.5);
}

#[test]
fn sweep_emitters_form_a_centred_delayed_line() {
    let tuning = PingTuning::default();
    let t = timing();
    let origin = Vec2::new(10.5, -3.5);
    let heading = Vec2::new(3.0, 4.0);
    let ping = PingSchedule::new(&tuning, PingKind::Sweep, origin, heading, 100);
    let k = tuning.sweep_elements as usize;
    assert_eq!(ping.emitter_count(), k);
    assert_eq!(ping.heading(), Vec2::new(0.6, 0.8));
    let samples = ping.samples(&t);
    assert_eq!(samples[0].0, 100);
    let first = &samples[0].1;
    let spacing = 0.25 * 8.0 * CELL_SIZE_M;
    let centroid = first.iter().map(|e| e.pos).sum::<Vec2>() / k as f32;
    assert!((centroid - origin).length() < 1e-4);
    for w in first.windows(2) {
        let d = w[1].pos - w[0].pos;
        assert!((d - ping.heading() * spacing).length() < 1e-4, "{d}");
    }
    // Rearmost element peaks first; each next one `beta * spacing / C` later.
    let peak_at = |i: usize| {
        samples
            .iter()
            .max_by(|a, b| a.1[i].amplitude.total_cmp(&b.1[i].amplitude))
            .map(|s| s.0)
            .expect("samples")
    };
    let step = ping.delay_factor() * spacing / t.courant;
    for i in 1..k {
        let dt = (peak_at(i) - peak_at(0)) as f32;
        assert!((dt - i as f32 * step).abs() <= 1.0, "element {i}: {dt}");
    }
    // Each element carries amplitude / K.
    let max = samples
        .iter()
        .flat_map(|s| s.1.iter())
        .fold(0.0f32, |m, e| m.max(e.amplitude));
    assert!((max - tuning.sweep.amplitude / k as f32).abs() < 0.01 * max);
    assert!(samples.iter().all(|s| s.1.len() == k));
}

/// Forward-to-backward energy at r = 100 cells is at least 6 dB, along an axis
/// and along an oblique heading; the beam's −6 dB half-angle is near the tunable
/// and widens when the tunable does.
#[test]
fn sweep_is_forward_with_a_cone() {
    let tuning = PingTuning::default();
    let mut measured = Vec::new();
    for heading in [Vec2::X, Vec2::new(0.6, 0.8), Vec2::new(-1.0, 1.0)] {
        let (env, ef, eb) = ring_pattern(&tuning, PingKind::Sweep, heading, 100.0);
        let fb = 10.0 * (ef / eb).log10();
        let ha = half_angle(&env);
        println!("sweep heading {heading}: front/back {fb:.1} dB, -6 dB half-angle {ha:.1} deg");
        assert!(fb >= 6.0, "heading {heading}: front/back {fb:.1} dB");
        // Measured 40.2–40.5° on all three headings at Courant 0.8 (P1-17;
        // 45.1–45.5° at Courant 0.5, P1-15: more dispersion, a wider beam).
        assert!(
            (36.0..=46.0).contains(&ha),
            "heading {heading}: half-angle {ha}"
        );
        measured.push(ha);
    }
    let wide = PingTuning {
        sweep_half_angle_deg: 60.0,
        ..PingTuning::default()
    };
    let (env, _, _) = ring_pattern(&wide, PingKind::Sweep, Vec2::X, 100.0);
    assert!(
        half_angle(&env) > measured[0] + 3.0,
        "60 deg target is not wider"
    );
}

// ---------------------------------------------------------------------------
// Ranges
// ---------------------------------------------------------------------------

/// Open water: the envelope stays above `range_threshold` out to about
/// 30 / 100 / 130 m along an axis (±15 %), each kind clearly (25 %) beyond the
/// previous one (survey over Sweep: measured 32 %).
#[test]
fn kinds_reach_their_target_ranges_in_open_water() {
    let tuning = PingTuning::default();
    let mut last = 0.0;
    for (shot, target) in TARGET_RANGE_M {
        let (ping_kind, tuning) = shot.of(&tuning);
        let kind = shot;
        let (ray, mps) = open_water_ray(ping_kind, &tuning, false);
        let r = reach(&ray, mps, tuning.range_threshold);
        println!("{kind:?}: open-water reach {r} m (target {target} m)");
        assert!(
            r > last * 1.25,
            "{kind:?} ({r} m) not clearly beyond the previous kind ({last} m)"
        );
        assert!(
            (r - target).abs() <= 0.15 * target,
            "{kind:?}: {r} m vs {target} m"
        );
        last = r;
    }
}

/// Test cavern (P1-08a): from the sub start, aimed east down the chamber
/// towards the passage, the farthest water lit above threshold grows clearly
/// from Tick to Sweep and again to the survey ping, which lights far more of
/// the cavern than the Tick. (The Sweep lights a cone, so its area need not
/// exceed the Tick's. The cavern's walls cap the survey's lead over the Sweep's
/// beam down the passage: about 9 % in the P1-16 field, about 5 % at the
/// P1-17 defaults, 145 vs 138 m.)
#[test]
fn kinds_reach_different_ranges_in_the_cavern() {
    let tuning = PingTuning::default();
    let start = TestCavern::START;
    let mut last = (0.0f32, 0usize);
    let mut areas = Vec::new();
    for (shot, target) in TARGET_RANGE_M {
        let (ping_kind, tuning) = shot.of(&tuning);
        let kind = shot;
        let mut g = WaveGrid::with_world(
            TestCavern::SIZE as u32,
            TestCavern::WINDOW_ORIGIN,
            &MaterialPalette::default(),
            FdtdParams::default(),
            &fixtures::test_cavern(),
        );
        let ping = PingSchedule::new(&tuning, ping_kind, start.center(), Vec2::X, 0);
        // Time for the wavefront to travel 1.2x the kind's open-water range.
        let steps = ping.end_substep(&timing()) + substeps_for(&timing(), target * 1.2);
        run_ping(&mut g, &ping, steps, |_| {});
        // Farthest lit water cell and lit area.
        let (mut far, mut area) = (0.0f32, 0usize);
        for (i, &e) in g.envelope().iter().enumerate() {
            if e >= tuning.range_threshold {
                let c = g.world_of(i);
                far = far.max((c.center() - start.center()).length());
                area += 1;
            }
        }
        println!("{kind:?}: cavern reach {far:.0} m, lit area {area} cells");
        let lead = if shot == Shot::Survey { 1.03 } else { 1.3 };
        assert!(far > last.0 * lead, "{kind:?}: reach {far} vs {}", last.0);
        areas.push(area);
        last = (far, area);
    }
    assert!(
        2 * areas[2] > 3 * areas[0],
        "survey area {} vs Tick {}",
        areas[2],
        areas[0]
    );
}

// ---------------------------------------------------------------------------
// Schedules: determinism, timing, solver hygiene
// ---------------------------------------------------------------------------

fn bits(samples: &[(u64, Vec<GpuEmitter>)]) -> Vec<(u64, Vec<[u32; 4]>)> {
    samples
        .iter()
        .map(|(s, row)| {
            let row = row
                .iter()
                .map(|e| {
                    [
                        e.pos.x.to_bits(),
                        e.pos.y.to_bits(),
                        e.amplitude.to_bits(),
                        e.radius.to_bits(),
                    ]
                })
                .collect();
            (*s, row)
        })
        .collect()
}

#[test]
fn schedules_are_deterministic_and_time_invariant() {
    let tuning = PingTuning::default();
    let t = timing();
    for kind in PingKind::ALL {
        let make = |start| {
            PingSchedule::new(
                &tuning,
                kind,
                Vec2::new(7.25, 3.5),
                Vec2::new(1.0, -2.0),
                start,
            )
        };
        let a = make(40).samples(&t);
        let b = make(40).samples(&t);
        assert_eq!(bits(&a), bits(&b), "{kind:?}");
        // Same rows at another start substep, only shifted.
        let c = make(1_000_000).samples(&t);
        assert_eq!(a.len(), c.len());
        for (x, y) in a.iter().zip(&c) {
            assert_eq!(y.0 - x.0, 1_000_000 - 40);
            assert_eq!(bits(&[(0, x.1.clone())]), bits(&[(0, y.1.clone())]));
        }
        // `emitters_at` agrees with `samples` and is empty outside the span.
        let ping = make(40);
        for (s, row) in &a {
            assert_eq!(
                bits(&[(0, ping.emitters_at(*s, &t))]),
                bits(&[(0, row.clone())])
            );
        }
        assert!(ping.emitters_at(39, &t).is_empty());
        assert!(ping.emitters_at(ping.end_substep(&t), &t).is_empty());
        assert!(ping.is_finished(ping.end_substep(&t), &t));
        assert!(!ping.is_finished(ping.end_substep(&t) - 1, &t));
    }
}

/// ADR 0004: the sound speed does not change a schedule (everything is in
/// cells and substeps); the Courant number is read at evaluation time.
#[test]
fn schedules_follow_the_timing_in_force() {
    let tuning = PingTuning::default();
    let ping = PingSchedule::new(&tuning, PingKind::Sweep, Vec2::ZERO, Vec2::Y, 0);
    let slow = WaveTiming {
        sound_speed_mps: 30.0,
        ..timing()
    };
    let fast = WaveTiming {
        sound_speed_mps: 240.0,
        ..timing()
    };
    assert_eq!(bits(&ping.samples(&slow)), bits(&ping.samples(&fast)));
    // A smaller Courant number means more substeps per wavelength: same length in cells.
    let c3 = WaveTiming {
        courant: 0.3,
        ..timing()
    };
    let (n_default, n3) = (
        ping.end_substep(&timing()) as f32,
        ping.end_substep(&c3) as f32,
    );
    assert!(
        (n_default * timing().courant - n3 * 0.3).abs() <= 1.0,
        "{n_default} vs {n3}"
    );
}

/// The source scale is 1 at the reference Courant number and `(C / 0.8)^2`
/// elsewhere, applied to every emitter sample (P1-17).
#[test]
fn emitter_samples_carry_the_source_scale() {
    assert_eq!(source_scale(&timing()), 1.0);
    let half = WaveTiming {
        courant: 0.5,
        ..timing()
    };
    // (0.5 / 0.8)^2, up to the f32 rounding of 0.8.
    assert!((source_scale(&half) - 0.390_625).abs() < 1e-7);
    let tuning = PingTuning::default();
    for kind in PingKind::ALL {
        let ping = PingSchedule::new(&tuning, kind, Vec2::new(3.5, -1.5), Vec2::X, 0);
        let peak = |t: &WaveTiming| {
            ping.samples(t)
                .iter()
                .flat_map(|(_, row)| row.iter())
                .fold(0.0f32, |m, e| m.max(e.amplitude.abs()))
        };
        // Per element: amplitude / K for the Sweep. Coarse sampling may miss
        // the exact centre by up to half a substep.
        let k = if kind == PingKind::Sweep {
            tuning.sweep_elements as f32
        } else {
            1.0
        };
        let a = tuning.spec(kind).amplitude / k;
        let (p_ref, p_half) = (peak(&timing()) / a, peak(&half) / (a * 0.390_625));
        assert!(p_ref > 0.9 && p_ref < 1.01, "{kind:?}: {p_ref}");
        assert!(p_half > 0.9 && p_half < 1.01, "{kind:?}: {p_half}");
    }
}

/// A ping leaves no DC offset behind: long after it has left through the
/// sponge, the mean pressure is ~1e-8 of the peak. Quiescence is off here,
/// because the at-rest skip (P1-02) would freeze the slow tail of the wave
/// (~1e-4 of the peak) before the sponge has drained it.
#[test]
fn ping_leaves_no_dc_offset() {
    let tuning = PingTuning::default();
    let params = FdtdParams {
        quiet_epsilon: 0.0,
        ..FdtdParams::default()
    };
    for kind in PingKind::ALL {
        let mut g = WaveGrid::with_world(
            128,
            CellCoord::new(0, 0),
            &MaterialPalette::default(),
            params,
            &fixtures::open_water(),
        );
        let ping = PingSchedule::new(&tuning, kind, CellCoord::new(64, 64).center(), Vec2::X, 0);
        let mut peak = 0.0f32;
        run_ping(&mut g, &ping, 4000, |g| peak = peak.max(g.max_abs()));
        let mean = g.p().iter().map(|&v| f64::from(v)).sum::<f64>() / g.p().len() as f64;
        assert!(
            mean.abs() < 1e-7 * f64::from(peak),
            "{kind:?}: mean {mean}, peak {peak}"
        );
        assert!(
            g.max_abs() < 1e-6 * peak,
            "{kind:?}: max |p| {}",
            g.max_abs()
        );
    }
}

/// P1-15: with the isotropic 9-point Laplacian an omni Ricker's envelope at
/// r = 100 cells is the same on the diagonals as on the axes. The 5-point
/// stencil measured 1.64 (λ 6), 1.46 (λ 8) and 1.12 (λ 12) here; the 9-point
/// one measures 0.997 / 1.013 / 0.986 at Courant 0.8 (1.005 / 1.005 / 1.002 at
/// 0.5; targets: ≤ 1.15 at λ 6, ≤ 1.05 at λ 12).
#[test]
fn omni_envelope_is_isotropic() {
    for (lambda, limit) in [(6.0f32, 1.03f32), (8.0, 1.03), (12.0, 1.02)] {
        let mut t = PingTuning::default();
        t.tick.wavelength_cells = lambda;
        let (env, _, _) = ring_pattern(&t, PingKind::Tick, Vec2::X, 100.0);
        // Both diagonals and all three axes the half ring crosses.
        let diag = 0.5 * (env[45] + env[135]);
        let axis = (env[0] + env[90] + env[180]) / 3.0;
        let ratio = diag / axis;
        println!("omni λ {lambda}: envelope diagonal / axis at r = 100: {ratio:.3}");
        assert!(
            (1.0 / limit..=limit).contains(&ratio),
            "λ {lambda}: diagonal / axis {ratio}"
        );
    }
}

/// P1-17 acceptance: absorption, the sponge and the sources are rescaled with
/// the Courant number, so a ping radiates the same field at Courant 0.5 as at
/// the default 0.8. Per kind, the open-water envelope 20 m out agrees within
/// 15 %, and so does the survey ping's reach. Only grid dispersion still differs: it
/// is larger at 0.5 and spreads the short Tick and Sweep wavelets as they
/// travel, so their reach (where the slowly decaying envelope crosses the
/// threshold, very sensitive to its level) is shorter at 0.5, and only
/// within 25 % (measured 24 vs 30 m and 81 vs 99 m; the plan asked 15 %).
/// The survey ping: 118 vs 131 m. Levels at 20 m: 11 / 1.6 / 0.5 % apart.
/// Without the rescaling the field at 0.5 would be 2.56x the field at 0.8.
#[test]
fn ranges_and_levels_are_courant_invariant() {
    let tuning = PingTuning::default();
    let reference = timing();
    assert_eq!(reference.courant, crate::timing::REFERENCE_COURANT);
    let half = WaveTiming {
        courant: 0.5,
        ..reference
    };
    for (shot, reach_tolerance) in [
        (Shot::Tick, 0.25),
        (Shot::Sweep, 0.25),
        (Shot::Survey, 0.15),
    ] {
        let (ping_kind, tuning) = shot.of(&tuning);
        let kind = shot;
        let (a, m) = open_water_ray_at(&reference, ping_kind, &tuning, false);
        let (b, _) = open_water_ray_at(&half, ping_kind, &tuning, false);
        let at_20 = (20.0 / m).round() as usize;
        let (level_ref, level_half) = (a[at_20], b[at_20]);
        let (reach_ref, reach_half) = (
            reach(&a, m, tuning.range_threshold),
            reach(&b, m, tuning.range_threshold),
        );
        println!(
            "{kind:?}: Courant 0.8 / 0.5: level at 20 m {level_ref:.4} / {level_half:.4}, \
             reach {reach_ref} / {reach_half} m"
        );
        assert!(
            (level_half / level_ref - 1.0).abs() <= 0.15,
            "{kind:?}: level at 20 m {level_half} at 0.5 vs {level_ref} at 0.8"
        );
        assert!(
            (reach_half / reach_ref - 1.0).abs() <= reach_tolerance,
            "{kind:?}: reach {reach_half} m at 0.5 vs {reach_ref} m at 0.8"
        );
        // Dispersion only ever shortens the reach at the smaller Courant number.
        assert!(reach_half <= reach_ref, "{kind:?}");
    }
}

/// Every kind reaches about as far along a diagonal as along an axis (±10 %).
#[test]
fn ranges_are_isotropic() {
    let tuning = PingTuning::default();
    for shot in [Shot::Tick, Shot::Survey] {
        let (ping_kind, tuning) = shot.of(&tuning);
        let kind = shot;
        let (axis, m1) = open_water_ray(ping_kind, &tuning, false);
        let (diag, m2) = open_water_ray(ping_kind, &tuning, true);
        let (a, d) = (
            reach(&axis, m1, tuning.range_threshold),
            reach(&diag, m2, tuning.range_threshold),
        );
        println!("{kind:?}: reach axis {a:.0} m, diagonal {d:.0} m");
        assert!(
            (d - a).abs() <= 0.1 * a,
            "{kind:?}: axis {a} m, diagonal {d} m"
        );
    }
}

/// Prints the measurements quoted in the module docs and open questions:
/// `cargo test -p pinger_acoustics -- --ignored report_ping --nocapture`.
#[test]
#[ignore]
fn report_ping_measurements() {
    let tuning = PingTuning::default();
    for kind in PingKind::ALL {
        let (axis, m1) = open_water_ray(kind, &tuning, false);
        let (diag, m2) = open_water_ray(kind, &tuning, true);
        println!(
            "{kind:?}: reach axis {:.0} m, diagonal {:.0} m",
            reach(&axis, m1, tuning.range_threshold),
            reach(&diag, m2, tuning.range_threshold)
        );
    }
    for (design, k) in [
        (45.0f32, 6u32),
        (45.0, 8),
        (40.0, 8),
        (35.0, 4),
        (35.0, 6),
        (35.0, 8),
    ] {
        let t = PingTuning {
            sweep_elements: k,
            sweep_half_angle_deg: design,
            ..PingTuning::default()
        };
        for heading in [Vec2::X, Vec2::ONE] {
            let (env, ef, eb) = ring_pattern(&t, PingKind::Sweep, heading, 100.0);
            println!(
                "Sweep design {design} K={k} beta={:.3} heading {heading}: half-angle {:.1} deg, front/back {:.1} dB",
                sweep_delay_factor(k, t.sweep_spacing_wavelengths, t.sweep_half_angle_deg),
                half_angle(&env),
                10.0 * (ef / eb).log10()
            );
        }
    }
    for lambda in [6.0f32, 8.0, 10.0, 12.0, 16.0] {
        let mut t = PingTuning::default();
        t.tick.wavelength_cells = lambda;
        let (env, _, _) = ring_pattern(&t, PingKind::Tick, Vec2::X, 100.0);
        println!(
            "omni lambda {lambda}: envelope diagonal / axis at r=100: {:.3}",
            env[45] / env[0]
        );
    }
}

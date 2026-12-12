use super::*;
use crate::fixtures;
use glam::Vec2;
use pinger_core::{MaterialId, MaterialParams};

const C: f32 = 0.5;

fn timing() -> WaveTiming {
    WaveTiming::default()
}

/// Ricker wavelet sample at step `t` with peak frequency `fp` (cycles per step), centred on `delay`.
fn ricker(t: f32, fp: f32, delay: f32) -> f32 {
    let a = (std::f32::consts::PI * fp * (t - delay)).powi(2);
    (1.0 - 2.0 * a) * (-a).exp()
}

/// Peak wavelength `lambda` (cells) as (fp, delay, duration) in steps.
fn ricker_params(lambda: f32) -> (f32, f32, u32) {
    let fp = C / lambda;
    let delay = 1.5 / fp;
    (fp, delay, (2.0 * delay).ceil() as u32)
}

fn lossless_water() -> MaterialPalette {
    let mut pal = MaterialPalette::default();
    pal.entries[MaterialId::Water as usize].absorption = 0.0;
    pal
}

fn emitter_at(c: CellCoord, amplitude: f32, radius: f32) -> GpuEmitter {
    GpuEmitter {
        pos: c.center(),
        amplitude,
        radius,
    }
}

/// Run a Ricker point pulse from `src` and record `p` at `receivers` every step.
fn record_point_pulse(
    grid: &mut WaveGrid,
    src: CellCoord,
    lambda: f32,
    steps: u32,
    receivers: &[CellCoord],
) -> Vec<Vec<f32>> {
    let (fp, delay, dur) = ricker_params(lambda);
    let mut out = vec![Vec::with_capacity(steps as usize); receivers.len()];
    for t in 0..steps {
        let em = if t < dur {
            vec![emitter_at(src, ricker(t as f32, fp, delay), 1.5)]
        } else {
            vec![]
        };
        grid.step(&timing(), &em);
        for (o, r) in out.iter_mut().zip(receivers) {
            o.push(grid.pressure(*r));
        }
    }
    out
}

/// Sub-step time of the largest `|v|`, refined by a parabola through its neighbours.
fn peak_time(series: &[f32]) -> f32 {
    let (i, _) = series
        .iter()
        .enumerate()
        .map(|(i, v)| (i, v.abs()))
        .fold((0, 0.0f32), |a, b| if b.1 > a.1 { b } else { a });
    if i == 0 || i + 1 >= series.len() {
        return i as f32;
    }
    let (a, b, c) = (series[i - 1].abs(), series[i].abs(), series[i + 1].abs());
    let den = a - 2.0 * b + c;
    if den == 0.0 {
        i as f32
    } else {
        i as f32 + 0.5 * (a - c) / den
    }
}

/// Discrete energy conserved by the lossless scheme (rigid walls): kinetic
/// term between the two time levels plus the staggered potential term over
/// water-water faces.
fn energy(grid: &WaveGrid, c2: f32) -> f64 {
    let n = grid.n;
    let solid = |i: usize| is_solid(grid.material[i], grid.solid_min);
    let mut e = 0.0f64;
    for y in 0..n {
        for x in 0..n {
            let i = y * n + x;
            if solid(i) {
                continue;
            }
            let dp = f64::from(grid.p[i] - grid.p_prev[i]);
            e += dp * dp;
            for j in [y * n + (x + 1) % n, ((y + 1) % n) * n + x] {
                if solid(j) {
                    continue;
                }
                let a = f64::from(grid.p[i] - grid.p[j]);
                let b = f64::from(grid.p_prev[i] - grid.p_prev[j]);
                e += f64::from(c2) * a * b;
            }
        }
    }
    e
}

/// Amplitude ratio (RMS over the pulse windows) of the wave a straight wall of
/// `wall` sends back, for a normally incident plane Ricker pulse of peak wavelength `lambda`.
fn measured_reflection(wall: MaterialId, lambda: f32) -> f32 {
    let n = 256;
    let params = FdtdParams {
        sponge_width: 0,
        ..Default::default()
    };
    let face = 160;
    let mut g = WaveGrid::with_world(
        n,
        CellCoord::new(0, 0),
        &lossless_water(),
        params,
        &fixtures::straight_wall(face, wall),
    );
    let x0 = 64.0f32;
    let profile = |x: f32| {
        let a = (std::f32::consts::PI * (x - x0) / lambda).powi(2);
        (1.0 - 2.0 * a) * (-a).exp()
    };
    for y in 0..n as i32 {
        for x in 0..face {
            let xf = x as f32;
            g.set_pressure(CellCoord::new(x, y), profile(xf), profile(xf + C));
        }
    }
    let xr = 130;
    let rx = CellCoord::new(xr, 7);
    let mut series = Vec::new();
    for _ in 0..360 {
        g.step(&timing(), &[]);
        series.push(g.pressure(rx));
    }
    let t_inc = ((xr as f32 - x0) / C) as usize;
    let t_ref = (((face as f32 - 0.5 - x0) + (face as f32 - 0.5 - xr as f32)) / C) as usize;
    let rms = |t: usize| {
        series[t - 60..t + 60]
            .iter()
            .map(|v| f64::from(*v).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    (rms(t_ref) / rms(t_inc)) as f32
}

/// Throughput of a 512^2 substep with a ping in flight (`--release`):
/// `cargo test --release -p pinger_acoustics -- --ignored perf_ --nocapture`.
/// Targets (plan P1-02): <= 1.0 ms serial, <= 0.25 ms with rayon.
#[test]
#[ignore]
fn perf_fdtd_512_substep() {
    use std::time::Instant;
    let n = pinger_core::units::SIM_WINDOW_CELLS;
    let world = fixtures::scattered_rocks();
    let mut g = WaveGrid::with_world(
        n,
        CellCoord::new(-256, -256),
        &MaterialPalette::default(),
        FdtdParams::default(),
        &world,
    );
    let src = [emitter_at(CellCoord::new(0, 0), 1.0, 3.0)];
    // Warm up and put energy everywhere so no step is skipped.
    for _ in 0..50 {
        g.step(&timing(), &src);
    }
    let steps = 400;
    let best_of = |g: &mut WaveGrid, f: &dyn Fn(&mut WaveGrid)| {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let t = Instant::now();
            for _ in 0..steps {
                f(g);
            }
            best = best.min(t.elapsed().as_secs_f64() * 1e3 / f64::from(steps));
        }
        best
    };
    let serial = best_of(&mut g, &|g| {
        assert_eq!(g.step(&timing(), &src), StepOutcome::Stepped);
    });
    println!("perf_fdtd_512_substep: serial {serial:.3} ms/substep");
    #[cfg(feature = "rayon")]
    {
        let par = best_of(&mut g, &|g| {
            assert_eq!(g.step_par(&timing(), &src), StepOutcome::Stepped);
        });
        println!(
            "perf_fdtd_512_substep: rayon {par:.3} ms/substep ({} threads)",
            rayon::current_num_threads()
        );
        assert!(par <= 0.25, "rayon substep {par:.3} ms > 0.25 ms");
    }
    assert!(serial <= 1.0, "serial substep {serial:.3} ms > 1.0 ms");
}

// ---------------------------------------------------------------------------
// Acceptance tests (plan P1-02), one per bullet.
// ---------------------------------------------------------------------------

/// Max |p| over each 1000-step window of a pulse ringing in a closed box.
fn ring_closed_box(palette: &MaterialPalette, steps: u32) -> (Vec<f32>, Vec<f64>) {
    let n = 64;
    let params = FdtdParams {
        sponge_width: 4,
        ..Default::default()
    };
    let world = fixtures::closed_box(
        CellCoord::new(6, 6),
        CellCoord::new(58, 58),
        MaterialId::Rock,
    );
    let mut g = WaveGrid::with_world(n, CellCoord::new(0, 0), palette, params, &world);
    let (fp, delay, dur) = ricker_params(10.0);
    let src = CellCoord::new(23, 37);
    let mut window_max = Vec::new();
    let mut energies = Vec::new();
    let mut m = 0.0f32;
    for t in 0..steps {
        let em = if t < dur {
            vec![emitter_at(src, ricker(t as f32, fp, delay), 1.5)]
        } else {
            vec![]
        };
        g.step(&timing(), &em);
        assert!(
            g.p().iter().all(|v| v.is_finite()),
            "non-finite field at step {t}"
        );
        if t >= dur {
            m = m.max(g.max_abs());
            if t % 500 == 0 {
                energies.push(energy(&g, C * C));
            }
        }
        if (t + 1) % 1000 == 0 {
            window_max.push(m);
            m = 0.0;
        }
    }
    (window_max, energies)
}

/// Stability: 10,000 steps in a closed rock box at the default Courant number
/// stay bounded: no later 1000-step window exceeds the first one.
#[test]
fn stability_closed_rock_box_10k_steps() {
    let (windows, _) = ring_closed_box(&MaterialPalette::default(), 10_000);
    let first = windows[0];
    assert!(first > 0.0);
    for (i, w) in windows.iter().enumerate() {
        assert!(
            *w <= first,
            "window {i}: max |p| {w} > first window {first}"
        );
    }
    // The default palette is lossy, so the field must also decay.
    assert!(windows[9] < 0.5 * first, "{windows:?}");
}

/// Stronger form of the stability check: with lossless water and perfectly
/// rigid walls the scheme's discrete energy is conserved over 10,000 steps.
#[test]
fn lossless_closed_box_conserves_discrete_energy() {
    let mut pal = lossless_water();
    pal.entries[MaterialId::Rock as usize] = MaterialParams {
        reflection: 1.0,
        absorption: 0.0,
        ..pal.entries[MaterialId::Rock as usize]
    };
    let (windows, energies) = ring_closed_box(&pal, 10_000);
    let e0 = energies[0];
    for e in &energies {
        assert!((e - e0).abs() <= 1e-4 * e0, "energy drifted: {e} vs {e0}");
    }
    assert!(
        windows
            .iter()
            .all(|w| w.is_finite() && *w < 10.0 * windows[0])
    );
}

/// Arrival times (sub-step peak of |p|) at receivers for a λ = 12 Ricker point
/// pulse (the Pulse wavelength) from the centre of a 384^2 open-water window.
///
/// Measurement method: arrival = time of the |p| peak minus the source's own
/// peak time. With wavelengths of 6-8 cells grid dispersion delays the peak
/// by ~6 %, so the criterion is measured at λ = 12 (see the commit notes).
fn arrivals(receivers: &[CellCoord]) -> Vec<f32> {
    let lambda = 12.0;
    let mut g = WaveGrid::new(
        384,
        CellCoord::new(-192, -192),
        &lossless_water(),
        FdtdParams::default(),
    );
    let rec = record_point_pulse(&mut g, CellCoord::new(0, 0), lambda, 420, receivers);
    let (_, delay, _) = ricker_params(lambda);
    rec.iter().map(|s| peak_time(s) - delay).collect()
}

/// Wave speed: a pulse arrives at 100 cells after 100 / C steps (±3 %),
/// measured from the source and, to cancel near-field phase, between 50 and 150 cells.
#[test]
fn wave_speed_arrival_at_100_cells_matches_courant() {
    let t = arrivals(&[
        CellCoord::new(100, 0),
        CellCoord::new(50, 0),
        CellCoord::new(150, 0),
    ]);
    let expected = 100.0 / C;
    let direct = t[0] / expected;
    let differential = (t[2] - t[1]) / expected;
    println!("wave speed: direct {direct:.4}, 50->150 {differential:.4} (1.0 = exact)");
    assert!(
        (direct - 1.0).abs() < 0.03,
        "arrival {} vs {expected} steps",
        t[0]
    );
    assert!(
        (differential - 1.0).abs() < 0.03,
        "50->150 travel {} vs {expected} steps",
        t[2] - t[1]
    );
}

/// Isotropy: axis and diagonal arrivals at r = 100 differ by under 3 %.
#[test]
fn isotropy_axis_vs_diagonal_at_r100() {
    let t = arrivals(&[CellCoord::new(100, 0), CellCoord::new(70, 70)]);
    // Receiver cell centres relative to the source cell centre.
    let r_axis = 100.0f32;
    let r_diag = (2.0f32 * 70.0 * 70.0).sqrt();
    let v_axis = r_axis / t[0];
    let v_diag = r_diag / t[1];
    let diff = (v_axis - v_diag).abs() / v_axis;
    println!("isotropy: axis {v_axis:.4}, diagonal {v_diag:.4} cells/step, diff {diff:.4}");
    assert!(
        diff < 0.03,
        "axis {v_axis} vs diagonal {v_diag} cells/step ({diff})"
    );
}

/// Reflection: a plane wavefront hitting a straight wall returns an amplitude
/// ratio within ±10 % of the material's R, for rock, silt and metal, at the
/// wall reference wavelength (10) and the Pulse wavelength (12).
#[test]
fn wall_reflection_matches_material_r() {
    let pal = MaterialPalette::default();
    for wall in [MaterialId::Rock, MaterialId::Silt, MaterialId::Metal] {
        let r = pal.get(wall).reflection;
        for lambda in [10.0, 12.0] {
            let got = measured_reflection(wall, lambda);
            println!("reflection {wall:?} λ {lambda}: {got:.3} (R = {r})");
            assert!(
                (got - r).abs() <= 0.1 * r,
                "{wall:?} at λ {lambda}: reflected {got}, R = {r}"
            );
        }
    }
}

/// The plan's wall rule (`p_ghost = R * p`) would reflect everything; ours
/// does not. Silt must be clearly dimmer than rock and metal.
#[test]
fn silt_is_much_dimmer_than_rock() {
    let silt = measured_reflection(MaterialId::Silt, 12.0);
    let rock = measured_reflection(MaterialId::Rock, 12.0);
    assert!(silt < 0.4 * rock, "silt {silt}, rock {rock}");
}

/// Sponge: at least 95 % of a pulse's energy is gone once it has left the
/// window, for the Tick, Sweep and Pulse wavelengths, and nothing visible
/// wraps around into the interior.
#[test]
fn sponge_absorbs_outgoing_pulse() {
    let n = 256;
    for lambda in [6.0f32, 8.0, 12.0] {
        let mut g = WaveGrid::new(
            n,
            CellCoord::new(0, 0),
            &lossless_water(),
            FdtdParams::default(),
        );
        let (fp, delay, dur) = ricker_params(lambda);
        let src = CellCoord::new(128, 128);
        let probe = CellCoord::new(128 + 80, 128);
        let mut e0 = 0.0;
        let mut direct_peak = 0.0f32;
        // Long enough for the wavefront to cross the corner sponge (r = 181 + 24).
        let end = dur + 450;
        for t in 0..end {
            let em = if t < dur {
                vec![emitter_at(src, ricker(t as f32, fp, delay), 1.5)]
            } else {
                vec![]
            };
            g.step(&timing(), &em);
            if t + 1 == dur {
                e0 = energy(&g, C * C);
            }
            if t < dur + 220 {
                direct_peak = direct_peak.max(g.pressure(probe).abs());
            }
        }
        let e1 = energy(&g, C * C);
        println!("sponge λ {lambda}: {:.3} % energy left", 100.0 * e1 / e0);
        assert!(
            e1 <= 0.05 * e0,
            "λ {lambda}: {:.2} % energy left",
            100.0 * e1 / e0
        );
        // No visible wrap-around: the interior is far below the direct wave seen at r = 80.
        let w = g.params().sponge_width as i32;
        let mut interior_max = 0.0f32;
        for y in w..n as i32 - w {
            for x in w..n as i32 - w {
                interior_max = interior_max.max(g.pressure(CellCoord::new(x, y)).abs());
            }
        }
        assert!(
            interior_max < 0.05 * direct_peak,
            "λ {lambda}: interior {interior_max} vs direct {direct_peak}"
        );
    }
}

fn pulse_emitters(t: u32) -> Vec<GpuEmitter> {
    let (fp, delay, dur) = ricker_params(10.0);
    if t < dur {
        vec![
            emitter_at(CellCoord::new(0, 0), ricker(t as f32, fp, delay), 2.0),
            GpuEmitter {
                pos: Vec2::new(-20.3, 13.7),
                amplitude: 0.5 * ricker(t as f32, fp, delay + 7.0),
                radius: 3.5,
            },
        ]
    } else {
        vec![]
    }
}

/// Scrolling: a window that scrolls by a cell or two every 10 steps holds the
/// same field, in world coordinates, as a fixed window, for cells away from
/// either window's sponge.
#[test]
fn scroll_matches_unscrolled_run() {
    let world = fixtures::scattered_rocks();
    let pal = MaterialPalette::default();
    let params = FdtdParams::default();
    let n = 256;
    let fixed_origin = CellCoord::new(-128, -128);
    let mut fixed = WaveGrid::with_world(n, fixed_origin, &pal, params, &world);
    let mut origin = CellCoord::new(-136, -120);
    let mut moving = WaveGrid::with_world(n, origin, &pal, params, &world);
    let steps = 150;
    for t in 0..steps {
        if t % 10 == 9 {
            origin = CellCoord::new(origin.0.x + 1, origin.0.y - 1);
            moving.scroll_to(origin, &world);
        }
        let em = pulse_emitters(t);
        fixed.step(&timing(), &em);
        moving.step(&timing(), &em);
    }
    assert_eq!(moving.origin(), CellCoord::new(-121, -135));
    // Cells inside every window's interior (sponge 24 + 1 margin) over the run.
    let w = params.sponge_width as i32 + 1;
    let peak = fixed.p().iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.01);
    let mut compared = 0;
    for y in (-120 + w)..(-135 + n as i32 - w) {
        for x in (-121 + w)..(-136 + n as i32 - w) {
            let c = CellCoord::new(x, y);
            let (a, b) = (fixed.pressure(c), moving.pressure(c));
            assert!(
                (a - b).abs() <= 1e-6 * peak,
                "{c:?}: fixed {a}, scrolled {b}"
            );
            compared += 1;
        }
    }
    assert!(compared > 150 * 150);
}

/// After any scroll the material and every coefficient equal a fresh build at
/// the new origin, so only strips and sponge bands needed rebuilding.
#[test]
fn scroll_rebuilds_exactly_what_a_fresh_window_has() {
    let world = fixtures::scattered_rocks();
    let pal = MaterialPalette::default();
    let params = FdtdParams {
        sponge_width: 8,
        ..Default::default()
    };
    let n = 64;
    let mut g = WaveGrid::with_world(n, CellCoord::new(5, -9), &pal, params, &world);
    for d in [
        (1, 0),
        (0, -1),
        (3, 2),
        (-7, 0),
        (0, 12),
        (-1, -1),
        (30, -30),
        (200, 0),
        (-5, 64),
    ] {
        let o = CellCoord::new(g.origin().0.x + d.0, g.origin().0.y + d.1);
        g.scroll_to(o, &world);
        let fresh = WaveGrid::with_world(n, o, &pal, params, &world);
        assert_eq!(g.material, fresh.material, "material after {d:?}");
        assert_eq!(g.coef_k, fresh.coef_k, "k after {d:?}");
        assert_eq!(g.coef_damp, fresh.coef_damp, "damp after {d:?}");
        assert_eq!(g.coef_inv, fresh.coef_inv, "inv after {d:?}");
    }
}

/// Scrolling clears the field in the strips that wrap around.
#[test]
fn scroll_clears_wrapped_strips() {
    let world = fixtures::open_water();
    let mut g = WaveGrid::new(
        32,
        CellCoord::new(0, 0),
        &MaterialPalette::default(),
        FdtdParams {
            sponge_width: 4,
            ..Default::default()
        },
    );
    for y in 0..32 {
        for x in 0..32 {
            g.set_pressure(CellCoord::new(x, y), 1.0, 1.0);
        }
    }
    g.scroll_to(CellCoord::new(3, -2), &world);
    for y in -2..30 {
        for x in 3..35 {
            let c = CellCoord::new(x, y);
            let kept = (0..32).contains(&x) && (0..32).contains(&y);
            assert_eq!(g.pressure(c), if kept { 1.0 } else { 0.0 }, "{c:?}");
        }
    }
}

fn run_scene(par: bool) -> WaveGrid {
    let world = fixtures::scattered_rocks();
    let mut g = WaveGrid::with_world(
        128,
        CellCoord::new(-64, -64),
        &MaterialPalette::default(),
        FdtdParams::default(),
        &world,
    );
    for t in 0..300 {
        if t % 50 == 0 {
            g.begin_frame();
        }
        if t == 120 {
            g.scroll_to(CellCoord::new(-61, -66), &world);
        }
        let em = pulse_emitters(t);
        #[cfg(feature = "rayon")]
        if par {
            g.step_par(&timing(), &em);
            continue;
        }
        let _ = par;
        g.step(&timing(), &em);
    }
    g
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

/// Deterministic: two runs produce bit-identical buffers.
#[test]
fn two_runs_are_bit_identical() {
    let a = run_scene(false);
    let b = run_scene(false);
    assert!(a.max_abs() > 0.0);
    assert_eq!(bits(a.p()), bits(b.p()));
    assert_eq!(bits(a.p_prev()), bits(b.p_prev()));
    assert_eq!(bits(a.envelope()), bits(b.envelope()));
}

/// The rayon path matches the canonical serial path bit for bit, for any thread count.
#[cfg(feature = "rayon")]
#[test]
fn step_par_matches_step_bitwise_for_any_thread_count() {
    let serial = run_scene(false);
    for threads in [1, 2, 3, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("thread pool");
        let par = pool.install(|| run_scene(true));
        assert_eq!(bits(serial.p()), bits(par.p()), "{threads} threads");
        assert_eq!(
            bits(serial.p_prev()),
            bits(par.p_prev()),
            "{threads} threads"
        );
        assert_eq!(
            bits(serial.envelope()),
            bits(par.envelope()),
            "{threads} threads"
        );
        assert_eq!(serial.max_abs().to_bits(), par.max_abs().to_bits());
    }
}

/// Quiescence: a quiet field with no active source skips the step without
/// touching any buffer; a source wakes it up; a decayed pulse goes quiet again.
#[test]
fn quiet_field_skips_steps() {
    let params = FdtdParams {
        sponge_width: 8,
        ..Default::default()
    };
    let mut g = WaveGrid::new(
        48,
        CellCoord::new(0, 0),
        &MaterialPalette::default(),
        params,
    );
    assert_eq!(g.step(&timing(), &[]), StepOutcome::Skipped);
    let silent = GpuEmitter {
        amplitude: 0.0,
        ..emitter_at(CellCoord::new(24, 24), 0.0, 2.0)
    };
    assert_eq!(g.step(&timing(), &[silent]), StepOutcome::Skipped);
    assert_eq!(
        g.step(&timing(), &[emitter_at(CellCoord::new(24, 24), 1.0, 2.0)]),
        StepOutcome::Stepped
    );
    assert!(!g.is_quiet());
    let mut steps = 0;
    while g.step(&timing(), &[]) == StepOutcome::Stepped {
        steps += 1;
        assert!(steps < 20_000, "pulse never decayed below epsilon");
    }
    let snapshot = (bits(g.p()), bits(g.p_prev()), bits(g.envelope()));
    for _ in 0..10 {
        assert_eq!(g.step(&timing(), &[]), StepOutcome::Skipped);
    }
    assert_eq!(
        snapshot,
        (bits(g.p()), bits(g.p_prev()), bits(g.envelope()))
    );
}

// ---------------------------------------------------------------------------
// Unit tests of the pieces.
// ---------------------------------------------------------------------------

#[test]
fn solid_cells_hold_zero_and_sources_skip_them() {
    let world = fixtures::straight_wall(16, MaterialId::Rock);
    let mut g = WaveGrid::with_world(
        32,
        CellCoord::new(0, 0),
        &MaterialPalette::default(),
        FdtdParams {
            sponge_width: 2,
            ..Default::default()
        },
        &world,
    );
    // An emitter straddling the wall face.
    let em = [emitter_at(CellCoord::new(16, 16), 1.0, 4.0)];
    for _ in 0..40 {
        g.step(&timing(), &em);
    }
    assert!(g.pressure(CellCoord::new(15, 16)).abs() > 0.0);
    for (i, c) in g.material().iter().enumerate() {
        if c.density > 0 {
            assert_eq!(g.p()[i], 0.0, "solid cell {:?}", g.world_of(i));
            assert_eq!(g.envelope()[i], 0.0);
        }
    }
    // Direct writes to solid cells are ignored.
    g.set_pressure(CellCoord::new(20, 3), 5.0, 5.0);
    assert_eq!(g.pressure(CellCoord::new(20, 3)), 0.0);
}

#[test]
fn soft_source_adds_cone_falloff_once() {
    let mut g = WaveGrid::new(
        32,
        CellCoord::new(0, 0),
        &lossless_water(),
        FdtdParams {
            sponge_width: 2,
            ..Default::default()
        },
    );
    let em = GpuEmitter {
        pos: Vec2::new(10.5, 10.5),
        amplitude: 2.0,
        radius: 2.0,
    };
    g.step(&timing(), &[em]);
    // Field was at rest, so p_next is exactly the source term.
    assert_eq!(g.pressure(CellCoord::new(10, 10)), 2.0);
    assert_eq!(g.pressure(CellCoord::new(11, 10)), 2.0 * 0.5);
    assert_eq!(g.pressure(CellCoord::new(12, 10)), 0.0);
    let diag = 2.0 * (1.0 - 2f32.sqrt() / 2.0);
    assert_eq!(g.pressure(CellCoord::new(11, 11)), diag);
    let total: f32 = g.p().iter().sum();
    assert!(total > 2.0 && total < 2.0 + 4.0 + 4.0 * diag + 0.01);
}

#[test]
fn envelope_tracks_max_and_begin_frame_zeroes() {
    let mut g = WaveGrid::new(
        32,
        CellCoord::new(0, 0),
        &MaterialPalette::default(),
        FdtdParams {
            sponge_width: 2,
            ..Default::default()
        },
    );
    let c = CellCoord::new(16, 16);
    g.step(&timing(), &[emitter_at(c, -3.0, 1.0)]);
    assert_eq!(g.envelope_at(c), 3.0);
    for _ in 0..5 {
        g.step(&timing(), &[]);
    }
    assert_eq!(g.envelope_at(c), 3.0, "envelope keeps the frame max");
    for (e, p) in g.envelope().iter().zip(g.p()) {
        assert!(*e >= p.abs());
    }
    g.begin_frame();
    assert!(g.envelope().iter().all(|e| *e == 0.0));
}

#[test]
fn sponge_profile_is_quadratic_on_the_logical_edge() {
    let params = FdtdParams {
        sponge_width: 4,
        sponge_max: 0.8,
        ..Default::default()
    };
    let n = 16;
    let origin = CellCoord::new(5, -3);
    let g = WaveGrid::new(n, origin, &MaterialPalette::default(), params);
    let at = |lx: i32, ly: i32| {
        let i = CellCoord::new(origin.0.x + lx, origin.0.y + ly).toroidal_index(n);
        g.sponge(i % n as usize, i / n as usize)
    };
    assert_eq!(at(0, 8), 0.8);
    assert_eq!(at(15, 8), 0.8);
    assert_eq!(at(1, 8), 0.8 * (0.75 * 0.75));
    assert_eq!(at(3, 8), 0.8 * (0.25 * 0.25));
    assert_eq!(at(4, 8), 0.0);
    assert_eq!(at(8, 8), 0.0);
    assert_eq!(at(8, 13), 0.8 * (0.5 * 0.5));
    assert_eq!(at(8, 14), 0.8 * (0.75 * 0.75));
    assert_eq!(at(1, 0), 0.8, "corner takes the deeper axis");
}

#[test]
fn index_and_world_round_trip() {
    let g = WaveGrid::new(
        16,
        CellCoord::new(-37, 1000),
        &MaterialPalette::default(),
        FdtdParams {
            sponge_width: 2,
            ..Default::default()
        },
    );
    for idx in 0..256 {
        let c = g.world_of(idx);
        assert!(g.contains(c));
        assert_eq!(g.index_of(c), Some(idx));
    }
    assert_eq!(g.index_of(CellCoord::new(-38, 1000)), None);
    assert_eq!(g.index_of(CellCoord::new(-37 + 16, 1000)), None);
}

#[test]
fn set_cell_matches_fresh_build() {
    let pal = MaterialPalette::default();
    let params = FdtdParams {
        sponge_width: 3,
        ..Default::default()
    };
    let mut g = WaveGrid::new(16, CellCoord::new(0, 0), &pal, params);
    let edits = [
        (CellCoord::new(5, 5), Cell::solid(MaterialId::Metal)),
        (CellCoord::new(0, 7), Cell::solid(MaterialId::Silt)),
        (CellCoord::new(15, 7), Cell::solid(MaterialId::Rock)),
        (CellCoord::new(5, 5), Cell::WATER),
        (
            CellCoord::new(6, 5),
            Cell {
                material: 1,
                density: 200,
            },
        ),
    ];
    for (c, cell) in edits {
        g.set_cell(c, cell);
    }
    let world = |c: CellCoord| {
        edits
            .iter()
            .rev()
            .find(|(e, _)| *e == c)
            .map_or(Cell::WATER, |(_, cell)| *cell)
    };
    let fresh = WaveGrid::with_world(16, CellCoord::new(0, 0), &pal, params, &world);
    assert_eq!(g.material, fresh.material);
    assert_eq!(g.coef_k, fresh.coef_k);
    assert_eq!(g.coef_damp, fresh.coef_damp);
    assert_eq!(g.coef_inv, fresh.coef_inv);
}

#[test]
fn courant_change_rebuilds_wall_coefficients() {
    let world = fixtures::straight_wall(8, MaterialId::Silt);
    let pal = MaterialPalette::default();
    let params = FdtdParams {
        sponge_width: 2,
        ..Default::default()
    };
    let mut g = WaveGrid::with_world(16, CellCoord::new(0, 0), &pal, params, &world);
    let i = CellCoord::new(7, 8).toroidal_index(16);
    let before = g.coef_damp[i];
    let slow = WaveTiming {
        courant: 0.3,
        ..Default::default()
    };
    g.step(&slow, &[emitter_at(CellCoord::new(4, 8), 1.0, 1.0)]);
    assert_ne!(g.coef_damp[i], before);
    assert_eq!(
        g.gpu_palette(),
        &GpuPalette::build(&pal, 0.3, params.wall_ref_wavelength_cells)
    );
}

#[test]
fn sim_params_mirror_the_grid() {
    let g = WaveGrid::new(
        64,
        CellCoord::new(-3, 4),
        &MaterialPalette::default(),
        FdtdParams::default(),
    );
    let sp = g.sim_params(&timing(), 7, 2, 5);
    assert_eq!(sp.window_origin, glam::IVec2::new(-3, 4));
    assert_eq!(sp.grid_size, 64);
    assert_eq!(sp.courant_sq, 0.25);
    assert_eq!(sp.sponge_width, 24);
    assert_eq!(sp.sponge_max, FdtdParams::default().sponge_max);
    assert_eq!(sp.solid_density_min, 128);
    assert_eq!((sp.frame, sp.substep, sp.emitter_count), (7, 2, 5));
}

#[test]
fn fdtd_params_round_trip_through_ron_with_defaults() {
    let p = FdtdParams::default();
    let text = ron::to_string(&p).expect("serialise");
    let back: FdtdParams = ron::from_str(&text).expect("parse");
    assert_eq!(p, back);
    let partial: FdtdParams = ron::from_str("(sponge_width: 16)").expect("parse partial");
    assert_eq!(partial.sponge_width, 16);
    assert_eq!(partial.sponge_max, p.sponge_max);
}

/// An impulse (non-zero-sum source) leaves a uniform DC offset that never
/// decays; the field still counts as quiet once it stops moving.
#[test]
fn resting_dc_offset_is_quiet() {
    let mut g = WaveGrid::new(
        24,
        CellCoord::new(0, 0),
        &MaterialPalette::default(),
        FdtdParams {
            sponge_width: 4,
            ..Default::default()
        },
    );
    g.step(&timing(), &[emitter_at(CellCoord::new(12, 12), 1.0, 2.0)]);
    let mut steps = 0;
    while g.step(&timing(), &[]) == StepOutcome::Stepped {
        steps += 1;
        assert!(steps < 50_000);
    }
    assert!(
        g.max_abs() > g.params().quiet_epsilon,
        "expected a DC level, got {}",
        g.max_abs()
    );
    assert!(g.max_delta() < g.params().quiet_epsilon);
}

/// A displaced field at rest (p == p_prev) is not quiet: it must start moving.
#[test]
fn displaced_field_at_rest_is_stepped() {
    let mut g = WaveGrid::new(
        24,
        CellCoord::new(0, 0),
        &MaterialPalette::default(),
        FdtdParams {
            sponge_width: 4,
            ..Default::default()
        },
    );
    g.set_pressure(CellCoord::new(12, 12), 1.0, 1.0);
    assert_eq!(g.step(&timing(), &[]), StepOutcome::Stepped);
    assert!(g.pressure(CellCoord::new(13, 12)) > 0.0);
    assert_eq!(g.step(&timing(), &[]), StepOutcome::Stepped);
}

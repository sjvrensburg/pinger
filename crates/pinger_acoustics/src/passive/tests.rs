use super::*;
use approx::assert_abs_diff_eq;
use pinger_core::{Band, EmissionKind, PingKind, TrenchPos};

const DT: f32 = 1.0 / 60.0;
const ROCK: f32 = 0.92;
const SILT: f32 = 0.25;

fn tuning() -> PassiveTuning {
    PassiveTuning::default()
}

/// Ticks per full turn at the default period.
fn turn_ticks(t: &PassiveTuning) -> u64 {
    (t.period_s / DT).round() as u64
}

/// Power sum of levels, dB.
fn sum_db(levels: &[f32]) -> f32 {
    let p: f64 = levels
        .iter()
        .map(|&l| 10f64.powf(f64::from(l) / 10.0))
        .sum();
    (10.0 * p.log10()) as f32
}

fn sound(kind: EmissionKind, level: f32, t: f64, duration_s: f32) -> Emission {
    Emission {
        kind,
        pos: TrenchPos::new(0.0, 0.0, 3040.0),
        t,
        source_level_db: level,
        band: Band::Low,
        duration_s,
        directivity: None,
    }
}

/// The default noise model's continuous sources at effective throttle
/// `throttle` (scrubber 95, heater 90, thrusters 100 + 25·|throttle|).
fn running(throttle: f32, t: f64) -> Vec<Emission> {
    vec![
        sound(EmissionKind::Scrubber, 95.0, t, DT),
        sound(EmissionKind::HeaterTick, 90.0, t, DT),
        sound(EmissionKind::Thrusters, 100.0 + 25.0 * throttle, t, DT),
    ]
}

/// Run `ticks` steps from tick `from` (1-based), sub at `origin`, with the
/// sounds `noise(t)` each tick.
fn run(
    sweep: &mut PassiveSweep,
    from: u64,
    ticks: u64,
    origin: Vec2,
    seed: u64,
    cell: &impl Fn(IVec2) -> Option<f32>,
    t: &PassiveTuning,
    noise: &dyn Fn(f64) -> Vec<Emission>,
) -> SweepTick {
    let mut total = SweepTick::default();
    for tick in from..from + ticks {
        let now_s = (tick - 1) as f64 * f64::from(DT);
        let sounds = noise(now_s);
        let out = sweep.step(
            &SweepInput {
                tick,
                dt: DT,
                now_s,
                origin,
                seed: Seed(seed),
                own_sounds: &sounds,
            },
            cell,
            t,
        );
        total.rays += out.rays;
        total.painted += out.painted;
    }
    total
}

fn quiet(t: f64) -> Vec<Emission> {
    running(0.0, t)
}

/// Solid everywhere at least `r` cells (by cell centre) from the origin cell
/// `(0, 0)`'s centre, with reflectivity `refl`.
fn ring(r: f32, refl: f32) -> impl Fn(IVec2) -> Option<f32> {
    move |c: IVec2| ((c.as_vec2() + 0.5).length() >= r).then_some(refl)
}

#[test]
fn range_falls_linearly_in_db_from_quiet_to_deaf() {
    let t = tuning();
    let idle = sum_db(&[95.0, 90.0, 100.0]);
    assert!((101.0..102.0).contains(&idle), "idle {idle}");
    assert_eq!(t.range_m(idle), 30.0, "sitting still gives the full range");
    let half = sum_db(&[95.0, 90.0, 112.5]);
    assert_abs_diff_eq!(t.range_m(half), 20.0, epsilon = 0.6);
    let full = sum_db(&[95.0, 90.0, 125.0]);
    assert_abs_diff_eq!(t.range_m(full), 9.0, epsilon = 0.6);
    // Clamped at both ends; silence is quiet, NaN is deaf.
    assert_eq!(t.range_m(f32::NEG_INFINITY), 30.0);
    assert_eq!(t.range_m(60.0), 30.0);
    assert_eq!(t.range_m(130.0), 4.0);
    assert_eq!(t.range_m(190.0), 4.0);
    assert_eq!(t.range_m(f32::NAN), 4.0);
    // Linear in dB between.
    assert_abs_diff_eq!(t.range_m(116.0), 17.0, epsilon = 1e-4);
    // Grain grows with masking, with a quiet floor.
    assert_eq!(t.dropout(idle), t.dropout_quiet);
    assert!(t.dropout_quiet > 0.0 && t.jitter_quiet_m > 0.0);
    assert!(t.dropout(full) > t.dropout(half) && t.dropout(half) > t.dropout(idle));
    assert!(t.jitter_m(full) > t.jitter_m(half) && t.jitter_m(half) > t.jitter_m(idle));
}

#[test]
fn own_noise_sums_continuous_sources_and_holds_impulses_for_their_duration() {
    let mut n = OwnNoise::default();
    assert_eq!(n.level_db(0.0, &[]), f32::NEG_INFINITY);
    let idle = n.level_db(0.0, &quiet(0.0));
    assert_abs_diff_eq!(idle, sum_db(&[95.0, 90.0, 100.0]), epsilon = 1e-4);
    // A Tick ping (150 dB, 0.05 s) at the start of tick 10 deafens ticks 10..=12.
    let t10 = 9.0 * f64::from(DT);
    let ping = sound(EmissionKind::Ping(PingKind::Tick), 150.0, t10, 0.05);
    let mut sounds = quiet(t10);
    sounds.push(ping);
    let mut levels = vec![n.level_db(t10, &sounds)];
    for k in 1..5 {
        let now = t10 + f64::from(k as f32 * DT);
        levels.push(n.level_db(now, &quiet(now)));
    }
    for l in &levels[..3] {
        assert!(*l > 149.9, "{levels:?}");
    }
    for l in &levels[3..] {
        assert_abs_diff_eq!(*l, idle, epsilon = 1e-4);
    }
    assert_eq!(n.impulses(), 0, "the ping is forgotten once over");
    // A continuous source counts only on its tick.
    assert_eq!(n.level_db(1.0, &[]), f32::NEG_INFINITY);
}

#[test]
fn an_own_ping_briefly_shrinks_the_range() {
    let t = tuning();
    let mut s = PassiveSweep::new();
    let ping_tick = 5u64;
    let noise = |now: f64| {
        let mut v = quiet(now);
        if (now - (ping_tick - 1) as f64 * f64::from(DT)).abs() < 1e-9 {
            v.push(sound(EmissionKind::Ping(PingKind::Pulse), 190.0, now, 0.15));
        }
        v
    };
    let cell = |_: IVec2| None;
    let mut ranges = Vec::new();
    for tick in 1..=20 {
        run(&mut s, tick, 1, Vec2::ZERO, 1, &cell, &t, &noise);
        ranges.push(s.range_m());
    }
    // 0.15 s = 9 ticks of deafness from tick 5.
    assert_eq!(ranges[3], 30.0);
    assert!(
        ranges[4..13].iter().all(|&r| r == t.min_range_m),
        "{ranges:?}"
    );
    assert_eq!(ranges[13], 30.0);
}

#[test]
fn first_hit_finds_the_wall_entry_exactly() {
    let wall = |c: IVec2| (c.x >= 10).then_some(ROCK);
    let east = first_hit(
        Vec2::new(0.5, 0.5),
        std::f32::consts::FRAC_PI_2,
        30.0,
        &wall,
    )
    .expect("wall to the east");
    assert_abs_diff_eq!(east.distance_m, 9.5, epsilon = 1e-4);
    assert_eq!(east.reflection, ROCK);
    assert!(
        first_hit(Vec2::new(0.5, 0.5), 0.0, 30.0, &wall).is_none(),
        "north is open"
    );
    assert!(
        first_hit(Vec2::new(0.5, 0.5), std::f32::consts::FRAC_PI_2, 9.0, &wall).is_none(),
        "out of range"
    );
    // North-east at 45°: enters x = 10 at 9.5·√2.
    let ne = first_hit(
        Vec2::new(0.5, 0.5),
        std::f32::consts::FRAC_PI_4,
        30.0,
        &wall,
    )
    .expect("diagonal hit");
    assert_abs_diff_eq!(ne.distance_m, 9.5 * 2f32.sqrt(), epsilon = 1e-3);
    // Starting inside rock hits at once.
    let inside = first_hit(Vec2::new(12.5, 0.5), 0.0, 30.0, &wall).expect("inside");
    assert_eq!(inside.distance_m, 0.0);
}

#[test]
fn one_turn_casts_every_ray_once_clockwise_from_north() {
    let t = tuning();
    let mut s = PassiveSweep::new();
    assert_eq!(s.bearing(), 0.0);
    let cell = |_: IVec2| None;
    let out = run(
        &mut s,
        1,
        turn_ticks(&t) / 4,
        Vec2::ZERO,
        1,
        &cell,
        &t,
        &quiet,
    );
    // A quarter turn: the beam points east (clockwise from north).
    assert_abs_diff_eq!(s.bearing(), std::f32::consts::FRAC_PI_2, epsilon = 1e-4);
    let rest = run(
        &mut s,
        1 + turn_ticks(&t) / 4,
        turn_ticks(&t) - turn_ticks(&t) / 4,
        Vec2::ZERO,
        1,
        &cell,
        &t,
        &quiet,
    );
    // Every ray once (the f32 tick is a hair over 1/60 s, so the turn can
    // just reach ray 0 again).
    let rays = out.rays + rest.rays;
    assert!(
        (t.rays_per_turn..=t.rays_per_turn + 1).contains(&rays),
        "{rays}"
    );
    assert_eq!(out.painted + rest.painted, 0, "open water paints nothing");
}

#[test]
fn walls_are_painted_within_a_turn_and_nothing_behind_them() {
    let t = tuning();
    // A wall 2 cells thick at x = 10..12 and another, hidden, at x >= 20.
    let cell = |c: IVec2| (c.x >= 10 && c.x < 12 || c.x >= 20).then_some(ROCK);
    let mut s = PassiveSweep::new();
    let origin = Vec2::new(0.5, 0.5);
    let out = run(&mut s, 1, turn_ticks(&t), origin, 7, &cell, &t, &quiet);
    assert!(out.painted > 20, "{out:?}");
    let jitter = t.jitter_quiet_m + 1e-4;
    for d in s.dots() {
        assert!(
            (d.pos.x - 10.0).abs() <= jitter,
            "dot at {:?} is not on the near wall",
            d.pos
        );
        assert!((d.pos - origin).length() <= t.full_range_m + jitter);
    }
    // About (1 − dropout) of the rays that reach the wall within range paint.
    let reach = (0..t.rays_per_turn)
        .filter(|&i| {
            let b = i as f32 / t.rays_per_turn as f32 * TAU;
            first_hit(origin, b, t.full_range_m, &cell).is_some()
        })
        .count() as f32;
    let share = out.painted as f32 / reach;
    assert!(
        (share - (1.0 - t.dropout_quiet)).abs() < 0.12,
        "share {share}"
    );
}

#[test]
fn dots_lie_only_within_the_range() {
    let t = tuning();
    // Walls all round at 40 m: beyond the full range, nothing is painted.
    let mut s = PassiveSweep::new();
    let out = run(
        &mut s,
        1,
        turn_ticks(&t),
        Vec2::splat(0.5),
        3,
        &ring(40.0, ROCK),
        &t,
        &quiet,
    );
    assert_eq!(out.painted, 0);
    // At 25 m: painted, all at the wall.
    let out = run(
        &mut s,
        1,
        turn_ticks(&t),
        Vec2::splat(0.5),
        3,
        &ring(25.0, ROCK),
        &t,
        &quiet,
    );
    assert!(out.painted > 100, "{out:?}");
    for d in s.dots() {
        let r = (d.pos - Vec2::splat(0.5)).length();
        assert!((23.0..=26.5).contains(&r), "dot at {r} m");
    }
    // At full throttle (≈ 9 m) the same walls at 25 m are out of range.
    let full = |now: f64| running(1.0, now);
    let mut s = PassiveSweep::new();
    let out = run(
        &mut s,
        1,
        turn_ticks(&t),
        Vec2::splat(0.5),
        3,
        &ring(25.0, ROCK),
        &t,
        &full,
    );
    assert_eq!(out.painted, 0);
    assert_abs_diff_eq!(s.range_m(), 9.0, epsilon = 0.6);
    // ... while walls at 6 m are painted, grainier (more dropout).
    let out_near = run(
        &mut s,
        1,
        turn_ticks(&t),
        Vec2::splat(0.5),
        3,
        &ring(6.0, ROCK),
        &t,
        &full,
    );
    let mut q = PassiveSweep::new();
    let out_quiet = run(
        &mut q,
        1,
        turn_ticks(&t),
        Vec2::splat(0.5),
        3,
        &ring(6.0, ROCK),
        &t,
        &quiet,
    );
    assert!(out_near.painted > 0);
    assert!(
        out_near.painted < out_quiet.painted,
        "{out_near:?} vs {out_quiet:?}"
    );
}

#[test]
fn dots_fade_linearly_and_are_gone_after_fade_s() {
    let t = tuning();
    let mut s = PassiveSweep::new();
    let wall = ring(15.0, ROCK);
    // Paint for 1 s, then only open water (the sub "moves away").
    run(&mut s, 1, 60, Vec2::splat(0.5), 5, &wall, &t, &quiet);
    let painted: Vec<SweepDot> = s.dots().copied().collect();
    assert!(!painted.is_empty());
    let d = painted[0];
    assert_eq!(d.persistence(d.tick, DT, t.fade_s), d.strength);
    let half = d.tick + (t.fade_s / 2.0 / DT).round() as u64;
    assert_abs_diff_eq!(
        d.persistence(half, DT, t.fade_s),
        d.strength * 0.5,
        epsilon = 1e-5
    );
    let fade_ticks = (t.fade_s / DT).round() as u64;
    assert_eq!(d.persistence(d.tick + fade_ticks, DT, t.fade_s), 0.0);

    let open = |_: IVec2| None;
    let last_paint = painted.iter().map(|d| d.tick).max().expect("dots");
    // Ticks 61..=last_paint + fade_ticks.
    let until_gone = last_paint + fade_ticks - 60;
    run(
        &mut s,
        61,
        until_gone,
        Vec2::splat(0.5),
        5,
        &open,
        &t,
        &quiet,
    );
    assert_eq!(
        s.dot_count(),
        0,
        "every dot is gone fade_s after it was painted"
    );
    // One tick earlier the newest were still there (faint).
    let mut early = PassiveSweep::new();
    run(&mut early, 1, 60, Vec2::splat(0.5), 5, &wall, &t, &quiet);
    run(
        &mut early,
        61,
        until_gone - 1,
        Vec2::splat(0.5),
        5,
        &open,
        &t,
        &quiet,
    );
    assert!(early.dot_count() > 0);
}

#[test]
fn softer_materials_paint_dimmer() {
    let t = tuning();
    let mean = |refl: f32| {
        let mut s = PassiveSweep::new();
        run(
            &mut s,
            1,
            turn_ticks(&t),
            Vec2::splat(0.5),
            11,
            &ring(15.0, refl),
            &t,
            &quiet,
        );
        let n = s.dot_count() as f32;
        assert!(n > 100.0);
        s.dots().map(|d| d.strength).sum::<f32>() / n
    };
    let (rock, silt, metal) = (mean(ROCK), mean(SILT), mean(0.98));
    assert!(silt < 0.6 * rock, "silt {silt} rock {rock}");
    assert!(metal > rock, "metal {metal} rock {rock}");
    assert!(rock <= t.dot_brightness * (1.0 + t.brightness_jitter));
}

#[test]
fn the_same_seed_and_inputs_give_bit_identical_dots() {
    let t = tuning();
    let go = |seed: u64| {
        let mut s = PassiveSweep::new();
        let mut origin = Vec2::new(0.5, 0.5);
        for tick in 1..=900 {
            origin.x += 0.01;
            run(&mut s, tick, 1, origin, seed, &ring(18.0, ROCK), &t, &quiet);
        }
        let mut h = StableHasher::new();
        s.hash_into(&mut h);
        (s, h.finish())
    };
    let (a, ha) = go(42);
    let (b, hb) = go(42);
    assert_eq!(a, b);
    assert_eq!(ha, hb);
    let bits = |s: &PassiveSweep| -> Vec<u32> {
        s.dots()
            .flat_map(|d| [d.pos.x.to_bits(), d.pos.y.to_bits(), d.strength.to_bits()])
            .collect()
    };
    assert_eq!(bits(&a), bits(&b));
    let (c, hc) = go(43);
    assert_ne!(bits(&a), bits(&c), "another seed, other grain");
    assert_ne!(ha, hc);
}

#[test]
fn the_dot_buffer_is_bounded() {
    let t = PassiveTuning {
        dropout_quiet: 0.0,
        ..tuning()
    };
    let mut s = PassiveSweep::new();
    run(
        &mut s,
        1,
        3 * turn_ticks(&t),
        Vec2::splat(0.5),
        2,
        &ring(10.0, ROCK),
        &t,
        &quiet,
    );
    let fresh = (t.fade_s / t.period_s * t.rays_per_turn as f32).ceil() as usize + 2;
    assert!(s.dot_count() <= fresh, "{} dots", s.dot_count());
    assert!(s.dot_count() <= t.rays_per_turn as usize);
}

#[test]
fn validate_rejects_bad_values() {
    assert_eq!(tuning().validate(), Ok(()));
    let bad = [
        PassiveTuning {
            fade_s: 12.0,
            ..tuning()
        },
        PassiveTuning {
            fade_s: 0.0,
            ..tuning()
        },
        PassiveTuning {
            period_s: 0.0,
            ..tuning()
        },
        PassiveTuning {
            full_range_m: -1.0,
            ..tuning()
        },
        PassiveTuning {
            min_range_m: -1.0,
            ..tuning()
        },
        PassiveTuning {
            min_range_m: 31.0,
            ..tuning()
        },
        PassiveTuning {
            deaf_db: 102.0,
            ..tuning()
        },
        PassiveTuning {
            deaf_db: 90.0,
            ..tuning()
        },
        PassiveTuning {
            dropout_quiet: 1.5,
            ..tuning()
        },
        PassiveTuning {
            dropout_deaf: 0.1,
            ..tuning()
        },
        PassiveTuning {
            jitter_quiet_m: -0.1,
            ..tuning()
        },
        PassiveTuning {
            jitter_deaf_m: 0.1,
            ..tuning()
        },
        PassiveTuning {
            dot_brightness: -0.1,
            ..tuning()
        },
        PassiveTuning {
            dot_brightness: f32::NAN,
            ..tuning()
        },
        PassiveTuning {
            rays_per_turn: 0,
            ..tuning()
        },
        PassiveTuning {
            rays_per_turn: MAX_RAYS_PER_TURN + 1,
            ..tuning()
        },
        PassiveTuning {
            full_range_m: MAX_RANGE_M + 1.0,
            ..tuning()
        },
    ];
    for t in bad {
        assert!(t.validate().is_err(), "{t:?}");
    }
    // Off (brightness 0) is valid.
    let off = PassiveTuning {
        dot_brightness: 0.0,
        sweep_line_brightness: 0.0,
        ..tuning()
    };
    assert_eq!(off.validate(), Ok(()));
}

#[test]
fn tuning_round_trips_through_ron_and_partial_files_default() {
    let t = tuning();
    let text = ron::to_string(&t).expect("serialise");
    assert_eq!(ron::from_str::<PassiveTuning>(&text).expect("parse"), t);
    let partial: PassiveTuning = ron::from_str("(period_s: 12.0)").expect("partial");
    assert_eq!(partial.period_s, 12.0);
    assert_eq!(partial.full_range_m, t.full_range_m);
}

#[test]
fn shipped_ron_parses_and_validates() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/tuning/passive.ron"
    );
    let text = std::fs::read_to_string(path).expect("assets/tuning/passive.ron");
    let shipped: PassiveTuning = ron::from_str(&text).expect("parse passive.ron");
    assert_eq!(shipped.validate(), Ok(()));
}

/// Cost per tick with every ray hitting a wall within range (the worst
/// case). `cargo test --release -p pinger_acoustics -- --ignored perf_passive --nocapture`
#[test]
#[ignore = "timing; run in --release"]
fn perf_passive_step() {
    let t = tuning();
    let mut s = PassiveSweep::new();
    let wall = ring(25.0, ROCK);
    let ticks = 6000u64;
    let start = std::time::Instant::now();
    let out = run(&mut s, 1, ticks, Vec2::splat(0.5), 1, &wall, &t, &quiet);
    let per_tick = start.elapsed().as_secs_f64() / ticks as f64;
    println!(
        "passive sweep: {:.2} us per tick, {} rays and {} dots per turn, {} live",
        per_tick * 1e6,
        out.rays / 10,
        out.painted / 10,
        s.dot_count()
    );
}

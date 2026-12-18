use super::*;
use crate::timing::PLAYTEST_RANGE_MPS;
use approx::assert_abs_diff_eq;
use glam::{Vec2, Vec3};
use pinger_core::{EmissionKind, PingKind};
use pinger_trench::fixtures::{TEST_SECTOR_THERMOCLINE_M, shared_test_sector};
use pinger_vessel::NoiseTuning;
use proptest::prelude::*;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

const Z: f32 = 3040.0;

fn tuning() -> LedgerTuning {
    LedgerTuning::default()
}

fn emission(kind: EmissionKind, level: f32, band: Band, pos: TrenchPos) -> Emission {
    Emission {
        kind,
        pos,
        t: 10.0,
        source_level_db: level,
        band,
        duration_s: 1.0 / 60.0,
        directivity: None,
    }
}

fn open_env<'a>(thermoclines: &'a [Thermocline], sofar: &'a [SofarChannel]) -> AcousticEnv<'a> {
    AcousticEnv {
        field: &OpenWater,
        thermoclines,
        sofar,
        timing: WaveTiming::default(),
    }
}

fn default_listener(pos: TrenchPos) -> Listener {
    Listener::new(pos, &tuning().default_listener)
}

fn thermo(depth_m: f32, energy_loss: f32) -> Thermocline {
    Thermocline {
        depth_m,
        energy_loss,
    }
}

/// Solid rock for `x` in `[x0, x1]`, water elsewhere.
struct Slab {
    x0: f32,
    x1: f32,
}

impl OcclusionField for Slab {
    fn solid_fraction(&self, p: TrenchPos) -> f32 {
        if (self.x0..=self.x1).contains(&p.x) {
            1.0
        } else {
            0.0
        }
    }
}

// --- acceptance (plan P3-01), against the shipped defaults -------------------

struct Case {
    name: &'static str,
    level_db: f32,
    band: Band,
    /// Listener offset from the emitter (x, z), metres; the emitter is at depth `from_z`.
    from_z: f32,
    dx: f32,
    to_z: f32,
    thermoclines: &'static [(f32, f32)],
    audible: bool,
}

#[test]
fn acceptance_table() {
    let noise = NoiseTuning::default();
    let scrubber = noise.scrubber;
    let thrust = noise.thruster_level_db(1.0);
    // A loud low source: the level and band the Pulse had (dropped by Q258).
    let (loud_db, loud_band) = (150.0, Band::Low);
    assert_eq!(scrubber.band, Band::Low);
    let th = TEST_SECTOR_THERMOCLINE_M;
    let cases = [
        Case {
            name: "scrubber @ 100 m",
            level_db: scrubber.level_db,
            band: scrubber.band,
            from_z: Z,
            dx: 100.0,
            to_z: Z,
            thermoclines: &[],
            audible: false,
        },
        Case {
            name: "full thrust @ 100 m",
            level_db: thrust,
            band: noise.thrusters.band,
            from_z: Z,
            dx: 100.0,
            to_z: Z,
            thermoclines: &[],
            audible: true,
        },
        // Q220 (2026-12-14): the loud source is 150 dB, no longer
        // 190, so the thermocline cases run at 700 m instead of 2 km (the
        // same ~+7 dB margin on the near side).
        Case {
            name: "150 dB low @ 700 m, same side",
            level_db: loud_db,
            band: loud_band,
            from_z: th - 10.0,
            dx: 700.0,
            to_z: th - 5.0,
            thermoclines: &[(TEST_SECTOR_THERMOCLINE_M, 0.95)],
            audible: true,
        },
        Case {
            name: "150 dB low @ 700 m, across a 0.95 thermocline",
            level_db: loud_db,
            band: loud_band,
            from_z: th - 10.0,
            dx: 700.0,
            to_z: th + 10.0,
            thermoclines: &[(TEST_SECTOR_THERMOCLINE_M, 0.95)],
            audible: false,
        },
        Case {
            name: "150 dB low @ 700 m, across a 0.98 thermocline (from below)",
            level_db: loud_db,
            band: loud_band,
            from_z: th + 10.0,
            dx: 700.0,
            to_z: th - 10.0,
            thermoclines: &[(TEST_SECTOR_THERMOCLINE_M, 0.98)],
            audible: false,
        },
    ];
    let t = tuning();
    let ledger = Ledger::new(&t);
    for c in cases {
        let layers: Vec<Thermocline> = c.thermoclines.iter().map(|&(d, l)| thermo(d, l)).collect();
        let env = open_env(&layers, &[]);
        let e = emission(
            EmissionKind::Scrubber,
            c.level_db,
            c.band,
            TrenchPos::new(0.0, 0.0, c.from_z),
        );
        let listener = default_listener(TrenchPos::new(c.dx, 0.0, c.to_z));
        let rx = ledger.hear(&e, &listener, &env);
        println!(
            "{}: SL {} RL {:.2} required {:.2} margin {:+.2}",
            c.name,
            c.level_db,
            rx.received_level_db,
            rx.required_db,
            rx.margin_db()
        );
        assert_eq!(rx.audible, c.audible, "{}: {rx:?}", c.name);
        // Not on a knife edge: at least 3 dB either way.
        assert!(rx.margin_db().abs() >= 3.0, "{}: {rx:?}", c.name);
    }
}

#[test]
fn arrival_time_matches_wave_timing() {
    let t = tuning();
    let ledger = Ledger::new(&t);
    let e = emission(
        EmissionKind::Ping(PingKind::Tick),
        150.0,
        Band::High,
        TrenchPos::new(3.0, -4.0, Z),
    );
    let listener = default_listener(TrenchPos::new(33.0, 36.0, Z + 30.0));
    let r = 50.0f32.hypot(30.0) as f64;
    for speed in [
        *PLAYTEST_RANGE_MPS.start(),
        60.0,
        90.0,
        120.0,
        *PLAYTEST_RANGE_MPS.end(),
    ] {
        let timing = WaveTiming {
            sound_speed_mps: speed,
            ..WaveTiming::default()
        };
        let env = AcousticEnv {
            timing,
            ..open_env(&[], &[])
        };
        let rx = ledger.hear(&e, &listener, &env);
        assert_abs_diff_eq!(rx.loss.distance_m as f64, r, epsilon = 1e-4);
        assert_eq!(
            rx.arrival_time_s,
            e.t + f64::from(timing.travel_time(rx.loss.distance_m))
        );
        assert_abs_diff_eq!(
            rx.arrival_time_s,
            e.t + r / f64::from(speed),
            epsilon = 1e-5
        );
    }
}

#[test]
fn spreading_and_absorption() {
    let t = tuning();
    let ledger = Ledger::new(&t);
    let env = open_env(&[], &[]);
    let e = emission(
        EmissionKind::Flood,
        115.0,
        Band::Mid,
        TrenchPos::new(0.0, 0.0, Z),
    );
    let rx = ledger.hear(&e, &default_listener(TrenchPos::new(0.0, 100.0, Z)), &env);
    assert_abs_diff_eq!(rx.loss.spreading_db, 40.0, epsilon = 1e-4);
    assert_abs_diff_eq!(
        rx.loss.absorption_db,
        100.0 * t.absorption_db_per_m.mid,
        epsilon = 1e-4
    );
    assert_eq!(rx.loss.thermocline_db, 0.0);
    assert_eq!(rx.loss.cone_db, 0.0);
    assert_abs_diff_eq!(
        rx.received_level_db,
        115.0 - rx.loss.total_db(),
        epsilon = 1e-4
    );
    // Inside 1 m: no spreading gain above the source level.
    let near = ledger.hear(&e, &default_listener(TrenchPos::new(0.0, 0.5, Z)), &env);
    assert_eq!(near.loss.spreading_db, 0.0);
    assert!(near.received_level_db <= 115.0);
    // High absorbs more than Mid more than Low.
    let a = t.absorption_db_per_m;
    assert!(a.high > a.mid && a.mid > a.low);
}

#[test]
fn thermocline_crossings_use_layer_strength() {
    let sector = shared_test_sector();
    let layers = sector.volume.thermoclines();
    assert_eq!(layers.len(), 1);
    let t = tuning();
    let ledger = Ledger::new(&t);
    let env = open_env(layers, &[]);
    let e = emission(
        EmissionKind::Pump,
        120.0,
        Band::Low,
        TrenchPos::new(0.0, 0.0, 3090.0),
    );
    let below = ledger.transmission(&e, TrenchPos::new(0.0, 0.0, 3110.0), &env);
    assert_eq!(below.thermocline_crossings, 1);
    assert_abs_diff_eq!(below.thermocline_db, 13.0103, epsilon = 1e-3);
    let above = ledger.transmission(&e, TrenchPos::new(0.0, 0.0, 3010.0), &env);
    assert_eq!(above.thermocline_crossings, 0);
    assert_eq!(above.thermocline_db, 0.0);

    // Two layers, both crossed, any list order.
    let two = [thermo(3150.0, 0.98), thermo(3100.0, 0.95)];
    let env = open_env(&two, &[]);
    let deep = ledger.transmission(&e, TrenchPos::new(0.0, 0.0, 3190.0), &env);
    assert_eq!(deep.thermocline_crossings, 2);
    assert_abs_diff_eq!(deep.thermocline_db, 13.0103 + 16.9897, epsilon = 1e-3);
    // Each crossing is in the plan's 13-17 dB range.
    for l in &two {
        assert!((13.0..=17.0 + 1e-3).contains(&l.transmission_loss_db()));
    }
}

#[test]
fn sofar_channel_spreads_cylindrically() {
    let t = tuning();
    let ledger = Ledger::new(&t);
    let channels = [
        SofarChannel {
            top_m: 3080.0,
            bottom_m: 3120.0,
        },
        SofarChannel {
            top_m: 3150.0,
            bottom_m: 3170.0,
        },
    ];
    let env = open_env(&[], &channels);
    let creak = |z| {
        emission(
            EmissionKind::HullCreak,
            110.0,
            Band::Low,
            TrenchPos::new(0.0, 0.0, z),
        )
    };
    let inside = ledger.transmission(&creak(3090.0), TrenchPos::new(400.0, 0.0, 3090.0), &env);
    assert!(inside.cylindrical);
    assert_abs_diff_eq!(inside.spreading_db, 10.0 * 400f32.log10(), epsilon = 1e-4);
    // Edges count as inside.
    let edge = ledger.transmission(&creak(3080.0), TrenchPos::new(400.0, 0.0, 3120.0), &env);
    assert!(edge.cylindrical);
    // One end outside, or the ends in different channels: spherical.
    let out = ledger.transmission(&creak(3090.0), TrenchPos::new(400.0, 0.0, 3130.0), &env);
    assert!(!out.cylindrical);
    assert_abs_diff_eq!(
        out.spreading_db,
        20.0 * out.distance_m.log10(),
        epsilon = 1e-4
    );
    let apart = ledger.transmission(&creak(3090.0), TrenchPos::new(400.0, 0.0, 3160.0), &env);
    assert!(!apart.cylindrical);
    // A creak carries much further in the channel.
    let listener = default_listener(TrenchPos::new(400.0, 0.0, 3090.0));
    assert!(ledger.hear(&creak(3090.0), &listener, &env).audible);
    assert!(
        !ledger
            .hear(&creak(3090.0), &listener, &open_env(&[], &[]))
            .audible
    );
}

#[test]
fn cone_rolls_off_linearly_outside_the_half_angle() {
    let t = tuning();
    let ledger = Ledger::new(&t);
    // Sweep east, half-angle 45 degrees.
    let cone = Cone::new(FRAC_PI_2, FRAC_PI_4);
    let at = |deg: f32| {
        let h = FRAC_PI_2 + deg.to_radians();
        ledger.cone_loss_db(&cone, Vec2::new(h.sin(), h.cos()))
    };
    assert_eq!(at(0.0), 0.0);
    assert_eq!(at(-30.0), 0.0);
    assert_eq!(at(44.0), 0.0);
    let half = 45.0 + t.cone_rolloff_deg / 2.0;
    assert_abs_diff_eq!(at(half), t.cone_off_axis_db / 2.0, epsilon = 0.05);
    assert_abs_diff_eq!(at(-half), t.cone_off_axis_db / 2.0, epsilon = 0.05);
    assert_eq!(at(45.0 + t.cone_rolloff_deg + 1.0), t.cone_off_axis_db);
    assert_eq!(at(180.0), t.cone_off_axis_db);
    // Never more than the full off-axis loss, and non-decreasing off axis.
    let mut prev = 0.0;
    for d in 0..=180 {
        let l = at(d as f32);
        assert!(l >= prev - 1e-5 && l <= t.cone_off_axis_db, "{d}: {l}");
        prev = l;
    }
    // A step with no roll-off.
    let step = LedgerTuning {
        cone_rolloff_deg: 0.0,
        ..tuning()
    };
    let stepped = Ledger::new(&step);
    let just_out = FRAC_PI_2 + FRAC_PI_4 + 0.01;
    assert_eq!(
        stepped.cone_loss_db(&cone, Vec2::new(just_out.sin(), just_out.cos())),
        step.cone_off_axis_db
    );
    // In a reception: behind the Sweep loses the full off-axis loss, omni nothing.
    let mut sweep = emission(
        EmissionKind::Ping(PingKind::Sweep),
        170.0,
        Band::Mid,
        TrenchPos::new(0.0, 0.0, Z),
    );
    sweep.directivity = Some(cone);
    let env = open_env(&[], &[]);
    let ahead = ledger.hear(
        &sweep,
        &default_listener(TrenchPos::new(300.0, 0.0, Z)),
        &env,
    );
    let behind = ledger.hear(
        &sweep,
        &default_listener(TrenchPos::new(-300.0, 0.0, Z)),
        &env,
    );
    assert_eq!(ahead.loss.cone_db, 0.0);
    assert_eq!(behind.loss.cone_db, t.cone_off_axis_db);
    assert_abs_diff_eq!(
        ahead.received_level_db - behind.received_level_db,
        t.cone_off_axis_db,
        epsilon = 1e-3
    );
    // Straight below the source (no horizontal offset) counts as on-axis.
    let below = ledger.hear(
        &sweep,
        &default_listener(TrenchPos::new(0.0, 0.0, Z + 50.0)),
        &env,
    );
    assert_eq!(below.loss.cone_db, 0.0);
}

#[test]
fn masking_table() {
    let t = tuning();
    let ledger = Ledger::new(&t);
    let env = open_env(&[], &[]);
    let spec = t.default_listener;
    // (band, noise dB, threshold dB, snr_min, received level wanted, audible)
    // Received level is set by moving the source level; the listener is 10 m away (20 dB spreading).
    let cases = [
        // Quiet water: the threshold rules.
        (Band::Mid, 30.0, 60.0, 6.0, 61.0, true),
        (Band::Mid, 30.0, 60.0, 6.0, 59.0, false),
        // Noisy water: noise + snr rules.
        (Band::Low, 70.0, 60.0, 6.0, 75.0, false),
        (Band::Low, 70.0, 60.0, 6.0, 77.0, true),
        // Self-noise of a loud sub drowns a contact that a quiet sub hears.
        (Band::High, 90.0, 0.0, 3.0, 80.0, false),
        (Band::High, 40.0, 0.0, 3.0, 80.0, true),
    ];
    for (band, noise, threshold, snr_min, want_rl, audible) in cases {
        let listener = Listener {
            pos: TrenchPos::new(10.0, 0.0, Z),
            threshold_db: threshold,
            snr_min_db: snr_min,
            noise_db: PerBand::splat(noise),
        };
        let absorption = t.absorption_db_per_m.get(band) * 10.0;
        let e = emission(
            EmissionKind::Manipulator,
            want_rl + 20.0 + absorption,
            band,
            TrenchPos::new(0.0, 0.0, Z),
        );
        let rx = ledger.hear(&e, &listener, &env);
        assert_abs_diff_eq!(rx.received_level_db, want_rl, epsilon = 1e-3);
        assert_eq!(rx.required_db, threshold.max(noise + snr_min));
        assert_abs_diff_eq!(rx.snr_db, want_rl - noise, epsilon = 1e-3);
        assert_eq!(
            rx.audible, audible,
            "{band:?} noise {noise} rl {want_rl}: {rx:?}"
        );
    }
    // Exactly at the required level is not heard (strict).
    // (At the source: no spreading and no absorption, so RL = SL exactly.)
    let listener = default_listener(TrenchPos::new(0.0, 0.0, Z));
    let required = listener.required_db(Band::High);
    let e = emission(
        EmissionKind::HeaterTick,
        required,
        Band::High,
        TrenchPos::new(0.0, 0.0, Z),
    );
    let rx = ledger.hear(&e, &listener, &env);
    assert_eq!(rx.received_level_db, required);
    assert!(!rx.audible);
    let louder = Emission {
        source_level_db: required + 0.01,
        ..e
    };
    assert!(ledger.hear(&louder, &listener, &env).audible);
    // The default listener's noise is the tuned ambient, per band.
    assert_eq!(listener.noise_db, spec.ambient_db);
    // Ambient plus self-noise combine as powers.
    let sum = PerBand::splat(60.0).power_add(PerBand::splat(60.0));
    assert_abs_diff_eq!(sum.mid, 63.0103, epsilon = 1e-3);
    assert_eq!(power_sum_db(&[]), f32::NEG_INFINITY);
}

#[test]
fn occlusion_charges_metres_of_rock_and_caps() {
    let t = tuning();
    let ledger = Ledger::new(&t);
    let a = TrenchPos::new(0.0, 0.0, Z);
    let b = TrenchPos::new(100.0, 0.0, Z);
    // Midpoints at 1, 3, ..., 99: the slab [40, 50] holds 41..49, five 2 m segments.
    let slab = Slab { x0: 40.0, x1: 50.0 };
    assert_abs_diff_eq!(ledger.occlusion_db(a, b, &slab), 15.0, epsilon = 1e-4);
    assert_eq!(ledger.occlusion_db(a, b, &OpenWater), 0.0);
    let thick = Slab { x0: 10.0, x1: 90.0 };
    assert_eq!(ledger.occlusion_db(a, b, &thick), t.occlusion_max_db);
    // Symmetric.
    assert_eq!(
        ledger.occlusion_db(b, a, &slab),
        ledger.occlusion_db(a, b, &slab)
    );
    // Zero length.
    assert_eq!(ledger.occlusion_db(a, a, &thick), 0.0);

    // hear: audible -> marched; inaudible without occlusion -> skipped.
    let env = AcousticEnv {
        field: &slab,
        ..open_env(&[], &[])
    };
    // A cavitating sub, 145 dB at 100 m: 145 - 40 - 2.5 - 15 = 87.5 dB.
    let loud = emission(EmissionKind::Cavitation, 145.0, Band::Low, a);
    let rx = ledger.hear(&loud, &default_listener(b), &env);
    assert_eq!(rx.occlusion, OcclusionStatus::Marched);
    assert!(rx.audible);
    assert_abs_diff_eq!(rx.loss.occlusion_db, 15.0, epsilon = 1e-4);
    assert_eq!(rx.loss, ledger.transmission(&loud, b, &env));
    let pump = emission(EmissionKind::Pump, 120.0, Band::Low, a);
    let quiet = emission(EmissionKind::Scrubber, 95.0, Band::Low, a);
    let rx = ledger.hear(&quiet, &default_listener(b), &env);
    assert_eq!(rx.occlusion, OcclusionStatus::Skipped);
    assert!(!rx.audible);
    assert_eq!(rx.loss.occlusion_db, 0.0);
    let exact = 95.0 - ledger.transmission(&quiet, b, &env).total_db();
    assert!(rx.received_level_db >= exact);

    // Audible without occlusion, but the slab pushes it under: the march
    // stops early, and the reception is skipped (inaudible, upper bound).
    // Pump at 100 m: 120 - 40 - 2.5 = 77.5 dB, 9.5 above the default 68.
    let wall = Slab { x0: 20.0, x1: 80.0 };
    let env = AcousticEnv {
        field: &wall,
        ..open_env(&[], &[])
    };
    let rx = ledger.hear(&pump, &default_listener(b), &env);
    assert_eq!(rx.occlusion, OcclusionStatus::Skipped);
    assert!(!rx.audible);
    assert_eq!(rx.loss.occlusion_db, 0.0);
    assert_abs_diff_eq!(rx.received_level_db, 77.5, epsilon = 1e-3);
    assert!(77.5 - ledger.transmission(&pump, b, &env).occlusion_db <= 68.0);
}

#[test]
fn test_sector_occlusion() {
    let sector = shared_test_sector();
    let t = tuning();
    let ledger = Ledger::new(&t);
    let [a, _b, _c, d] = sector.chambers;
    // Across open water in chamber A: nothing.
    let p = a.centre;
    let q = TrenchPos::new(p.x + 20.0, p.y, p.z);
    assert_eq!(ledger.occlusion_db(p, q, &sector.volume), 0.0);
    // A to D in a straight line: through a lot of rock, capped.
    assert_eq!(
        ledger.occlusion_db(a.centre, d.centre, &sector.volume),
        t.occlusion_max_db
    );
}

#[test]
fn volume_occlusion_field_agrees_with_its_density_field() {
    let sector = shared_test_sector();
    let v = &sector.volume;
    // At cell centres on slice depths the coarse lookup is the cell density,
    // which is what the trilinear field gives there too.
    for (x, y, s) in [
        (110, 256, 8),
        (150, 256, 8),
        (300, 370, 13),
        (0, 0, 0),
        (700, 5, 3),
    ] {
        let p = TrenchPos::new(x as f32 + 0.5, y as f32 + 0.5, v.slice_depth(s));
        assert_abs_diff_eq!(
            v.solid_fraction(p),
            DensityField::density(v, p),
            epsilon = 1e-6
        );
    }
    // Outside the sector: rock.
    assert_eq!(v.solid_fraction(TrenchPos::new(-50.0, 10.0, 3040.0)), 1.0);
    assert_eq!(v.solid_fraction(TrenchPos::new(10.0, 10.0, 2900.0)), 1.0);
    // A path from A into the rock: the coarse and the smooth march agree
    // within a few dB.
    let t = LedgerTuning {
        occlusion_max_db: 1e9,
        ..tuning()
    };
    let ledger = Ledger::new(&t);
    let a = sector.spawn;
    let b = TrenchPos::new(a.x - 80.0, a.y + 10.0, a.z + 12.0);
    let coarse = ledger.occlusion_db(a, b, v);
    let smooth = ledger.occlusion_db(a, b, &Smooth(v));
    assert!(coarse > 10.0, "{coarse}");
    assert!(
        (coarse - smooth).abs() <= 0.1 * smooth.max(1.0),
        "{coarse} vs {smooth}"
    );
}

#[test]
fn hear_all_matches_hear_bit_for_bit() {
    let sector = shared_test_sector();
    let t = tuning();
    let ledger = Ledger::new(&t);
    let sofar = [SofarChannel {
        top_m: 3120.0,
        bottom_m: 3150.0,
    }];
    let env = AcousticEnv {
        field: &sector.volume,
        thermoclines: sector.volume.thermoclines(),
        sofar: &sofar,
        timing: WaveTiming::default(),
    };
    let sub = sector.spawn;
    let elsewhere = sector.chambers[2].centre;
    let mut sweep = emission(EmissionKind::Ping(PingKind::Sweep), 170.0, Band::Mid, sub);
    sweep.directivity = Some(Cone::new(1.0, FRAC_PI_4));
    let emissions = [
        emission(EmissionKind::Scrubber, 95.0, Band::Low, sub),
        emission(EmissionKind::HeaterTick, 90.0, Band::High, sub),
        emission(EmissionKind::Thrusters, 125.0, Band::Low, sub),
        emission(EmissionKind::Cavitation, 145.0, Band::High, sub),
        emission(EmissionKind::Impact, 129.0, Band::Low, elsewhere),
        sweep,
        emission(EmissionKind::Ping(PingKind::Tick), 190.0, Band::Low, sub),
    ];
    let listeners: Vec<Listener> = sector
        .chambers
        .iter()
        .map(|c| c.centre)
        .chain([
            sector.under_shelf,
            TrenchPos::new(sub.x + 30.0, sub.y, sub.z),
        ])
        .map(default_listener)
        .collect();
    let mut out = Vec::new();
    ledger.hear_all(&emissions, &listeners, &env, &mut out);
    assert_eq!(out.len(), emissions.len() * listeners.len());
    let mut audible = 0;
    for (l, listener) in listeners.iter().enumerate() {
        for (e, em) in emissions.iter().enumerate() {
            let one = ledger.hear(em, listener, &env);
            let batch = out[l * emissions.len() + e];
            assert_eq!(bits(&one), bits(&batch), "listener {l} emission {e}");
            audible += usize::from(one.audible);
        }
    }
    assert!(audible > 0 && audible < out.len(), "{audible}");
    // Reusing the buffer gives the same again.
    let first = out.iter().map(bits).collect::<Vec<_>>();
    ledger.hear_all(&emissions, &listeners, &env, &mut out);
    assert_eq!(out.iter().map(bits).collect::<Vec<_>>(), first);
}

/// Every float of a reception by bit pattern.
fn bits(r: &Reception) -> Vec<u64> {
    let l = &r.loss;
    let mut v: Vec<u64> = [
        r.received_level_db,
        r.noise_db,
        r.snr_db,
        r.required_db,
        l.distance_m,
        l.spreading_db,
        l.absorption_db,
        l.thermocline_db,
        l.occlusion_db,
        l.cone_db,
    ]
    .iter()
    .map(|f| u64::from(f.to_bits()))
    .collect();
    v.push(r.arrival_time_s.to_bits());
    v.push(u64::from(r.audible) | u64::from(l.cylindrical) << 1);
    v.push(u64::from(l.thermocline_crossings));
    v.push(u64::from(r.occlusion == OcclusionStatus::Marched));
    v
}

#[test]
fn tuning_validates_and_round_trips() {
    let t = tuning();
    t.validate().expect("defaults are valid");
    let text = ron::to_string(&t).expect("ser");
    assert_eq!(ron::from_str::<LedgerTuning>(&text).expect("de"), t);
    let partial: LedgerTuning = ron::from_str("(occlusion_max_db: 20.0)").expect("partial");
    assert_eq!(partial.occlusion_max_db, 20.0);
    assert_eq!(partial.absorption_db_per_m, t.absorption_db_per_m);
    let bad = [
        LedgerTuning {
            absorption_db_per_m: PerBand {
                high: -0.1,
                ..t.absorption_db_per_m
            },
            ..tuning()
        },
        LedgerTuning {
            occlusion_db_per_m: -1.0,
            ..tuning()
        },
        LedgerTuning {
            occlusion_step_m: 0.1,
            ..tuning()
        },
        LedgerTuning {
            occlusion_max_db: f32::NAN,
            ..tuning()
        },
        LedgerTuning {
            cone_off_axis_db: -3.0,
            ..tuning()
        },
        LedgerTuning {
            cone_rolloff_deg: 200.0,
            ..tuning()
        },
        LedgerTuning {
            default_listener: HearingSpec {
                ambient_db: PerBand::splat(f32::INFINITY),
                ..t.default_listener
            },
            ..tuning()
        },
    ];
    for b in bad {
        assert!(b.validate().is_err(), "{b:?}");
    }
}

// --- properties --------------------------------------------------------------

fn any_band() -> impl Strategy<Value = Band> {
    prop_oneof![Just(Band::Low), Just(Band::Mid), Just(Band::High)]
}

proptest! {
    /// Received level never rises with distance along one direction (omni,
    /// open water, with or without a SOFAR channel holding both ends).
    #[test]
    fn level_is_monotonic_in_distance(
        dir in (-1.0f32..1.0, -1.0f32..1.0, -0.2f32..0.2),
        r1 in 0.0f32..3000.0,
        dr in 0.0f32..3000.0,
        band in any_band(),
        level in 80.0f32..200.0,
        in_channel in any::<bool>(),
    ) {
        let d = Vec3::new(dir.0, dir.1, dir.2);
        prop_assume!(d.length() > 1e-3);
        let d = d.normalize();
        let t = tuning();
        let ledger = Ledger::new(&t);
        let channels = [SofarChannel { top_m: 2000.0, bottom_m: 4000.0 }];
        let sofar: &[SofarChannel] = if in_channel { &channels } else { &[] };
        let env = open_env(&[], sofar);
        let o = TrenchPos::new(10.0, -20.0, Z);
        let at = |r: f32| TrenchPos::new(o.x + d.x * r, o.y + d.y * r, o.z + d.z * r);
        let e = emission(EmissionKind::Pump, level, band, o);
        let near = ledger.hear(&e, &default_listener(at(r1)), &env);
        let far = ledger.hear(&e, &default_listener(at(r1 + dr)), &env);
        if far.loss.distance_m >= near.loss.distance_m {
            prop_assert!(far.received_level_db <= near.received_level_db, "{near:?} {far:?}");
            prop_assert!(far.arrival_time_s >= near.arrival_time_s);
        }
    }

    /// Adding a thermocline never makes a sound louder.
    #[test]
    fn more_thermoclines_never_louder(
        layers in prop::collection::vec((2900.0f32..3300.0, 0.0f32..0.999), 0..6),
        z_e in 2900.0f32..3300.0,
        z_l in 2900.0f32..3300.0,
        dx in 0.0f32..500.0,
        band in any_band(),
    ) {
        let t = tuning();
        let ledger = Ledger::new(&t);
        let all: Vec<Thermocline> = layers.iter().map(|&(d, l)| thermo(d, l)).collect();
        let e = emission(EmissionKind::Pump, 150.0, band, TrenchPos::new(0.0, 0.0, z_e));
        let listener = default_listener(TrenchPos::new(dx, 0.0, z_l));
        let mut prev = f32::INFINITY;
        let mut prev_crossings = 0;
        for k in 0..=all.len() {
            let rx = ledger.hear(&e, &listener, &open_env(&all[..k], &[]));
            prop_assert!(rx.received_level_db <= prev);
            prop_assert!(rx.loss.thermocline_crossings >= prev_crossings);
            prev = rx.received_level_db;
            prev_crossings = rx.loss.thermocline_crossings;
        }
    }

    /// A thicker rock slab on the path never makes a sound louder.
    #[test]
    fn more_rock_never_louder(
        x0 in 0.0f32..200.0,
        w in 0.0f32..100.0,
        dw in 0.0f32..100.0,
        len in 1.0f32..300.0,
        dy in -50.0f32..50.0,
        level in 100.0f32..200.0,
        step in 0.5f32..5.0,
    ) {
        let t = LedgerTuning { occlusion_step_m: step, ..tuning() };
        let ledger = Ledger::new(&t);
        let thin = Slab { x0, x1: x0 + w };
        let thick = Slab { x0, x1: x0 + w + dw };
        let e = emission(EmissionKind::Pump, level, Band::Low, TrenchPos::new(0.0, 0.0, Z));
        let b = TrenchPos::new(len, dy, Z);
        let listener = default_listener(b);
        let env_thin = AcousticEnv { field: &thin, ..open_env(&[], &[]) };
        let env_thick = AcousticEnv { field: &thick, ..open_env(&[], &[]) };
        let o_thin = ledger.transmission(&e, b, &env_thin).occlusion_db;
        let o_thick = ledger.transmission(&e, b, &env_thick).occlusion_db;
        prop_assert!(o_thick >= o_thin);
        prop_assert!(o_thick <= t.occlusion_max_db);
        // Through `hear`: never more audible, and never louder when both
        // levels are exact (a skipped one reports its unoccluded upper bound).
        let rx_thin = ledger.hear(&e, &listener, &env_thin);
        let rx_thick = ledger.hear(&e, &listener, &env_thick);
        prop_assert!(!rx_thick.audible || rx_thin.audible);
        if rx_thin.occlusion == OcclusionStatus::Marched && rx_thick.occlusion == OcclusionStatus::Marched {
            prop_assert!(rx_thick.received_level_db <= rx_thin.received_level_db);
        }
    }

    /// Same inputs, bit-identical outputs (also through `hear_all`).
    #[test]
    fn deterministic(
        e_pos in (0.0f32..512.0, 0.0f32..512.0, 3000.0f32..3195.0),
        l_pos in (0.0f32..512.0, 0.0f32..512.0, 3000.0f32..3195.0),
        level in 80.0f32..200.0,
        band in any_band(),
        heading in 0.0f32..std::f32::consts::TAU,
        directional in any::<bool>(),
        t_emit in 0.0f64..1e5,
    ) {
        let sector = shared_test_sector();
        let t = tuning();
        let ledger = Ledger::new(&t);
        let env = AcousticEnv {
            field: &sector.volume,
            thermoclines: sector.volume.thermoclines(),
            sofar: &[],
            timing: WaveTiming::default(),
        };
        let mut e = emission(EmissionKind::Impact, level, band, TrenchPos::new(e_pos.0, e_pos.1, e_pos.2));
        e.t = t_emit;
        e.directivity = directional.then(|| Cone::new(heading, FRAC_PI_4));
        let listener = default_listener(TrenchPos::new(l_pos.0, l_pos.1, l_pos.2));
        let a = ledger.hear(&e, &listener, &env);
        let b = ledger.hear(&e, &listener, &env);
        prop_assert_eq!(bits(&a), bits(&b));
        let mut out = Vec::new();
        ledger.hear_all(&[e], &[listener], &env, &mut out);
        prop_assert_eq!(bits(&a), bits(&out[0]));
    }

    /// Emissions from one position share a march in `hear_all`, whatever
    /// order of levels they come in, with the same result as `hear` alone.
    #[test]
    fn shared_march_matches_hear(
        levels in prop::collection::vec(60.0f32..200.0, 1..8),
        e_pos in (0.0f32..512.0, 0.0f32..512.0, 3000.0f32..3195.0),
        listeners in prop::collection::vec((0.0f32..512.0, 0.0f32..512.0, 3000.0f32..3195.0), 1..4),
    ) {
        let sector = shared_test_sector();
        let t = tuning();
        let ledger = Ledger::new(&t);
        let env = AcousticEnv {
            field: &sector.volume,
            thermoclines: sector.volume.thermoclines(),
            sofar: &[],
            timing: WaveTiming::default(),
        };
        let pos = TrenchPos::new(e_pos.0, e_pos.1, e_pos.2);
        let emissions: Vec<Emission> = levels
            .iter()
            .map(|&l| emission(EmissionKind::Impact, l, Band::Low, pos))
            .collect();
        let listeners: Vec<Listener> = listeners
            .iter()
            .map(|&(x, y, z)| default_listener(TrenchPos::new(x, y, z)))
            .collect();
        let mut out = Vec::new();
        ledger.hear_all(&emissions, &listeners, &env, &mut out);
        for (l, listener) in listeners.iter().enumerate() {
            for (i, e) in emissions.iter().enumerate() {
                prop_assert_eq!(bits(&ledger.hear(e, listener, &env)), bits(&out[l * emissions.len() + i]));
            }
        }
    }
}

// --- cost --------------------------------------------------------------------

/// Cost per call (`--release`):
/// `cargo test --release -p pinger_acoustics -- --ignored perf_ --nocapture`.
#[test]
#[ignore]
fn perf_ledger() {
    use std::hint::black_box;
    use std::time::Instant;
    let sector = shared_test_sector();
    let t = tuning();
    let ledger = Ledger::new(&t);
    let env = AcousticEnv {
        field: &sector.volume,
        thermoclines: sector.volume.thermoclines(),
        sofar: &[],
        timing: WaveTiming::default(),
    };
    let best = |iters: u32, f: &dyn Fn()| {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let start = Instant::now();
            for _ in 0..iters {
                f();
            }
            best = best.min(start.elapsed().as_secs_f64() / f64::from(iters));
        }
        best
    };

    // A 200 m path that stays under the cap: the full march (100 samples).
    let no_cap = LedgerTuning {
        occlusion_max_db: 1e9,
        ..tuning()
    };
    let full = Ledger::new(&no_cap);
    let a = sector.spawn;
    let b = TrenchPos::new(a.x + 160.0, a.y + 120.0, a.z);
    let pulse = emission(EmissionKind::Ping(PingKind::Sweep), 190.0, Band::Low, a);
    let per_march = best(2000, &|| {
        black_box(full.transmission(black_box(&pulse), black_box(b), &env));
    });
    println!(
        "perf_ledger: 200 m path, full march (100 samples): {:.2} us/call",
        per_march * 1e6
    );

    // 50 emissions x 64 listeners: the sub's 5 continuous sources + 45 impulses
    // spread over the sector, listeners on a grid in all four chambers.
    let sub = sector.spawn;
    let mut emissions = vec![
        emission(EmissionKind::Scrubber, 95.0, Band::Low, sub),
        emission(EmissionKind::HeaterTick, 90.0, Band::High, sub),
        emission(EmissionKind::Thrusters, 125.0, Band::Low, sub),
        emission(EmissionKind::Cavitation, 145.0, Band::High, sub),
        emission(EmissionKind::Pump, 120.0, Band::Low, sub),
    ];
    for i in 0..45 {
        let c = sector.chambers[i % 4];
        let f = i as f32;
        let p = TrenchPos::new(
            c.centre.x + (f * 7.0) % 30.0 - 15.0,
            c.centre.y + (f * 13.0) % 30.0 - 15.0,
            c.centre.z,
        );
        let level = 110.0 + (f * 3.0) % 40.0;
        emissions.push(emission(EmissionKind::Impact, level, Band::Low, p));
    }
    let listeners: Vec<Listener> = (0..64)
        .map(|i| {
            let c = sector.chambers[i % 4];
            let f = i as f32;
            default_listener(TrenchPos::new(
                c.centre.x + (f * 11.0) % 40.0 - 20.0,
                c.centre.y + (f * 5.0) % 40.0 - 20.0,
                c.centre.z,
            ))
        })
        .collect();
    let mut out = Vec::new();
    ledger.hear_all(&emissions, &listeners, &env, &mut out);
    let marched = out
        .iter()
        .filter(|r| r.occlusion == OcclusionStatus::Marched)
        .count();
    let per_tick = best(20, &|| {
        let mut out = Vec::with_capacity(emissions.len() * listeners.len());
        ledger.hear_all(black_box(&emissions), black_box(&listeners), &env, &mut out);
        black_box(&out);
    });
    println!(
        "perf_ledger: 50 emissions x 64 listeners: {:.3} ms/tick ({marched} of {} pairs marched)",
        per_tick * 1e3,
        out.len()
    );
    // And the worst case: every pair audible and marched (no early-out).
    let loud: Vec<Emission> = emissions
        .iter()
        .map(|e| Emission {
            source_level_db: 250.0,
            ..*e
        })
        .collect();
    let worst = best(5, &|| {
        let mut out = Vec::with_capacity(loud.len() * listeners.len());
        full.hear_all(black_box(&loud), black_box(&listeners), &env, &mut out);
        black_box(&out);
    });
    println!(
        "perf_ledger: 50 x 64, all marched uncapped: {:.3} ms/tick",
        worst * 1e3
    );
}

#[test]
fn reach_bounds_where_a_sound_can_still_be_heard() {
    let t = tuning();
    let ledger = Ledger::new(&t);
    let env = open_env(&[], &[]);
    let cap = 5000.0;
    for (level, band) in [
        (95.0, Band::Low),
        (125.0, Band::Low),
        (145.0, Band::High),
        (190.0, Band::Low),
    ] {
        let floor = 50.0;
        let r = ledger.reach_m(level, band, floor, false, cap);
        assert!(r > 1.0 && r < cap, "{level} dB reaches {r} m");
        // Just inside the reach the level is at or above the floor, just
        // outside below it (open water, no thermocline: the bound is tight).
        let at = |d: f32| {
            let e = emission(
                EmissionKind::Impact,
                level,
                band,
                TrenchPos::new(0.0, 0.0, Z),
            );
            let l = Listener {
                threshold_db: floor,
                ..default_listener(TrenchPos::new(d, 0.0, Z))
            };
            ledger.hear(&e, &l, &env).received_level_db
        };
        assert!(
            at(r - 0.05) >= floor - 1e-3,
            "{level}: {} at {r}",
            at(r - 0.05)
        );
        assert!(at(r + 0.05) < floor, "{level}: {} past {r}", at(r + 0.05));
        // Cylindrical spreading reaches further; a higher floor less far.
        assert!(ledger.reach_m(level, band, floor, true, cap) >= r);
        assert!(ledger.reach_m(level, band, floor + 10.0, false, cap) < r);
    }
    assert_eq!(ledger.reach_m(40.0, Band::Low, 50.0, false, cap), 0.0);
    assert_eq!(ledger.reach_m(400.0, Band::Low, 50.0, false, cap), cap);
    assert_eq!(ledger.reach_m(f32::NAN, Band::Low, 50.0, false, cap), cap);
}

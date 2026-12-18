use super::*;
use crate::nav::distance;
use approx::assert_relative_eq;
use pinger_acoustics::ledger::{AcousticEnv, Ledger, LedgerTuning, Listener, OpenWater};
use pinger_acoustics::timing::WaveTiming;
use pinger_core::{PingKind, Seed};
use proptest::prelude::*;
use rand_chacha::rand_core::SeedableRng;

const LISTENER: TrenchPos = TrenchPos::new(0.0, 0.0, 3050.0);

fn emission(kind: EmissionKind, source_level_db: f32, pos: TrenchPos) -> Emission {
    Emission {
        kind,
        pos,
        t: 10.0,
        source_level_db,
        band: Band::Low,
        duration_s: if kind.is_continuous() {
            1.0 / 60.0
        } else {
            0.1
        },
        directivity: None,
    }
}

/// What the default listener at [`LISTENER`] receives of `e` in open water.
fn receive(e: &Emission) -> Reception {
    let tuning = LedgerTuning::default();
    let env = AcousticEnv {
        field: &OpenWater,
        thermoclines: &[],
        sofar: &[],
        timing: WaveTiming::default(),
    };
    let listener = Listener::new(LISTENER, &tuning.default_listener);
    Ledger::new(&tuning).hear(e, &listener, &env)
}

fn rng(seed: u64) -> ChaCha8Rng {
    ChaCha8Rng::seed_from_u64(Seed(seed).derive("test/perception").0)
}

#[test]
fn sigma_table() {
    let t = PerceptionTuning::default();
    assert_relative_eq!(snr_linear(20.0), 10.0, max_relative = 1e-6);
    assert_relative_eq!(snr_linear(6.0), 1.9953, max_relative = 1e-4);
    // (snr dB, σ m): k = 120 m over the amplitude ratio, clamped to [2, 60].
    for (snr, sigma) in [
        (-10.0, 60.0),
        (0.0, 60.0),
        (6.0, 60.0),
        (10.0, 37.947),
        (20.0, 12.0),
        (30.0, 3.7947),
        (35.0, 2.1340),
        (40.0, 2.0),
        (90.0, 2.0),
    ] {
        assert_relative_eq!(t.sigma_m(snr), sigma, max_relative = 1e-3);
    }
    assert_eq!(t.sigma_m(f32::INFINITY), 2.0);
    let zero_k = PerceptionTuning {
        sigma_k_m: 0.0,
        ..t.clone()
    };
    assert_eq!(
        zero_k.sigma_m(f32::INFINITY),
        2.0,
        "0 / inf clamps to the floor"
    );
}

#[test]
fn continuous_sources_carry_their_integration_time() {
    let t = PerceptionTuning::default();
    let base = t.sigma_m(20.0);
    let tick = 1.0 / 60.0;
    assert_relative_eq!(
        t.observation_sigma_m(20.0, EmissionKind::Thrusters, tick),
        base * 60f32.sqrt(),
        max_relative = 1e-5
    );
    assert_eq!(
        t.observation_sigma_m(20.0, EmissionKind::Thrusters, 1.0),
        base
    );
    assert_eq!(
        t.observation_sigma_m(20.0, EmissionKind::Thrusters, 2.0),
        base
    );
    assert_eq!(
        t.observation_sigma_m(20.0, EmissionKind::Ping(PingKind::Tick), 0.01),
        base,
        "impulses are never widened"
    );
}

#[test]
fn heard_copies_the_reception() {
    let e = emission(
        EmissionKind::Ping(PingKind::Sweep),
        190.0,
        TrenchPos::new(300.0, 40.0, 3060.0),
    );
    let r = receive(&e);
    assert!(r.audible);
    let h = perceive(&r, &e, &PerceptionTuning::default(), &mut rng(1)).expect("heard");
    assert_eq!(h.emission_kind, e.kind);
    assert_eq!(h.band, e.band);
    assert_eq!(h.level_db, r.received_level_db);
    assert_eq!(h.snr_db, r.snr_db);
    assert_eq!(h.t_arrival_s, r.arrival_time_s);
    assert_eq!(h.duration_s, e.duration_s);
    assert_eq!(h.sigma_m, 2.0, "a loud ping at 300 m is pinpointed");
    assert!(distance(h.origin_estimate, e.pos) < 20.0);
    assert_ne!(h.origin_estimate, e.pos, "but never exactly");
}

/// `perceive` returns `None` and leaves the RNG untouched.
fn assert_unheard(r: &Reception, e: &Emission, t: &PerceptionTuning) {
    let mut a = rng(7);
    let mut b = rng(7);
    assert_eq!(perceive(r, e, t, &mut a), None);
    assert_eq!(a.next_u64(), b.next_u64(), "no draw for an unheard sound");
}

#[test]
fn inaudible_and_skipped_receptions_are_never_heard() {
    let t = PerceptionTuning::default();
    // Inaudible without a march: a scrubber at 100 m (Q31: ≈ 21 m range).
    let e = emission(
        EmissionKind::Scrubber,
        95.0,
        TrenchPos::new(100.0, 0.0, 3050.0),
    );
    let r = receive(&e);
    assert!(!r.audible);
    assert_eq!(r.occlusion, OcclusionStatus::Skipped);
    assert_unheard(&r, &e, &t);
    // Even a malformed Skipped reception claiming to be audible.
    let forged = Reception { audible: true, ..r };
    assert_unheard(&forged, &e, &t);
    // Marched but below the required level.
    let marched = Reception {
        audible: false,
        occlusion: OcclusionStatus::Marched,
        ..r
    };
    assert_unheard(&marched, &e, &t);
}

#[test]
fn the_listener_ignores_the_beacons() {
    let listener = crate::FaunaTuning::default().listener.perception;
    for kind in [EmissionKind::RecorderBeacon, EmissionKind::BuoyBeacon] {
        assert!(!listener.hears_kind(kind), "{kind:?}");
        let e = emission(kind, 125.0, TrenchPos::new(20.0, 0.0, 3050.0));
        assert!(receive(&e).audible);
        assert!(perceive(&receive(&e), &e, &listener, &mut rng(1)).is_none());
    }
    // The arm's whine is prey noise.
    assert!(listener.hears_kind(EmissionKind::ManipulatorWhine));
}

#[test]
fn species_filters_kind_and_range() {
    let latcher = PerceptionTuning {
        max_range_m: Some(60.0),
        kinds: Some(vec![EmissionKind::Thrusters]),
        ..PerceptionTuning::default()
    };
    let near = emission(
        EmissionKind::Thrusters,
        125.0,
        TrenchPos::new(50.0, 0.0, 3050.0),
    );
    let far = emission(
        EmissionKind::Thrusters,
        125.0,
        TrenchPos::new(70.0, 0.0, 3050.0),
    );
    let ping = emission(
        EmissionKind::Ping(PingKind::Sweep),
        190.0,
        TrenchPos::new(50.0, 0.0, 3050.0),
    );
    for e in [&near, &far, &ping] {
        assert!(receive(e).audible, "{:?}", e.kind);
    }
    assert!(perceive(&receive(&near), &near, &latcher, &mut rng(1)).is_some());
    assert_unheard(&receive(&far), &far, &latcher);
    assert_unheard(&receive(&ping), &ping, &latcher);
}

/// The P3-03 acceptance test: over 1000 seeded samples per level, the mean
/// estimate error falls as the SNR rises, and matches the σ model (the mean
/// length of a 3D isotropic Gaussian error is `2σ·sqrt(2/π)` ≈ 1.596σ).
#[test]
fn estimate_error_shrinks_as_snr_rises() {
    let t = PerceptionTuning::default();
    let origin = TrenchPos::new(200.0, 0.0, 3050.0);
    let mut r = rng(2024);
    let mut last_mean = f32::INFINITY;
    let mut levels = Vec::new();
    // Source levels putting a 0.1 s Low-band impulse at 200 m at SNR ≈ 8.5,
    // 15, 21, 27, 33 dB (TL = 46.0 + 5.0 dB, noise 62 dB).
    for sl in [121.5f32, 128.0, 134.0, 140.0, 146.0] {
        let e = emission(EmissionKind::Impact, sl, origin);
        let rec = receive(&e);
        assert!(rec.audible, "SL {sl}");
        let sigma = t.sigma_m(rec.snr_db);
        let n = 1000;
        let mut sum = 0.0f64;
        for _ in 0..n {
            let h = perceive(&rec, &e, &t, &mut r).expect("heard");
            assert_eq!(h.sigma_m, sigma);
            sum += f64::from(distance(h.origin_estimate, origin));
        }
        let mean = (sum / f64::from(n)) as f32;
        let expected = sigma * 2.0 * (2.0 / std::f32::consts::PI).sqrt();
        assert_relative_eq!(mean, expected, max_relative = 0.06);
        assert!(
            mean < last_mean,
            "SNR {} dB: {mean} >= {last_mean}",
            rec.snr_db
        );
        last_mean = mean;
        levels.push((rec.snr_db, mean));
    }
    // From barely audible to clear, the error falls by more than 5×.
    assert!(levels[0].1 > 5.0 * levels[4].1, "{levels:?}");
}

#[test]
fn depth_noise_scales_separately() {
    let flat = PerceptionTuning {
        depth_sigma_scale: 0.0,
        ..PerceptionTuning::default()
    };
    let e = emission(
        EmissionKind::Impact,
        130.0,
        TrenchPos::new(100.0, 0.0, 3050.0),
    );
    let rec = receive(&e);
    let mut r = rng(3);
    for _ in 0..50 {
        let h = perceive(&rec, &e, &flat, &mut r).expect("heard");
        assert_eq!(h.origin_estimate.z, e.pos.z);
        assert_ne!(h.origin_estimate.x, e.pos.x);
    }
}

#[test]
fn same_seed_same_estimate() {
    let e = emission(
        EmissionKind::Impact,
        130.0,
        TrenchPos::new(100.0, 0.0, 3050.0),
    );
    let rec = receive(&e);
    let t = PerceptionTuning::default();
    let a = perceive(&rec, &e, &t, &mut rng(9)).expect("heard");
    let b = perceive(&rec, &e, &t, &mut rng(9)).expect("heard");
    let c = perceive(&rec, &e, &t, &mut rng(10)).expect("heard");
    let hash = |h: &Heard| {
        let mut s = StableHasher::new();
        h.hash_into(&mut s);
        s.finish()
    };
    assert_eq!(hash(&a), hash(&b));
    assert_ne!(hash(&a), hash(&c));
}

#[test]
fn validate_rejects_nonsense() {
    let ok = PerceptionTuning::default();
    ok.validate().expect("defaults are valid");
    for bad in [
        PerceptionTuning {
            sigma_min_m: 0.0,
            ..ok.clone()
        },
        PerceptionTuning {
            sigma_max_m: 1.0,
            ..ok.clone()
        },
        PerceptionTuning {
            sigma_k_m: f32::NAN,
            ..ok.clone()
        },
        PerceptionTuning {
            continuous_integration_s: 0.0,
            ..ok.clone()
        },
        PerceptionTuning {
            max_range_m: Some(-1.0),
            ..ok.clone()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

#[test]
fn kind_codes_are_unique() {
    let mut kinds = vec![
        EmissionKind::Scrubber,
        EmissionKind::HeaterTick,
        EmissionKind::Thrusters,
        EmissionKind::Cavitation,
        EmissionKind::Pump,
        EmissionKind::VentHiss,
        EmissionKind::Flood,
        EmissionKind::Manipulator,
        EmissionKind::HullCreak,
        EmissionKind::Impact,
    ];
    kinds.extend(PingKind::ALL.map(EmissionKind::Ping));
    let mut codes: Vec<u8> = kinds.iter().map(|&k| kind_code(k)).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), kinds.len());
}

proptest! {
    #[test]
    fn sigma_stays_in_bounds(snr in -200.0f32..300.0, k in 0.0f32..1000.0) {
        let t = PerceptionTuning { sigma_k_m: k, ..PerceptionTuning::default() };
        let s = t.sigma_m(snr);
        prop_assert!((t.sigma_min_m..=t.sigma_max_m).contains(&s), "{s}");
    }

    #[test]
    fn sigma_never_grows_with_snr(a in -50.0f32..120.0, b in -50.0f32..120.0) {
        let t = PerceptionTuning::default();
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        prop_assert!(t.sigma_m(hi) <= t.sigma_m(lo));
    }
}

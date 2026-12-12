use super::*;
use crate::perception::PerceptionTuning;
use approx::assert_relative_eq;
use pinger_core::{Band, EmissionKind, PingKind};
use proptest::prelude::*;

fn heard(kind: EmissionKind, snr_db: f32, at: TrenchPos, sigma_m: f32, t: f64) -> Heard {
    Heard {
        emission_kind: kind,
        band: Band::Low,
        origin_estimate: at,
        sigma_m,
        level_db: 62.0 + snr_db,
        snr_db,
        t_arrival_s: t,
        duration_s: if kind.is_continuous() {
            1.0 / 60.0
        } else {
            0.1
        },
    }
}

const PING: EmissionKind = EmissionKind::Ping(PingKind::Pulse);
const P: TrenchPos = TrenchPos::new(100.0, 50.0, 3050.0);

fn memory() -> Memory {
    Memory::new(Territory::home(TrenchPos::new(0.0, 0.0, 3050.0)))
}

#[test]
fn interest_gain_table() {
    let t = BrainTuning::default();
    // (snr dB, gain): below 6 dB nothing; 0.25 + 0.005 per dB above, at most 0.45.
    for (snr, gain) in [
        (0.0, 0.0),
        (5.9, 0.0),
        (6.0, 0.25),
        (26.0, 0.35),
        (46.0, 0.45),
        (90.0, 0.45),
    ] {
        assert_relative_eq!(
            Memory::interest_gain(&heard(PING, snr, P, 2.0, 0.0), &t),
            gain,
            max_relative = 1e-5
        );
    }
    // A continuous source adds the same per second of hearing.
    let hum = heard(EmissionKind::Thrusters, 26.0, P, 2.0, 0.0);
    assert_relative_eq!(
        Memory::interest_gain(&hum, &t),
        0.35 / 60.0,
        max_relative = 1e-5
    );
    let mut m = memory();
    for i in 0..60 {
        m.hear(
            &heard(EmissionKind::Thrusters, 26.0, P, 2.0, f64::from(i) / 60.0),
            &t,
        );
    }
    assert_relative_eq!(m.interest, 0.35, max_relative = 1e-4);
}

#[test]
fn interest_decays_linearly_and_stops_at_zero() {
    let t = BrainTuning::default();
    let mut m = memory();
    assert!(m.hear(&heard(PING, 46.0, P, 2.0, 0.0), &t));
    assert_relative_eq!(m.interest, 0.45);
    m.pass(10.0, &t);
    assert_relative_eq!(m.interest, 0.25, max_relative = 1e-5);
    assert_eq!(m.since_heard_s, 10.0);
    m.pass(100.0, &t);
    assert_eq!(m.interest, 0.0);
    m.pass(-5.0, &t);
    assert_eq!(
        m.since_heard_s, 110.0,
        "negative time does not run backwards"
    );
}

#[test]
fn a_counted_sound_refreshes_memory_and_a_quiet_one_does_not() {
    let t = BrainTuning::default();
    let mut m = memory();
    m.pass(30.0, &t);
    let faint = heard(PING, 3.0, P, 60.0, 1.0);
    assert!(!m.hear(&faint, &t));
    assert_eq!(m.since_heard_s, 30.0);
    assert_eq!(m.last_heard, None);
    assert_eq!(m.track, None);
    let loud = heard(PING, 30.0, P, 2.0, 2.0);
    assert!(m.hear(&loud, &t));
    assert_eq!(m.since_heard_s, 0.0);
    assert_eq!(m.last_heard, Some(loud));
    assert_eq!(m.track.map(|tr| tr.estimate), Some(P));
}

#[test]
fn track_fuses_agreeing_estimates() {
    let t = BrainTuning::default();
    let a = TrenchPos::new(100.0, 50.0, 3050.0);
    let b = TrenchPos::new(104.0, 50.0, 3050.0);
    let mut track = Track::new(&heard(PING, 20.0, a, 10.0, 5.0));
    // Same time, same σ: the mean, and σ / sqrt 2.
    track.fuse(&heard(PING, 20.0, b, 10.0, 5.0), &t);
    assert_relative_eq!(track.estimate.x, 102.0, max_relative = 1e-6);
    assert_relative_eq!(track.sigma_m, 10.0 / 2f32.sqrt(), max_relative = 1e-5);
    // A sharper estimate pulls harder.
    let mut sharp = Track::new(&heard(PING, 20.0, a, 10.0, 5.0));
    sharp.fuse(&heard(PING, 20.0, b, 1.0, 5.0), &t);
    assert!(sharp.estimate.x > 103.9, "{:?}", sharp.estimate);
    // Time inflates the old track's variance: 3 s at 4 m²/s adds 12 m².
    let mut old = Track::new(&heard(PING, 20.0, a, 8.0, 5.0));
    old.fuse(&heard(PING, 20.0, a, 10.0, 8.0), &t);
    let (var_t, var_n) = (64.0f32 + 12.0, 100.0f32);
    assert_relative_eq!(
        old.sigma_m,
        (var_t * var_n / (var_t + var_n)).sqrt(),
        max_relative = 1e-5
    );
    assert_eq!(old.t_s, 8.0);
}

/// A continuous source heard steadily: the fused σ settles at
/// `sqrt(σ₁ · sqrt(D))` whatever the tick rate (σ₁ the one-second σ, `D` the
/// diffusion), as the module docs and open question Q34 claim.
#[test]
fn continuous_track_settles_independently_of_tick_rate() {
    let t = BrainTuning::default();
    let p = PerceptionTuning::default();
    for (snr, settled) in [(6.0, 10.954), (20.0, 4.899)] {
        for hz in [30u32, 60, 120] {
            let d = 1.0 / hz as f32;
            let sigma = p.observation_sigma_m(snr, EmissionKind::Thrusters, d);
            let mut m = memory();
            for i in 0..(hz * 120) {
                let mut h = heard(
                    EmissionKind::Thrusters,
                    snr,
                    P,
                    sigma,
                    f64::from(i) / f64::from(hz),
                );
                h.duration_s = d;
                assert!(m.hear(&h, &t));
            }
            let s = m.track.expect("track").sigma_m;
            assert_relative_eq!(s, settled, max_relative = 0.03);
        }
    }
}

#[test]
fn track_is_replaced_by_a_distant_or_stale_estimate() {
    let t = BrainTuning::default();
    let a = TrenchPos::new(100.0, 50.0, 3050.0);
    // 3 σ gate: combined σ sqrt(2)·2 m ≈ 2.83, gate ≈ 8.5 m.
    let far = TrenchPos::new(110.0, 50.0, 3050.0);
    let mut track = Track::new(&heard(PING, 40.0, a, 2.0, 5.0));
    let decoy = heard(PING, 40.0, far, 2.0, 5.0);
    track.fuse(&decoy, &t);
    assert_eq!(track, Track::new(&decoy));
    // Older than fuse_window_s (5 s).
    let mut track = Track::new(&heard(PING, 40.0, a, 2.0, 5.0));
    let later = heard(PING, 40.0, a, 2.0, 10.5);
    track.fuse(&later, &t);
    assert_eq!(track, Track::new(&later));
}

#[test]
fn hash_sees_memory() {
    let t = BrainTuning::default();
    let hash = |m: &Memory| {
        let mut h = StableHasher::new();
        m.hash_into(&mut h);
        h.finish()
    };
    let base = memory();
    let mut heard_one = base.clone();
    heard_one.hear(&heard(PING, 30.0, P, 2.0, 1.0), &t);
    let mut later = base.clone();
    later.pass(0.5, &t);
    let mut patrols = base.clone();
    patrols.territory.patrol.push(NodeId(3));
    let h0 = hash(&base);
    assert_eq!(h0, hash(&memory()));
    for m in [&heard_one, &later, &patrols] {
        assert_ne!(hash(m), h0);
    }
}

fn arb_heard() -> impl Strategy<Value = Heard> {
    (
        prop::bool::ANY,
        -20.0f32..120.0,
        0.5f32..80.0,
        0.0f64..100.0,
    )
        .prop_map(|(continuous, snr, sigma, t)| {
            let kind = if continuous {
                EmissionKind::Thrusters
            } else {
                EmissionKind::Impact
            };
            heard(kind, snr, P, sigma, t)
        })
}

proptest! {
    #[test]
    fn interest_stays_in_range(
        steps in prop::collection::vec((prop::option::of(arb_heard()), -1.0f32..30.0), 1..80),
        decay in 0.0f32..1.0,
        base in 0.0f32..2.0,
    ) {
        let t = BrainTuning {
            interest_decay_per_s: decay,
            interest_base: base,
            max_gain_per_heard: 2.0,
            ..BrainTuning::default()
        };
        let mut m = memory();
        for (h, dt) in steps {
            if let Some(h) = h {
                m.hear(&h, &t);
            }
            m.pass(dt, &t);
            prop_assert!((0.0..=INTEREST_MAX).contains(&m.interest), "{}", m.interest);
            prop_assert!(m.since_heard_s >= 0.0);
            if let Some(track) = m.track {
                prop_assert!(track.sigma_m.is_finite() && track.sigma_m > 0.0);
            }
        }
    }
}

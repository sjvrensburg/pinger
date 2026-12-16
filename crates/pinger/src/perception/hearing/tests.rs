use super::*;
use crate::acoustics::{InFlightTuning, tick_at_or_after};
use pinger_acoustics::ledger::OpenWater;
use pinger_core::Emission;
use pinger_trench::Thermocline;

const Z: f32 = 3040.0;

fn at(x: f32, y: f32, z: f32) -> TrenchPos {
    TrenchPos::new(x, y, z)
}

fn t_of(tick: u64) -> f64 {
    (tick - 1) as f64 / FIXED_TICK_HZ
}

fn sound(kind: EmissionKind, level: f32, band: Band, pos: TrenchPos, tick: u64) -> Emission {
    Emission {
        kind,
        pos,
        t: t_of(tick),
        source_level_db: level,
        band,
        duration_s: if kind.is_continuous() {
            1.0 / 60.0
        } else {
            0.3
        },
        directivity: None,
    }
}

/// The sub's own continuous sources at throttle `throttle` (the default noise
/// model, `noise.ron`); `dark` switches everything off.
fn own_sources(dark: bool, throttle: f32) -> Vec<(EmissionKind, f32, Band)> {
    if dark {
        return Vec::new();
    }
    let thrusters = 100.0 + 25.0 * throttle;
    let mut v = vec![
        (EmissionKind::Scrubber, 95.0, Band::Low),
        (EmissionKind::HeaterTick, 90.0, Band::High),
        (EmissionKind::Thrusters, thrusters, Band::Low),
    ];
    if throttle > 0.8 {
        v.push((EmissionKind::Cavitation, thrusters + 20.0, Band::High));
    }
    v
}

/// The store and the hydrophone, stepped like the game does (record,
/// prune, hear), in open water unless thermoclines are given.
struct Rig {
    sounds: SoundsInFlight,
    state: HearingState,
    tick: u64,
    sub: TrenchPos,
    ledger: LedgerTuning,
    hydro: HydrophoneTuning,
    in_flight: InFlightTuning,
    timing: WaveTiming,
    thermoclines: Vec<Thermocline>,
    seed: Seed,
}

impl Rig {
    fn new() -> Self {
        Self {
            sounds: SoundsInFlight::new(),
            state: HearingState::new(),
            tick: 0,
            sub: at(0.0, 0.0, Z),
            ledger: LedgerTuning::default(),
            hydro: HydrophoneTuning::default(),
            in_flight: InFlightTuning::default(),
            timing: WaveTiming::default(),
            thermoclines: Vec::new(),
            seed: Seed(7),
        }
    }

    /// One tick with these sounds starting on it.
    fn step(&mut self, emissions: &[Emission]) {
        self.tick += 1;
        let ledger = Ledger::new(&self.ledger);
        self.sounds.prune(self.tick, &self.timing);
        for e in emissions {
            let reach = ledger.reach_m(
                e.source_level_db,
                e.band,
                self.in_flight.floor_db,
                false,
                self.in_flight.max_range_m,
            );
            self.sounds.record(self.tick, *e, reach);
        }
        let env = AcousticEnv {
            field: &OpenWater,
            thermoclines: &self.thermoclines,
            sofar: &[],
            timing: self.timing,
        };
        let input = HydrophoneInput {
            tick: self.tick,
            seed: self.seed,
            pos: self.sub,
            hull_length_m: 6.0,
            ambient_db: self.ledger.default_listener.ambient_db,
        };
        self.state
            .step(&input, &self.sounds, &env, &ledger, &self.hydro);
    }

    /// One tick of the own sources plus `extra`.
    fn step_own(&mut self, own: &[(EmissionKind, f32, Band)], extra: &[Emission]) {
        let tick = self.tick + 1;
        let mut all: Vec<Emission> = own
            .iter()
            .map(|&(k, l, b)| sound(k, l, b, self.sub, tick))
            .collect();
        all.extend_from_slice(extra);
        self.step(&all);
    }

    fn world(&self) -> Vec<HeardCue> {
        self.state
            .active()
            .chain(self.state.recent())
            .filter(|c| !c.is_self)
            .copied()
            .collect()
    }
}

/// Whether a world impulse of `level` dB (Low) 100 m north is heard with
/// the sub running `own`.
fn hears(own: &[(EmissionKind, f32, Band)], level: f32) -> Option<HeardCue> {
    let mut rig = Rig::new();
    rig.step_own(own, &[]);
    let tick = rig.tick + 1;
    let contact = sound(
        EmissionKind::Impact,
        level,
        Band::Low,
        at(0.0, 100.0, Z),
        tick,
    );
    rig.step_own(own, &[contact]);
    // 100 m at 90 m/s: 67 ticks.
    for _ in 0..80 {
        rig.step_own(own, &[]);
    }
    rig.world().first().copied()
}

#[test]
fn self_noise_raises_the_floor_per_band() {
    let mut rig = Rig::new();
    rig.step_own(&own_sources(true, 0.0), &[]);
    let dark = rig.state.noise_db().expect("noise");
    assert_eq!(
        dark, rig.ledger.default_listener.ambient_db,
        "dark: ambient only"
    );
    let mut rig = Rig::new();
    rig.step_own(&own_sources(false, 0.0), &[]);
    let idle = rig.state.noise_db().expect("noise");
    // 62 ⊕ (100 − 40) ⊕ (95 − 40) = 64.6 dB in Low; 50 ⊕ (90 − 40) = 53 in High.
    assert!((idle.low - 64.63).abs() < 0.01, "{idle:?}");
    assert_eq!(idle.mid, 56.0);
    assert!((idle.high - 53.01).abs() < 0.01, "{idle:?}");
    let mut rig = Rig::new();
    rig.step_own(&own_sources(false, 1.0), &[]);
    let full = rig.state.noise_db().expect("noise");
    assert!((full.low - 85.02).abs() < 0.01, "{full:?}");
    assert!(full.high > 104.0, "cavitation: {full:?}");
}

/// The masking table: a contact 100 m away (Low; 42.5 dB of loss) against
/// the noise of the sub's own running systems.
#[test]
fn quiet_contacts_are_masked_while_the_sub_is_loud() {
    let dark = own_sources(true, 0.0);
    let idle = own_sources(false, 0.0);
    let full = own_sources(false, 1.0);
    // (own, source level, heard): needs 68 dB dark, 70.6 idle, 91.0 at full throttle.
    let table: [(&[(EmissionKind, f32, Band)], f32, bool); 8] = [
        (&dark, 115.0, true),  // 72.5
        (&idle, 115.0, true),  // 72.5
        (&full, 115.0, false), // 72.5
        (&dark, 112.0, true),  // 69.5: only running dark reveals it
        (&idle, 112.0, false), // 69.5
        (&dark, 130.0, true),  // 87.5
        (&full, 130.0, false), // 87.5
        (&full, 135.0, true),  // 92.5
    ];
    for (i, (own, level, want)) in table.into_iter().enumerate() {
        let got = hears(own, level);
        assert_eq!(got.is_some(), want, "row {i}: {level} dB: {got:?}");
        if let Some(c) = got {
            assert_eq!(c.signature_id, "impact");
            assert_eq!(c.band, Band::Low);
            assert_eq!(c.level_db, whole_db(level - 42.5));
            assert!(c.snr_db >= 6, "{c:?}");
            assert!(!c.is_self);
        }
    }
}

#[test]
fn a_cue_is_delayed_by_the_travel_time() {
    for speed in [60.0, 90.0] {
        let mut rig = Rig::new();
        rig.timing.sound_speed_mps = speed;
        rig.step(&[]);
        let contact = sound(EmissionKind::Impact, 130.0, Band::Low, at(0.0, 150.0, Z), 2);
        rig.step(&[contact]);
        let want = tick_at_or_after(t_of(2) + 150.0 / f64::from(speed));
        while rig.tick < want - 1 {
            rig.step(&[]);
            assert!(
                rig.world().is_empty(),
                "{speed}: heard early at {}",
                rig.tick
            );
        }
        rig.step(&[]);
        let c = rig.world()[0];
        assert_eq!(c.onset_tick, want, "{speed} m/s");
    }
}

#[test]
fn bearings_are_jittered_within_bounds_and_quantised() {
    let t = HydrophoneTuning::default();
    for true_deg in [0.0f32, 3.0, 44.0, 181.5, 358.0] {
        for k in 0..=100 {
            let u = k as f32 / 100.0 * 0.999_999;
            let b = t.quantise_bearing(true_deg, u);
            assert!(b < 360);
            assert_eq!(f32::from(b) % t.bearing_step_deg, 0.0, "{b} on the 5° grid");
            let err = (f32::from(b) - true_deg).rem_euclid(360.0);
            let err = err.min(360.0 - err);
            assert!(
                err <= t.bearing_jitter_deg + t.bearing_step_deg / 2.0 + 1e-3,
                "{true_deg}: {b} ({err}°)"
            );
        }
    }
    // Through the hydrophone: a contact due east, heard many times.
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..40 {
        let mut rig = Rig::new();
        rig.seed = Seed(seed);
        let contact = sound(EmissionKind::Impact, 120.0, Band::Low, at(30.0, 0.0, Z), 1);
        rig.step(&[contact]);
        for _ in 0..30 {
            rig.step(&[]);
        }
        let c = rig.world()[0];
        let b = c.bearing_deg.expect("a world cue has a bearing");
        assert!((80..=100).contains(&b), "{b}");
        seen.insert(b);
    }
    assert!(seen.len() >= 3, "the jitter varies with the seed: {seen:?}");
}

#[test]
fn elevation_has_three_steps() {
    let t = HydrophoneTuning::default();
    let sub = at(0.0, 0.0, 3100.0);
    // 100 m away horizontally; tan(10°) · 100 ≈ 17.6 m.
    assert_eq!(t.elevation(sub, at(100.0, 0.0, 3100.0)), Elevation::Level);
    assert_eq!(t.elevation(sub, at(100.0, 0.0, 3085.0)), Elevation::Level);
    assert_eq!(t.elevation(sub, at(100.0, 0.0, 3080.0)), Elevation::Above);
    assert_eq!(t.elevation(sub, at(100.0, 0.0, 3115.0)), Elevation::Level);
    assert_eq!(t.elevation(sub, at(100.0, 0.0, 3120.0)), Elevation::Below);
    assert_eq!(t.elevation(sub, at(0.0, 0.0, 3090.0)), Elevation::Above);
    assert_eq!(t.elevation(sub, at(0.0, 0.0, 3110.0)), Elevation::Below);
    let flat = HydrophoneTuning {
        elevation_level_deg: 0.0,
        ..t.clone()
    };
    assert_eq!(
        flat.elevation(sub, at(100.0, 0.0, 3099.0)),
        Elevation::Above
    );
    // Through the hydrophone.
    let mut rig = Rig::new();
    let up = sound(
        EmissionKind::Impact,
        130.0,
        Band::Low,
        at(0.0, 30.0, Z - 20.0),
        1,
    );
    let down = sound(
        EmissionKind::Flood,
        130.0,
        Band::Mid,
        at(30.0, 0.0, Z + 20.0),
        1,
    );
    rig.step(&[up, down]);
    for _ in 0..40 {
        rig.step(&[]);
    }
    let cues = rig.world();
    let of = |sig: &str| {
        cues.iter()
            .find(|c| c.signature_id == sig)
            .expect(sig)
            .elevation
    };
    assert_eq!(of("impact"), Elevation::Above);
    assert_eq!(of("flood"), Elevation::Below);
}

#[test]
fn a_contact_across_the_thermocline_is_quieter_by_its_loss() {
    let layer = Thermocline {
        depth_m: Z + 2.0,
        energy_loss: 0.95,
    };
    let mut rig = Rig::new();
    rig.thermoclines = vec![layer];
    // Same distance (√(200² + 5²)), one above the sub, one across the layer.
    let same_side = sound(
        EmissionKind::Impact,
        140.0,
        Band::Low,
        at(200.0, 0.0, Z - 5.0),
        1,
    );
    let across = sound(
        EmissionKind::Flood,
        140.0,
        Band::Low,
        at(-200.0, 0.0, Z + 5.0),
        1,
    );
    rig.step(&[same_side, across]);
    for _ in 0..200 {
        rig.step(&[]);
    }
    let cues = rig.world();
    let level = |sig: &str| {
        cues.iter()
            .find(|c| c.signature_id == sig)
            .unwrap_or_else(|| panic!("{sig} heard: {cues:?}"))
            .level_db
    };
    let drop = level("impact") - level("flood");
    let want = layer.transmission_loss_db();
    assert!((want - 13.0).abs() < 0.1);
    assert!((f32::from(drop) - want).abs() <= 1.0, "{drop} dB vs {want}");
    // P5-03: the crossing is heard as muffling, the open path is not.
    let muffle = |sig: &str| {
        cues.iter()
            .find(|c| c.signature_id == sig)
            .map(|c| c.muffle_db)
    };
    assert_eq!(muffle("impact"), Some(0));
    assert_eq!(muffle("flood"), Some(13));
    // ... and the scope draws it amber: it came across a layer (Q237).
    let across = |sig: &str| {
        cues.iter()
            .find(|c| c.signature_id == sig)
            .map(|c| c.across_layer)
    };
    assert_eq!(across("impact"), Some(false));
    assert_eq!(across("flood"), Some(true));
}

#[test]
fn self_cues_are_never_muffled() {
    let mut rig = Rig::new();
    rig.thermoclines = vec![Thermocline {
        depth_m: Z + 1.0,
        energy_loss: 0.98,
    }];
    rig.step_own(&own_sources(false, 1.0), &[]);
    let own: Vec<HeardCue> = rig.state.active().filter(|c| c.is_self).copied().collect();
    assert!(!own.is_empty());
    assert!(
        own.iter().all(|c| c.muffle_db == 0 && !c.across_layer),
        "{own:?}"
    );
}

#[test]
fn every_signature_names_its_kind() {
    for k in SIGNATURE_KINDS {
        assert_eq!(signature_kind(signature_id(k)), Some(k));
    }
    assert_eq!(signature_kind("whale.song"), None);
}

#[test]
fn own_systems_are_self_cues_that_end_when_switched_off() {
    let mut rig = Rig::new();
    let on = own_sources(false, 0.0);
    for _ in 0..10 {
        rig.step_own(&on, &[]);
    }
    let own_cues: Vec<HeardCue> = rig.state.active().filter(|c| c.is_self).copied().collect();
    let sigs: Vec<&str> = own_cues.iter().map(|c| c.signature_id).collect();
    assert_eq!(sigs, ["scrubber", "heater", "thrusters"]);
    let scrubber = own_cues[0];
    assert_eq!(scrubber.onset_tick, 1);
    assert_eq!(scrubber.duration_ticks, 10);
    assert_eq!(scrubber.bearing_deg, None);
    assert_eq!(scrubber.elevation, Elevation::Level);
    assert_eq!(scrubber.level_db, 55, "95 dB at 1 m, 40 dB isolation");
    assert!(
        rig.world().is_empty(),
        "own sounds never come through the ledger"
    );
    // Scrubber off: its cue ends on the first tick without it.
    let without: Vec<_> = on[1..].to_vec();
    rig.step_own(&without, &[]);
    assert!(rig.state.active().all(|c| c.signature_id != "scrubber"));
    let ended = rig
        .state
        .recent()
        .find(|c| c.signature_id == "scrubber")
        .expect("recent");
    assert_eq!((ended.id, ended.duration_ticks), (scrubber.id, 10));
    // Back on: a new cue.
    rig.step_own(&on, &[]);
    let again = rig
        .state
        .active()
        .find(|c| c.signature_id == "scrubber")
        .expect("on");
    assert!(again.id > scrubber.id);
    assert_eq!(again.onset_tick, 12);
}

#[test]
fn own_impulses_are_self_cues_for_their_duration() {
    let mut rig = Rig::new();
    let mut ping = sound(
        EmissionKind::Ping(PingKind::Tick),
        150.0,
        Band::High,
        rig.sub,
        1,
    );
    ping.duration_s = 0.05;
    rig.step(&[ping]);
    let c = *rig.state.active().next().expect("heard");
    assert!(c.is_self);
    assert_eq!(c.signature_id, "ping.tick");
    assert_eq!(c.duration_ticks, 3);
    assert_eq!(c.level_db, 110);
    // SNR against the ambient (the ping is the only own noise).
    assert_eq!(c.snr_db, 60);
    rig.step(&[]);
    rig.step(&[]);
    assert_eq!(rig.state.active().count(), 1, "3 ticks");
    rig.step(&[]);
    assert_eq!(rig.state.active().count(), 0);
    assert_eq!(rig.state.recent().count(), 1);
}

#[test]
fn continuous_world_sources_coalesce_into_one_ongoing_cue() {
    let mut rig = Rig::new();
    let src = at(0.0, 40.0, Z);
    for tick in 1..=60 {
        rig.step(&[sound(EmissionKind::Pump, 120.0, Band::Low, src, tick)]);
    }
    let cues = rig.world();
    assert_eq!(cues.len(), 1, "{cues:?}");
    let c = cues[0];
    // 40 m at 90 m/s: 27 ticks after the first emission.
    assert_eq!(c.onset_tick, tick_at_or_after(t_of(1) + 40.0 / 90.0));
    assert_eq!(c.duration_ticks as u64, 60 - c.onset_tick + 1);
    assert_eq!(c.signature_id, "pump");
    // It stops: the last front arrives, then the hold (15 ticks) runs out.
    for _ in 0..45 {
        rig.step(&[]);
    }
    assert!(rig.state.active().next().is_none());
    let ended = rig.world()[0];
    assert_eq!(ended.id, c.id);
    assert_eq!(ended.last_tick(), tick_at_or_after(t_of(60) + 40.0 / 90.0));
}

#[test]
fn recent_cues_are_bounded() {
    let mut rig = Rig::new();
    rig.hydro.max_recent = 4;
    for tick in 1..=10 {
        let mut ping = sound(
            EmissionKind::Ping(PingKind::Tick),
            150.0,
            Band::High,
            rig.sub,
            tick,
        );
        ping.duration_s = 0.0;
        rig.step(&[ping]);
    }
    rig.step(&[]);
    assert_eq!(rig.state.recent().count(), 4);
    for _ in 0..(10 * 60 + 1) {
        rig.step(&[]);
    }
    assert_eq!(rig.state.recent().count(), 0, "older than recent_s");
}

#[test]
fn the_same_inputs_give_the_same_cues() {
    let run = || {
        let mut rig = Rig::new();
        for tick in 1..=120u64 {
            let mut extra = Vec::new();
            if tick % 7 == 0 {
                extra.push(sound(
                    EmissionKind::Impact,
                    125.0,
                    Band::Low,
                    at(tick as f32, 50.0, Z + 3.0),
                    tick,
                ));
            }
            rig.step_own(&own_sources(false, 0.5), &extra);
        }
        let mut h = StableHasher::new();
        rig.state.hash_into(&mut h);
        (h.finish(), rig.world())
    };
    let (a, cues) = run();
    assert!(!cues.is_empty());
    assert_eq!(run(), (a, cues));
}

#[test]
fn signatures_are_stable_and_distinct() {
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
    let mut sigs: Vec<&str> = kinds.iter().map(|&k| signature_id(k)).collect();
    assert_eq!(sigs[0], "scrubber");
    assert_eq!(sigs[12], "ping.pulse");
    sigs.sort_unstable();
    sigs.dedup();
    assert_eq!(sigs.len(), kinds.len());
}

#[test]
fn validate_rejects_bad_values() {
    let ok = HydrophoneTuning::default();
    assert!(ok.validate().is_ok());
    for bad in [
        HydrophoneTuning {
            bearing_step_deg: 0.0,
            ..ok.clone()
        },
        HydrophoneTuning {
            bearing_jitter_deg: -1.0,
            ..ok.clone()
        },
        HydrophoneTuning {
            elevation_level_deg: 91.0,
            ..ok.clone()
        },
        HydrophoneTuning {
            self_noise_isolation_db: PerBand::splat(-1.0),
            ..ok.clone()
        },
        HydrophoneTuning {
            threshold_db: f32::NAN,
            ..ok.clone()
        },
        HydrophoneTuning {
            max_recent: 5000,
            ..ok.clone()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

/// Per-tick cost of the hydrophone (record, prune, hear) in `test_sector`:
/// the sub idling at the spawn with everything on, 50 world impulses in
/// flight from all four chambers (each marched once on arrival).
/// `cargo test --release -p pinger --lib -- --ignored perf_hearing --nocapture`
#[test]
#[ignore = "timing; run in --release"]
fn perf_hearing() {
    use std::hint::black_box;
    use std::time::Instant;

    let sector = pinger_trench::fixtures::shared_test_sector();
    let ledger_t = LedgerTuning::default();
    let ledger = Ledger::new(&ledger_t);
    let hydro = HydrophoneTuning::default();
    let in_flight = InFlightTuning::default();
    let timing = WaveTiming::default();
    let env = AcousticEnv {
        field: &sector.volume,
        thermoclines: sector.volume.thermoclines(),
        sofar: &[],
        timing,
    };
    let sub = sector.spawn;
    for throttle in [0.0, 1.0] {
        let own = own_sources(false, throttle);
        let mut sounds = SoundsInFlight::new();
        let mut state = HearingState::new();
        let record = |sounds: &mut SoundsInFlight, tick: u64, es: &[Emission]| {
            sounds.prune(tick, &timing);
            for e in es {
                let reach = ledger.reach_m(
                    e.source_level_db,
                    e.band,
                    in_flight.floor_db,
                    false,
                    in_flight.max_range_m,
                );
                sounds.record(tick, *e, reach);
            }
        };
        let input = |tick: u64| HydrophoneInput {
            tick,
            seed: Seed(1),
            pos: sub,
            hull_length_m: 6.0,
            ambient_db: ledger_t.default_listener.ambient_db,
        };
        // Warm up to the steady state of the sub's own sounds.
        let mut tick = 0;
        for _ in 0..400 {
            tick += 1;
            let es: Vec<Emission> = own
                .iter()
                .map(|&(k, l, b)| sound(k, l, b, sub, tick))
                .collect();
            record(&mut sounds, tick, &es);
            state.step(&input(tick), &sounds, &env, &ledger, &hydro);
        }
        let own_in_flight = sounds.len();
        // 50 world impulses on one tick, 20 to 400 m away in the four chambers.
        tick += 1;
        let mut es: Vec<Emission> = own
            .iter()
            .map(|&(k, l, b)| sound(k, l, b, sub, tick))
            .collect();
        for i in 0..50 {
            let c = sector.chambers[i % 4];
            let f = i as f32;
            let p = at(
                c.centre.x + (f * 7.0) % 30.0 - 15.0,
                c.centre.y + (f * 13.0) % 30.0 - 15.0,
                c.centre.z,
            );
            es.push(sound(
                EmissionKind::Impact,
                140.0 + (f * 3.0) % 20.0,
                Band::Low,
                p,
                tick,
            ));
        }
        record(&mut sounds, tick, &es);
        state.step(&input(tick), &sounds, &env, &ledger, &hydro);
        let mut times = Vec::new();
        let mut heard = 0;
        for _ in 0..400 {
            tick += 1;
            let es: Vec<Emission> = own
                .iter()
                .map(|&(k, l, b)| sound(k, l, b, sub, tick))
                .collect();
            let start = Instant::now();
            record(&mut sounds, tick, &es);
            state.step(&input(tick), black_box(&sounds), &env, &ledger, &hydro);
            times.push(start.elapsed().as_secs_f64());
            heard += state.started_on(tick).filter(|c| !c.is_self).count();
        }
        times.sort_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        println!(
            "perf_hearing (throttle {throttle}): {own_in_flight} own + 50 world sounds in flight: mean {:.2} us, median {:.2} us, max {:.2} us per tick; {heard} world cues",
            mean * 1e6,
            times[times.len() / 2] * 1e6,
            times[times.len() - 1] * 1e6,
        );
    }
}

#[test]
fn a_creature_sound_on_the_hull_is_a_contact_not_a_self_cue() {
    // An attached Latcher (P3-05) rasps 2.5 m to starboard (east) of the
    // hull centre: inside a hull length, but a creature's sound.
    let mut rig = Rig::new();
    let on_hull = at(2.5, 0.0, Z);
    for _ in 0..30 {
        let tick = rig.tick + 1;
        rig.step_own(
            &own_sources(false, 0.0),
            &[sound(
                EmissionKind::LatcherScrape,
                115.0,
                Band::Mid,
                on_hull,
                tick,
            )],
        );
    }
    let scrape: Vec<HeardCue> = rig
        .state
        .active()
        .filter(|c| c.signature_id == "latcher.scrape")
        .copied()
        .collect();
    assert_eq!(scrape.len(), 1, "one ongoing cue: {scrape:?}");
    let c = scrape[0];
    assert!(!c.is_self);
    // 2.5 m at 90 m/s is 1.7 ticks: heard from the second tick on.
    assert_eq!(c.duration_ticks, 29);
    let bearing = c.bearing_deg.expect("a contact has a bearing");
    assert!((80..=100).contains(&bearing), "east: {bearing}");
    assert!(c.snr_db > 20, "{c:?}");
    // It is not the sub's own noise either: it does not mask other sounds.
    let noise = rig.state.noise_db().expect("noise");
    let mut quiet = Rig::new();
    quiet.step_own(&own_sources(false, 0.0), &[]);
    assert_eq!(noise, quiet.state.noise_db().expect("noise"));
}

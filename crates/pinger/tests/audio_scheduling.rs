//! P5-08: audio scheduling, without an audio device or an app. An emission
//! goes through the sounds in flight and the hydrophone (the same code the
//! game runs: `SoundsInFlight`, the ledger, `HearingState`), and the cue it
//! makes through `CueVoice::of` (the mapping the audio plays). Checked:
//!
//! * **delay**: a voice starts on the arrival tick, `ceil(r / c · 60)` ticks
//!   after the emission, following the sound speed in force (ADR 0004);
//! * **gain**: the received level sets it, so the ledger's TL shows dB for
//!   dB (times `level_slope`), clamped; never louder than `max_gain_db`;
//! * **cutoff**: rock and thermocline crossings on the way lower it,
//!   monotonically; open water leaves it open;
//! * **direction, looping**: contacts around the listener's heading,
//!   continuous cues looping; self cues get no hydrophone voice (P5-02's
//!   hull foley plays them).

use bevy::math::Vec3;
use pinger::acoustics::{InFlightTuning, SoundsInFlight, tick_at_or_after};
use pinger::audio::Sound;
use pinger::audio::cue_voice::{CueAudioTuning, CueVoice, MAX_CUTOFF_HZ, hrtf_direction};
use pinger::perception::hearing::HydrophoneInput;
use pinger::perception::{Elevation, HeardCue, HearingState, HydrophoneTuning};
use pinger_acoustics::ledger::{AcousticEnv, Ledger, LedgerTuning, OcclusionField, OpenWater};
use pinger_acoustics::timing::WaveTiming;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Band, Emission, EmissionKind, PingKind, Seed, TrenchPos};
use pinger_trench::Thermocline;

const Z: f32 = 3040.0;

fn at(x: f32, y: f32, z: f32) -> TrenchPos {
    TrenchPos::new(x, y, z)
}

/// Rock between `x0` and `x1` (east), everywhere else open water.
struct Slab {
    x0: f32,
    x1: f32,
}

impl OcclusionField for Slab {
    fn solid_fraction(&self, p: TrenchPos) -> f32 {
        if (self.x0..self.x1).contains(&p.x) {
            1.0
        } else {
            0.0
        }
    }
}

/// The store and the hydrophone, stepped like the game (prune, record,
/// hear), the sub dark (no own noise) at the origin.
struct Rig {
    sounds: SoundsInFlight,
    state: HearingState,
    tick: u64,
    ledger: LedgerTuning,
    timing: WaveTiming,
    thermoclines: Vec<Thermocline>,
    rock: Option<Slab>,
    /// Every cue, as first heard.
    cues: Vec<HeardCue>,
}

impl Rig {
    fn new() -> Self {
        Self {
            sounds: SoundsInFlight::new(),
            state: HearingState::new(),
            tick: 0,
            ledger: LedgerTuning::default(),
            timing: WaveTiming::default(),
            thermoclines: Vec::new(),
            rock: None,
            cues: Vec::new(),
        }
    }

    fn step(&mut self, emissions: &[Emission]) {
        self.tick += 1;
        let ledger = Ledger::new(&self.ledger);
        let in_flight = InFlightTuning::default();
        self.sounds.prune(self.tick, &self.timing);
        for e in emissions {
            let reach = ledger.reach_m(
                e.source_level_db,
                e.band,
                in_flight.floor_db,
                false,
                in_flight.max_range_m,
            );
            self.sounds.record(self.tick, *e, reach);
        }
        let field: &dyn OcclusionField = match &self.rock {
            Some(slab) => slab,
            None => &OpenWater,
        };
        let env = AcousticEnv {
            field,
            thermoclines: &self.thermoclines,
            sofar: &[],
            timing: self.timing,
        };
        let input = HydrophoneInput {
            tick: self.tick,
            seed: Seed(11),
            pos: at(0.0, 0.0, Z),
            hull_length_m: 6.0,
            ambient_db: self.ledger.default_listener.ambient_db,
        };
        self.state.step(
            &input,
            &self.sounds,
            &env,
            &ledger,
            &HydrophoneTuning::default(),
        );
        let tick = self.tick;
        self.cues.extend(
            self.state
                .active()
                .filter(|c| c.onset_tick == tick)
                .copied(),
        );
    }

    /// Emit `e` on the next tick, run `ticks` more, and return the cues it made.
    fn hear(&mut self, e: Emission, ticks: u64) -> Vec<HeardCue> {
        let from = self.cues.len();
        self.step(&[e]);
        for _ in 0..ticks {
            self.step(&[]);
        }
        self.cues[from..].to_vec()
    }

    fn t(&self) -> f64 {
        self.tick as f64 / FIXED_TICK_HZ
    }
}

fn impulse(kind: EmissionKind, level: f32, band: Band, pos: TrenchPos, t: f64) -> Emission {
    Emission {
        kind,
        pos,
        t,
        source_level_db: level,
        band,
        duration_s: if kind.is_continuous() {
            1.0 / 60.0
        } else {
            0.05
        },
        directivity: None,
    }
}

/// A clatter click `east` metres east of the sub (and `down` below it).
fn click(rig: &Rig, east: f32, down: f32) -> Emission {
    impulse(
        EmissionKind::ClatterClick,
        150.0,
        Band::High,
        at(east, 0.0, Z + down),
        rig.t(),
    )
}

fn voice(cue: &HeardCue, heading: f32) -> CueVoice {
    CueVoice::of(cue, heading, &CueAudioTuning::default()).expect("a contact has a voice")
}

fn one(cues: &[HeardCue]) -> HeardCue {
    assert_eq!(cues.len(), 1, "one cue: {cues:?}");
    cues[0]
}

#[test]
fn a_voice_starts_on_the_arrival_tick() {
    for (range_m, speed) in [(45.0, 90.0), (90.0, 90.0), (180.0, 90.0), (90.0, 45.0)] {
        let mut rig = Rig::new();
        rig.timing.sound_speed_mps = speed;
        rig.step(&[]);
        let e = click(&rig, range_m, 0.0);
        let cue = one(&rig.hear(e, 400));
        let v = voice(&cue, 0.0);
        assert_eq!(v.start_tick, cue.onset_tick);
        // Tick N ends at N / 60 s: the voice's tick is the first to end at
        // or after the arrival, `r / c` after the emission.
        let arrival = e.t + f64::from(range_m) / f64::from(speed);
        assert_eq!(
            v.start_tick,
            tick_at_or_after(arrival),
            "{range_m} m at {speed} m/s"
        );
        let late_s = v.start_tick as f64 / FIXED_TICK_HZ - arrival;
        assert!(
            (-1e-9..1.0 / FIXED_TICK_HZ).contains(&late_s),
            "{range_m} m at {speed} m/s: {late_s} s late"
        );
    }
    // Twice the range, twice the delay (and half the speed, the same).
    let delay = |range_m: f32, speed: f32| {
        let mut rig = Rig::new();
        rig.timing.sound_speed_mps = speed;
        rig.step(&[]);
        let e = click(&rig, range_m, 0.0);
        voice(&one(&rig.hear(e, 400)), 0.0).start_tick + 401 - rig.tick
    };
    assert_eq!(delay(90.0, 90.0), 60);
    assert_eq!(delay(180.0, 90.0), 120);
    assert_eq!(delay(90.0, 45.0), 120);
}

#[test]
fn gain_follows_the_received_level() {
    let tuning = CueAudioTuning::default();
    let mut rig = Rig::new();
    rig.step(&[]);
    let near = one(&rig.hear(click(&rig, 20.0, 0.0), 120));
    let far = one(&rig.hear(click(&rig, 80.0, 0.0), 120));
    // The ledger: 12 dB of spreading and 4.8 dB of absorption between them.
    let tl = f32::from(near.level_db - far.level_db);
    assert!((tl - 16.8).abs() <= 1.0, "{tl}");
    // With the shipped slope (0.35, Q247) both clicks are loud enough to
    // play at the maximum, so the shipped gains are only ordered and bounded.
    let (gn, gf) = (voice(&near, 0.0).gain_db, voice(&far, 0.0).gain_db);
    assert!(gn >= gf);
    assert!(gn <= tuning.max_gain_db && gf >= tuning.min_gain_db);
    // Below the maximum the gain follows the level at the slope.
    let open = CueAudioTuning {
        reference_level_db: 160.0,
        ..tuning.clone()
    };
    let (gn, gf) = (open.gain_db(near.level_db), open.gain_db(far.level_db));
    assert!(gf > open.min_gain_db && gn < open.max_gain_db, "{gn} {gf}");
    assert!(gn > gf);
    assert!(((gn - gf) - tl * open.level_slope).abs() < 1e-4);
    // dB for dB with a slope of 1.
    let unity = CueAudioTuning {
        level_slope: 1.0,
        reference_level_db: 140.0,
        ..tuning.clone()
    };
    let g = |c: &HeardCue| unity.gain_db(c.level_db);
    assert!(((g(&near) - g(&far)) - tl).abs() < 1e-4);
    // Clamped at both ends, monotonic between.
    let mut last = f32::NEG_INFINITY;
    for level in 0..=200 {
        let gain = tuning.gain_db(level);
        assert!(gain >= last && (tuning.min_gain_db..=tuning.max_gain_db).contains(&gain));
        last = gain;
    }
    assert_eq!(tuning.gain_db(200), tuning.max_gain_db);
    // The shipped slope never reaches the floor for a real level (0 dB plays
    // at -42 dB), so the floor is checked below any level.
    assert_eq!(tuning.gain_db(-100), tuning.min_gain_db);
}

#[test]
fn cutoff_falls_with_rock_and_thermocline_crossings() {
    let cutoff = |rock_m: f32, layers: usize| {
        let mut rig = Rig::new();
        if rock_m > 0.0 {
            rig.rock = Some(Slab {
                x0: 20.0,
                x1: 20.0 + rock_m,
            });
        }
        rig.thermoclines = (0..layers)
            .map(|i| Thermocline {
                depth_m: Z + 2.0 + i as f32,
                energy_loss: 0.95,
            })
            .collect();
        rig.step(&[]);
        // 60 m east and 10 m down: below every layer.
        let e = click(&rig, 60.0, 10.0);
        let cue = one(&rig.hear(e, 120));
        (cue.muffle_db, voice(&cue, 0.0).cutoff_hz)
    };
    let (m0, open) = cutoff(0.0, 0);
    assert_eq!(m0, 0);
    assert_eq!(open, MAX_CUTOFF_HZ);
    let (m1, one_layer) = cutoff(0.0, 1);
    assert_eq!(m1, 13);
    let (m2, two_layers) = cutoff(0.0, 2);
    assert_eq!(m2, 26);
    let (m3, rock) = cutoff(6.0, 0);
    assert!((8..=10).contains(&m3), "6 m of rock at 1.5 dB/m: {m3}");
    let (m4, both) = cutoff(6.0, 1);
    assert!(m4 > m1 && m4 > m3);
    assert!(
        open > one_layer && one_layer > two_layers,
        "{one_layer} / {two_layers}"
    );
    assert!(open > rock && rock > both && one_layer > both);
    // One 13 dB layer at 5 dB per octave: 2.6 octaves down.
    assert!((one_layer - MAX_CUTOFF_HZ / 2f32.powf(2.6)).abs() < 1.0);
    // Never below the floor.
    let t = CueAudioTuning::default();
    assert_eq!(t.cutoff_hz(i16::MAX), t.min_cutoff_hz);
    assert_eq!(t.cutoff_hz(-5), t.open_cutoff_hz);
}

#[test]
fn direction_turns_with_the_heading() {
    let lvl = Elevation::Level;
    let close = |a: Vec3, b: Vec3| (a - b).length() < 1e-5;
    // A contact to the east: right of a sub facing north, ahead facing east,
    // behind facing west.
    assert!(close(hrtf_direction(90.0, 0.0, lvl, 35.0), Vec3::X));
    assert!(close(hrtf_direction(90.0, 90.0, lvl, 35.0), Vec3::NEG_Z));
    assert!(close(hrtf_direction(90.0, 270.0, lvl, 35.0), Vec3::Z));
    assert!(close(hrtf_direction(0.0, 90.0, lvl, 35.0), Vec3::NEG_X));
    // Above and below tilt it; it stays a unit vector.
    let up = hrtf_direction(0.0, 0.0, Elevation::Above, 35.0);
    let down = hrtf_direction(0.0, 0.0, Elevation::Below, 35.0);
    assert!(up.y > 0.5 && down.y < -0.5 && up.z < 0.0);
    assert!((up.length() - 1.0).abs() < 1e-5);

    // Through the hydrophone: a click to the east, heard with its
    // quantised bearing (± 7.5° jitter, 5° steps).
    let mut rig = Rig::new();
    rig.step(&[]);
    let cue = one(&rig.hear(click(&rig, 50.0, 0.0), 60));
    let dir = voice(&cue, 0.0).direction;
    assert!(dir.x > 0.95, "east is to the right: {dir}");
    assert!(
        voice(&cue, 90.0).direction.z < -0.95,
        "ahead when facing east"
    );
}

#[test]
fn self_cues_are_the_hull_foleys_and_presence_loops() {
    let tuning = CueAudioTuning::default();
    let mut rig = Rig::new();
    rig.step(&[]);
    // The sub's own sounds (a ping, its machinery, the decoy thunk) are
    // P5-02's hull foley: no hydrophone voice.
    for (kind, level, band) in [
        (EmissionKind::Ping(PingKind::Sweep), 190.0, Band::Mid),
        (EmissionKind::Scrubber, 95.0, Band::Low),
        (EmissionKind::ClatterLaunch, 100.0, Band::Low),
    ] {
        let own = one(&rig.hear(impulse(kind, level, band, at(0.0, 0.0, Z), rig.t()), 5));
        assert!(own.is_self, "{own:?}");
        assert_eq!(CueVoice::of(&own, 0.0, &tuning), None, "{own:?}");
    }

    let presence = one(&rig.hear(
        impulse(
            EmissionKind::ListenerPresence,
            110.0,
            Band::Low,
            at(0.0, 30.0, Z),
            rig.t(),
        ),
        30,
    ));
    let v = voice(&presence, 0.0);
    assert!(v.looping);
    assert_eq!(v.sound, Sound::ListenerPresence);
    let click = one(&rig.hear(click(&rig, 30.0, 0.0), 30));
    let v = voice(&click, 0.0);
    assert!(!v.looping);
    assert_eq!(v.sound, Sound::ClatterClick);
}

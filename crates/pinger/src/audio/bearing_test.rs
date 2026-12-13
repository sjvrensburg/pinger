//! `--audio-bearing-test`: the P5-03 blindfold test, as a dev aid
//! (protocol: `docs/playtests/p5-bearing-test.md`).
//!
//! On the title screen (it pauses anywhere else) a contact loops on the
//! hydrophone bus from a hidden bearing, through the same mapping as a
//! heard cue ([`hrtf_direction`], [`CueAudioTuning::gain_db`]). The tester,
//! blindfolded, turns with **← / →** until it sounds straight ahead and
//! presses **Space**. Each answer is logged with its error; after
//! [`TRIALS`] trials the log gives the score against the acceptance
//! (within ±30° in at least 80 % of trials). Each new bearing is drawn
//! uniformly around the tester's current facing from the run seed
//! (`--seed`), so a session can be repeated.
//!
//! Never runs without the flag; the contact plays at the level of a
//! 100 dB cue (−15 dB with the default `cue_audio.ron`).

use bevy::prelude::*;
use bevy_seedling::pool::sample_effects::{EffectsQuery, SampleEffects};
use bevy_seedling::prelude::{HrtfNode, SamplePlayer, sample_effects};
use pinger_core::Seed;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};

use super::bank::SoundBank;
use super::buses::{sample_volume, spawn_on_bus};
use super::cue_voice::{CueAudioTuning, hrtf_direction};
use super::hydrophone::{HRTF_OFFSET_M, voice_hrtf};
use super::synth::{BusKind, Sound};
use crate::perception::Elevation;
use crate::runtime::RunSeed;
use crate::state::AppState;
use crate::tuning::Tuned;

/// Trials per session.
pub const TRIALS: u32 = 10;
/// The acceptance: an answer within this of the true bearing is a hit, degrees.
pub const HIT_DEG: f32 = 30.0;
/// ... in at least this share of trials.
pub const PASS_SHARE: f32 = 0.8;
/// How fast ← / → turn the listener, degrees per second.
const TURN_DEG_PER_S: f32 = 60.0;
/// Silence between trials (and before the first), seconds.
const GAP_S: f32 = 1.5;
/// The contact: a broadband scrape, at the level of a cue heard at this, dB.
const CONTACT: Sound = Sound::LatcherScrape;
const CONTACT_LEVEL_DB: i16 = 100;

/// Signed difference `a − b` of two compass angles, degrees, in `(−180, 180]`.
pub fn angle_error(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// One answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Answer {
    /// The hidden bearing, compass degrees.
    pub bearing_deg: f32,
    /// Where the tester faced when answering, compass degrees.
    pub facing_deg: f32,
}

impl Answer {
    /// How far off, degrees (`(−180, 180]`, positive: the contact was to the right).
    pub fn error_deg(&self) -> f32 {
        angle_error(self.bearing_deg, self.facing_deg)
    }

    /// Within [`HIT_DEG`].
    pub fn hit(&self) -> bool {
        self.error_deg().abs() <= HIT_DEG
    }
}

/// Hits out of answers, and whether that passes ([`PASS_SHARE`]).
pub fn score(answers: &[Answer]) -> (usize, usize, bool) {
    let hits = answers.iter().filter(|a| a.hit()).count();
    let n = answers.len();
    (hits, n, n > 0 && hits as f32 >= PASS_SHARE * n as f32)
}

/// The session.
#[derive(Resource, Debug)]
pub struct BearingTest {
    rng: ChaCha8Rng,
    /// Where the tester faces, compass degrees.
    pub facing_deg: f32,
    /// The hidden bearing of the current trial.
    bearing_deg: f32,
    /// The looping contact, while a trial runs.
    voice: Option<Entity>,
    wait_s: f32,
    /// Answers so far.
    pub answers: Vec<Answer>,
}

impl BearingTest {
    /// A session drawing its bearings from `seed`.
    pub fn new(seed: Seed) -> Self {
        Self {
            rng: ChaCha8Rng::seed_from_u64(seed.derive("audio/bearing_test").0),
            facing_deg: 0.0,
            bearing_deg: 0.0,
            voice: None,
            wait_s: GAP_S,
            answers: Vec::new(),
        }
    }

    /// The next hidden bearing: uniform around the current facing.
    pub fn draw_bearing(&mut self) -> f32 {
        let u = (self.rng.next_u32() >> 8) as f32 / (1u32 << 24) as f32;
        (self.facing_deg + 360.0 * u).rem_euclid(360.0)
    }

    /// Whether every trial is answered.
    pub fn done(&self) -> bool {
        self.answers.len() >= TRIALS as usize
    }
}

pub(crate) fn add(app: &mut App) {
    app.add_systems(Update, run_bearing_test.run_if(in_state(AppState::Title)));
}

/// `Update`, on the title screen: run the session.
#[allow(clippy::too_many_arguments)]
fn run_bearing_test(
    time: Res<Time<Real>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    bank: Option<Res<SoundBank>>,
    tuning: Option<Res<Tuned<CueAudioTuning>>>,
    seed: Option<Res<RunSeed>>,
    test: Option<ResMut<BearingTest>>,
    effects: Query<&SampleEffects>,
    mut hrtfs: Query<&mut HrtfNode>,
    mut commands: Commands,
) {
    let Some(mut test) = test else {
        let seed = seed.map_or(Seed(0), |s| s.0);
        commands.insert_resource(BearingTest::new(seed));
        info!(
            "bearing test: {TRIALS} trials. Blindfolded, turn with Left / Right until the \
             sound is straight ahead, then press Space."
        );
        return;
    };
    let (Some(keys), Some(bank), Some(tuning)) = (keys, bank, tuning) else {
        return;
    };
    if test.done() {
        return;
    }
    let dt = time.delta_secs();
    let Some(voice) = test.voice else {
        test.wait_s -= dt;
        if test.wait_s > 0.0 {
            return;
        }
        let Some(sample) = bank.get(CONTACT) else {
            return;
        };
        test.bearing_deg = test.draw_bearing();
        let dir = hrtf_direction(
            test.bearing_deg,
            test.facing_deg,
            Elevation::Level,
            tuning.elevation_deg,
        );
        let level = sample_volume(tuning.gain_db(CONTACT_LEVEL_DB, false));
        let entity = spawn_on_bus(
            &mut commands,
            BusKind::Hydrophone,
            (
                SamplePlayer::new(sample).looping(),
                sample_effects![level, voice_hrtf(dir, tuning.open_cutoff_hz)],
            ),
        )
        .id();
        test.voice = Some(entity);
        info!(
            "bearing test: trial {}/{TRIALS}: where is it? Turn to face it, then Space.",
            test.answers.len() + 1
        );
        return;
    };
    let turn = f32::from(i8::from(keys.pressed(KeyCode::ArrowRight)))
        - f32::from(i8::from(keys.pressed(KeyCode::ArrowLeft)));
    if turn != 0.0 {
        test.facing_deg = (test.facing_deg + turn * TURN_DEG_PER_S * dt).rem_euclid(360.0);
        let dir = hrtf_direction(
            test.bearing_deg,
            test.facing_deg,
            Elevation::Level,
            tuning.elevation_deg,
        );
        if let Ok(fx) = effects.get(voice)
            && let Ok(mut h) = hrtfs.get_effect_mut(fx)
        {
            h.offset = dir * HRTF_OFFSET_M;
        }
    }
    if keys.just_pressed(KeyCode::Space) {
        let answer = Answer {
            bearing_deg: test.bearing_deg,
            facing_deg: test.facing_deg,
        };
        test.answers.push(answer);
        commands.entity(voice).try_despawn();
        test.voice = None;
        test.wait_s = GAP_S;
        info!(
            "bearing test: trial {}/{TRIALS}: off by {:+.0} deg ({})",
            test.answers.len(),
            answer.error_deg(),
            if answer.hit() { "hit" } else { "miss" }
        );
        if test.done() {
            let (hits, n, pass) = score(&test.answers);
            info!(
                "bearing test: {hits}/{n} within +/-{HIT_DEG:.0} deg: {} (needs {:.0} %)",
                if pass { "PASS" } else { "FAIL" },
                PASS_SHARE * 100.0
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angle_error_wraps() {
        assert_eq!(angle_error(10.0, 350.0), 20.0);
        assert_eq!(angle_error(350.0, 10.0), -20.0);
        assert_eq!(angle_error(180.0, 0.0), 180.0);
        assert_eq!(angle_error(90.0, 90.0), 0.0);
    }

    #[test]
    fn scoring_follows_the_acceptance() {
        let a = |b: f32, f: f32| Answer {
            bearing_deg: b,
            facing_deg: f,
        };
        let mut answers: Vec<Answer> = (0..8)
            .map(|i| a(i as f32 * 40.0, i as f32 * 40.0 + 29.0))
            .collect();
        answers.push(a(0.0, 31.0));
        answers.push(a(0.0, 180.0));
        assert_eq!(score(&answers), (8, 10, true));
        answers[0] = a(0.0, 330.0 - 1.0);
        assert_eq!(score(&answers), (7, 10, false));
        assert_eq!(score(&[]), (0, 0, false));
    }

    #[test]
    fn bearings_are_seeded_and_spread_around_the_facing() {
        let draw = |seed| {
            let mut t = BearingTest::new(Seed(seed));
            (0..200).map(|_| t.draw_bearing()).collect::<Vec<f32>>()
        };
        assert_eq!(draw(3), draw(3));
        assert_ne!(draw(3), draw(4));
        let b = draw(3);
        assert!(b.iter().all(|x| (0.0..360.0).contains(x)));
        // Every quadrant gets some.
        for q in 0..4 {
            let lo = q as f32 * 90.0;
            assert!(
                b.iter().any(|x| (lo..lo + 90.0).contains(x)),
                "quadrant {q}"
            );
        }
    }
}

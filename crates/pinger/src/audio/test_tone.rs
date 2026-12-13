//! `--audio-test` (P5-01/P5-09 acceptance): play a test tone on each bus,
//! then every placeholder sound on its bus, once, logging each one, so a
//! human can check both buses (and the hydrophone's left/right) and audition
//! the sound pass. Never runs without the flag.

use bevy::prelude::*;
use bevy_seedling::prelude::{AudioSample, HrtfNode, SamplePlayer, sample_effects};

use super::bank::SoundBank;
use super::buses::{default_hrtf, sample_volume, spawn_on_bus};
use super::synth::{BusKind, Sound};

/// Level of every test item, dB (placeholders are normalised to −6 dBFS,
/// so items peak near −18 dBFS: clearly audible, never loud).
pub const TEST_LEVEL_DB: f32 = -12.0;

/// Silence after each item, seconds.
const GAP_S: f32 = 0.6;

/// Metres from the listener of the hydrophone test tones.
const HYDROPHONE_TEST_RANGE_M: f32 = 2.0;

/// Where a test item plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TestPlacement {
    /// The hull bus (dry).
    Hull,
    /// The hydrophone bus, from this offset (x right, y up, −z ahead).
    Hydrophone(Vec3),
}

/// One item of the test sequence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestItem {
    /// What plays.
    pub sound: Sound,
    /// Where.
    pub placement: TestPlacement,
    /// For the log.
    pub label: &'static str,
}

/// The sequence: the tone on the hull bus, on the hydrophone bus from the
/// right and then the left, then each placeholder on its own bus (external
/// sounds from straight ahead).
pub fn test_sequence() -> Vec<TestItem> {
    let r = HYDROPHONE_TEST_RANGE_M;
    let mut items = vec![
        TestItem {
            sound: Sound::TestTone,
            placement: TestPlacement::Hull,
            label: "test tone, hull bus (centre)",
        },
        TestItem {
            sound: Sound::TestTone,
            placement: TestPlacement::Hydrophone(Vec3::new(r, 0.0, 0.0)),
            label: "test tone, hydrophone bus (right)",
        },
        TestItem {
            sound: Sound::TestTone,
            placement: TestPlacement::Hydrophone(Vec3::new(-r, 0.0, 0.0)),
            label: "test tone, hydrophone bus (left)",
        },
    ];
    items.extend(
        Sound::ALL
            .into_iter()
            .filter(|s| *s != Sound::TestTone)
            .map(|sound| TestItem {
                sound,
                placement: match sound.bus() {
                    BusKind::Hull => TestPlacement::Hull,
                    BusKind::Hydrophone => TestPlacement::Hydrophone(Vec3::new(0.0, 0.0, -r)),
                },
                label: sound.name(),
            }),
    );
    items
}

/// Play `item` once. Returns the entity, or `None` before the bank exists.
pub fn play_test_item(commands: &mut Commands, bank: &SoundBank, item: TestItem) -> Option<Entity> {
    // Loops play once here: the test is an audition, not a soak.
    let player = SamplePlayer::new(bank.get(item.sound)?);
    let level = sample_volume(TEST_LEVEL_DB);
    let entity = match item.placement {
        TestPlacement::Hull => {
            spawn_on_bus(commands, BusKind::Hull, (player, sample_effects![level])).id()
        }
        TestPlacement::Hydrophone(offset) => spawn_on_bus(
            commands,
            BusKind::Hydrophone,
            (
                player,
                sample_effects![
                    level,
                    HrtfNode {
                        offset,
                        ..default_hrtf()
                    }
                ],
            ),
        )
        .id(),
    };
    Some(entity)
}

/// Progress through [`test_sequence`].
#[derive(Resource, Debug)]
pub(crate) struct AudioTestRun {
    items: Vec<TestItem>,
    next: usize,
    wait_s: f32,
}

impl Default for AudioTestRun {
    fn default() -> Self {
        Self {
            items: test_sequence(),
            next: 0,
            // Let the window and stream settle first.
            wait_s: 1.0,
        }
    }
}

/// `Update`: play the next item when the previous one has had its time.
pub(crate) fn run_audio_test(
    time: Res<Time<Real>>,
    bank: Option<Res<SoundBank>>,
    samples: Res<Assets<AudioSample>>,
    mut run: ResMut<AudioTestRun>,
    mut commands: Commands,
) {
    let Some(bank) = bank else { return };
    if run.next >= run.items.len() {
        return;
    }
    run.wait_s -= time.delta_secs();
    if run.wait_s > 0.0 {
        return;
    }
    let item = run.items[run.next];
    run.next += 1;
    if play_test_item(&mut commands, &bank, item).is_some() {
        info!(
            "audio test {}/{}: {}",
            run.next,
            run.items.len(),
            item.label
        );
    }
    let frames = bank
        .get(item.sound)
        .and_then(|h| samples.get(&h))
        .map_or(0, |s| s.get().len_frames());
    let len_s = frames as f32 / bank.sample_rate().max(1) as f32;
    run.wait_s = len_s + GAP_S;
    if run.next == run.items.len() {
        info!("audio test: done");
    }
}

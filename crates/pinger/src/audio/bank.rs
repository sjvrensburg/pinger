//! The sound bank: every [`Sound`] as an [`AudioSample`] asset, synthesised
//! at the stream's sample rate when the stream starts (and again if a
//! restart changes the rate). Firewheel's sampler does not resample
//! in-memory buffers, so they must match the stream.

use std::collections::BTreeMap;
use std::num::{NonZeroU32, NonZeroUsize};
use std::ops::Range;

use bevy::prelude::*;
use bevy_seedling::context::{StreamRestartEvent, StreamStartEvent};
use bevy_seedling::firewheel::sample_resource::{
    SampleResource, SampleResourceInfo, fill_buffers_deinterleaved_f32,
};
use bevy_seedling::prelude::{AudioSample, SamplePlayer, Volume};

use super::synth::Sound;

/// The placeholder sounds, ready to play. Absent until the stream starts.
#[derive(Resource, Debug, Clone)]
pub struct SoundBank {
    samples: BTreeMap<Sound, Handle<AudioSample>>,
    sample_rate: u32,
}

impl SoundBank {
    /// The sample of `sound`.
    pub fn get(&self, sound: Sound) -> Option<Handle<AudioSample>> {
        self.samples.get(&sound).cloned()
    }

    /// The sample rate the bank was synthesised at.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// A player for `sound` at `volume_db` (looping if the sound is a loop).
    pub fn player(&self, sound: Sound, volume_db: f32) -> Option<SamplePlayer> {
        let player = SamplePlayer::new(self.get(sound)?).with_volume(Volume::Decibels(volume_db));
        Some(if sound.loops() {
            player.looping()
        } else {
            player
        })
    }
}

/// Synthesise every sound at `sample_rate` into `assets`.
pub fn build_bank(sample_rate: NonZeroU32, assets: &mut Assets<AudioSample>) -> SoundBank {
    let samples = Sound::ALL
        .into_iter()
        .map(|sound| {
            let data = sound.synthesize(sample_rate.get());
            let resource = MonoSample { data, sample_rate };
            (sound, assets.add(AudioSample::new(resource, sample_rate)))
        })
        .collect();
    SoundBank {
        samples,
        sample_rate: sample_rate.get(),
    }
}

pub(crate) fn on_stream_start(
    start: On<StreamStartEvent>,
    mut assets: ResMut<Assets<AudioSample>>,
    mut commands: Commands,
) {
    commands.insert_resource(build_bank(start.sample_rate, &mut assets));
}

pub(crate) fn on_stream_restart(
    restart: On<StreamRestartEvent>,
    mut assets: ResMut<Assets<AudioSample>>,
    mut commands: Commands,
) {
    if restart.previous_rate != restart.current_rate {
        commands.insert_resource(build_bank(restart.current_rate, &mut assets));
    }
}

/// A mono buffer at a known rate.
///
/// Not Firewheel's `InterleavedResourceF32`: for anything but stereo its
/// `fill_buffers_interleaved` (firewheel-core 0.15) offsets by the start
/// frame twice, so a mono buffer stops filling after the first block and the
/// sampler repeats stale data (found by `tests/audio.rs`). The deinterleaved
/// path is correct.
#[derive(Debug, Clone)]
pub struct MonoSample {
    /// Samples, one channel.
    pub data: Vec<f32>,
    /// Their rate, Hz.
    pub sample_rate: NonZeroU32,
}

impl SampleResourceInfo for MonoSample {
    fn num_channels(&self) -> NonZeroUsize {
        NonZeroUsize::MIN
    }

    fn len_frames(&self) -> u64 {
        self.data.len() as u64
    }

    fn sample_rate(&self) -> Option<NonZeroU32> {
        Some(self.sample_rate)
    }
}

impl SampleResource for MonoSample {
    fn fill_buffers(
        &self,
        out_buffer: &mut [&mut [f32]],
        out_buffer_range: Range<usize>,
        start_frame: u64,
    ) -> usize {
        fill_buffers_deinterleaved_f32(
            out_buffer,
            out_buffer_range,
            start_frame,
            std::slice::from_ref(&self.data),
            self.data.len(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_sample_fills_from_the_start_frame() {
        let s = MonoSample {
            data: (0..1000).map(|i| i as f32).collect(),
            sample_rate: NonZeroU32::new(48_000).expect("nonzero"),
        };
        let mut l = vec![-1.0; 8];
        let mut r = vec![-1.0; 8];
        let n = s.fill_buffers(&mut [&mut l, &mut r], 2..6, 700);
        assert_eq!(n, 4);
        assert_eq!(l, [-1.0, -1.0, 700.0, 701.0, 702.0, 703.0, -1.0, -1.0]);
        // A mono resource fills only the first channel (the sampler copies it).
        assert_eq!(r, [-1.0; 8]);
        // Past the end: partial, then nothing.
        assert_eq!(s.fill_buffers(&mut [&mut l], 0..8, 996), 4);
        assert_eq!(s.fill_buffers(&mut [&mut l], 0..8, 1000), 0);
    }
}

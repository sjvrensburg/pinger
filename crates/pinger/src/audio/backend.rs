//! Where the audio graph's output goes (P5-01).
//!
//! `bevy_seedling`'s own `CpalPlatformPlugin` returns an error from its
//! startup system when there is no device, which Bevy's default error
//! handler turns into a panic. So the game drives the stream itself:
//!
//! * [`AudioBackend::Device`]: open the default output with `cpal`. If that
//!   fails (no device, CI, a busy or headless machine), log a warning and
//!   fall back to the **null sink**: the graph is processed in real time
//!   and its output discarded, so pools, clocks and scheduled events keep
//!   working and nothing panics. A device lost mid-run falls back the same way.
//! * [`AudioBackend::Offline`]: no device is ever opened. The caller pulls
//!   output with [`OfflineAudio::render`] (tests, P5-10's parity recorder).
//!
//! Headless runs never build any of this (see [`super::audio_enabled`]).

use bevy::platform::time::Instant;
use std::num::NonZeroU32;
use std::sync::Mutex;
use std::time::Duration;

use audioadapter_buffers::direct::InterleavedSlice;
use bevy::prelude::*;
use bevy_seedling::context::{AudioContext, SampleRate};
use bevy_seedling::firewheel::ActivateInfo;
use bevy_seedling::firewheel::backend::BackendProcessInfo;
use bevy_seedling::firewheel::node::StreamStatus;
use bevy_seedling::firewheel::processor::FirewheelProcessor;
use bevy_seedling::platform::cpal::{CpalConfig, CpalOutputConfig, CpalStream};
use bevy_seedling::platform::initialize_stream;

/// Which output the audio plugin drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioBackend {
    /// The default output device (falls back to the null sink without one).
    #[default]
    Device,
    /// No device: the caller renders with [`OfflineAudio::render`].
    Offline,
}

/// What is actually running. Presentation state only.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioOutput {
    /// A real output device.
    Device {
        /// Its sample rate, Hz.
        sample_rate: u32,
    },
    /// No device could be used: the graph runs into the null sink.
    NullSink,
    /// Rendered on demand by the caller ([`AudioBackend::Offline`]).
    Offline,
}

/// Sample rate of the null sink and the offline backend.
pub const OFFLINE_SAMPLE_RATE: NonZeroU32 = NonZeroU32::new(48_000).expect("nonzero");

/// Largest block the offline processor is handed at once.
const OFFLINE_BLOCK_FRAMES: usize = 512;

/// The block size the offline processor is made for. In a browser it is the
/// device's: a stream that fails to start has already sent the graph's
/// schedule for its own block size, and a processor made for another one
/// panics on it.
const OFFLINE_MAX_BLOCK_FRAMES: u32 = if cfg!(target_arch = "wasm32") {
    WEB_BLOCK_FRAMES
} else {
    OFFLINE_BLOCK_FRAMES as u32
};

/// Output channels of the offline processor (stereo, like the graph).
pub const OFFLINE_CHANNELS: usize = 2;

/// The null sink never renders more than this per frame (a stall or a
/// debugger pause must not make it catch up for seconds).
const NULL_SINK_MAX_STEP: Duration = Duration::from_millis(100);

/// The running `cpal` stream. Dropping it stops the device.
#[derive(Resource)]
pub(crate) struct DeviceStream(Mutex<CpalStream>);

/// A Firewheel processor driven by the game instead of a device callback.
///
/// With [`AudioBackend::Offline`] the caller renders; as the null sink
/// ([`AudioOutput::NullSink`]) a `Last` system renders in real time and
/// drops the samples.
#[derive(Resource)]
pub struct OfflineAudio {
    processor: Mutex<FirewheelProcessor>,
    sample_rate: NonZeroU32,
    rendered_frames: Mutex<u64>,
    /// Null sink: the wall-clock instant rendered up to.
    paced_until: Mutex<Option<Instant>>,
}

impl OfflineAudio {
    fn new(processor: FirewheelProcessor, sample_rate: NonZeroU32) -> Self {
        Self {
            processor: Mutex::new(processor),
            sample_rate,
            rendered_frames: Mutex::new(0),
            paced_until: Mutex::new(None),
        }
    }

    /// Its sample rate, Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.get()
    }

    /// Process `frames` frames of the graph and return them, interleaved
    /// stereo (`[l0, r0, l1, r1, …]`). Events queued by the last app update
    /// take effect from the first block.
    pub fn render(&self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * OFFLINE_CHANNELS];
        let Ok(mut processor) = self.processor.lock() else {
            return out;
        };
        let Ok(mut rendered) = self.rendered_frames.lock() else {
            return out;
        };
        let input = [0.0_f32; OFFLINE_BLOCK_FRAMES * OFFLINE_CHANNELS];
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(OFFLINE_BLOCK_FRAMES);
            let block = &mut out[done * OFFLINE_CHANNELS..(done + n) * OFFLINE_CHANNELS];
            let (Ok(input), Ok(mut output)) = (
                InterleavedSlice::new(&input[..n * OFFLINE_CHANNELS], OFFLINE_CHANNELS, n),
                InterleavedSlice::new_mut(block, OFFLINE_CHANNELS, n),
            ) else {
                break;
            };
            let since_start =
                Duration::from_secs_f64(*rendered as f64 / self.sample_rate.get() as f64);
            processor.process(
                &input,
                &mut output,
                BackendProcessInfo {
                    frames: n,
                    process_timestamp: None,
                    duration_since_stream_start: since_start,
                    input_stream_status: StreamStatus::empty(),
                    output_stream_status: StreamStatus::empty(),
                    dropped_frames: 0,
                    process_to_playback_delay: None,
                },
            );
            *rendered += n as u64;
            done += n;
        }
        out
    }

    /// Frames rendered so far.
    pub fn rendered_frames(&self) -> u64 {
        self.rendered_frames.lock().map_or(0, |n| *n)
    }
}

/// Set while the null sink waits for the context to release a lost device's processor.
#[derive(Resource)]
pub(crate) struct PendingNullSink;

/// Frames per block in a browser, more than the default. The page's one
/// thread also draws, and on WebGL 2 simulates the water, so a slow frame must
/// not leave a gap. Sound comes up to two blocks late (0.09 or 0.17 s).
const WEB_BLOCK_FRAMES: u32 = if cfg!(feature = "webgl2") { 4096 } else { 2048 };

fn device_config() -> CpalConfig {
    let mut output = CpalOutputConfig::default();
    if cfg!(target_arch = "wasm32") {
        output.desired_block_frames = Some(WEB_BLOCK_FRAMES);
    }
    CpalConfig {
        output,
        ..default()
    }
}

/// `PostStartup` (`SeedlingStartupSystems::StreamInitialization`): start the
/// configured backend. Never returns an error, so it never panics.
pub(crate) fn start_stream(
    In(backend): In<AudioBackend>,
    mut context: ResMut<AudioContext>,
    mut commands: Commands,
) {
    if backend == AudioBackend::Device {
        let started =
            context.with(|cx| CpalStream::new(cx, device_config()).map_err(|e| e.to_string()));
        match started {
            Ok(stream) => {
                let rate = stream.info().sample_rate;
                info!("audio: output device running at {rate} Hz");
                commands.insert_resource(AudioOutput::Device {
                    sample_rate: rate.get(),
                });
                commands.insert_resource(DeviceStream(Mutex::new(stream)));
                initialize_stream(SampleRate::new(rate), commands);
                return;
            }
            Err(err) => {
                warn!("audio: no output device ({err}); sound is off for this run");
            }
        }
    }
    let output = match backend {
        AudioBackend::Device => AudioOutput::NullSink,
        AudioBackend::Offline => AudioOutput::Offline,
    };
    match activate_offline(&mut context, OFFLINE_SAMPLE_RATE) {
        Some(offline) => {
            commands.insert_resource(offline);
        }
        None => error!("audio: the offline audio graph failed to start; sound is off"),
    }
    commands.insert_resource(output);
    // Pools and the sound bank need a sample rate even with no output.
    initialize_stream(SampleRate::new(OFFLINE_SAMPLE_RATE), commands);
}

fn activate_offline(context: &mut AudioContext, rate: NonZeroU32) -> Option<OfflineAudio> {
    let activated = context.with(move |cx| {
        cx.activate(ActivateInfo {
            sample_rate: rate,
            max_block_frames: NonZeroU32::new(OFFLINE_MAX_BLOCK_FRAMES).expect("nonzero"),
            num_stream_in_channels: OFFLINE_CHANNELS as u32,
            num_stream_out_channels: OFFLINE_CHANNELS as u32,
            input_to_output_latency_seconds: 0.0,
        })
        .map_err(|e| e.to_string())
    });
    match activated {
        Ok(processor) => Some(OfflineAudio::new(processor, rate)),
        Err(err) => {
            debug!("audio: offline activation failed: {err}");
            None
        }
    }
}

/// `Last`: log device errors; if the device stopped, drop it and switch to
/// the null sink (no panic, no restart: sound stays off for the run).
pub(crate) fn poll_device(stream: Option<Res<DeviceStream>>, mut commands: Commands) {
    let Some(stream) = stream else { return };
    let Ok(mut stream) = stream.0.lock() else {
        return;
    };
    for err in stream.poll_status() {
        warn!("audio: {err}");
    }
    if !stream.output_stream_ok() {
        warn!("audio: the output device stopped; sound is off for the rest of this run");
        commands.remove_resource::<DeviceStream>();
        commands.insert_resource(PendingNullSink);
        commands.insert_resource(AudioOutput::NullSink);
    }
}

/// `Last`: once the lost device's processor is back in the context, run the
/// graph into the null sink at the old sample rate.
pub(crate) fn activate_null_sink(
    pending: Option<Res<PendingNullSink>>,
    rate: Option<Res<SampleRate>>,
    mut context: ResMut<AudioContext>,
    mut commands: Commands,
) {
    if pending.is_none() {
        return;
    }
    let rate = rate.map_or(OFFLINE_SAMPLE_RATE, |r| r.get());
    if let Some(offline) = activate_offline(&mut context, rate) {
        commands.insert_resource(offline);
        commands.remove_resource::<PendingNullSink>();
    }
}

/// `Last`: the null sink renders as much as real time has passed and
/// discards it, so the audio clock and sample lifetimes keep moving.
pub(crate) fn pump_null_sink(output: Option<Res<AudioOutput>>, offline: Option<Res<OfflineAudio>>) {
    let (Some(AudioOutput::NullSink), Some(offline)) = (output.as_deref(), offline) else {
        return;
    };
    let now = Instant::now();
    let Ok(mut until) = offline.paced_until.lock() else {
        return;
    };
    let elapsed = until.map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
    *until = Some(now);
    drop(until);
    let step = elapsed.min(NULL_SINK_MAX_STEP);
    let frames = (step.as_secs_f64() * offline.sample_rate() as f64) as usize;
    if frames > 0 {
        offline.render(frames);
    }
}

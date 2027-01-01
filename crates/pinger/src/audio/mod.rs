//! Audio (phase 5, ADR 0007): `bevy_seedling` (Firewheel) with two buses
//! into a master, plus the placeholder sound bank.
//!
//! * [`buses`]: `HullBus` (dry) and `HydrophoneBus` (HRTF per sampler) →
//!   `MainBus` → limiter → output (P5-01).
//! * [`settings`]: bus volumes in dB from `assets/settings/audio.ron` and
//!   `UiCommand::SetSetting { key: "audio.*" }` (Q89).
//! * [`backend`]: the output device, with a null-sink fallback, or the
//!   offline renderer for tests (Q88).
//! * [`synth`] + [`bank`]: the placeholder sounds, synthesised in memory at
//!   the stream's sample rate (P5-09, Q91).
//! * [`wav`]: `assets/audio/<name>.wav` replaces the synthesised sound of
//!   that name when present (Q119).
//! * [`foley`]: the hull foley, every `self` cue voiced on the hull bus,
//!   steered by the gauges (P5-02, Q118).
//! * [`test_tone`]: `--audio-test`, a test tone on each bus and an audition
//!   of every placeholder.
//! * [`cue_voice`] + [`hydrophone`]: every world `HeardCue` as a voice,
//!   spatialised on the hydrophone bus (HRTF, gain from the received level,
//!   low-pass from the muffling, started on the arrival tick; P5-03). Self
//!   cues are the hull foley's (P5-02).
//! * [`thermocline`]: the hydrophone bus's low-pass sweep as the sub crosses
//!   a thermocline (P5-04), from the crossing as felt.
//! * [`comms`]: Moss's voiced lines on the hull bus (the cabin speaker),
//!   from `assets/audio/comms/<line id>.wav`, as `MossComms` says them.
//! * [`music`]: a loop on the title, one on the briefing, none in a dive
//!   (Q345), on a bus of its own.
//! * [`bearing_test`]: `--audio-bearing-test`, the blindfold bearing test
//!   (P5-03 acceptance, `docs/playtests/p5-bearing-test.md`).
//!
//! # Agent parity and determinism (ADR 0008)
//! Audio only **presents**: nothing in the simulation reads anything here,
//! no audio state enters the `StateHash`, and volume settings are not
//! tunables (so not in replays or checksums). The emitters render the
//! perception data only: `HeardCue`s (P5-03), checked 1:1 by
//! `tests/audio_parity.rs` (P5-10).
//!
//! # When it runs
//! Only in the windowed game ([`audio_enabled`]): headless runs (CPU and
//! GPU, agents, tests, CI) never add [`PingerAudioPlugin`], so they open no
//! device and spawn no audio thread. `--no-audio` turns it off in a window.
//! With no usable device the plugin falls back to a null sink and logs a
//! warning; it never panics.

pub mod backend;
pub mod bank;
pub mod bearing_test;
pub mod buses;
pub mod comms;
pub mod cue_voice;
pub mod death;
pub mod fade;
pub mod foley;
pub mod hydrophone;
pub mod music;
pub mod settings;
pub mod synth;
pub mod test_tone;
pub mod thermocline;
pub mod wav;

use bevy::prelude::*;
use bevy_seedling::SeedlingCorePlugin;
use bevy_seedling::SeedlingSystems;
use bevy_seedling::prelude::{AudioGraphTemplate, RegisterNode, SeedlingStartupSystems};
use firewheel::nodes::svf::SvfNode;

pub use backend::{AudioBackend, AudioOutput, OfflineAudio};
pub use bank::SoundBank;
pub use buses::{
    HullBus, HullPool, HydrophoneBus, HydrophonePool, MusicBus, MusicPool, spawn_on_bus,
};
pub use cue_voice::{CueAudioTuning, CueVoice};
pub use foley::{FoleyPlugin, FoleyTuning, FoleyVoice};
pub use hydrophone::{CueVoices, VoiceLog, VoiceOf, VoiceStart};
pub use music::{MusicTuning, MusicVoice, Track};
pub use settings::AudioSettings;
pub use synth::{BusKind, Sound};
pub use thermocline::HydrophoneSweep;
pub use wav::{SoundFiles, SoundSource};

use crate::cli::LaunchOptions;
use crate::runtime::RuntimeMode;

/// Whether a run with these options plays audio: the windowed game only,
/// unless `--no-audio`.
pub fn audio_enabled(opts: &LaunchOptions) -> bool {
    opts.mode == RuntimeMode::Windowed && !opts.no_audio
}

/// The audio plugin. Needs `AssetPlugin` (and `TimePlugin`); added by
/// [`build_app`](crate::build_app) only when [`audio_enabled`].
#[derive(Debug, Clone, Default)]
pub struct PingerAudioPlugin {
    /// Device (with null-sink fallback) or offline.
    pub backend: AudioBackend,
    /// `--audio-test`: play the test sequence once at startup.
    pub audio_test: bool,
    /// `--audio-bearing-test`: run the blindfold bearing test.
    pub bearing_test: bool,
    /// Settings to start from; `None` reads [`AudioSettings::default_path`].
    pub settings: Option<AudioSettings>,
}

impl PingerAudioPlugin {
    /// An offline graph rendered by the caller ([`OfflineAudio::render`]),
    /// with default settings: for tests.
    pub fn offline() -> Self {
        Self {
            backend: AudioBackend::Offline,
            audio_test: false,
            bearing_test: false,
            settings: Some(AudioSettings::default()),
        }
    }
}

impl Plugin for PingerAudioPlugin {
    fn build(&self, app: &mut App) {
        let settings = self
            .settings
            .unwrap_or_else(|| AudioSettings::load(&AudioSettings::default_path()));
        let backend = self.backend;
        app.add_plugins((SeedlingCorePlugin, foley::FoleyPlugin))
            // The game builds its own graph (buses::spawn_graph).
            .insert_resource(AudioGraphTemplate::Empty)
            .insert_resource(settings)
            .add_systems(Startup, buses::spawn_graph)
            .add_systems(
                PostStartup,
                (move || backend)
                    .pipe(backend::start_stream)
                    .in_set(SeedlingStartupSystems::StreamInitialization),
            )
            .add_systems(
                Update,
                buses::apply_volumes.run_if(resource_changed::<AudioSettings>),
            )
            .add_systems(FixedUpdate, settings::apply_setting_commands)
            .add_systems(
                Update,
                settings::follow_player_settings.before(buses::apply_volumes),
            )
            .init_resource::<CueVoices>()
            .add_systems(FixedPostUpdate, hydrophone::render_cues)
            // The hydrophone bus's thermocline sweep (bevy_seedling registers
            // the SVF node only with its `effects` feature, which is off).
            .register_node::<SvfNode>()
            .add_systems(FixedPostUpdate, thermocline::sweep_hydrophone)
            .add_systems(FixedPostUpdate, comms::voice_moss)
            .add_systems(FixedPostUpdate, fade::fade_voices)
            .add_systems(FixedPostUpdate, death::play_scene)
            .add_systems(Update, death::hush_outside.after(buses::apply_volumes))
            .add_systems(Update, comms::play_recorder)
            .add_systems(
                Last,
                (
                    backend::poll_device,
                    backend::activate_null_sink,
                    backend::pump_null_sink,
                )
                    .chain()
                    .after(SeedlingSystems::Flush),
            )
            .add_observer(bank::on_stream_start)
            .add_observer(bank::on_stream_restart)
            .add_observer(death::on_stream_start)
            .add_observer(death::on_stream_restart)
            .add_observer(comms::on_stream_start)
            .add_observer(comms::on_stream_restart)
            .add_observer(music::on_stream_start)
            .add_observer(music::on_stream_restart);
        // The listening tests are heard without music.
        if !self.audio_test && !self.bearing_test {
            app.add_systems(Update, (music::load_music, music::play_music).chain());
        }
        if self.audio_test {
            app.init_resource::<test_tone::AudioTestRun>()
                .add_systems(Update, test_tone::run_audio_test);
        }
        if self.bearing_test {
            bearing_test::add(app);
        }
    }
}

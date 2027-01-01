//! Moss's voice on the cabin speaker (2026-12-18): the baked take of each
//! voiced line (`assets/audio/comms/<line id>.wav`), played on the hull bus
//! while [`MossComms`] says the line, and faded out when the link cuts it.
//!
//! Presentation only, like the rest of the audio: it renders what the
//! perception says ([`MossComms::speaking`]). A missing take is silent; the
//! subtitle still shows.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy_seedling::context::{StreamRestartEvent, StreamStartEvent};
use bevy_seedling::prelude::{AudioSample, SamplePlayer, sample_effects};

use super::bank::MonoSample;
use super::buses::{sample_volume, spawn_on_bus};
use super::fade::{CUT_S, DIVE_END_S, fade_out};
use super::synth::BusKind;
use super::wav::load_mono;
use crate::flow::GameText;
use crate::perception::MossComms;

/// The takes, under `assets/`.
pub const VOICE_DIR: &str = "audio/comms";
/// The *Tern*'s last recorder (Q321), under `assets/`.
pub const RECORDER_TAKE: &str = "audio/story/tern_last.wav";

/// Every line's take, ready to play. Absent until the stream starts.
#[derive(Resource, Debug, Clone, Default)]
pub struct CommsVoiceBank(pub BTreeMap<String, Handle<AudioSample>>);

/// The *Tern*'s last recorder, ready to play (`None`: no take). Absent
/// until the stream starts.
#[derive(Resource, Debug, Clone, Default)]
pub struct RecorderTake(pub Option<Handle<AudioSample>>);

/// `<asset root>/assets/audio/comms`.
pub fn voice_dir() -> PathBuf {
    crate::files::base_path().join("assets").join(VOICE_DIR)
}

/// The take of every line in `text` found in `dir`, at `rate`.
pub fn build_voice_bank(
    rate: NonZeroU32,
    dir: &Path,
    text: &GameText,
    assets: &mut Assets<AudioSample>,
) -> CommsVoiceBank {
    let mut bank = BTreeMap::new();
    for line in &text.moss.lines {
        let path = dir.join(format!("{}.wav", line.id));
        if !crate::files::is_file(&path) {
            continue;
        }
        match load_mono(&path, rate.get()) {
            Ok(data) => {
                let sample = AudioSample::new(
                    MonoSample {
                        data,
                        sample_rate: rate,
                    },
                    rate,
                );
                bank.insert(line.id.clone(), assets.add(sample));
            }
            Err(e) => warn!("comms voice {}: {e:?}", path.display()),
        }
    }
    CommsVoiceBank(bank)
}

/// The recorder's take at `rate`, if the file is there.
fn recorder_take(rate: NonZeroU32, assets: &mut Assets<AudioSample>) -> RecorderTake {
    let path = crate::files::base_path().join("assets").join(RECORDER_TAKE);
    if !crate::files::is_file(&path) {
        return RecorderTake(None);
    }
    match load_mono(&path, rate.get()) {
        Ok(data) => RecorderTake(Some(assets.add(AudioSample::new(
            MonoSample {
                data,
                sample_rate: rate,
            },
            rate,
        )))),
        Err(e) => {
            warn!("recorder take {}: {e:?}", path.display());
            RecorderTake(None)
        }
    }
}

fn rebuild(
    rate: NonZeroU32,
    text: Option<&GameText>,
    assets: &mut Assets<AudioSample>,
) -> CommsVoiceBank {
    let fallback;
    let text = match text {
        Some(t) => t,
        None => {
            fallback = GameText::default();
            &fallback
        }
    };
    build_voice_bank(rate, &voice_dir(), text, assets)
}

pub(crate) fn on_stream_start(
    start: On<StreamStartEvent>,
    text: Option<Res<GameText>>,
    mut assets: ResMut<Assets<AudioSample>>,
    mut commands: Commands,
) {
    commands.insert_resource(rebuild(start.sample_rate, text.as_deref(), &mut assets));
    commands.insert_resource(recorder_take(start.sample_rate, &mut assets));
}

pub(crate) fn on_stream_restart(
    restart: On<StreamRestartEvent>,
    text: Option<Res<GameText>>,
    mut assets: ResMut<Assets<AudioSample>>,
    mut commands: Commands,
) {
    if restart.previous_rate != restart.current_rate {
        commands.insert_resource(rebuild(restart.current_rate, text.as_deref(), &mut assets));
        commands.insert_resource(recorder_take(restart.current_rate, &mut assets));
    }
}

/// The take playing: the line's start tick and id, and its player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playing {
    start_tick: u64,
    id: String,
    entity: Entity,
}

/// `FixedPostUpdate`: start the take when a line starts, stop it when the
/// line is cut or the dive ends.
pub(crate) fn voice_moss(
    moss: Option<Res<MossComms>>,
    bank: Option<Res<CommsVoiceBank>>,
    text: Option<Res<GameText>>,
    ended: Option<Res<crate::vessel::DiveEnded>>,
    mut playing: Local<Option<Playing>>,
    mut commands: Commands,
) {
    let now = moss
        .as_deref()
        .and_then(|m| m.speaking.as_ref())
        .map(|s| (s.start_tick, s.id.clone()));
    let same = match (&*playing, &now) {
        (Some(p), Some((t, id))) => p.start_tick == *t && &p.id == id,
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    // A cut, an end or a new line: the old take stops, in a moment and not
    // with a click; with the dive, as its other sounds do (Q351).
    if let Some(p) = playing.take() {
        let seconds = if ended.is_some() { DIVE_END_S } else { CUT_S };
        fade_out::<()>(&mut commands, p.entity, seconds);
    }
    let Some((start_tick, id)) = now else {
        return;
    };
    let Some(sample) = bank.as_deref().and_then(|b| b.0.get(&id)) else {
        return;
    };
    let db = text.as_deref().map_or(0, |t| t.moss.voice_db) as f32;
    let entity = spawn_on_bus(
        &mut commands,
        BusKind::Hull,
        (
            SamplePlayer::new(sample.clone()),
            sample_effects![sample_volume(db)],
        ),
    )
    .id();
    *playing = Some(Playing {
        start_tick,
        id,
        entity,
    });
}

/// `Update` (menus hold the fixed clock): the *Tern*'s last recorder plays
/// while its screen is open (Q321), from the start each time it opens, and
/// stops when it closes. On the cabin speaker, like Moss.
pub(crate) fn play_recorder(
    overlay: Option<Res<crate::flow::MenuOverlay>>,
    take: Option<Res<RecorderTake>>,
    mut playing: Local<Option<Entity>>,
    mut commands: Commands,
) {
    let open = overlay
        .as_deref()
        .and_then(crate::flow::MenuOverlay::top)
        .is_some_and(|m| m == crate::flow::Menu::Recorder);
    match (open, *playing) {
        (true, None) => {
            if let Some(sample) = take.as_deref().and_then(|t| t.0.clone()) {
                let entity = spawn_on_bus(
                    &mut commands,
                    BusKind::Hull,
                    (
                        SamplePlayer::new(sample),
                        sample_effects![sample_volume(0.0)],
                    ),
                )
                .id();
                *playing = Some(entity);
            }
        }
        (false, Some(entity)) => {
            if let Ok(mut e) = commands.get_entity(entity) {
                e.despawn();
            }
            *playing = None;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The story's last word must not be dropped with only a warning in the
    /// log (it was, up to Q328: the take was longer than `MAX_FILE_S`).
    #[test]
    fn the_shipped_recorder_take_loads() {
        let rate = NonZeroU32::new(48_000).expect("nonzero");
        let mut assets = Assets::<AudioSample>::default();
        let take = recorder_take(rate, &mut assets);
        assert!(take.0.is_some(), "{RECORDER_TAKE} (git lfs pull?)");
    }

    /// Every shipped line's take loads.
    #[test]
    fn every_shipped_voice_take_loads() {
        let rate = NonZeroU32::new(48_000).expect("nonzero");
        let text = GameText::load(&GameText::default_dir());
        let bank = build_voice_bank(rate, &voice_dir(), &text, &mut Assets::default());
        for line in &text.moss.lines {
            assert!(bank.0.contains_key(&line.id), "no take of {}", line.id);
        }
    }
}

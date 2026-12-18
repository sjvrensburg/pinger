//! Moss's voice on the cabin speaker (2026-12-18): the baked take of each
//! voiced line (`assets/audio/comms/<line id>.wav`), played on the hull bus
//! while [`MossComms`] says the line, and stopped when the link cuts it.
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
use super::synth::BusKind;
use super::wav::load_mono;
use crate::flow::GameText;
use crate::perception::MossComms;

/// The takes, under `assets/`.
pub const VOICE_DIR: &str = "audio/comms";

/// Every line's take, ready to play. Absent until the stream starts.
#[derive(Resource, Debug, Clone, Default)]
pub struct CommsVoiceBank(pub BTreeMap<String, Handle<AudioSample>>);

/// `<asset root>/assets/audio/comms`.
pub fn voice_dir() -> PathBuf {
    bevy::asset::io::file::FileAssetReader::get_base_path()
        .join("assets")
        .join(VOICE_DIR)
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
        if !path.is_file() {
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
}

pub(crate) fn on_stream_restart(
    restart: On<StreamRestartEvent>,
    text: Option<Res<GameText>>,
    mut assets: ResMut<Assets<AudioSample>>,
    mut commands: Commands,
) {
    if restart.previous_rate != restart.current_rate {
        commands.insert_resource(rebuild(restart.current_rate, text.as_deref(), &mut assets));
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
    // A cut, an end or a new line: the old take stops.
    if let Some(p) = playing.take()
        && let Ok(mut e) = commands.get_entity(p.entity)
    {
        e.despawn();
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

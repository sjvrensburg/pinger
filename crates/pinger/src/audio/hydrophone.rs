//! External emitters (P5-03): every world [`HeardCue`] (not `self`) the
//! hydrophone hears, played as a [`CueVoice`] on the hydrophone bus (ADR
//! 0008 R3: the audio renders cues and nothing else, never emissions or
//! true positions). Self cues are P5-02's hull foley (open question Q116).
//!
//! [`render_cues`] runs once per fixed tick, in `FixedPostUpdate` (after
//! the hearing step of that tick), so a cue starts on the very tick it is
//! heard even when a frame runs several ticks:
//!
//! * a **new world cue** (its id not voiced yet) gets a sampler in the
//!   [`HydrophonePool`](super::HydrophonePool) (gain, then the HRTF with its
//!   low-pass); a self cue gets none ([`CueVoice::of`]);
//! * a **continuous** cue loops, follows the cue (level, muffling, bearing)
//!   tick by tick, and stops on the tick the cue ends;
//! * a **one-shot** plays its sound once (seedling despawns it at the end);
//!   while it plays its direction still follows the heading;
//! * a **train of calls** ([`cue_pulses`](super::cue_voice::cue_pulses): a
//!   swarm's clicks, the Listener's warning) is one cue but plays its sound
//!   for every call heard, each from where that call came: such a voice keeps
//!   its own bearing and level, and only the heading turns it;
//! * every voice turns with the sub: the listener faces the bow, read from
//!   the compass on the [`HudState`] (what the pilot sees);
//! * leaving the dive (the [`HearingState`] goes) stops every voice, and a
//!   new hearing state (a new dive) starts afresh.
//!
//! Nothing here is read by the simulation or hashed. [`VoiceLog`], when a
//! test inserts it, records each voice started (P5-10's parity recorder).

use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy_seedling::pool::sample_effects::SampleEffects;
use bevy_seedling::prelude::{HrtfNode, SamplePlayer, Volume, VolumeNode, sample_effects};

use super::bank::SoundBank;
use super::buses::{default_hrtf, effect_mut, sample_volume, spawn_on_bus};
use super::cue_voice::{CueAudioTuning, CueVoice};
use super::synth::{BusKind, Sound};
use crate::perception::{HeardCue, HearingState, HudState};
use crate::sim::SimTick;
use crate::tuning::Tuned;

/// A voice's distance from the listener in the HRTF, metres: inside the
/// node's reference distance, so the node adds no distance gain (the gain
/// comes from the cue's level, [`CueAudioTuning::gain_db`]).
pub const HRTF_OFFSET_M: f32 = 1.0;

/// On a sampler entity: the cue it voices, as last heard.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct VoiceOf {
    /// The cue (its bearing, level and muffling follow it while it lasts,
    /// but for a `pulse`).
    pub cue: HeardCue,
    /// One call of a train: it stays the call it was.
    pub pulse: bool,
}

/// One voice started (see [`VoiceLog`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceStart {
    /// The cue it voices.
    pub cue_id: u64,
    /// The fixed tick it started on.
    pub tick: u64,
    /// What plays.
    pub sound: Sound,
    /// It loops until its cue ends.
    pub looping: bool,
    /// The sampler entity.
    pub entity: Entity,
}

/// Every voice started, when inserted (tests: P5-10's parity recorder).
#[derive(Resource, Debug, Clone, Default)]
pub struct VoiceLog(pub Vec<VoiceStart>);

/// The cue voices in play. Presentation state only.
#[derive(Resource, Debug, Clone, Default)]
pub struct CueVoices {
    /// Continuous cues and their looping sampler.
    looping: BTreeMap<u64, Entity>,
    /// Every cue id up to this one has been considered.
    voiced_up_to: u64,
}

/// The HRTF of a hydrophone voice: from `direction` (a unit offset),
/// low-passed at `cutoff_hz`.
pub fn voice_hrtf(direction: Vec3, cutoff_hz: f32) -> HrtfNode {
    let mut node = default_hrtf();
    node.offset = direction * HRTF_OFFSET_M;
    node.muffle_cutoff_hz = cutoff_hz;
    // Distance lives in the gain: the node adds neither attenuation nor
    // distance muffling (both off at or under these factors).
    node.distance_attenuation.distance_gain_factor = 0.0;
    node.distance_attenuation.distance_muffle_factor = 0.0;
    node
}

fn spawn_voice(
    commands: &mut Commands,
    bank: &SoundBank,
    cue: &HeardCue,
    voice: &CueVoice,
) -> Option<Entity> {
    let mut player = SamplePlayer::new(bank.get(voice.sound)?).with_volume(Volume::UNITY_GAIN);
    if voice.looping {
        player = player.looping();
    }
    let level = sample_volume(voice.gain_db);
    let tag = VoiceOf {
        cue: *cue,
        pulse: voice.pulse,
    };
    let entity = spawn_on_bus(
        commands,
        BusKind::Hydrophone,
        (
            player,
            tag,
            sample_effects![level, voice_hrtf(voice.direction, voice.cutoff_hz)],
        ),
    )
    .id();
    Some(entity)
}

/// `FixedPostUpdate`: start, follow and stop the cue voices. See the
/// [module docs](self).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_cues(
    hearing: Option<Res<HearingState>>,
    tick: Option<Res<SimTick>>,
    hud: Option<Res<HudState>>,
    tuning: Option<Res<Tuned<CueAudioTuning>>>,
    bank: Option<Res<SoundBank>>,
    mut voices: ResMut<CueVoices>,
    mut log: Option<ResMut<VoiceLog>>,
    mut tags: Query<(Entity, &mut VoiceOf, Option<&SampleEffects>)>,
    mut volumes: Query<&mut VolumeNode>,
    mut hrtfs: Query<&mut HrtfNode>,
    mut commands: Commands,
) {
    let stop_all = |commands: &mut Commands, voices: &mut CueVoices| {
        for (entity, ..) in &tags {
            commands.entity(entity).try_despawn();
        }
        *voices = CueVoices::default();
    };
    // Without the game (a bare audio app) there is nothing to hear.
    let (Some(hearing), Some(tick), Some(tuning)) = (hearing, tick, tuning) else {
        // No dive: silence.
        stop_all(&mut commands, &mut voices);
        return;
    };
    if hearing.is_added() {
        // A new dive: cue ids start again.
        stop_all(&mut commands, &mut voices);
    }
    let heading = hud.map_or(0.0, |h| f32::from(h.heading_deg));

    // Continuous cues that ended: stop.
    let ended: Vec<u64> = voices
        .looping
        .keys()
        .copied()
        .filter(|id| !hearing.active().any(|c| c.id == *id))
        .collect();
    for id in ended {
        if let Some(entity) = voices.looping.remove(&id)
            && let Ok(mut e) = commands.get_entity(entity)
        {
            e.try_despawn();
        }
    }

    // New cues: start. Ids increase with onset, so one high-water mark
    // covers every cue considered.
    if let Some(bank) = bank {
        let from = voices.voiced_up_to;
        let mut up_to = from;
        for cue in hearing.active() {
            up_to = up_to.max(cue.id);
            // A cue already voiced sounds again only for a new call of a
            // train: a call heard this tick is what makes it last until now.
            let again = cue.id <= from;
            if again && cue.last_tick() != tick.0 {
                continue;
            }
            let Some(voice) = CueVoice::of(cue, heading, &tuning) else {
                continue;
            };
            if again && !voice.pulse {
                continue;
            }
            let Some(entity) = spawn_voice(&mut commands, &bank, cue, &voice) else {
                continue;
            };
            if voice.looping {
                voices.looping.insert(cue.id, entity);
            }
            if let Some(log) = log.as_deref_mut() {
                log.0.push(VoiceStart {
                    cue_id: cue.id,
                    tick: tick.0,
                    sound: voice.sound,
                    looping: voice.looping,
                    entity,
                });
            }
        }
        voices.voiced_up_to = up_to;
    }

    // Every voice in play follows its cue and the heading.
    for (_, mut tag, effects) in &mut tags {
        if !tag.pulse
            && let Some(now) = hearing.active().find(|c| c.id == tag.cue.id)
        {
            tag.cue = *now;
        }
        let Some(voice) = CueVoice::of(&tag.cue, heading, &tuning) else {
            continue;
        };
        let Some(effects) = effects else { continue };
        if let Some(mut v) = effect_mut(&mut volumes, effects) {
            let target = Volume::Decibels(voice.gain_db);
            if v.volume != target {
                v.volume = target;
            }
        }
        if let Some(mut h) = effect_mut(&mut hrtfs, effects) {
            let offset = voice.direction * HRTF_OFFSET_M;
            if h.offset != offset || h.muffle_cutoff_hz != voice.cutoff_hz {
                h.offset = offset;
                h.muffle_cutoff_hz = voice.cutoff_hz;
            }
        }
    }
}

//! The sound of the death scenes (Q351, [`crate::death_scene`]): one take
//! per scene (`assets/audio/death/<take>.wav`) on the hull bus, from the tick
//! the dive ends, while the hydrophone's world goes silent around it. The
//! pilot's breath and the hull's creaks fade in the foley.
//!
//! Presentation only: it plays what [`DeathSequence`] says. A missing take is
//! silent; the picture still plays.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy_seedling::context::{StreamRestartEvent, StreamStartEvent};
use bevy_seedling::prelude::{AudioSample, SamplePlayer, VolumeNode, sample_effects};

use super::bank::MonoSample;
use super::buses::{HydrophoneBus, sample_volume, spawn_on_bus};
use super::settings::{AudioSettings, MUTE_DB, bus_volume};
use super::synth::BusKind;
use super::wav::load_mono;
use crate::death_scene::{DeathSceneTuning, moment_of};
use crate::flow::DeathSequence;
use crate::state::AppState;
use crate::tuning::Tuned;

/// The takes, under `assets/`.
pub const DEATH_DIR: &str = "audio/death";

/// Every scene's take by name, ready to play. Absent until the stream starts.
#[derive(Resource, Debug, Clone, Default)]
pub struct DeathTakes(pub BTreeMap<String, Handle<AudioSample>>);

/// The playing take of a death scene.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct DeathVoice(pub String);

/// `<asset root>/assets/audio/death`.
pub fn death_dir() -> PathBuf {
    crate::files::base_path().join("assets").join(DEATH_DIR)
}

/// The takes that `tuning`'s scripts name, found in `dir`, at `rate`.
pub fn build_takes(
    rate: NonZeroU32,
    dir: &Path,
    tuning: &DeathSceneTuning,
    assets: &mut Assets<AudioSample>,
) -> DeathTakes {
    let mut takes = BTreeMap::new();
    for (_, script) in tuning.scripts() {
        let path = dir.join(format!("{}.wav", script.take));
        if takes.contains_key(&script.take) || !crate::files::is_file(&path) {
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
                takes.insert(script.take.clone(), assets.add(sample));
            }
            Err(e) => warn!("death take {}: {e:?}", path.display()),
        }
    }
    DeathTakes(takes)
}

fn rebuild(
    rate: NonZeroU32,
    tuning: Option<&Tuned<DeathSceneTuning>>,
    assets: &mut Assets<AudioSample>,
) -> DeathTakes {
    let fallback = DeathSceneTuning::default();
    build_takes(
        rate,
        &death_dir(),
        tuning.map_or(&fallback, |t| &t.0),
        assets,
    )
}

pub(crate) fn on_stream_start(
    start: On<StreamStartEvent>,
    tuning: Option<Res<Tuned<DeathSceneTuning>>>,
    mut assets: ResMut<Assets<AudioSample>>,
    mut commands: Commands,
) {
    commands.insert_resource(rebuild(start.sample_rate, tuning.as_deref(), &mut assets));
}

pub(crate) fn on_stream_restart(
    restart: On<StreamRestartEvent>,
    tuning: Option<Res<Tuned<DeathSceneTuning>>>,
    mut assets: ResMut<Assets<AudioSample>>,
    mut commands: Commands,
) {
    if restart.previous_rate != restart.current_rate {
        commands.insert_resource(rebuild(
            restart.current_rate,
            tuning.as_deref(),
            &mut assets,
        ));
    }
}

/// `FixedPostUpdate`: the take starts with the sequence and goes with it.
pub(crate) fn play_scene(
    death: Option<Res<DeathSequence>>,
    tuning: Option<Res<Tuned<DeathSceneTuning>>>,
    takes: Option<Res<DeathTakes>>,
    voices: Query<Entity, With<DeathVoice>>,
    mut playing: Local<Option<u64>>,
    mut commands: Commands,
) {
    let Some(death) = death else {
        if playing.take().is_some() {
            for e in &voices {
                commands.entity(e).despawn();
            }
        }
        return;
    };
    if *playing == Some(death.started_tick) {
        return;
    }
    *playing = Some(death.started_tick);
    let fallback = DeathSceneTuning::default();
    let take = &tuning
        .as_deref()
        .map_or(&fallback, |t| &t.0)
        .script(death.cause)
        .take;
    let Some(sample) = takes.as_deref().and_then(|t| t.0.get(take)) else {
        return;
    };
    spawn_on_bus(
        &mut commands,
        BusKind::Hull,
        (
            SamplePlayer::new(sample.clone()),
            sample_effects![sample_volume(0.0)],
            DeathVoice(take.clone()),
        ),
    );
}

/// The hydrophone bus's level with the world outside at `gain` (0-1).
pub fn outside_db(settings_db: f32, gain: f32) -> f32 {
    if gain <= 1e-3 {
        MUTE_DB
    } else {
        settings_db + 20.0 * gain.min(1.0).log10()
    }
}

/// The world outside (0-1) this frame: as the scene has it, then silent under
/// the debrief, where the last voices of the dive still fade; `None`: as the
/// settings have it. `hushed`: whether it was silenced before.
fn outside_gain(moment: Option<f32>, hushed: bool, state: Option<AppState>) -> Option<f32> {
    moment.or((hushed && state == Some(AppState::Debrief)).then_some(0.0))
}

/// `Update`, after the settings: the world outside goes silent in a death
/// scene, and is back once the debrief is left.
pub(crate) fn hush_outside(
    death: Option<Res<DeathSequence>>,
    tuning: Option<Res<Tuned<DeathSceneTuning>>>,
    settings: Res<AudioSettings>,
    state: Option<Res<State<AppState>>>,
    mut hushed: Local<bool>,
    mut buses: Query<&mut VolumeNode, With<HydrophoneBus>>,
) {
    let gain = outside_gain(
        moment_of(death.as_deref(), tuning.as_deref()).map(|m| m.outside),
        *hushed,
        state.map(|s| *s.get()),
    );
    if gain.is_none() && !*hushed {
        return;
    }
    *hushed = gain.is_some();
    let volume = bus_volume(outside_db(settings.hydrophone_db, gain.unwrap_or(1.0)));
    for mut node in &mut buses {
        if node.volume != volume {
            node.volume = volume;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_script_has_its_take() {
        let rate = NonZeroU32::new(48_000).expect("nonzero");
        let t = DeathSceneTuning::default();
        let takes = build_takes(rate, &death_dir(), &t, &mut Assets::default());
        for (name, s) in t.scripts() {
            assert!(
                takes.0.contains_key(&s.take),
                "{name}: no {} (git lfs pull?)",
                s.take
            );
        }
    }

    #[test]
    fn the_world_outside_stays_silent_under_the_debrief_of_a_death() {
        let debrief = Some(AppState::Debrief);
        assert_eq!(
            outside_gain(Some(0.4), false, Some(AppState::Dive)),
            Some(0.4)
        );
        assert_eq!(outside_gain(None, true, debrief), Some(0.0));
        assert_eq!(outside_gain(None, true, Some(AppState::Title)), None);
        // An extraction's debrief leaves it alone.
        assert_eq!(outside_gain(None, false, debrief), None);
    }

    #[test]
    fn the_world_outside_fades_from_its_own_level() {
        assert_eq!(outside_db(-3.0, 1.0), -3.0);
        assert!((outside_db(-3.0, 0.5) + 9.02).abs() < 0.01);
        assert_eq!(outside_db(-3.0, 0.0), MUTE_DB);
    }
}

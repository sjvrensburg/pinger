//! The bus graph (P5-01, ADR 0007):
//!
//! ```text
//!  HullPool samplers ─► [Volume] ─► HullBus ───────┐
//!  (dry)                                           ├─► MainBus (master) ─► Limiter ─► output
//!  HydrophonePool samplers ─► [Volume, Hrtf] ─► HydrophoneBus ─► Sweep ─┤
//!  MusicPool samplers ─► [Volume, low-pass] ─► MusicBus ─────────────────┘
//! ```
//!
//! * [`HullBus`]: the sub's own machinery heard inside the hull, dry and
//!   unspatialised (P5-02 foley plays in [`HullPool`]).
//! * [`HydrophoneBus`]: the world outside through the hydrophone. Each
//!   [`HydrophonePool`] sampler has its own `VolumeNode` and `HrtfNode`;
//!   P5-03 sets the HRTF offset from a `HeardCue`'s bearing and elevation
//!   relative to the heading, and adds the per-emitter low-pass in front of it.
//! * `Sweep`: the hydrophone bus's low-pass, wide open except for the half
//!   second after a thermocline crossing ([`super::thermocline`], P5-04).
//! * [`MusicBus`]: the menu music ([`super::music`], Q345), stereo as it is.
//! * `MainBus` is the master; each bus volume comes from
//!   [`AudioSettings`](super::AudioSettings).

use bevy::ecs::component::Mutable;
use bevy::prelude::*;
use bevy_seedling::prelude::{
    AudioGraphOutput, Connect, HrtfNode, LimiterNode, MainBus, NodeLabel, PoolLabel, SampleEffects,
    SamplerPool, Volume, VolumeNode, sample_effects,
};

use super::settings::{AudioSettings, bus_volume};
use super::synth::BusKind;
use super::thermocline::{HydrophoneSweep, hydrophone_filter};
use crate::perception::ThermoclineFxTuning;
use crate::tuning::Tuned;

/// The dry bus: sounds inside the hull.
#[derive(NodeLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HullBus;

/// The external bus: sounds heard through the hydrophone.
#[derive(NodeLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HydrophoneBus;

/// Sampler pool feeding [`HullBus`].
#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HullPool;

/// Sampler pool feeding [`HydrophoneBus`] (per-sampler HRTF).
#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HydrophonePool;

/// The music's bus (Q345): the title and the briefing, never a dive.
#[derive(NodeLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MusicBus;

/// Sampler pool feeding [`MusicBus`] (a low-pass per sampler).
#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MusicPool;

/// Limiter on the master bus: attack and release, seconds (seedling's
/// game template uses the same).
const LIMITER_ATTACK_S: f32 = 0.003;
const LIMITER_RELEASE_S: f32 = 0.15;

/// `Startup`: spawn the buses and pools. Connections resolve in seedling's
/// `Last` sets once the stream has started.
pub(crate) fn spawn_graph(
    mut commands: Commands,
    settings: Res<AudioSettings>,
    fx: Option<Res<Tuned<ThermoclineFxTuning>>>,
) {
    let sweep = fx.map_or_else(|| ThermoclineFxTuning::default().sweep, |t| t.sweep);
    commands
        .spawn((
            MainBus,
            VolumeNode {
                volume: bus_volume(settings.master_db),
                ..default()
            },
            Name::new("Master bus"),
        ))
        .chain_node(LimiterNode::new(LIMITER_ATTACK_S, LIMITER_RELEASE_S))
        .connect(AudioGraphOutput);
    commands
        .spawn((
            HullBus,
            VolumeNode {
                volume: bus_volume(settings.hull_db),
                ..default()
            },
            Name::new("Hull bus"),
        ))
        .connect(MainBus);
    commands
        .spawn((
            HydrophoneBus,
            VolumeNode {
                volume: bus_volume(settings.hydrophone_db),
                ..default()
            },
            Name::new("Hydrophone bus"),
        ))
        .chain_node((
            hydrophone_filter(&sweep),
            HydrophoneSweep,
            Name::new("Hydrophone sweep"),
        ))
        .connect(MainBus);
    commands
        .spawn((
            SamplerPool(HullPool),
            Name::new("Hull pool"),
            sample_effects![VolumeNode::default()],
        ))
        .connect(HullBus);
    commands
        .spawn((
            SamplerPool(HydrophonePool),
            Name::new("Hydrophone pool"),
            sample_effects![VolumeNode::default(), default_hrtf()],
        ))
        .connect(HydrophoneBus);
    commands
        .spawn((
            MusicBus,
            VolumeNode {
                volume: bus_volume(settings.music_db),
                ..default()
            },
            Name::new("Music bus"),
        ))
        .connect(MainBus);
    commands
        .spawn((
            SamplerPool(MusicPool),
            Name::new("Music pool"),
            sample_effects![
                VolumeNode::default(),
                super::music::music_filter(&super::MusicTuning::default())
            ],
        ))
        .connect(MusicBus);
}

/// The hydrophone pool's HRTF baseline: straight ahead at 1 m (a zero
/// offset has no direction).
pub fn default_hrtf() -> HrtfNode {
    HrtfNode {
        offset: Vec3::NEG_Z,
        ..default()
    }
}

/// The buses, told apart by their labels.
type Buses<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut VolumeNode,
        Has<MainBus>,
        Has<HullBus>,
        Has<HydrophoneBus>,
        Has<MusicBus>,
    ),
>;

/// `Update`, when [`AudioSettings`] changed: push the volumes to the buses.
pub(crate) fn apply_volumes(settings: Res<AudioSettings>, mut buses: Buses) {
    for (mut node, master, hull, hydrophone, music) in &mut buses {
        node.volume = bus_volume(match (master, hull, hydrophone, music) {
            (true, ..) => settings.master_db,
            (_, true, ..) => settings.hull_db,
            (_, _, true, _) => settings.hydrophone_db,
            (.., true) => settings.music_db,
            // A sampler's own level.
            _ => continue,
        });
    }
}

/// A per-sample level, as the pools' `VolumeNode` effect (it can change
/// while the sample plays, unlike `SamplePlayer::volume`).
pub fn sample_volume(db: f32) -> VolumeNode {
    VolumeNode {
        volume: Volume::Decibels(db),
        ..default()
    }
}

/// The node of type `C` among a playing sample's `effects`.
///
/// Not `EffectsQuery::get_effect_mut` (`bevy_seedling` 0.9): it counts all the
/// sample's effects instead of those that match, so for a sample with two it
/// always fails. Up to Q345 the hydrophone's voices never followed their cues.
pub fn effect_mut<'q, C: Component<Mutability = Mutable>>(
    nodes: &'q mut Query<&mut C>,
    effects: &SampleEffects,
) -> Option<Mut<'q, C>> {
    let node = effects.iter().find(|e| nodes.contains(*e))?;
    nodes.get_mut(node).ok()
}

/// Spawn `bundle` (a `SamplePlayer` and friends) into the pool of `bus`.
pub fn spawn_on_bus<'a>(
    commands: &'a mut Commands,
    bus: BusKind,
    bundle: impl Bundle,
) -> EntityCommands<'a> {
    match bus {
        BusKind::Hull => commands.spawn((HullPool, bundle)),
        BusKind::Hydrophone => commands.spawn((HydrophonePool, bundle)),
    }
}

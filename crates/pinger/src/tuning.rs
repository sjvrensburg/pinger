//! Tunables (P0-05): gameplay numbers live in `assets/tuning/<name>.ron`, not in code.
//!
//! * A pure-crate struct becomes tunable by implementing [`Tunable`] here
//!   (file name + validation). Bevy code reads it as `Res<Tuned<T>>`, **every
//!   frame**: never cache values derived from a tunable (ADR 0004).
//! * At app build the file is read **synchronously**, so a run starts with its
//!   final values on tick 1 in every mode (deterministic; no async wait in
//!   Boot). A missing file means defaults; a malformed or invalid file logs a
//!   warning and uses defaults.
//! * In windowed mode the files are also loaded as assets and **hot-reload**
//!   (with `cargo dev`, which enables the file watcher). A bad edit logs a
//!   warning and keeps the previous values.
//! * [`TunablesInForce`] keeps the RON text in force per file. It goes into
//!   `.pingrec` headers and the determinism checksum, and replays restore it
//!   through [`apply_tunable_text`].

use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::path::PathBuf;

use bevy::asset::io::Reader;
use bevy::asset::io::file::FileAssetReader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::prelude::*;
use pinger_acoustics::timing::{PLAYTEST_RANGE_MPS, WaveTiming};
use pinger_core::MaterialPalette;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::determinism::{DeterminismSystems, StateHash};
use crate::runtime::RuntimeMode;

/// A struct loaded from `assets/tuning/<NAME>.ron`.
pub trait Tunable:
    Clone + Default + Serialize + DeserializeOwned + Send + Sync + std::fmt::Debug + 'static
{
    /// File stem under the tuning directory.
    const NAME: &'static str;

    /// Reject values the game cannot run with. The error is logged.
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

impl Tunable for WaveTiming {
    const NAME: &'static str = "wave";

    fn validate(&self) -> Result<(), String> {
        if !PLAYTEST_RANGE_MPS.contains(&self.sound_speed_mps) {
            return Err(format!(
                "sound_speed_mps {} outside the playtest range {:?}",
                self.sound_speed_mps, PLAYTEST_RANGE_MPS
            ));
        }
        if !self.is_stable() {
            return Err(format!("courant {} is not stable", self.courant));
        }
        Ok(())
    }
}

impl Tunable for MaterialPalette {
    const NAME: &'static str = "materials";

    fn validate(&self) -> Result<(), String> {
        for (i, m) in self.entries.iter().enumerate() {
            let ok = (0.0..=1.0).contains(&m.reflection)
                && (0.0..1.0).contains(&m.absorption)
                && m.ambient_noise >= 0.0
                && m.phosphor_hold > 0.0;
            if !ok {
                return Err(format!("material {i} out of range: {m:?}"));
            }
        }
        Ok(())
    }
}

/// The values of tunable `T` in force. Read it every frame.
#[derive(Resource, Debug, Clone, Default, Deref, DerefMut)]
pub struct Tuned<T: Tunable>(pub T);

/// Directory the tunables are read from (`--tunables`, default `assets/tuning`).
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct TuningDir(pub PathBuf);

impl TuningDir {
    /// `<asset root>/assets/tuning`, the same place Bevy's asset server looks.
    pub fn default_dir() -> PathBuf {
        FileAssetReader::get_base_path()
            .join("assets")
            .join("tuning")
    }

    fn is_default(&self) -> bool {
        self.0 == Self::default_dir()
    }
}

impl Default for TuningDir {
    fn default() -> Self {
        Self(Self::default_dir())
    }
}

/// RON text in force per tunable file (name → text). Recorded in replays.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct TunablesInForce(pub BTreeMap<String, String>);

type Applier = fn(&mut World, &str) -> Result<(), String>;

#[derive(Resource, Default)]
struct TunableRegistry(BTreeMap<&'static str, Applier>);

/// Parse and validate RON text as `T`.
pub fn parse_tunable<T: Tunable>(text: &str) -> Result<T, String> {
    let value: T = ron::from_str(text).map_err(|e| format!("{}.ron: {e}", T::NAME))?;
    value
        .validate()
        .map_err(|e| format!("{}.ron: {e}", T::NAME))?;
    Ok(value)
}

fn apply<T: Tunable>(world: &mut World, text: &str) -> Result<(), String> {
    let value = parse_tunable::<T>(text)?;
    world.insert_resource(Tuned(value));
    world
        .resource_mut::<TunablesInForce>()
        .0
        .insert(T::NAME.to_string(), text.to_string());
    Ok(())
}

/// Replace tunable `name` with the values in `text` (used by replays and agent
/// `Reset`). Errors name the file and the problem.
pub fn apply_tunable_text(world: &mut World, name: &str, text: &str) -> Result<(), String> {
    let applier = world
        .get_resource::<TunableRegistry>()
        .and_then(|r| r.0.get(name).copied())
        .ok_or_else(|| format!("unknown tunable {name:?}"))?;
    applier(world, text)
}

/// Makes `T` tunable from `<TuningDir>/<T::NAME>.ron`.
pub struct TunablesPlugin<T: Tunable>(PhantomData<T>);

impl<T: Tunable> Default for TunablesPlugin<T> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<T: Tunable> Plugin for TunablesPlugin<T> {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<TuningCorePlugin>() {
            app.add_plugins(TuningCorePlugin);
        }
        let dir = app.world().resource::<TuningDir>().clone();
        let path = dir.0.join(format!("{}.ron", T::NAME));
        let (value, text) = match std::fs::read_to_string(&path) {
            Ok(text) => match parse_tunable::<T>(&text) {
                Ok(v) => (v, text),
                Err(err) => {
                    warn!("tunables: {err}; using defaults");
                    default_with_text::<T>()
                }
            },
            Err(err) => {
                info!(
                    "tunables: {} not read ({err}); using defaults",
                    path.display()
                );
                default_with_text::<T>()
            }
        };
        app.insert_resource(Tuned(value));
        app.world_mut()
            .resource_mut::<TunablesInForce>()
            .0
            .insert(T::NAME.to_string(), text);
        app.world_mut()
            .resource_mut::<TunableRegistry>()
            .0
            .insert(T::NAME, apply::<T>);

        let windowed = app.world().get_resource::<RuntimeMode>() == Some(&RuntimeMode::Windowed);
        if windowed && dir.is_default() && app.is_plugin_added::<AssetPlugin>() {
            app.add_systems(Startup, watch::<T>)
                .add_systems(PreUpdate, reload::<T>);
        }
    }
}

fn default_with_text<T: Tunable>() -> (T, String) {
    let value = T::default();
    let text = ron::ser::to_string_pretty(&value, ron::ser::PrettyConfig::default())
        .unwrap_or_else(|e| format!("// default (serialise failed: {e})"));
    (value, text)
}

/// Shared parts: registry, text map, checksum contribution, asset loader.
struct TuningCorePlugin;

impl Plugin for TuningCorePlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<TuningDir>() {
            app.init_resource::<TuningDir>();
        }
        app.init_resource::<TunablesInForce>()
            .init_resource::<TunableRegistry>()
            .add_systems(
                FixedLast,
                hash_tunables.in_set(DeterminismSystems::Contribute),
            );
        if app.is_plugin_added::<AssetPlugin>() {
            app.init_asset::<TuningText>()
                .register_asset_loader(TuningTextLoader);
        }
    }
}

fn hash_tunables(force: Res<TunablesInForce>, mut hash: ResMut<StateHash>) {
    hash.add("tunables", |h| {
        for (name, text) in &force.0 {
            h.write_str(name).write_str(text);
        }
    });
}

/// Raw text of a tuning file, as an asset so the file watcher can reload it.
#[derive(Asset, TypePath, Debug)]
pub struct TuningText(pub String);

#[derive(Default, TypePath)]
struct TuningTextLoader;

impl AssetLoader for TuningTextLoader {
    type Asset = TuningText;
    type Settings = ();
    type Error = std::io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<TuningText, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        String::from_utf8(bytes)
            .map(TuningText)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    fn extensions(&self) -> &[&str] {
        &["ron"]
    }
}

#[derive(Resource)]
struct Watched<T: Tunable>(Handle<TuningText>, PhantomData<T>);

fn watch<T: Tunable>(server: Res<AssetServer>, mut commands: Commands) {
    let handle = server.load::<TuningText>(format!("tuning/{}.ron", T::NAME));
    commands.insert_resource(Watched::<T>(handle, PhantomData));
}

fn reload<T: Tunable>(
    mut events: MessageReader<AssetEvent<TuningText>>,
    watched: Option<Res<Watched<T>>>,
    texts: Res<Assets<TuningText>>,
    force: Res<TunablesInForce>,
    mut commands: Commands,
) {
    let Some(watched) = watched else { return };
    for event in events.read() {
        let id = match event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => *id,
            _ => continue,
        };
        if id != watched.0.id() {
            continue;
        }
        let Some(TuningText(text)) = texts.get(id) else {
            continue;
        };
        if force.0.get(T::NAME) == Some(text) {
            continue;
        }
        match parse_tunable::<T>(text) {
            Ok(value) => {
                info!("tunables: reloaded {}.ron: {value:?}", T::NAME);
                let text = text.clone();
                commands.insert_resource(Tuned(value));
                commands.queue(move |world: &mut World| {
                    world
                        .resource_mut::<TunablesInForce>()
                        .0
                        .insert(T::NAME.to_string(), text);
                });
            }
            Err(err) => warn!("tunables: {err}; keeping previous values"),
        }
    }
}

/// Registers every shipped tunable. Part of [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct GameTunablesPlugin;

impl Plugin for GameTunablesPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            TunablesPlugin::<WaveTiming>::default(),
            TunablesPlugin::<MaterialPalette>::default(),
        ));
    }
}

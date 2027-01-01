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
//!   warning and keeps the previous values. Replays never hot-reload: the
//!   recorded tunables stay in force (`ReplayRun`, P2-19).
//! * [`TunablesInForce`] keeps the RON text in force per file. It goes into
//!   `.pingrec` headers and the determinism checksum, and replays restore it
//!   through [`apply_tunable_text`].

use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::path::PathBuf;

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::prelude::*;
use pinger_acoustics::fdtd::FdtdParams;
use pinger_acoustics::ledger::LedgerTuning;
use pinger_acoustics::passive::PassiveTuning;
use pinger_acoustics::phosphor::PhosphorTuning;
use pinger_acoustics::timing::{
    COURANT_LIMIT_2D, PLAYTEST_RANGE_MPS, REFERENCE_COURANT, WaveTiming, damping_per_substep,
};
use pinger_acoustics::waveform::PingTuning;
use pinger_core::MaterialPalette;
use pinger_fauna::FaunaTuning;
use pinger_procgen::GenConfig;
use pinger_vessel::{MotionTuning, NoiseTuning, ResourceTuning, SonarTuning};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::acoustics::InFlightTuning;
use crate::ai::ListenerBodyTuning;
use crate::crt::CrtTuning;
use crate::determinism::{DeterminismSystems, StateHash};
use crate::hud::HudTuning;
use crate::perception::{BearingRingTuning, FathometerTuning, HydrophoneTuning, ScopeTuning};
use crate::runtime::RuntimeMode;
use crate::vessel::{ClatterTuning, DiveTuning, ImpactTuning};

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

    /// Whether the text in force goes into the world checksum. Only
    /// presentation that no rule, perception or observation reads may opt
    /// out (the palette, Q270): its text is still recorded in `.pingrec`
    /// headers, but changing it never changes a checksum, and recordings
    /// made before it existed keep theirs.
    const HASHED: bool = true;
}

impl Tunable for crate::palette::Palette {
    const NAME: &'static str = "palette";
    const HASHED: bool = false;

    fn validate(&self) -> Result<(), String> {
        self.check()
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
                && m.absorption >= 0.0
                // Rescaled with the Courant number (P1-17): below 1 even at the limit.
                && damping_per_substep(m.absorption, COURANT_LIMIT_2D) < 1.0
                && m.ambient_noise >= 0.0
                // 0: never glows (the Listener's absorber, P3-06a).
                && m.phosphor_hold >= 0.0;
            if !ok {
                return Err(format!("material {i} out of range: {m:?}"));
            }
        }
        Ok(())
    }
}

impl Tunable for PhosphorTuning {
    const NAME: &'static str = "phosphor";

    fn validate(&self) -> Result<(), String> {
        PhosphorTuning::validate(self)
    }
}

impl Tunable for FdtdParams {
    const NAME: &'static str = "fdtd";

    fn validate(&self) -> Result<(), String> {
        // The window is 512 cells (ADR 0003); the sponge must leave most of it usable.
        if !(1..=64).contains(&self.sponge_width) {
            return Err(format!("sponge_width {} outside 1..=64", self.sponge_width));
        }
        // Rescaled with the Courant number (P1-17); it must stay below 1 even at the limit.
        let at_limit = damping_per_substep(self.sponge_max, COURANT_LIMIT_2D);
        if !(self.sponge_max >= 0.0 && at_limit < 1.0) {
            return Err(format!(
                "sponge_max {} outside [0, {:.3}) (damping {at_limit} at the Courant limit)",
                self.sponge_max,
                REFERENCE_COURANT / COURANT_LIMIT_2D
            ));
        }
        if !(self.wall_ref_wavelength_cells >= 0.0 && self.wall_ref_wavelength_cells.is_finite()) {
            return Err(format!(
                "wall_ref_wavelength_cells {} must be >= 0",
                self.wall_ref_wavelength_cells
            ));
        }
        if !(self.quiet_epsilon >= 0.0 && self.quiet_epsilon.is_finite()) {
            return Err(format!("quiet_epsilon {} must be >= 0", self.quiet_epsilon));
        }
        Ok(())
    }
}

impl Tunable for InFlightTuning {
    const NAME: &'static str = "in_flight";

    fn validate(&self) -> Result<(), String> {
        InFlightTuning::validate(self)
    }
}

impl Tunable for crate::ai::CreatureTuning {
    const NAME: &'static str = "creatures";

    fn validate(&self) -> Result<(), String> {
        crate::ai::CreatureTuning::validate(self)
    }
}

impl Tunable for HydrophoneTuning {
    const NAME: &'static str = "hearing";

    fn validate(&self) -> Result<(), String> {
        HydrophoneTuning::validate(self)
    }
}

impl Tunable for ScopeTuning {
    const NAME: &'static str = "scope";

    fn validate(&self) -> Result<(), String> {
        ScopeTuning::validate(self)
    }
}

impl Tunable for ListenerBodyTuning {
    const NAME: &'static str = "listener_body";

    fn validate(&self) -> Result<(), String> {
        ListenerBodyTuning::validate(self)
    }
}

impl Tunable for FathometerTuning {
    const NAME: &'static str = "fathometer";

    fn validate(&self) -> Result<(), String> {
        FathometerTuning::validate(self)
    }
}

impl Tunable for PingTuning {
    const NAME: &'static str = "pings";

    fn validate(&self) -> Result<(), String> {
        PingTuning::validate(self)
    }
}

impl Tunable for CrtTuning {
    const NAME: &'static str = "crt";

    fn validate(&self) -> Result<(), String> {
        CrtTuning::validate(self)
    }
}

impl Tunable for MotionTuning {
    const NAME: &'static str = "motion";

    fn validate(&self) -> Result<(), String> {
        MotionTuning::validate(self)
    }
}

impl Tunable for ResourceTuning {
    const NAME: &'static str = "resources";

    fn validate(&self) -> Result<(), String> {
        ResourceTuning::validate(self)
    }
}

impl Tunable for SonarTuning {
    const NAME: &'static str = "sonar";

    fn validate(&self) -> Result<(), String> {
        SonarTuning::validate(self)
    }
}

impl Tunable for NoiseTuning {
    const NAME: &'static str = "noise";

    fn validate(&self) -> Result<(), String> {
        NoiseTuning::validate(self)
    }
}

impl Tunable for DiveTuning {
    const NAME: &'static str = "dive";

    fn validate(&self) -> Result<(), String> {
        DiveTuning::validate(self)
    }
}

impl Tunable for crate::flow::FlowTuning {
    const NAME: &'static str = "flow";

    fn validate(&self) -> Result<(), String> {
        crate::flow::FlowTuning::validate(self)
    }
}

impl Tunable for crate::recorders::RecorderTuning {
    const NAME: &'static str = "recorders";

    fn validate(&self) -> Result<(), String> {
        crate::recorders::RecorderTuning::validate(self)
    }
}

impl Tunable for ImpactTuning {
    const NAME: &'static str = "impact";

    fn validate(&self) -> Result<(), String> {
        ImpactTuning::validate(self)
    }
}

impl Tunable for PassiveTuning {
    const NAME: &'static str = "passive";

    fn validate(&self) -> Result<(), String> {
        PassiveTuning::validate(self)
    }
}

impl Tunable for LedgerTuning {
    const NAME: &'static str = "acoustics";

    fn validate(&self) -> Result<(), String> {
        LedgerTuning::validate(self)
    }
}

impl Tunable for FaunaTuning {
    const NAME: &'static str = "fauna";

    fn validate(&self) -> Result<(), String> {
        FaunaTuning::validate(self)
    }
}

impl Tunable for ClatterTuning {
    const NAME: &'static str = "clatter";

    fn validate(&self) -> Result<(), String> {
        ClatterTuning::validate(self)
    }
}

impl Tunable for crate::perception::GuidanceTuning {
    const NAME: &'static str = "guidance";

    fn validate(&self) -> Result<(), String> {
        crate::perception::GuidanceTuning::validate(self)
    }
}

impl Tunable for crate::perception::WaterfallTuning {
    const NAME: &'static str = "waterfall";

    fn validate(&self) -> Result<(), String> {
        crate::perception::WaterfallTuning::validate(self)
    }
}

impl Tunable for BearingRingTuning {
    const NAME: &'static str = "bearing_ring";

    fn validate(&self) -> Result<(), String> {
        BearingRingTuning::validate(self)
    }
}

impl Tunable for crate::audio::CueAudioTuning {
    const NAME: &'static str = "cue_audio";

    fn validate(&self) -> Result<(), String> {
        crate::audio::CueAudioTuning::validate(self)
    }
}

impl Tunable for crate::perception::ThermoclineFxTuning {
    const NAME: &'static str = "thermocline_fx";

    fn validate(&self) -> Result<(), String> {
        crate::perception::ThermoclineFxTuning::validate(self)
    }
}

impl Tunable for HudTuning {
    const NAME: &'static str = "hud";

    fn validate(&self) -> Result<(), String> {
        HudTuning::validate(self)
    }
}

impl Tunable for GenConfig {
    const NAME: &'static str = "procgen";

    fn validate(&self) -> Result<(), String> {
        GenConfig::validate(self).map_err(|e| e.to_string())
    }
}

impl Tunable for crate::perception::BriefingMapTuning {
    const NAME: &'static str = "briefing_map";
    const HASHED: bool = false;

    fn validate(&self) -> Result<(), String> {
        crate::perception::BriefingMapTuning::validate(self)
    }
}

impl Tunable for crate::audio::MusicTuning {
    const NAME: &'static str = "music";
    const HASHED: bool = false;

    fn validate(&self) -> Result<(), String> {
        crate::audio::MusicTuning::validate(self)
    }
}

impl Tunable for crate::squeeze::SqueezeTuning {
    const NAME: &'static str = "squeeze";
    const HASHED: bool = false;

    fn validate(&self) -> Result<(), String> {
        crate::squeeze::SqueezeTuning::validate(self)
    }
}

impl Tunable for crate::death_scene::DeathSceneTuning {
    const NAME: &'static str = "death_scene";
    const HASHED: bool = false;

    fn validate(&self) -> Result<(), String> {
        crate::death_scene::DeathSceneTuning::validate(self)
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
        crate::files::base_path().join("assets").join("tuning")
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

/// Tunables left out of the world checksum ([`Tunable::HASHED`] false).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct UnhashedTunables(pub std::collections::BTreeSet<&'static str>);

/// Tunables the command line set (`--sector`): hot reload leaves them alone,
/// so the values a run started with stay in force.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct PinnedTunables(pub std::collections::BTreeSet<String>);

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

/// Tunables that no longer exist but that older recordings carry: `haptics`,
/// a gamepad's rumble (removed in Q330).
const RETIRED: [&str; 1] = ["haptics"];

/// Replace tunable `name` with the values in `text` (used by replays and agent
/// `Reset`). Errors name the file and the problem. The text of a [`RETIRED`]
/// one is only kept, so an older recording's checksum still covers it.
pub fn apply_tunable_text(world: &mut World, name: &str, text: &str) -> Result<(), String> {
    if RETIRED.contains(&name) {
        world
            .resource_mut::<TunablesInForce>()
            .0
            .insert(name.to_string(), text.to_string());
        return Ok(());
    }
    let applier = world
        .get_resource::<TunableRegistry>()
        .and_then(|r| r.0.get(name).copied())
        .ok_or_else(|| format!("unknown tunable {name:?}"))?;
    applier(world, text)
}

/// [`apply_tunable_text`], then keep it from hot reloading
/// ([`PinnedTunables`]). For values the command line sets.
pub fn pin_tunable_text(world: &mut World, name: &str, text: &str) -> Result<(), String> {
    apply_tunable_text(world, name, text)?;
    world
        .get_resource_or_init::<PinnedTunables>()
        .0
        .insert(name.to_string());
    Ok(())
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
        let (value, text) = match crate::files::read_to_string(&path) {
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
        if !T::HASHED {
            app.world_mut()
                .resource_mut::<UnhashedTunables>()
                .0
                .insert(T::NAME);
        }

        let windowed = app.world().get_resource::<RuntimeMode>() == Some(&RuntimeMode::Windowed);
        // A replay keeps its recorded tunables (P2-19).
        let replay = app.world().contains_resource::<crate::runtime::ReplayRun>();
        if windowed && !replay && dir.is_default() && app.is_plugin_added::<AssetPlugin>() {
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
            .init_resource::<UnhashedTunables>()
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

fn hash_tunables(
    force: Res<TunablesInForce>,
    unhashed: Res<UnhashedTunables>,
    mut hash: ResMut<StateHash>,
) {
    hash.add("tunables", |h| {
        for (name, text) in &force.0 {
            if !unhashed.0.contains(name.as_str()) {
                h.write_str(name).write_str(text);
            }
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
    pinned: Option<Res<PinnedTunables>>,
    mut commands: Commands,
) {
    let Some(watched) = watched else { return };
    if pinned.is_some_and(|p| p.0.contains(T::NAME)) {
        events.clear();
        return;
    }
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
        ))
        .add_plugins((
            TunablesPlugin::<PhosphorTuning>::default(),
            TunablesPlugin::<PingTuning>::default(),
            TunablesPlugin::<FdtdParams>::default(),
            TunablesPlugin::<CrtTuning>::default(),
            TunablesPlugin::<ScopeTuning>::default(),
        ))
        .add_plugins((
            TunablesPlugin::<MotionTuning>::default(),
            TunablesPlugin::<ResourceTuning>::default(),
            TunablesPlugin::<NoiseTuning>::default(),
            TunablesPlugin::<ImpactTuning>::default(),
            TunablesPlugin::<FathometerTuning>::default(),
            TunablesPlugin::<HudTuning>::default(),
        ))
        .add_plugins((
            TunablesPlugin::<SonarTuning>::default(),
            TunablesPlugin::<PassiveTuning>::default(),
            TunablesPlugin::<LedgerTuning>::default(),
            TunablesPlugin::<FaunaTuning>::default(),
            TunablesPlugin::<crate::ai::CreatureTuning>::default(),
            TunablesPlugin::<GenConfig>::default(),
        ))
        .add_plugins((
            TunablesPlugin::<InFlightTuning>::default(),
            TunablesPlugin::<HydrophoneTuning>::default(),
            TunablesPlugin::<ListenerBodyTuning>::default(),
            TunablesPlugin::<DiveTuning>::default(),
            TunablesPlugin::<ClatterTuning>::default(),
            TunablesPlugin::<BearingRingTuning>::default(),
            TunablesPlugin::<crate::perception::WaterfallTuning>::default(),
            TunablesPlugin::<crate::perception::GuidanceTuning>::default(),
            TunablesPlugin::<crate::audio::CueAudioTuning>::default(),
        ))
        .add_plugins((
            TunablesPlugin::<crate::flow::FlowTuning>::default(),
            TunablesPlugin::<crate::recorders::RecorderTuning>::default(),
            TunablesPlugin::<crate::perception::ThermoclineFxTuning>::default(),
            TunablesPlugin::<crate::palette::Palette>::default(),
            TunablesPlugin::<crate::squeeze::SqueezeTuning>::default(),
            TunablesPlugin::<crate::perception::BriefingMapTuning>::default(),
            TunablesPlugin::<crate::audio::MusicTuning>::default(),
            TunablesPlugin::<crate::death_scene::DeathSceneTuning>::default(),
        ));
    }
}

/// Replace the numbers after successive occurrences of `field:` in RON text
/// with `values` (in order), keeping comments and layout. Returns `None` if
/// there are fewer occurrences than values. Used by the dev tuning panel's
/// "save to RON", so hand-written comments in `assets/tuning` survive.
pub fn rewrite_ron_numbers(text: &str, field: &str, values: &[f32]) -> Option<String> {
    let key = format!("{field}:");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    for value in values {
        // Find the next occurrence that is a whole field name, outside comments.
        let pos = loop {
            let i = rest.find(&key)?;
            let line_start = rest[..i].rfind('\n').map_or(0, |n| n + 1);
            let in_comment = rest[line_start..i].contains("//");
            let whole = rest[..i]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            if whole && !in_comment {
                break i;
            }
            out.push_str(&rest[..i + key.len()]);
            rest = &rest[i + key.len()..];
        };
        let after = pos + key.len();
        out.push_str(&rest[..after]);
        rest = &rest[after..];
        let ws = rest.len() - rest.trim_start().len();
        out.push_str(&rest[..ws]);
        rest = &rest[ws..];
        let num_len = rest
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
            .unwrap_or(rest.len());
        if num_len == 0 {
            return None;
        }
        let mut formatted = format!("{value}");
        if !formatted.contains(['.', 'e', 'E']) {
            formatted.push_str(".0");
        }
        out.push_str(&formatted);
        rest = &rest[num_len..];
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_keeps_comments_and_layout() {
        let text = "// sound_speed_mps: 1.0 in a comment\n(\n    // speed\n    sound_speed_mps: 90.0,\n    courant: 0.5,\n)\n";
        let out = rewrite_ron_numbers(text, "sound_speed_mps", &[120.0]).expect("rewrite");
        assert_eq!(
            out,
            text.replace("sound_speed_mps: 90.0", "sound_speed_mps: 120.0")
        );
        let t: WaveTiming = ron::from_str(&out).expect("still parses");
        assert_eq!(t.sound_speed_mps, 120.0);
    }

    #[test]
    fn rewrite_successive_occurrences_and_whole_names() {
        let text = "(a: [(xreflection: 9.0, reflection: 0.5), (reflection: -1.25e0)])";
        let out = rewrite_ron_numbers(text, "reflection", &[0.25, 0.75]).expect("rewrite");
        assert_eq!(
            out,
            "(a: [(xreflection: 9.0, reflection: 0.25), (reflection: 0.75)])"
        );
        assert!(rewrite_ron_numbers(text, "reflection", &[1.0, 2.0, 3.0]).is_none());
    }

    #[test]
    fn shipped_pings_parse_and_match_defaults() {
        let path = TuningDir::default_dir().join("pings.ron");
        let text = std::fs::read_to_string(path).expect("shipped pings.ron");
        assert_eq!(
            parse_tunable::<PingTuning>(&text).expect("parse"),
            PingTuning::default()
        );
    }

    #[test]
    fn shipped_materials_round_trip_through_rewrite() {
        let path = TuningDir::default_dir().join("materials.ron");
        let text = std::fs::read_to_string(path).expect("shipped materials.ron");
        let pal = MaterialPalette::default();
        let refl: Vec<f32> = pal.entries.iter().map(|m| m.reflection).collect();
        let out = rewrite_ron_numbers(&text, "reflection", &refl).expect("rewrite");
        assert_eq!(out, text, "same values must give the same text");
        assert_eq!(parse_tunable::<MaterialPalette>(&out).expect("parse"), pal);
    }

    #[test]
    fn shipped_fdtd_parses_as_default() {
        let path = TuningDir::default_dir().join("fdtd.ron");
        let text = std::fs::read_to_string(path).expect("shipped fdtd.ron");
        assert_eq!(
            parse_tunable::<FdtdParams>(&text).expect("parse"),
            FdtdParams::default()
        );
        assert!(parse_tunable::<FdtdParams>("(sponge_width: 0)").is_err());
        assert!(parse_tunable::<FdtdParams>("(sponge_max: 1.5)").is_err());
    }

    #[test]
    fn shipped_crt_parses_as_default() {
        let path = TuningDir::default_dir().join("crt.ron");
        let text = std::fs::read_to_string(path).expect("shipped crt.ron");
        assert_eq!(
            parse_tunable::<CrtTuning>(&text).expect("parse"),
            CrtTuning::default()
        );
        assert!(parse_tunable::<CrtTuning>("(flicker_intensity: 1.5)").is_err());
        assert!(parse_tunable::<CrtTuning>("(scope_fraction: 0.0)").is_err());
        let off = CrtTuning::default().effects_off();
        assert!(off.validate().is_ok());
    }

    #[test]
    fn shipped_phosphor_parses_as_default() {
        let path = TuningDir::default_dir().join("phosphor.ron");
        let text = std::fs::read_to_string(path).expect("shipped phosphor.ron");
        let t = parse_tunable::<PhosphorTuning>(&text).expect("parse");
        assert_eq!(t, PhosphorTuning::default());
        assert!(parse_tunable::<PhosphorTuning>("(lock_fraction: 1.5)").is_err());
    }

    #[test]
    fn shipped_vessel_tunables_parse_as_default() {
        let read = |name: &str| {
            std::fs::read_to_string(TuningDir::default_dir().join(format!("{name}.ron")))
                .unwrap_or_else(|e| panic!("shipped {name}.ron: {e}"))
        };
        assert_eq!(
            parse_tunable::<MotionTuning>(&read("motion")).expect("parse"),
            MotionTuning::default()
        );
        assert_eq!(
            parse_tunable::<ResourceTuning>(&read("resources")).expect("parse"),
            ResourceTuning::default()
        );
        assert_eq!(
            parse_tunable::<NoiseTuning>(&read("noise")).expect("parse"),
            NoiseTuning::default()
        );
        assert!(parse_tunable::<MotionTuning>("(mass_kg: -1.0)").is_err());
        assert!(parse_tunable::<ResourceTuning>("(battery_capacity_wh: 0.0)").is_err());
        assert!(parse_tunable::<NoiseTuning>("(sweep_half_angle_deg: 0.0)").is_err());
        assert_eq!(
            parse_tunable::<ImpactTuning>(&read("impact")).expect("parse"),
            ImpactTuning::default()
        );
        assert!(parse_tunable::<ImpactTuning>("(jolt_amplitude_max: -0.1)").is_err());
        assert_eq!(
            parse_tunable::<SonarTuning>(&read("sonar")).expect("parse"),
            SonarTuning::default()
        );
        assert!(parse_tunable::<SonarTuning>("(rate_jitter: 1.0)").is_err());
        assert!(parse_tunable::<SonarTuning>("(gauge_segments: 0)").is_err());
        assert_eq!(
            parse_tunable::<crate::flow::FlowTuning>(&read("flow")).expect("parse"),
            crate::flow::FlowTuning::default()
        );
        assert!(parse_tunable::<crate::flow::FlowTuning>("(death_sequence_s: -1.0)").is_err());
        assert_eq!(
            parse_tunable::<crate::recorders::RecorderTuning>(&read("recorders")).expect("parse"),
            crate::recorders::RecorderTuning::default()
        );
        assert!(parse_tunable::<crate::recorders::RecorderTuning>("(reach_m: 0.0)").is_err());
    }

    #[test]
    fn shipped_acoustics_parses_as_default() {
        let path = TuningDir::default_dir().join("acoustics.ron");
        let text = std::fs::read_to_string(path).expect("shipped acoustics.ron");
        assert_eq!(
            parse_tunable::<LedgerTuning>(&text).expect("parse"),
            LedgerTuning::default()
        );
        assert!(parse_tunable::<LedgerTuning>("(occlusion_step_m: 0.0)").is_err());
        assert!(parse_tunable::<LedgerTuning>("(cone_off_axis_db: -1.0)").is_err());
    }

    #[test]
    fn shipped_fauna_parses_as_default() {
        let path = TuningDir::default_dir().join("fauna.ron");
        let text = std::fs::read_to_string(path).expect("shipped fauna.ron");
        assert_eq!(
            parse_tunable::<FaunaTuning>(&text).expect("parse"),
            FaunaTuning::default()
        );
    }

    #[test]
    fn shipped_listener_body_parses_as_default() {
        let path = TuningDir::default_dir().join("listener_body.ron");
        let text = std::fs::read_to_string(path).expect("shipped listener_body.ron");
        assert_eq!(
            parse_tunable::<ListenerBodyTuning>(&text).expect("parse"),
            ListenerBodyTuning::default()
        );
        assert!(parse_tunable::<ListenerBodyTuning>("(width_m: 40.0)").is_err());
        assert!(parse_tunable::<ListenerBodyTuning>("(ghost_min_m: 3.0)").is_err());
        assert!(parse_tunable::<ListenerBodyTuning>("(contact_damage_pct: 120.0)").is_err());
    }

    #[test]
    fn shipped_hearing_tunables_parse_as_default() {
        let read =
            |name: &str| std::fs::read_to_string(TuningDir::default_dir().join(name)).expect(name);
        assert_eq!(
            parse_tunable::<InFlightTuning>(&read("in_flight.ron")).expect("parse"),
            InFlightTuning::default()
        );
        assert_eq!(
            parse_tunable::<HydrophoneTuning>(&read("hearing.ron")).expect("parse"),
            HydrophoneTuning::default()
        );
        assert!(parse_tunable::<InFlightTuning>("(max_range_m: 0.0)").is_err());
        assert!(parse_tunable::<HydrophoneTuning>("(bearing_step_deg: 0.0)").is_err());
    }

    #[test]
    fn shipped_clatter_parses_as_default() {
        let path = TuningDir::default_dir().join("clatter.ron");
        let text = std::fs::read_to_string(path).expect("shipped clatter.ron");
        assert_eq!(
            parse_tunable::<ClatterTuning>(&text).expect("parse"),
            ClatterTuning::default()
        );
        assert!(parse_tunable::<ClatterTuning>("(clicks_min: 0)").is_err());
        assert!(parse_tunable::<ClatterTuning>("(drag_per_s: 0.0)").is_err());
    }

    #[test]
    fn shipped_scope_parses_as_default() {
        let path = TuningDir::default_dir().join("scope.ron");
        let text = std::fs::read_to_string(path).expect("shipped scope.ron");
        assert_eq!(
            parse_tunable::<ScopeTuning>(&text).expect("parse"),
            ScopeTuning::default()
        );
        let heading = parse_tunable::<ScopeTuning>(
            "(size: 64, orientation: heading_up, quantisation: Gamma(2.2), saturation: 0.5)",
        )
        .expect("parse");
        assert_eq!(heading.size, 64);
        assert_eq!(heading.quantisation.gamma(), 2.2);
        assert!(parse_tunable::<ScopeTuning>("(size: 0)").is_err());
        assert!(parse_tunable::<ScopeTuning>("(size: 4096)").is_err());
        assert!(parse_tunable::<ScopeTuning>("(saturation: 0.0)").is_err());
        assert!(parse_tunable::<ScopeTuning>("(quantisation: Gamma(-1.0))").is_err());
    }

    #[test]
    fn shipped_death_scene_parses_as_default_and_is_not_hashed() {
        use crate::death_scene::DeathSceneTuning;
        let path = TuningDir::default_dir().join("death_scene.ron");
        let text = std::fs::read_to_string(path).expect("shipped death_scene.ron");
        assert_eq!(
            parse_tunable::<DeathSceneTuning>(&text).expect("parse"),
            DeathSceneTuning::default()
        );
        const { assert!(!<DeathSceneTuning as Tunable>::HASHED) };
    }

    #[test]
    fn shipped_palette_parses_as_default_and_is_not_hashed() {
        use bevy::ecs::system::RunSystemOnce;

        use crate::palette::Palette;
        let path = TuningDir::default_dir().join("palette.ron");
        let text = std::fs::read_to_string(path).expect("shipped palette.ron");
        assert_eq!(
            parse_tunable::<Palette>(&text).expect("parse"),
            Palette::default()
        );
        assert!(parse_tunable::<Palette>("(screen: \"teal\")").is_err());
        assert!(
            parse_tunable::<Palette>("(layer_cold: \"#C2E68A\")").is_err(),
            "layers that differ by hue alone"
        );
        const { assert!(!<Palette as Tunable>::HASHED) };

        // Retinting changes no checksum.
        let checksum = |palette: Option<&str>| {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .init_resource::<StateHash>()
                .add_plugins(TunablesPlugin::<Palette>::default())
                .add_plugins(TunablesPlugin::<PingTuning>::default());
            if let Some(text) = palette {
                apply_tunable_text(app.world_mut(), "palette", text).expect("apply");
            }
            app.world_mut()
                .run_system_once(hash_tunables)
                .expect("hash");
            format!("{:?}", app.world().resource::<StateHash>())
        };
        assert_eq!(
            checksum(None),
            checksum(Some("(screen: \"#50E0E0\")")),
            "the palette is not in the checksum"
        );
    }
}

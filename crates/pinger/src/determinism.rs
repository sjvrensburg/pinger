//! Determinism checks (P0-10, ADR 0008 R2/R7).
//!
//! Every [`ChecksumSettings::every`] fixed ticks, plugins hash their
//! gameplay-relevant state into [`StateHash`]; the result is appended to
//! [`WorldChecksum`]. The same build + seed + tunables + backend + command log
//! must give the same checksum sequence (bit-exact on the CPU backend).
//!
//! **Adding state:** when your plugin owns gameplay state (vessel, creatures,
//! RNG positions, the CPU wave field…), add a system
//! `.add_systems(FixedLast, hash_mine.in_set(DeterminismSystems::Contribute))`
//! that calls [`StateHash::add`]. Contributions are combined order-independently,
//! so contributing systems need no ordering among themselves. Hash floats by
//! bit pattern ([`StableHasher::write_f32`]) and iterate in a stable order
//! (sorted ids, never `HashMap` order).

use bevy::prelude::*;
use pinger_agent_protocol::{Checkpoint, Checksum};
use pinger_core::StableHasher;

use crate::AppState;
use crate::runtime::RunSeed;
use crate::sim::SimTick;

/// How often checksums are taken.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChecksumSettings {
    /// Fixed ticks between checkpoints (default 60: once per game second).
    pub every: u64,
}

impl Default for ChecksumSettings {
    fn default() -> Self {
        Self { every: 60 }
    }
}

/// Accumulates this checkpoint's contributions. Only valid inside
/// [`DeterminismSystems::Contribute`].
#[derive(Resource, Debug, Default)]
pub struct StateHash {
    acc: u64,
}

impl StateHash {
    /// Add one labelled contribution. Order of `add` calls does not matter;
    /// the label keeps equal data from different owners apart.
    pub fn add(&mut self, label: &str, write: impl FnOnce(&mut StableHasher)) {
        let mut h = StableHasher::new();
        h.write_str(label);
        write(&mut h);
        self.acc = self.acc.wrapping_add(h.finish());
    }
}

/// Every checkpoint of this run, plus a running chain over all of them.
#[derive(Resource, Debug, Default, Clone)]
pub struct WorldChecksum {
    history: Vec<Checkpoint>,
    chain: StableHasher,
}

impl WorldChecksum {
    /// All checkpoints so far, in tick order.
    pub fn history(&self) -> &[Checkpoint] {
        &self.history
    }

    /// One checksum summarising every checkpoint so far.
    pub fn chain(&self) -> Checksum {
        Checksum(self.chain.finish())
    }

    fn push(&mut self, cp: Checkpoint) {
        self.chain.write_u64(cp.tick).write_u64(cp.checksum.0);
        self.history.push(cp);
    }
}

/// Checksum phases in `FixedLast`, chained in this order.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum DeterminismSystems {
    /// Reset [`StateHash`].
    Begin,
    /// Plugins add their state.
    Contribute,
    /// Record the checkpoint.
    Finish,
}

/// Run condition: this tick is a checkpoint.
pub fn checksum_due(tick: Res<SimTick>, settings: Res<ChecksumSettings>) -> bool {
    settings.every > 0 && tick.0 > 0 && tick.0.is_multiple_of(settings.every)
}

/// Registers checksumming. Part of [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct DeterminismPlugin;

impl Plugin for DeterminismPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChecksumSettings>()
            .init_resource::<StateHash>()
            .init_resource::<WorldChecksum>()
            .configure_sets(
                FixedLast,
                (
                    DeterminismSystems::Begin,
                    DeterminismSystems::Contribute,
                    DeterminismSystems::Finish,
                )
                    .chain()
                    .run_if(checksum_due),
            )
            .add_systems(FixedLast, begin.in_set(DeterminismSystems::Begin))
            .add_systems(FixedLast, finish.in_set(DeterminismSystems::Finish))
            .add_systems(FixedLast, hash_core.in_set(DeterminismSystems::Contribute));
    }
}

fn begin(mut hash: ResMut<StateHash>) {
    hash.acc = 0;
}

fn finish(tick: Res<SimTick>, hash: Res<StateHash>, mut sum: ResMut<WorldChecksum>) {
    sum.push(Checkpoint {
        tick: tick.0,
        checksum: Checksum(hash.acc),
    });
}

fn hash_core(
    mut hash: ResMut<StateHash>,
    tick: Res<SimTick>,
    seed: Option<Res<RunSeed>>,
    state: Res<State<AppState>>,
) {
    hash.add("core", |h| {
        h.write_u64(tick.0)
            .write_u64(seed.map_or(0, |s| s.0.0))
            .write_str(&format!("{:?}", state.get()));
    });
}

/// Build a `.pingrec` from a finished (or paused) run.
pub fn recording(world: &World) -> pinger_agent_protocol::PingRec {
    use pinger_agent_protocol::{PROTOCOL_VERSION, PingRecHeader, replay::PINGREC_FORMAT};
    let mode = world
        .get_resource::<crate::RuntimeMode>()
        .copied()
        .unwrap_or_default();
    pinger_agent_protocol::PingRec {
        header: PingRecHeader {
            format: PINGREC_FORMAT.into(),
            protocol_version: PROTOCOL_VERSION,
            build: env!("CARGO_PKG_VERSION").into(),
            git_sha: option_env!("PINGER_GIT_SHA").map(Into::into),
            seed: world.get_resource::<RunSeed>().map_or(0, |s| s.0.0),
            backend: crate::wave::backend::run_label(
                mode,
                world
                    .get_resource::<crate::wave::WaveBackend>()
                    .copied()
                    .unwrap_or(crate::wave::WaveBackend::default_for(mode)),
            ),
            channel: "fair".into(),
            checksum_every: world.resource::<ChecksumSettings>().every,
            tunables: world
                .get_resource::<crate::tuning::TunablesInForce>()
                .map(|t| t.0.clone())
                .unwrap_or_default(),
        },
        commands: world
            .resource::<crate::command::RecordedCommands>()
            .0
            .clone(),
        checkpoints: world.resource::<WorldChecksum>().history().to_vec(),
        notes: Vec::new(),
    }
}

/// Prepare `app` to play `rec` back: the recorded tunables, replay command
/// source, its feed and its checksum interval. Returns the number of ticks to
/// run. The seed must already match (`build_app` with `rec.header.seed`).
pub fn install_replay(app: &mut App, rec: &pinger_agent_protocol::PingRec) -> Result<u64, String> {
    for (name, text) in &rec.header.tunables {
        crate::tuning::apply_tunable_text(app.world_mut(), name, text)?;
    }
    app.insert_resource(crate::command::CommandSource::Replay)
        .insert_resource(crate::command::ReplayFeed {
            log: rec.commands.clone(),
        })
        .insert_resource(ChecksumSettings {
            every: rec.header.checksum_every,
        });
    Ok(rec.commands.next_tick().saturating_sub(1))
}

//! Wave-field listener sampling (P3-02): what the simulated pressure field
//! sounds like at up to 64 [`WaveListener`]s, on both backends, as a
//! [`WaveHearing`] component on each listener entity.
//!
//! # Diagnostic only (open question Q30, decided)
//!
//! Gameplay hearing is the deterministic acoustic ledger's (P3-01, P3-03).
//! A [`WaveHearing`] is a **measurement**, for debug overlays (P3-08),
//! presentation, and calibrating the ledger's occlusion and reverberation
//! constants against the field (`tests/listeners.rs`, the `test_sector`
//! table). Nothing in `FixedUpdate` gameplay may read it and nothing of it is
//! hashed: on the GPU backend it arrives a variable number of frames late
//! (two in headless runs, more when the windowed game fast-forwards), so
//! acting on it would break replays. The CPU backend writes it synchronously
//! from `FixedUpdate`, but the rule is the same.
//!
//! # Flow
//!
//! | Where | System | Does |
//! |---|---|---|
//! | `FixedUpdate`, [`WaveSystems::Emit`](super::WaveSystems::Emit) after `emit_tick` | `collect_listeners` | every [`WaveListener`], sorted by id (the first 64), resolved against this tick's window ([`GpuListener::resolve`]) into [`WaveTickInput::listeners`](super::WaveTickInput) |
//! | CPU backend, in `run_cpu_tick` | [`CpuWave::apply`](super::CpuWave::apply) | clears [`CpuListenerBank`], then [`ListenerBank::record`] after every substep |
//! | CPU backend, after `run_cpu_tick` | `publish_cpu_hearing` | the bank → [`WaveHearing`] (this tick) |
//! | GPU backend, render world | `dispatch_wave` ([`super::render`]) | `clear_buffer` of the bank before the frame's first substep, then `sample_listeners.wgsl` (one 64-thread workgroup) after every substep |
//! | GPU backend, `Update` | `manage_listener_readback` | a [`Readback::buffer`] of [`WaveListenerBank`] while any listener exists |
//! | GPU backend, observer | `receive_listener_bank` | a newer bank → [`WaveHearing`] |
//!
//! # A listener
//!
//! [`WaveListener`]: a stable `id`, a world position in metres and a depth.
//! It is **inactive** (its hearing's `envelope` is `None`) when its bilinear
//! footprint is not inside the window's interior (the window minus the
//! sponge, `FdtdParams::sponge_width`: the field there is damped on purpose),
//! when it is more than [`LISTENER_SLICE_TOLERANCE_M`] from the active slice
//! (the [`WaveFocus`] depth; 0 without a focus), or when more than
//! [`MAX_LISTENERS`] listeners exist and its id is not among the 64 lowest.
//!
//! # The envelope and when it resets
//!
//! `pinger_acoustics::listener` defines it: the peak `|p|` of the bilinear
//! pressure over a **readback window**, the absolute substep of that peak
//! (`frame_of_max` in the plan) and the gradient there. On the CPU backend a
//! window is one tick. On the GPU it is one rendered frame's ticks: one tick
//! per frame in headless runs, none or several in the windowed game, so a
//! peak is never lost between readbacks. [`WaveHearing`] says which ticks and
//! substeps it covers; consumers that want a ping's overall peak keep the
//! largest ([`ListenerEnvelope::merge`]).
//!
//! # Latency and cost (measured, `tests/listeners.rs`)
//!
//! * GPU: the hearing of tick `T` is on the entity when the update of tick
//!   `T + 2` returns (two frames; `FixedUpdate` of `T + 3` would be the first
//!   to see it, the [`GPU_READBACK_LAG_TICKS`](super::GPU_READBACK_LAG_TICKS)).
//! * GPU cost: see `gpu_perf_listener_cost` (64 listeners against none, timestamp queries).
//! * CPU cost: `perf_listener_bank` (64 listeners, per substep).

use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::storage::ShaderBuffer;
use pinger_acoustics::fdtd::FdtdParams;
use pinger_acoustics::listener::{GpuListener, ListenerBank, MAX_LISTENERS};
use pinger_core::CellCoord;

use super::{WaveFocus, WaveSimSettings, WaveTick, WaveWindow};
use crate::tuning::Tuned;

pub use pinger_acoustics::listener::MAX_LISTENERS as MAX_WAVE_LISTENERS;

/// A listener more than this far (metres, vertically) from the active slice
/// hears nothing from the wave field: the field is one horizontal slice.
pub const LISTENER_SLICE_TOLERANCE_M: f32 = 5.0;

/// A point that samples the wave field (a creature's ear, a debug probe).
///
/// Authoritative data, not a `Transform`: its owner updates it in
/// `FixedUpdate` before [`WaveSystems::Emit`](super::WaveSystems::Emit).
/// Every listener gets a [`WaveHearing`].
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(WaveHearing)]
pub struct WaveListener {
    /// Stable id: listeners are ordered by it (never by entity), and the GPU
    /// readback is matched on it. Keep it unique.
    pub id: u32,
    /// World position in metres (`x` east, `y` north).
    pub pos: Vec2,
    /// Depth in metres, positive down.
    pub depth: f32,
}

/// What a [`WaveListener`] heard in the wave field during one readback window.
/// **Diagnostic only**: see the [module docs](self).
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct WaveHearing {
    /// The newest fixed tick the window covers (0: nothing heard yet).
    pub tick: u64,
    /// The first fixed tick the window covers.
    pub first_tick: u64,
    /// Absolute index of the window's first substep.
    pub first_substep: u64,
    /// Substeps in the window.
    pub substeps: u32,
    /// The peak, or `None` when the listener was not sampled (outside the
    /// window interior, off the slice, beyond the 64).
    pub envelope: Option<ListenerEnvelope>,
}

/// A listener's peak in one window (`pinger_acoustics::listener::ListenerSlot`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListenerEnvelope {
    /// Peak `|p|` of the bilinear pressure (solver units).
    pub max_env: f32,
    /// Absolute substep of the peak (the plan's `frame_of_max`).
    pub substep_of_max: u64,
    /// Pressure gradient at the peak, per metre (an axis hint; see
    /// `pinger_acoustics::listener`).
    pub grad_at_max: Vec2,
    /// Substeps this listener was sampled in the window.
    pub samples: u32,
}

impl ListenerEnvelope {
    /// The louder of two peaks (the earlier on a tie): a running peak over
    /// several windows.
    pub fn merge(self, other: Self) -> Self {
        if other.max_env > self.max_env
            || (other.max_env == self.max_env && other.substep_of_max < self.substep_of_max)
        {
            other
        } else {
            self
        }
    }
}

impl WaveHearing {
    /// Listener `id`'s hearing in `bank` (which must not be empty).
    pub fn from_bank(bank: &ListenerBank, id: u32) -> Self {
        let envelope = bank
            .active_slots()
            .iter()
            .find(|s| s.id == id && s.samples > 0)
            .map(|s| ListenerEnvelope {
                max_env: s.max_env,
                substep_of_max: s.substep_of_max(),
                grad_at_max: s.grad_at_max,
                samples: s.samples,
            });
        Self {
            tick: bank.tick(),
            first_tick: bank.first_tick(),
            first_substep: bank.first_substep(),
            substeps: bank.substeps,
            envelope,
        }
    }
}

/// The listener sites of one tick: the listeners sorted by id (duplicates
/// after the first dropped), at most [`MAX_LISTENERS`], each resolved against
/// an `n`-cell window at `origin` with a `margin`-cell sponge, and disabled
/// when off the slice at `slice_depth`.
pub fn resolve_listeners<'a>(
    listeners: impl IntoIterator<Item = &'a WaveListener>,
    origin: CellCoord,
    n: u32,
    margin: u32,
    slice_depth: f32,
) -> Vec<GpuListener> {
    let mut sorted: Vec<&WaveListener> = listeners.into_iter().collect();
    sorted.sort_by_key(|l| l.id);
    sorted.dedup_by_key(|l| l.id);
    sorted
        .into_iter()
        .take(MAX_LISTENERS)
        .map(|l| {
            if (l.depth - slice_depth).abs() <= LISTENER_SLICE_TOLERANCE_M {
                GpuListener::resolve(l.id, l.pos, origin, n, margin)
            } else {
                GpuListener::resolve(l.id, Vec2::NAN, origin, n, margin)
            }
        })
        .collect()
}

/// `FixedUpdate` ([`WaveSystems::Emit`](super::WaveSystems::Emit), after
/// `emit_tick`): this tick's listener sites.
pub(super) fn collect_listeners(
    listeners: Query<&WaveListener>,
    focus: Query<&WaveFocus>,
    window: Res<WaveWindow>,
    settings: Res<WaveSimSettings>,
    fdtd: Res<Tuned<FdtdParams>>,
    mut tick: ResMut<WaveTick>,
    mut warned: Local<bool>,
) {
    if listeners.is_empty() {
        tick.0.listeners.clear();
        return;
    }
    let count = listeners.iter().count();
    if count > MAX_LISTENERS && !*warned {
        warn!("wave: {count} listeners; only the {MAX_LISTENERS} lowest ids are sampled");
        *warned = true;
    }
    let depth = focus.single().map_or(0.0, |f| f.depth);
    tick.0.listeners = resolve_listeners(
        listeners.iter(),
        window.origin,
        settings.grid_size,
        fdtd.sponge_width,
        depth,
    );
}

/// The CPU backend's bank: the peaks of the current tick.
#[derive(Resource, Debug, Default, Deref, DerefMut)]
pub struct CpuListenerBank(pub ListenerBank);

/// `FixedUpdate` (CPU backend, after `run_cpu_tick`): this tick's bank onto
/// the listeners. A tick without substeps (paused) changes nothing.
pub(super) fn publish_cpu_hearing(
    bank: Res<CpuListenerBank>,
    mut listeners: Query<(&WaveListener, &mut WaveHearing)>,
) {
    if bank.is_empty() {
        return;
    }
    for (l, mut hearing) in &mut listeners {
        *hearing = WaveHearing::from_bank(&bank, l.id);
    }
}

/// Main world, GPU backend: the bank the render world samples into and
/// reads back (`ShaderBuffer`, [`ListenerBank::SIZE`] bytes).
#[derive(Resource, Debug, Clone, Deref)]
pub struct WaveListenerBank(pub Handle<ShaderBuffer>);

/// A new, zeroed bank buffer for the render world (storage, copy source for
/// the readback, copy destination for the per-frame clear).
pub fn listener_bank_buffer() -> ShaderBuffer {
    let mut buffer = ShaderBuffer::new(
        bytemuck::bytes_of(&ListenerBank::default()).to_vec(),
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    buffer.label = "wave_listener_bank".into();
    buffer
}

/// Marks the entity that reads [`WaveListenerBank`] back; remembers the
/// newest tick applied.
#[derive(Component, Debug, Default)]
pub struct ListenerReadback {
    applied: Option<u64>,
}

/// `Update` (GPU backend): read the bank back every frame while any
/// listener exists; stop when none is left.
pub(super) fn manage_listener_readback(
    mut commands: Commands,
    bank: Option<Res<WaveListenerBank>>,
    listeners: Query<(), With<WaveListener>>,
    readers: Query<Entity, With<ListenerReadback>>,
) {
    let Some(bank) = bank else {
        return;
    };
    match (listeners.is_empty(), readers.iter().next()) {
        (false, None) => {
            commands
                .spawn((
                    Readback::buffer(bank.0.clone()),
                    ListenerReadback::default(),
                ))
                .observe(receive_listener_bank);
        }
        (true, Some(reader)) => commands.entity(reader).despawn(),
        _ => {}
    }
}

/// Observer: a bank arrived. Applies it if it covers a newer tick than the
/// last one applied (frames without wave work read the same bank again).
fn receive_listener_bank(
    done: On<ReadbackComplete>,
    mut readers: Query<&mut ListenerReadback>,
    mut listeners: Query<(&WaveListener, &mut WaveHearing)>,
) {
    let Ok(mut reader) = readers.get_mut(done.entity) else {
        return;
    };
    let Some(bank) = ListenerBank::from_bytes(&done.data) else {
        warn!(
            "wave: listener readback of {} bytes, expected {}",
            done.data.len(),
            ListenerBank::SIZE
        );
        return;
    };
    if bank.is_empty() || reader.applied.is_some_and(|t| bank.tick() <= t) {
        return;
    }
    reader.applied = Some(bank.tick());
    for (l, mut hearing) in &mut listeners {
        *hearing = WaveHearing::from_bank(&bank, l.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_acoustics::listener::ListenerStep;

    fn listener(id: u32, x: f32, depth: f32) -> WaveListener {
        WaveListener {
            id,
            pos: Vec2::new(x, 0.5),
            depth,
        }
    }

    #[test]
    fn sorted_by_id_deduplicated_capped_and_off_slice() {
        let origin = CellCoord::new(-32, -32);
        let ls = [
            listener(7, 1.0, 3000.0),
            listener(2, 2.0, 3004.0),
            listener(7, 9.0, 3000.0),
            listener(4, 3.0, 3006.0),
            listener(1, 500.0, 3000.0),
        ];
        let out = resolve_listeners(&ls, origin, 64, 4, 3000.0);
        let ids: Vec<u32> = out.iter().map(|l| l.id).collect();
        assert_eq!(ids, [1, 2, 4, 7]);
        let on: Vec<bool> = out.iter().map(GpuListener::is_active).collect();
        // 1: outside the window; 2: 4 m off the slice (in); 4: 6 m off (out).
        assert_eq!(on, [false, true, false, true]);
        // The first of the duplicate ids is kept (stable sort).
        assert_eq!(
            out[3],
            GpuListener::resolve(7, Vec2::new(1.0, 0.5), origin, 64, 4)
        );
        // At most 64, the lowest ids.
        let many: Vec<WaveListener> = (0..100u32).rev().map(|i| listener(i, 0.0, 0.0)).collect();
        let out = resolve_listeners(&many, origin, 64, 4, 0.0);
        assert_eq!(out.len(), MAX_LISTENERS);
        assert!(out.iter().enumerate().all(|(i, l)| l.id == i as u32));
    }

    #[test]
    fn hearing_from_a_bank() {
        let ls = [
            GpuListener::resolve(3, Vec2::new(0.5, 0.5), CellCoord::new(-8, -8), 16, 0),
            GpuListener::resolve(9, Vec2::NAN, CellCoord::new(-8, -8), 16, 0),
        ];
        let mut bank = ListenerBank::default();
        for (k, v) in [0.25f32, -1.5, 0.5].into_iter().enumerate() {
            bank.record(&ListenerStep::new(0, 2, 30 + k as u64, 11), &ls, |_| v);
        }
        let h = WaveHearing::from_bank(&bank, 3);
        assert_eq!(
            (h.tick, h.first_tick, h.first_substep, h.substeps),
            (11, 11, 30, 3)
        );
        let e = h.envelope.expect("sampled");
        assert_eq!((e.max_env, e.substep_of_max, e.samples), (1.5, 31, 3));
        // Disabled and unknown listeners hear nothing, stamped all the same.
        for id in [9, 42] {
            let h = WaveHearing::from_bank(&bank, id);
            assert_eq!(h.envelope, None);
            assert_eq!(h.tick, 11);
        }
    }

    #[test]
    fn merge_keeps_the_louder_then_the_earlier() {
        let e = |max_env, substep_of_max| ListenerEnvelope {
            max_env,
            substep_of_max,
            grad_at_max: Vec2::ZERO,
            samples: 1,
        };
        assert_eq!(e(1.0, 5).merge(e(2.0, 9)), e(2.0, 9));
        assert_eq!(e(2.0, 5).merge(e(1.0, 9)), e(2.0, 5));
        assert_eq!(e(2.0, 9).merge(e(2.0, 5)), e(2.0, 5));
    }
}

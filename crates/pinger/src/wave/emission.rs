//! Pings: [`PingRequest`]s in, per-substep emitter samples out.

use std::collections::VecDeque;

use bevy::prelude::*;
use pinger_acoustics::gpu::GpuEmitter;
use pinger_acoustics::phosphor::{PHOSPHOR_PINGS, PingFront};
use pinger_acoustics::timing::WaveTiming;
use pinger_acoustics::waveform::{self, PingSchedule, PingTuning};
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::StableHasher;
use pinger_core::units::SLICE_SPACING_M;

use super::{WaveClock, WaveFocus, WaveSimSettings, WaveWindow};
use crate::command::CurrentCommands;
use crate::emission::SoundEmitted;
use crate::state::AppState;
use crate::tuning::Tuned;

/// Most emitters in one substep row (the `[substep][emitter]` upload). A Sweep
/// uses up to 8, so this allows several overlapping pings.
pub const MAX_EMITTERS_PER_SUBSTEP: usize = 64;

/// Pings that still have samples to emit, in firing order, and the record
/// of the newest pings fired.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct PendingEmissions {
    /// Active schedules, oldest first. Retired once every sample is emitted.
    pub pings: Vec<PingSchedule>,
    /// Pings queued since the start of the run (dropped ones not counted).
    pub fired: u64,
    /// The newest pings, kept after they are retired: the phosphor follows
    /// each one's first arrival (P1-16).
    pub recent: RecentPings,
}

/// The id of the `fired`-th ping (1-based): never 0, which marks an unarmed
/// phosphor texel; wraps after `u32::MAX` pings.
pub fn ping_id(fired: u64) -> u32 {
    (fired.saturating_sub(1) % u64::from(u32::MAX)) as u32 + 1
}

/// The newest [`PHOSPHOR_PINGS`] pings fired (P1-16), newest first, each with
/// its [`ping_id`]. Gameplay state: hashed into the determinism checksum with
/// [`PendingEmissions`]. Each tick, [`RecentPings::fronts`] gives the phosphor
/// how far each ping's front has travelled; nothing derived from the timing
/// is stored (ADR 0004).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecentPings {
    pings: VecDeque<(u32, PingSchedule)>,
}

impl RecentPings {
    /// Record `ping` with id `id` as the newest, dropping the oldest beyond
    /// [`PHOSPHOR_PINGS`].
    pub fn push(&mut self, id: u32, ping: PingSchedule) {
        self.pings.push_front((id, ping));
        self.pings.truncate(PHOSPHOR_PINGS);
    }

    /// `(id, ping)`, newest first.
    pub fn iter(&self) -> impl Iterator<Item = &(u32, PingSchedule)> {
        self.pings.iter()
    }

    /// Pings recorded (at most [`PHOSPHOR_PINGS`]).
    pub fn len(&self) -> usize {
        self.pings.len()
    }

    /// Whether no ping has been fired.
    pub fn is_empty(&self) -> bool {
        self.pings.is_empty()
    }

    /// Each ping's front at the end of a tick whose substeps end before
    /// `frame_end_substep`, newest first (pings not yet started included:
    /// their front is negative).
    pub fn fronts(&self, frame_end_substep: u64, timing: &WaveTiming) -> Vec<PingFront> {
        self.pings
            .iter()
            .map(|(id, p)| {
                PingFront::at(
                    *id,
                    p.origin(),
                    p.centre_substep(timing),
                    frame_end_substep,
                    timing,
                )
            })
            .collect()
    }

    fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.pings.len() as u64);
        for (id, p) in &self.pings {
            h.write_u64(u64::from(*id));
            hash_schedule(p, h);
        }
    }
}

/// Feed one schedule into a checksum.
fn hash_schedule(p: &PingSchedule, h: &mut StableHasher) {
    let spec = p.spec();
    h.write_u64(p.kind() as u64)
        .write_u64(p.start_substep())
        .write_u64(p.emitter_count() as u64)
        .write_f32s(&[
            p.origin().x,
            p.origin().y,
            p.heading().x,
            p.heading().y,
            p.delay_factor(),
            p.spacing_m(),
            spec.wavelength_cells,
            spec.amplitude,
            spec.source_radius_m,
        ]);
}

impl PendingEmissions {
    /// Emitters per substep row while these pings are active.
    pub fn width(&self) -> usize {
        self.pings.iter().map(PingSchedule::emitter_count).sum()
    }

    /// Queue `ping` unless the row would exceed [`MAX_EMITTERS_PER_SUBSTEP`].
    /// Returns whether it was queued.
    pub fn push(&mut self, ping: PingSchedule) -> bool {
        if self.width() + ping.emitter_count() > MAX_EMITTERS_PER_SUBSTEP {
            return false;
        }
        self.pings.push(ping);
        self.fired += 1;
        self.recent.push(ping_id(self.fired), ping);
        true
    }

    /// The `[substep][emitter]` samples for substeps `first .. first + count`:
    /// `count` rows of [`Self::width`] emitters, each ping's elements in
    /// firing order (inactive, all-zero emitters where a ping is silent).
    pub fn rows(&self, first: u64, count: u32, timing: &WaveTiming) -> Vec<GpuEmitter> {
        let width = self.width();
        let mut out = Vec::with_capacity(width * count as usize);
        for s in first..first + u64::from(count) {
            for ping in &self.pings {
                let row = ping.emitters_at(s, timing);
                if row.is_empty() {
                    out.extend(std::iter::repeat_n(
                        GpuEmitter::default(),
                        ping.emitter_count(),
                    ));
                } else {
                    debug_assert_eq!(row.len(), ping.emitter_count());
                    out.extend(row);
                }
            }
        }
        out
    }

    /// Drop pings with no samples at or after substep `next`.
    pub fn retire(&mut self, next: u64, timing: &WaveTiming) {
        self.pings.retain(|p| !p.is_finished(next, timing));
    }

    /// Feed the queue and the ping record into a determinism checksum
    /// (firing order).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.fired).write_u64(self.pings.len() as u64);
        for p in &self.pings {
            hash_schedule(p, h);
        }
        self.recent.hash_into(h);
    }
}

/// The acoustics-side twin of a protocol ping kind.
pub fn acoustic_kind(kind: PingKind) -> waveform::PingKind {
    match kind {
        PingKind::Tick => waveform::PingKind::Tick,
        PingKind::Sweep => waveform::PingKind::Sweep,
        PingKind::Pulse => waveform::PingKind::Pulse,
    }
}

/// Firing direction: `heading` turned `aim_deg` degrees clockwise (seen from
/// above, `y` north). `None` or 0 keeps the heading bit for bit.
pub fn aimed_heading(heading: Vec2, aim_deg: Option<f32>) -> Vec2 {
    let heading = heading.try_normalize().unwrap_or(Vec2::X);
    match aim_deg {
        Some(aim) if aim != 0.0 => Vec2::from_angle(-aim.to_radians()).rotate(heading),
        _ => heading,
    }
}

/// A ping for the wave simulation: the **only** way a ping enters
/// [`PendingEmissions`] (besides tests). Written in `FixedUpdate` before
/// [`WaveSystems::Commands`](super::WaveSystems::Commands) (or inside it,
/// before [`fire_pings`]), fired on the same tick in write order.
///
/// Producers, one per scene, so no ping is fired twice:
///
/// | Scene | Producer |
/// |---|---|
/// | dive ([`AppState::Dive`]) | the vessel's ping [`Emission`](pinger_core::Emission)s ([`SoundEmitted`]), in-slice only ([`pings_from_sound`]) |
/// | elsewhere (sandbox, title) | `PilotAction::Ping` in [`CurrentCommands`] at the [`WaveFocus`] ([`pings_from_commands`]); the sandbox's `ping_at` |
///
/// In a dive the pilot's ping commands reach the wave only through the
/// vessel, which may refuse them (P2-17: no charge, no ping).
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct PingRequest {
    /// Which ping.
    pub kind: waveform::PingKind,
    /// Where, world metres (`x` east, `y` north).
    pub pos: Vec2,
    /// Firing direction (any non-zero vector; a Sweep fires along it).
    pub heading: Vec2,
}

/// How far (metres, vertically) a sound may be from the window's slice (the
/// [`WaveFocus`] depth) and still enter the wave simulation: half the slice
/// spacing, so each sound belongs to the slice nearest to it. Sounds further
/// away are only heard through the ledger (ADR 0006). The window follows the
/// sub's depth, so the sub's own pings are always in the slice.
pub const IN_SLICE_TOLERANCE_M: f32 = SLICE_SPACING_M / 2.0;

/// Whether a sound at depth `z` is in the slice shown at `focus_depth`
/// ([`IN_SLICE_TOLERANCE_M`], edge included).
pub fn in_slice(z: f32, focus_depth: f32) -> bool {
    (z - focus_depth).abs() <= IN_SLICE_TOLERANCE_M
}

/// Run condition: not diving, so pings come straight from the commands.
pub(super) fn pings_from_commands_enabled(state: Option<Res<State<AppState>>>) -> bool {
    state.is_none_or(|s| *s.get() != AppState::Dive)
}

/// `FixedUpdate` ([`WaveSystems::Commands`](super::WaveSystems::Commands),
/// not in a dive): this tick's `PilotAction::Ping`s become [`PingRequest`]s
/// at the [`WaveFocus`] (or the window centre, facing east, without one).
pub(super) fn pings_from_commands(
    commands: Res<CurrentCommands>,
    settings: Res<WaveSimSettings>,
    window: Res<WaveWindow>,
    focus: Query<&WaveFocus>,
    mut out: MessageWriter<PingRequest>,
) {
    let (pos, heading) = match focus.single() {
        Ok(f) => (f.pos, f.heading),
        Err(_) => (window.centre(settings.grid_size), Vec2::X),
    };
    for action in &commands.pilot.actions {
        let PilotAction::Ping { kind, aim_deg } = *action else {
            continue;
        };
        out.write(PingRequest {
            kind: acoustic_kind(kind),
            pos,
            heading: aimed_heading(heading, aim_deg),
        });
    }
}

/// `FixedUpdate` ([`WaveSystems::Commands`](super::WaveSystems::Commands)):
/// ping [`Emission`](pinger_core::Emission)s within [`IN_SLICE_TOLERANCE_M`]
/// of the focus depth become [`PingRequest`]s at their origin. A Sweep fires
/// along its cone's axis; an omni ping faces the focus heading (it does not
/// matter which way).
pub(super) fn pings_from_sound(
    mut sounds: MessageReader<SoundEmitted>,
    focus: Query<&WaveFocus>,
    mut out: MessageWriter<PingRequest>,
) {
    let (depth, heading) = focus
        .single()
        .map_or((0.0, Vec2::X), |f| (f.depth, f.heading));
    for sound in sounds.read() {
        let Some(kind) = sound.kind.ping() else {
            continue;
        };
        if !in_slice(sound.pos.z, depth) {
            continue;
        }
        out.write(PingRequest {
            kind,
            pos: Vec2::new(sound.pos.x, sound.pos.y),
            heading: sound.directivity.map_or(heading, |cone| cone.axis()),
        });
    }
}

/// `FixedUpdate` ([`WaveSystems::Commands`](super::WaveSystems::Commands),
/// last): every [`PingRequest`] of this tick becomes a [`PingSchedule`]
/// starting on the tick's first substep, in write order.
pub(super) fn fire_pings(
    mut requests: MessageReader<PingRequest>,
    tuning: Res<Tuned<PingTuning>>,
    clock: Res<WaveClock>,
    mut pending: ResMut<PendingEmissions>,
) {
    for req in requests.read() {
        let ping = PingSchedule::new(&tuning, req.kind, req.pos, req.heading, clock.substep);
        if !pending.push(ping) {
            warn!(
                "wave: {:?} ping dropped: more than {MAX_EMITTERS_PER_SUBSTEP} emitters in flight",
                req.kind
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_slice_is_half_a_slice_either_way() {
        assert!(in_slice(3100.0, 3100.0));
        assert!(in_slice(3102.5, 3100.0));
        assert!(in_slice(3097.5, 3100.0));
        assert!(!in_slice(3102.6, 3100.0));
        assert!(!in_slice(3094.0, 3100.0));
        assert!(!in_slice(f32::NAN, 3100.0));
    }

    #[test]
    fn kinds_map_one_to_one() {
        assert_eq!(acoustic_kind(PingKind::Tick), waveform::PingKind::Tick);
        assert_eq!(acoustic_kind(PingKind::Sweep), waveform::PingKind::Sweep);
        assert_eq!(acoustic_kind(PingKind::Pulse), waveform::PingKind::Pulse);
    }

    #[test]
    fn aim_turns_clockwise() {
        let east = aimed_heading(Vec2::Y, Some(90.0));
        assert!((east - Vec2::X).length() < 1e-6, "{east}");
        let west = aimed_heading(Vec2::Y, Some(270.0));
        assert!((west + Vec2::X).length() < 1e-6, "{west}");
        assert_eq!(aimed_heading(Vec2::new(0.0, 2.0), None), Vec2::Y);
        assert_eq!(aimed_heading(Vec2::ZERO, Some(0.0)), Vec2::X);
    }

    #[test]
    fn rows_are_rectangular_and_match_the_schedules() {
        let tuning = PingTuning::default();
        let timing = WaveTiming::default();
        let mut q = PendingEmissions::default();
        let tick = PingSchedule::new(
            &tuning,
            waveform::PingKind::Tick,
            Vec2::new(10.0, 20.0),
            Vec2::X,
            5,
        );
        let sweep = PingSchedule::new(
            &tuning,
            waveform::PingKind::Sweep,
            Vec2::new(30.0, 40.0),
            Vec2::Y,
            8,
        );
        assert!(q.push(tick));
        assert!(q.push(sweep));
        let width = 1 + tuning.sweep_elements as usize;
        assert_eq!(q.width(), width);
        let rows = q.rows(3, 7, &timing);
        assert_eq!(rows.len(), 7 * width);
        for (r, s) in (3..10u64).enumerate() {
            let row = &rows[r * width..(r + 1) * width];
            let want_tick = tick.emitters_at(s, &timing);
            let want_sweep = sweep.emitters_at(s, &timing);
            if want_tick.is_empty() {
                assert_eq!(row[0], GpuEmitter::default(), "substep {s}");
            } else {
                assert_eq!(row[..1], want_tick[..], "substep {s}");
            }
            if want_sweep.is_empty() {
                assert!(row[1..].iter().all(|e| !e.is_active()), "substep {s}");
            } else {
                assert_eq!(row[1..], want_sweep[..], "substep {s}");
            }
        }
        // Before the tick ping starts, nothing is active.
        assert!(q.rows(0, 5, &timing).iter().all(|e| !e.is_active()));
        // Zero substeps: no rows.
        assert!(q.rows(9, 0, &timing).is_empty());
    }

    #[test]
    fn the_record_keeps_the_newest_pings_after_they_retire() {
        let tuning = PingTuning::default();
        let timing = WaveTiming::default();
        let mut q = PendingEmissions::default();
        let ping =
            |s| PingSchedule::new(&tuning, waveform::PingKind::Pulse, Vec2::ZERO, Vec2::X, s);
        for k in 0..(PHOSPHOR_PINGS as u64 + 3) {
            assert!(q.push(ping(k * 1000)));
            q.retire(k * 1000 + 999, &timing);
        }
        assert!(q.pings.is_empty(), "every ping retired");
        assert_eq!(q.recent.len(), PHOSPHOR_PINGS);
        let ids: Vec<u32> = q.recent.iter().map(|(id, _)| *id).collect();
        let want: Vec<u32> = (4..=PHOSPHOR_PINGS as u32 + 3).rev().collect();
        assert_eq!(ids, want, "newest first, ids from the fired count");
        // Fronts in metres from the emission centre, newest first.
        let fronts = q.recent.fronts(10_700, &timing);
        assert_eq!(fronts.len(), PHOSPHOR_PINGS);
        assert_eq!(fronts[0].id, PHOSPHOR_PINGS as u32 + 3);
        let newest = q.recent.iter().next().expect("recorded").1;
        let want = (10_700.0 - newest.centre_substep(&timing)) * f64::from(timing.courant);
        assert!((f64::from(fronts[0].front_m) - want).abs() < 1e-3);
        assert!(fronts.windows(2).all(|w| w[0].front_m < w[1].front_m));
        // The record is in the checksum.
        let hash = |q: &PendingEmissions| {
            let mut h = StableHasher::new();
            q.hash_into(&mut h);
            h.finish()
        };
        let mut other = q.clone();
        other.recent.push(99, ping(5));
        assert_ne!(hash(&q), hash(&other));
    }

    #[test]
    fn ping_ids_are_never_zero() {
        assert_eq!(ping_id(1), 1);
        assert_eq!(ping_id(2), 2);
        assert_eq!(ping_id(0), 1);
        assert_eq!(ping_id(u64::from(u32::MAX)), u32::MAX);
        assert_eq!(ping_id(u64::from(u32::MAX) + 1), 1);
    }

    #[test]
    fn retire_drops_finished_pings_and_cap_holds() {
        let tuning = PingTuning::default();
        let timing = WaveTiming::default();
        let mut q = PendingEmissions::default();
        let ping = PingSchedule::new(&tuning, waveform::PingKind::Pulse, Vec2::ZERO, Vec2::X, 0);
        q.push(ping);
        let end = ping.end_substep(&timing);
        q.retire(end - 1, &timing);
        assert_eq!(q.pings.len(), 1);
        q.retire(end, &timing);
        assert!(q.pings.is_empty());

        let sweep = PingSchedule::new(&tuning, waveform::PingKind::Sweep, Vec2::ZERO, Vec2::X, 0);
        let fits = MAX_EMITTERS_PER_SUBSTEP / sweep.emitter_count();
        for _ in 0..fits {
            assert!(q.push(sweep));
        }
        assert!(!q.push(sweep));
        assert_eq!(q.pings.len(), fits);
    }
}

//! Pings: commands in, per-substep emitter samples out.

use bevy::prelude::*;
use pinger_acoustics::gpu::GpuEmitter;
use pinger_acoustics::timing::WaveTiming;
use pinger_acoustics::waveform::{self, PingSchedule, PingTuning};
use pinger_agent_protocol::{PilotAction, PingKind};
use pinger_core::StableHasher;

use super::{WaveClock, WaveFocus, WaveSimSettings, WaveWindow};
use crate::command::CurrentCommands;
use crate::tuning::Tuned;

/// Most emitters in one substep row (the `[substep][emitter]` upload). A Sweep
/// uses up to 8, so this allows several overlapping pings.
pub const MAX_EMITTERS_PER_SUBSTEP: usize = 64;

/// Pings that still have samples to emit, in firing order.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct PendingEmissions {
    /// Active schedules, oldest first. Retired once every sample is emitted.
    pub pings: Vec<PingSchedule>,
    /// Pings queued since the start of the run (dropped ones not counted).
    pub fired: u64,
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

    /// Feed the queue into a determinism checksum (firing order).
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.fired).write_u64(self.pings.len() as u64);
        for p in &self.pings {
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

/// `FixedUpdate`: turn this tick's `PilotAction::Ping`s into [`PingSchedule`]s
/// starting on the tick's first substep, at the [`WaveFocus`] (or the window
/// centre, facing east, without one).
pub(super) fn fire_pings(
    commands: Res<CurrentCommands>,
    tuning: Res<Tuned<PingTuning>>,
    clock: Res<WaveClock>,
    settings: Res<WaveSimSettings>,
    window: Res<WaveWindow>,
    focus: Query<&WaveFocus>,
    mut pending: ResMut<PendingEmissions>,
) {
    let (pos, heading) = match focus.single() {
        Ok(f) => (f.pos, f.heading),
        Err(_) => (window.centre(settings.grid_size), Vec2::X),
    };
    for action in &commands.pilot.actions {
        let PilotAction::Ping { kind, aim_deg } = *action else {
            continue;
        };
        let ping = PingSchedule::new(
            &tuning,
            acoustic_kind(kind),
            pos,
            aimed_heading(heading, aim_deg),
            clock.substep,
        );
        if !pending.push(ping) {
            warn!(
                "wave: {kind:?} ping dropped: more than {MAX_EMITTERS_PER_SUBSTEP} emitters in flight"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

//! The wave clock: how many FDTD substeps each fixed tick runs (ADR 0004, ADR 0008 R2).

use bevy::prelude::*;
use pinger_acoustics::timing::{MAX_SUBSTEPS_PER_FRAME, WaveTiming};
use pinger_core::StableHasher;

/// Accumulates fixed-tick time into whole FDTD substeps.
///
/// Advanced once per fixed tick in `FixedUpdate` ([`super::WaveSystems::Clock`]),
/// never per rendered frame, so the substep sequence depends only on the tick
/// count, the tick rate and the [`WaveTiming`] in force on each tick. The timing
/// is passed in on every call and nothing derived from it is kept, so a sound
/// speed change takes effect on the next tick (ADR 0004).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct WaveClock {
    /// Seconds of simulated time not yet turned into a substep (always below
    /// one substep after an unclamped tick).
    pub accumulator: f32,
    /// Absolute index of the next substep to run (substeps run so far).
    pub substep: u64,
    /// Frozen: ticks add no time and run no substeps, except
    /// [`WaveClock::single_steps`]. The field and the phosphor stand still.
    pub paused: bool,
    /// Substeps to run on the next ticks while paused (a single-step key,
    /// P1-08b), at most [`MAX_SUBSTEPS_PER_FRAME`] per tick.
    pub single_steps: u32,
    /// What the last tick did.
    pub last: ClockStep,
    /// Ticks so far whose substep count hit [`MAX_SUBSTEPS_PER_FRAME`] and dropped time.
    pub clamped_ticks: u64,
}

/// One tick's share of the wave clock.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClockStep {
    /// Absolute index of this tick's first substep.
    pub first_substep: u64,
    /// Substeps this tick (`0..=MAX_SUBSTEPS_PER_FRAME`).
    pub substeps: u32,
    /// Simulated seconds this tick covers, for the phosphor ages: the tick
    /// length while running, `substeps * substep_dt` while paused.
    pub sim_dt: f32,
    /// The substep count was cut to [`MAX_SUBSTEPS_PER_FRAME`].
    pub clamped: bool,
}

impl WaveClock {
    /// Advance by one fixed tick of `tick_dt` seconds at `timing`.
    ///
    /// Running: `timing.substeps_for_frame` turns the accumulated time into
    /// whole substeps and carries the remainder. More than
    /// [`MAX_SUBSTEPS_PER_FRAME`] are cut to the cap and the excess time is
    /// dropped (the remainder stays below one substep), so a stall never
    /// snowballs. Paused: no time accumulates; queued single steps run.
    pub fn advance(&mut self, timing: &WaveTiming, tick_dt: f32) -> ClockStep {
        let first_substep = self.substep;
        let step = if self.paused {
            let substeps = self.single_steps.min(MAX_SUBSTEPS_PER_FRAME);
            self.single_steps -= substeps;
            ClockStep {
                first_substep,
                substeps,
                sim_dt: substeps as f32 * timing.substep_dt(),
                clamped: false,
            }
        } else {
            let n = timing.substeps_for_frame(tick_dt, &mut self.accumulator);
            let clamped = n > MAX_SUBSTEPS_PER_FRAME;
            ClockStep {
                first_substep,
                substeps: n.min(MAX_SUBSTEPS_PER_FRAME),
                sim_dt: tick_dt,
                clamped,
            }
        };
        if step.clamped {
            self.clamped_ticks += 1;
        }
        self.substep += u64::from(step.substeps);
        self.last = step;
        step
    }

    /// Feed the clock's state into a determinism checksum.
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_f32(self.accumulator)
            .write_u64(self.substep)
            .write_bool(self.paused)
            .write_u64(u64::from(self.single_steps));
    }
}

/// `FixedUpdate`: advance the clock by this tick, at the timing in force now.
pub(super) fn advance_clock(
    time: Res<Time<Fixed>>,
    timing: Res<crate::tuning::Tuned<WaveTiming>>,
    mut clock: ResMut<WaveClock>,
) {
    let step = clock.advance(&timing, time.timestep().as_secs_f32());
    if step.clamped && clock.clamped_ticks.is_power_of_two() {
        warn!(
            "wave clock: more than {MAX_SUBSTEPS_PER_FRAME} substeps in one tick at {} m/s; \
             dropping the excess ({} clamped ticks so far)",
            timing.sound_speed_mps, clock.clamped_ticks
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::units::CELL_SIZE_M;

    fn timing(speed: f32) -> WaveTiming {
        WaveTiming {
            sound_speed_mps: speed,
            ..Default::default()
        }
    }

    /// Long-run substep rate matches `seconds / substep_dt` at every tick rate
    /// and every playtest speed.
    #[test]
    fn rate_is_exact_at_30_60_144_hz() {
        for hz in [30.0f32, 60.0, 144.0] {
            for speed in [30.0f32, 60.0, 90.0, 120.0, 240.0] {
                let t = timing(speed);
                let mut clock = WaveClock::default();
                let ticks = (hz * 10.0) as u32;
                for _ in 0..ticks {
                    let s = clock.advance(&t, 1.0 / hz);
                    assert!(s.substeps <= MAX_SUBSTEPS_PER_FRAME);
                    assert!(!s.clamped, "{speed} m/s at {hz} Hz clamped");
                }
                let expected = 10.0 / t.substep_dt();
                assert!(
                    (clock.substep as f32 - expected).abs() <= 1.0,
                    "{speed} m/s at {hz} Hz: {} substeps, expected {expected}",
                    clock.substep
                );
            }
        }
    }

    #[test]
    fn default_speed_runs_whole_substeps_per_60hz_tick() {
        let t = WaveTiming::default();
        let mut clock = WaveClock::default();
        let counts: Vec<u32> = (0..8)
            .map(|_| clock.advance(&t, 1.0 / 60.0).substeps)
            .collect();
        // 90 m/s, Courant 0.8 (P1-17): dt = 8.89 ms, 1.875 substeps per tick,
        // so ticks run 1 or 2 and 8 ticks run 15 (the remainder carries; f32
        // rounding may shift one substep by a tick).
        let per_tick = t.sound_speed_mps / (t.courant * CELL_SIZE_M * 60.0);
        assert!(
            (per_tick - 1.875).abs() < 1e-5,
            "default timing changed: update this comment"
        );
        let total = counts.iter().sum::<u32>();
        assert!(total.abs_diff(15) <= 1, "{counts:?}");
        assert!(counts.iter().all(|&n| n == 1 || n == 2), "{counts:?}");
    }

    #[test]
    fn clamps_and_drops_excess_time() {
        let t = timing(240.0);
        let mut clock = WaveClock::default();
        // A 0.25 s stall at 240 m/s would need 75 substeps at Courant 0.8.
        assert!(0.25 / t.substep_dt() > 2.0 * MAX_SUBSTEPS_PER_FRAME as f32);
        let s = clock.advance(&t, 0.25);
        assert!(s.clamped);
        assert_eq!(s.substeps, MAX_SUBSTEPS_PER_FRAME);
        assert_eq!(clock.clamped_ticks, 1);
        assert!(clock.accumulator < t.substep_dt(), "excess time kept");
        // The next normal tick is back to normal (5 substeps at Courant 0.8).
        let per_tick = 1.0 / 60.0 / t.substep_dt();
        let s = clock.advance(&t, 1.0 / 60.0);
        assert!(!s.clamped);
        assert!(
            (s.substeps as f32 - per_tick).abs() <= 1.0,
            "{} vs {per_tick}",
            s.substeps
        );
    }

    #[test]
    fn pause_freezes_and_single_steps() {
        let t = WaveTiming::default();
        let mut clock = WaveClock::default();
        clock.advance(&t, 1.0 / 60.0);
        let before = clock.clone();
        clock.paused = true;
        for _ in 0..10 {
            let s = clock.advance(&t, 1.0 / 60.0);
            assert_eq!(s.substeps, 0);
            assert_eq!(s.sim_dt, 0.0);
        }
        assert_eq!(clock.substep, before.substep);
        assert_eq!(clock.accumulator, before.accumulator);
        clock.single_steps = 20;
        let s = clock.advance(&t, 1.0 / 60.0);
        assert_eq!(s.substeps, MAX_SUBSTEPS_PER_FRAME);
        assert_eq!(s.sim_dt, 16.0 * t.substep_dt());
        assert_eq!(clock.advance(&t, 1.0 / 60.0).substeps, 4);
        assert_eq!(clock.advance(&t, 1.0 / 60.0).substeps, 0);
        assert_eq!(clock.substep, before.substep + 20);
        clock.paused = false;
        assert!(clock.advance(&t, 1.0 / 60.0).substeps > 0);
    }

    /// Changing the speed mid-run changes the rate from the next tick on, with
    /// the carried remainder intact (no lost or doubled substep): simulated
    /// time is conserved across the switch.
    #[test]
    fn live_speed_change_takes_effect_next_tick() {
        let mut clock = WaveClock::default();
        let slow = timing(30.0);
        let fast = timing(240.0);
        for _ in 0..60 {
            clock.advance(&slow, 1.0 / 60.0);
        }
        let at_switch = clock.substep;
        // 1 s at 30 m/s: 37.5 substeps at Courant 0.8.
        let slow_rate = 1.0 / slow.substep_dt();
        assert!(
            (at_switch as f32 - slow_rate).abs() <= 1.0,
            "{at_switch} vs {slow_rate}"
        );
        // The first fast tick runs at the fast rate (5 per tick), plus the
        // slow remainder (under one slow substep) turned into fast substeps.
        let fast_rate = 1.0 / fast.substep_dt();
        let s = clock.advance(&fast, 1.0 / 60.0);
        let most = (1.0 / 60.0 + slow.substep_dt()) * fast_rate;
        assert!(
            s.substeps as f32 >= fast_rate / 60.0 - 1.0 && s.substeps as f32 <= most + 1.0,
            "{}",
            s.substeps
        );
        for _ in 1..60 {
            let s = clock.advance(&fast, 1.0 / 60.0);
            assert!((s.substeps as f32 - fast_rate / 60.0).abs() <= 1.0);
        }
        // 2 s in all: every second of it ran as substeps or is still carried.
        let fast_steps = (clock.substep - at_switch) as f32;
        let simulated = at_switch as f32 * slow.substep_dt()
            + fast_steps * fast.substep_dt()
            + clock.accumulator;
        assert!((simulated - 2.0).abs() < 1e-3, "{simulated} s");
    }
}

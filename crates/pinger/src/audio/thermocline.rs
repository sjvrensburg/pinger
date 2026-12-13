//! The audio side of a thermocline crossing (P5-04): a steep low-pass sweep
//! on the whole hydrophone bus, so for half a second the world outside goes
//! dull and comes back, while the hull's own sounds (the hull bus) stay dry.
//!
//! The filter is a 4-pole state-variable low-pass (Firewheel's `SvfNode`,
//! `LowpassX2`, 24 dB per octave) between the [`HydrophoneBus`](super::HydrophoneBus)
//! and the master ([`super::buses`]), tagged [`HydrophoneSweep`]. At rest it
//! sits wide open ([`SweepTuning::open_hz`]). After a crossing,
//! [`sweep_hydrophone`] moves its cutoff once per fixed tick along
//! [`sweep_cutoff_hz`]: down to [`SweepTuning::floor_hz`] in
//! [`SweepTuning::dip_s`], back open by [`SweepTuning::duration_s`], in
//! octaves.
//!
//! It plays [`ThermoclineObservation::last`], perception data (the crossing
//! as felt), and nothing reads it back: no state here enters the simulation
//! or the `StateHash`. The per-cue muffling across a layer (the cue's
//! `muffle_db`, P5-03) is separate and lasting; this is the moment of
//! passing through.

use bevy::prelude::*;
use firewheel::nodes::svf::{SvfNode, SvfType};
use pinger_core::units::FIXED_TICK_HZ;

use crate::perception::ThermoclineObservation;
use crate::perception::thermocline::{SweepTuning, ThermoclineFxTuning};
use crate::sim::SimTick;
use crate::tuning::Tuned;

/// Marks the hydrophone bus's sweep filter.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct HydrophoneSweep;

/// The filter's own parameter smoothing, s: one fixed tick, since the cutoff
/// moves once per tick (Firewheel's default, 62 ms, would blur a 0.5 s sweep).
pub const SWEEP_SMOOTH_S: f32 = (1.0 / FIXED_TICK_HZ) as f32;

/// The cutoff of the sweep `ticks_since` fixed ticks after a crossing
/// (`None`: no crossing), Hz. `open_hz` outside the sweep.
pub fn sweep_cutoff_hz(s: &SweepTuning, ticks_since: Option<u64>) -> f32 {
    let Some(ticks) = ticks_since else {
        return s.open_hz;
    };
    let t = (ticks as f64 / FIXED_TICK_HZ) as f32;
    if s.duration_s <= 0.0 || t >= s.duration_s {
        return s.open_hz;
    }
    let depth = if t < s.dip_s {
        smoothstep(t / s.dip_s.max(f32::EPSILON))
    } else {
        1.0 - smoothstep((t - s.dip_s) / (s.duration_s - s.dip_s).max(f32::EPSILON))
    };
    let octaves = (s.open_hz / s.floor_hz.max(1.0)).max(1.0).log2();
    s.open_hz / (octaves * depth).exp2()
}

/// The sweep filter at rest: wide open.
pub fn hydrophone_filter(s: &SweepTuning) -> SvfNode {
    SvfNode {
        filter_type: SvfType::LowpassX2,
        cutoff_hz: s.open_hz,
        q_factor: s.q,
        smooth_seconds: SWEEP_SMOOTH_S,
        ..SvfNode::from_lowpass_x2(s.open_hz, s.q)
    }
}

/// `FixedPostUpdate`: move the sweep filter's cutoff for this tick.
pub(crate) fn sweep_hydrophone(
    tick: Option<Res<SimTick>>,
    obs: Option<Res<ThermoclineObservation>>,
    tuning: Option<Res<Tuned<ThermoclineFxTuning>>>,
    mut filters: Query<&mut SvfNode, With<HydrophoneSweep>>,
) {
    // An audio-only app (tests, the bearing test's own harness) has no
    // simulation: the filter stays open.
    let (Some(tick), Some(tuning)) = (tick, tuning) else {
        return;
    };
    let since = obs
        .as_deref()
        .and_then(|o| o.last)
        .and_then(|c| c.ticks_since(tick.0));
    let cutoff = sweep_cutoff_hz(&tuning.sweep, since);
    for mut f in &mut filters {
        if f.cutoff_hz != cutoff || f.q_factor != tuning.sweep.q {
            f.cutoff_hz = cutoff;
            f.q_factor = tuning.sweep.q;
        }
    }
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sweep_dives_to_the_floor_and_opens_again() {
        let s = SweepTuning::default();
        let at = |sec: f64| sweep_cutoff_hz(&s, Some((sec * FIXED_TICK_HZ).round() as u64));
        assert_eq!(sweep_cutoff_hz(&s, None), s.open_hz);
        assert_eq!(at(0.0), s.open_hz);
        // The bottom tick (0.12 s rounds to 7 ticks) is within 5 % of the floor.
        let bottom = at(f64::from(s.dip_s));
        assert!(
            bottom >= s.floor_hz && bottom < s.floor_hz * 1.05,
            "{bottom}"
        );
        assert_eq!(at(f64::from(s.duration_s)), s.open_hz);
        assert_eq!(at(5.0), s.open_hz);
        // Down, then up, never below the floor.
        let curve: Vec<f32> = (0..=30).map(|i| sweep_cutoff_hz(&s, Some(i))).collect();
        let bottom = curve
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .expect("ticks");
        assert!(curve[..=bottom].windows(2).all(|w| w[1] <= w[0]));
        assert!(curve[bottom..].windows(2).all(|w| w[1] >= w[0]));
        assert!(curve.iter().all(|c| *c >= s.floor_hz - 0.5));
        let f = hydrophone_filter(&s);
        assert_eq!(
            (f.filter_type, f.cutoff_hz),
            (SvfType::LowpassX2, s.open_hz)
        );
        // No sweep at all when its duration is 0.
        let off = SweepTuning {
            duration_s: 0.0,
            dip_s: 0.0,
            ..s
        };
        assert_eq!(sweep_cutoff_hz(&off, Some(3)), s.open_hz);
    }
}

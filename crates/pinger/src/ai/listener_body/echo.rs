//! How the Listener's skin answers a ping (Q334): glints that slide along a
//! swimming body, not a still outline.
//!
//! A ping's front reaches the body and for [`EchoGlintTuning::ring_s`]
//! seconds after that the body stays lit, fading, *as it moves*. How strongly
//! each piece of skin answers depends on how it is turned: a flank square to
//! where the ping came from flashes, one turned away barely shows. Since the
//! body never stops bending, the flashes run along it and are never twice the
//! same. For one cell of the skin, with the strongest of the recent pings:
//!
//! ```text
//! age    = (front_m - distance) / (ring_s * c)          (0..1, else dark)
//! facing = skin normal . direction to the ping's origin
//! skin   = facing > 0 ? rim + flank * facing + (1 - rim - flank) * facing^glint_power
//!                     : rim / 2                         (the far side)
//! echo   = skin * (1 - age) * sqrt(1 - distance / reach) * beam
//! ```
//!
//! `beam` is 1 for a Tick; a Sweep's falls to one half at
//! `sweep_half_angle_deg` off its axis. A piece of skin with rock between it
//! and the ping's origin (in the slice on the scope) stays dark: nothing here
//! shows more than the ping could.
//!
//! The echo goes into the body cell's density byte
//! ([`pinger_acoustics::phosphor::body_echo_density`]), so both wave backends,
//! the scope and the agents' observation show the same thing, and it is
//! hashed with the overlay. No rule reads it.

use bevy::prelude::*;
use pinger_acoustics::phosphor::BODY_ECHO_MAX;
use pinger_acoustics::timing::WaveTiming;
use pinger_acoustics::waveform::PingKind;
use pinger_core::units::CELL_SIZE_M;
use serde::{Deserialize, Serialize};

use super::Silhouette;
use crate::wave::emission::RecentPings;

/// How the body answers a ping (`glints` in `listener_body.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EchoGlintTuning {
    /// Seconds the body stays lit after a ping's front reached it (> 0).
    pub ring_s: f32,
    /// What any piece of skin on the ping's side shows, as a share of the
    /// strongest glint (`0..=1`).
    pub rim: f32,
    /// What a flank adds by facing the ping, softly (`0..=1 - rim`).
    pub flank: f32,
    /// How narrow the glint is around skin square to the ping (>= 1).
    pub glint_power: f32,
    /// Metres at which a Tick shows nothing of the body any more (> 0).
    pub tick_reach_m: f32,
    /// ... and a Sweep, straight ahead (> 0).
    pub sweep_reach_m: f32,
    /// Degrees off a Sweep's axis at which it shows half as much (> 0).
    pub sweep_half_angle_deg: f32,
}

impl Default for EchoGlintTuning {
    fn default() -> Self {
        Self {
            ring_s: 2.5,
            rim: 0.16,
            flank: 0.2,
            glint_power: 8.0,
            tick_reach_m: 60.0,
            sweep_reach_m: 130.0,
            sweep_half_angle_deg: 40.0,
        }
    }
}

impl EchoGlintTuning {
    /// Reject values no echo can be worked out with.
    pub fn validate(&self) -> Result<(), String> {
        for (name, v, lo, hi) in [
            ("ring_s", self.ring_s, 0.05, 60.0),
            ("rim", self.rim, 0.0, 1.0),
            ("flank", self.flank, 0.0, 1.0),
            ("glint_power", self.glint_power, 1.0, 64.0),
            ("tick_reach_m", self.tick_reach_m, 1.0, 1000.0),
            ("sweep_reach_m", self.sweep_reach_m, 1.0, 1000.0),
            (
                "sweep_half_angle_deg",
                self.sweep_half_angle_deg,
                1.0,
                180.0,
            ),
        ] {
            // NaN is in no range.
            if !(lo..=hi).contains(&v) {
                return Err(format!("glints.{name} {v} outside {lo}..={hi}"));
            }
        }
        if self.rim + self.flank > 1.0 {
            return Err(format!(
                "glints: rim {} + flank {} must not exceed 1",
                self.rim, self.flank
            ));
        }
        Ok(())
    }

    /// What skin with this `facing` (cosine to the ping) shows, `0..=1`.
    fn skin(&self, facing: f32) -> f32 {
        if facing <= 0.0 {
            return 0.5 * self.rim;
        }
        self.rim
            + self.flank * facing
            + (1.0 - self.rim - self.flank) * facing.powf(self.glint_power)
    }
}

/// A recent ping as the body feels it this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EchoPing {
    /// Where it was fired, world metres.
    pub origin: Vec2,
    /// A Sweep's axis (unit); `None`: the same all round.
    pub axis: Option<Vec2>,
    /// How far its front has travelled, metres.
    pub front_m: f32,
    /// How far behind the front the body stays lit, metres.
    pub ring_m: f32,
    /// Where it shows nothing any more, metres.
    pub reach_m: f32,
}

/// The recent pings that can still light a body, at the end of a tick whose
/// substeps end before `frame_end_substep`. Rebuilt every tick: nothing from
/// the timing is kept (ADR 0004).
pub fn echo_pings(
    recent: &RecentPings,
    frame_end_substep: u64,
    timing: &WaveTiming,
    tuning: &EchoGlintTuning,
) -> Vec<EchoPing> {
    let ring_m = tuning.ring_s * timing.sound_speed_mps;
    recent
        .iter()
        .zip(recent.fronts(frame_end_substep, timing))
        .map(|((_, ping), front)| {
            let (axis, reach_m) = match ping.kind() {
                PingKind::Tick => (None, tuning.tick_reach_m),
                PingKind::Sweep => (Some(ping.heading()), tuning.sweep_reach_m),
            };
            EchoPing {
                origin: front.origin,
                axis,
                front_m: front.front_m,
                ring_m,
                reach_m,
            }
        })
        .filter(|p| p.front_m > 0.0 && p.front_m < p.reach_m + p.ring_m)
        .collect()
}

/// How strongly the skin at `at` (world metres) of `body` answers `pings`
/// now, `0..=BODY_ECHO_MAX`. `solid` says whether a point is rock.
pub fn skin_echo(
    body: &Silhouette,
    at: Vec2,
    pings: &[EchoPing],
    tuning: &EchoGlintTuning,
    solid: impl Fn(Vec2) -> bool,
) -> u8 {
    let mut best = 0.0f32;
    for ping in pings {
        let to = ping.origin - at;
        let r = to.length();
        let age = (ping.front_m - r) / ping.ring_m;
        if !(0.0..1.0).contains(&age) || r >= ping.reach_m {
            continue;
        }
        let dir = to.normalize_or(Vec2::Y);
        let beam = ping.axis.map_or(1.0, |axis| {
            let off = axis.angle_to(-dir).abs().to_degrees() / tuning.sweep_half_angle_deg;
            0.5f32.powf(off * off)
        });
        let echo = tuning.skin(body.normal(at).dot(dir))
            * (1.0 - age)
            * (1.0 - r / ping.reach_m).sqrt()
            * beam;
        if echo > best && in_sight(at, dir, r, &solid) {
            best = echo;
        }
    }
    (best * f32::from(BODY_ECHO_MAX)).round() as u8
}

/// Whether no rock lies on the way from `at` along `dir` for `r` metres.
fn in_sight(at: Vec2, dir: Vec2, r: f32, solid: &impl Fn(Vec2) -> bool) -> bool {
    // The skin may touch a wall: start a cell and a half out.
    let mut d = 1.5 * CELL_SIZE_M;
    while d < r {
        if solid(at + dir * d) {
            return false;
        }
        d += CELL_SIZE_M;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::super::{Footprint, Pose, SilhouetteTuning, Swim};
    use super::*;

    /// An eel 40 m north of the origin, heading east.
    fn eel(phase: f32) -> Silhouette {
        let swim = Swim {
            phase,
            ..Swim::new(0)
        };
        Silhouette {
            footprint: Footprint {
                centre: Vec2::new(0.0, 40.0),
                axis: Vec2::X,
                semi_major: 15.0,
                semi_minor: 6.0,
            },
            pose: Some(Pose::of(&swim, 15.0, &SilhouetteTuning::default())),
        }
    }

    fn tick(front_m: f32) -> EchoPing {
        EchoPing {
            origin: Vec2::ZERO,
            axis: None,
            front_m,
            ring_m: 200.0,
            reach_m: 60.0,
        }
    }

    /// The echo of the skin nearest the ping in each metre from tail to head.
    fn flank(s: &Silhouette, ping: EchoPing) -> Vec<u8> {
        let t = EchoGlintTuning::default();
        (-13..=13)
            .map(|x| {
                let y = (28..=52)
                    .find(|y| s.contains(Vec2::new(x as f32, *y as f32)))
                    .expect("the body spans the column");
                skin_echo(s, Vec2::new(x as f32, y as f32), &[ping], &t, |_| false)
            })
            .collect()
    }

    #[test]
    fn the_tuning_is_valid_and_rejects_nonsense() {
        let t = EchoGlintTuning::default();
        assert_eq!(t.validate(), Ok(()));
        for bad in [
            EchoGlintTuning { ring_s: 0.0, ..t },
            EchoGlintTuning { flank: 0.9, ..t },
            EchoGlintTuning {
                tick_reach_m: f32::NAN,
                ..t
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    /// Parts of a bent body flash and others are dim, and the flashes move
    /// along it as it swims.
    #[test]
    fn glints_slide_along_a_swimming_body() {
        let brightest = |phase: f32| {
            let e = flank(&eel(phase), tick(45.0));
            let (lo, hi) = (
                *e.iter().min().expect("skin"),
                *e.iter().max().expect("skin"),
            );
            assert!(hi > 3 * lo.max(1), "phase {phase}: {e:?}");
            assert!(lo > 0, "the ping's side always shows a little: {e:?}");
            e
        };
        let (a, b) = (brightest(0.0), brightest(0.25));
        let moved = a
            .iter()
            .zip(&b)
            .filter(|(a, b)| a.abs_diff(**b) > 20)
            .count();
        assert!(moved >= 5, "{moved} places changed: {a:?} {b:?}");
    }

    /// Nothing before the front arrives, then it fades to nothing; nothing
    /// out of reach, behind rock or behind a Sweep.
    #[test]
    fn it_shows_no_more_than_the_ping_could() {
        let sum = |p: EchoPing| {
            flank(&eel(0.2), p)
                .iter()
                .map(|e| u32::from(*e))
                .sum::<u32>()
        };
        assert_eq!(sum(tick(30.0)), 0, "the front is still on its way");
        let (fresh, later) = (sum(tick(50.0)), sum(tick(150.0)));
        assert!(fresh > 2 * later && later > 0, "{fresh} -> {later}");
        assert_eq!(sum(tick(260.0)), 0, "it has died away");
        let short = EchoPing {
            reach_m: 30.0,
            ..tick(50.0)
        };
        assert_eq!(sum(short), 0, "out of reach");
        let sweep = |axis: Vec2| {
            sum(EchoPing {
                axis: Some(axis),
                ..tick(50.0)
            })
        };
        assert!(sweep(Vec2::Y) * 10 > fresh * 8, "ahead");
        assert!(sweep(Vec2::NEG_Y) < 5, "astern");
        let s = eel(0.2);
        let at = Vec2::new(0.0, 40.0);
        let t = EchoGlintTuning::default();
        let wall = |p: Vec2| (p.y - 20.0).abs() < 1.0;
        assert!(skin_echo(&s, at, &[tick(50.0)], &t, |_| false) > 0);
        assert_eq!(skin_echo(&s, at, &[tick(50.0)], &t, wall), 0);
    }
}

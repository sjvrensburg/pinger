//! The CRT jolt (P2-13): a hull impact shakes the scope image for a fraction
//! of a second.
//!
//! Presentation only, drawn from the fair [`ImpactObservation`]: the last
//! impact's age (fixed ticks since the hit, plus the frame's overstep in
//! windowed mode), its speed and the side of the hull that hit. The CRT quad
//! ([`CrtScreen`]) is moved by [`jolt_offset`] along the hit's direction on
//! screen, in the same units as the CRT camera's `1 × 1` view, so the whole
//! tube image (scope, overlay, fathometer strip) jumps together and the
//! black border shows at the edge. [`CrtLayout`](super::CrtLayout) does not
//! follow the jolt: picking may be off by the offset for those few frames.
//!
//! Amplitude and duration scale with the impact speed
//! ([`ImpactTuning`](crate::vessel::ImpactTuning), `assets/tuning/impact.ron`).
//! The envelope is `(1 − t/D)²` over the duration `D`, times
//! `cos(2π f t)`: a full push on the tick of the hit, ringing down to exactly
//! zero at `D`. Nothing reads the wall clock, so a `headless-gpu` frame is
//! reproducible.

use std::f32::consts::TAU;

use bevy::prelude::*;
use pinger_core::units::FIXED_TICK_HZ;

use super::{CrtCamera, CrtScreen, CrtView};
use crate::perception::{ImpactObservation, ImpactSide};
use crate::sim::SimTick;
use crate::tuning::Tuned;
use crate::vessel::ImpactTuning;
use crate::wave::WaveFocus;

/// Jolt envelope at `age_s` seconds after an impact at `speed` m/s: the
/// signed displacement along the hit's direction, fraction of the screen
/// height. Zero before the hit, at and after the jolt's duration, and for a
/// non-positive or non-finite speed.
pub fn jolt_envelope(age_s: f32, speed: f32, tuning: &ImpactTuning) -> f32 {
    let amp = tuning.jolt_amplitude(speed);
    let dur = tuning.jolt_duration(speed);
    if !(age_s >= 0.0 && age_s < dur && amp > 0.0) {
        return 0.0;
    }
    let fade = 1.0 - age_s / dur;
    amp * fade * fade * (TAU * tuning.jolt_frequency_hz * age_s).cos()
}

/// Unit direction of a hit on `side` on screen (`x` right, `y` up), for a
/// sub whose heading is the unit vector `heading` (`(sin h, cos h)`: north
/// `+y`) on a scope turned by `rotation` ([`CrtView::rotation`], radians
/// counter-clockwise from north at the top). Keel and top hits shake the
/// image vertically (down and up).
pub fn screen_dir(side: ImpactSide, heading: Vec2, rotation: f32) -> Vec2 {
    let ahead = heading.try_normalize().unwrap_or(Vec2::Y);
    let starboard = Vec2::new(ahead.y, -ahead.x);
    let world = match side {
        ImpactSide::Bow => ahead,
        ImpactSide::Stern => -ahead,
        ImpactSide::Starboard => starboard,
        ImpactSide::Port => -starboard,
        ImpactSide::Keel => return Vec2::NEG_Y,
        ImpactSide::Top => return Vec2::Y,
    };
    // The bearing `rotation` (counter-clockwise from north) is at the top.
    Vec2::from_angle(-rotation).rotate(world)
}

/// The jolt offset of the scope image for `obs` at fixed tick `now` plus
/// `overstep_s` seconds, fraction of the screen height (`x` right, `y` up).
pub fn jolt_offset(
    obs: &ImpactObservation,
    now: u64,
    overstep_s: f32,
    heading: Vec2,
    rotation: f32,
    tuning: &ImpactTuning,
) -> Vec2 {
    let Some(feel) = obs.last else {
        return Vec2::ZERO;
    };
    let age = feel.age_s(now) + overstep_s.max(0.0);
    screen_dir(feel.side, heading, rotation) * jolt_envelope(age, feel.speed_mps, tuning)
}

/// `PostUpdate`: place every CRT quad at the current jolt offset (zero when
/// nothing hit recently).
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_jolt(
    obs: Option<Res<ImpactObservation>>,
    tuning: Res<Tuned<ImpactTuning>>,
    tick: Res<SimTick>,
    fixed: Res<Time<Fixed>>,
    view: Res<CrtView>,
    focus: Query<&WaveFocus>,
    cameras: Query<&Camera, With<CrtCamera>>,
    mut screens: Query<(&CrtScreen, &mut Transform)>,
) {
    let offset = obs.map_or(Vec2::ZERO, |obs| {
        let heading = focus.single().map_or(Vec2::Y, |f| f.heading);
        let overstep = (fixed.overstep_fraction_f64() / FIXED_TICK_HZ) as f32;
        jolt_offset(&obs, tick.0, overstep, heading, view.rotation, &tuning)
    });
    for (screen, mut transform) in &mut screens {
        // The view is 1 × 1: x is in widths, so scale by height / width.
        let aspect = cameras
            .get(screen.camera)
            .ok()
            .and_then(Camera::physical_target_size)
            .filter(|s| s.x > 0 && s.y > 0)
            .map_or(1.0, |s| s.y as f32 / s.x as f32);
        let want = Vec2::new(offset.x * aspect, offset.y);
        if transform.translation.truncate() != want {
            transform.translation.x = want.x;
            transform.translation.y = want.y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::{ImpactFeel, ImpactSeverity};
    use std::f32::consts::FRAC_PI_2;

    fn feel(tick: u64, speed: f32, side: ImpactSide) -> ImpactObservation {
        let mut obs = ImpactObservation::default();
        obs.feel(ImpactFeel {
            tick,
            speed_mps: speed,
            severity: ImpactSeverity::Damaging,
            side,
        });
        obs
    }

    #[test]
    fn envelope_starts_full_and_decays_to_zero() {
        let t = ImpactTuning::default();
        let (amp, dur) = (t.jolt_amplitude(3.0), t.jolt_duration(3.0));
        assert!(amp > 0.0 && dur > 0.0);
        assert_eq!(jolt_envelope(0.0, 3.0, &t), amp, "full push on the hit");
        assert_eq!(jolt_envelope(-0.01, 3.0, &t), 0.0, "nothing before");
        assert_eq!(jolt_envelope(dur, 3.0, &t), 0.0, "gone at the duration");
        assert_eq!(jolt_envelope(10.0, 3.0, &t), 0.0);
        // Bounded by the shrinking envelope all the way down.
        let mut last_bound = f32::INFINITY;
        for i in 0..100 {
            let age = dur * i as f32 / 100.0;
            let bound = amp * (1.0 - age / dur).powi(2);
            assert!(jolt_envelope(age, 3.0, &t).abs() <= bound + 1e-7, "{age}");
            assert!(bound <= last_bound);
            last_bound = bound;
        }
        // Within a few frames of the end it is (nearly) still.
        assert!(jolt_envelope(dur - 1.0 / 60.0, 3.0, &t).abs() < 0.01 * amp);
    }

    #[test]
    fn envelope_scales_with_speed_and_tuning() {
        let t = ImpactTuning::default();
        let peak = |v: f32, t: &ImpactTuning| jolt_envelope(0.0, v, t);
        assert!(peak(0.86, &t) > 0.0, "a scrape is felt");
        assert!(peak(3.0, &t) > 2.0 * peak(0.86, &t), "a ram much more");
        assert_eq!(peak(0.0, &t), 0.0);
        assert_eq!(peak(f32::NAN, &t), 0.0);
        // A ram lasts longer than a scrape.
        let late = 0.9 * t.jolt_duration(0.86);
        let ram_late = (0..10)
            .map(|i| jolt_envelope(late + i as f32 * 0.005, 3.0, &t).abs())
            .fold(0.0, f32::max);
        assert!(ram_late > 0.0);
        // Tunable: twice the amplitude per m/s, twice the push (below the cap).
        let loud = ImpactTuning {
            jolt_amplitude_per_mps: 2.0 * t.jolt_amplitude_per_mps,
            jolt_amplitude_max: 1.0,
            ..t
        };
        assert!((peak(1.0, &loud) - 2.0 * peak(1.0, &t)).abs() < 1e-7);
        // Off: no amplitude or no duration.
        for off in [
            ImpactTuning {
                jolt_amplitude_per_mps: 0.0,
                ..t
            },
            ImpactTuning {
                jolt_duration_per_mps: 0.0,
                ..t
            },
        ] {
            assert_eq!(peak(3.0, &off), 0.0);
        }
    }

    #[test]
    fn offset_follows_the_hit_on_screen() {
        let t = ImpactTuning::default();
        let north = Vec2::Y;
        // Nothing felt: no offset.
        let none = ImpactObservation::default();
        assert_eq!(jolt_offset(&none, 5, 0.0, north, 0.0, &t), Vec2::ZERO);
        // A bow hit heading north on a north-up scope: straight up, full amplitude.
        let obs = feel(100, 3.0, ImpactSide::Bow);
        let o = jolt_offset(&obs, 100, 0.0, north, 0.0, &t);
        assert!(
            (o - Vec2::new(0.0, t.jolt_amplitude(3.0))).length() < 1e-7,
            "{o}"
        );
        // Heading east, the bow points right; a starboard hit points down.
        let east = Vec2::X;
        let o = jolt_offset(&obs, 100, 0.0, east, 0.0, &t);
        assert!(o.x > 0.0 && o.y.abs() < 1e-7, "{o}");
        let s = screen_dir(ImpactSide::Starboard, east, 0.0);
        assert!((s - Vec2::NEG_Y).length() < 1e-6, "{s}");
        // Heading-up (rotation = the heading's angle counter-clockwise from
        // north): the bow is always up.
        let h = 1.0_f32; // compass radians, clockwise
        let heading = Vec2::new(h.sin(), h.cos());
        let d = screen_dir(ImpactSide::Bow, heading, -h);
        assert!((d - Vec2::Y).length() < 1e-5, "{d}");
        assert!((screen_dir(ImpactSide::Port, heading, -h) - Vec2::NEG_X).length() < 1e-5);
        // Keel and top: vertical whatever the heading.
        assert_eq!(screen_dir(ImpactSide::Keel, east, FRAC_PI_2), Vec2::NEG_Y);
        assert_eq!(screen_dir(ImpactSide::Top, east, 0.0), Vec2::Y);
        // Long after the hit: still.
        assert_eq!(jolt_offset(&obs, 160, 0.0, north, 0.0, &t), Vec2::ZERO);
        // The overstep moves the envelope on between ticks.
        let a = jolt_offset(&obs, 100, 0.0, north, 0.0, &t);
        let b = jolt_offset(&obs, 100, 0.5 / 60.0, north, 0.0, &t);
        assert_ne!(a, b);
    }

    #[test]
    fn system_moves_the_crt_quad_and_puts_it_back() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(Tuned(ImpactTuning::default()));
        world.insert_resource(SimTick(50));
        world.insert_resource(Time::<Fixed>::default());
        world.insert_resource(CrtView::default());
        world.insert_resource(feel(50, 3.0, ImpactSide::Bow));
        let quad = world
            .spawn((
                CrtScreen {
                    camera: Entity::PLACEHOLDER,
                },
                Transform::from_xyz(0.0, 0.0, 0.5),
            ))
            .id();
        let at = |world: &mut World| {
            world.run_system_once(apply_jolt).expect("run");
            world.get::<Transform>(quad).expect("quad").translation
        };
        // No focus: north-up bow hit moves the image up by the full amplitude.
        let t = at(&mut world);
        assert!((t.y - ImpactTuning::default().jolt_amplitude(3.0)).abs() < 1e-7);
        assert_eq!((t.x, t.z), (0.0, 0.5));
        // A second later the quad is back in place.
        world.insert_resource(SimTick(110));
        assert_eq!(at(&mut world), Vec3::new(0.0, 0.0, 0.5));
    }
}

//! The passive ambient sweep (P2-18) as perception data: a slow, silent,
//! rotating beam that faintly paints the walls near the sub between pings.
//!
//! The model is pure ([`pinger_acoustics::passive`]): beam, masking by the
//! sub's own noise, occlusion, grain, fade. This module runs it in a dive and
//! turns it into what the player sees:
//!
//! * [`AmbientSweep`]: the sweep's state, inserted on entering a dive and
//!   removed on leaving. [`sweep_passive`] steps it once per fixed tick
//!   ([`PerceptionSystems::Passive`](super::PerceptionSystems::Passive), after
//!   the vessel step and the slice streaming), so on both wave backends it
//!   reads the same thing: the **active slice** the trench streams into the
//!   wave window ([`SliceStream::active`], sampled at the sub's depth), the
//!   sub's position, and the sub's own [`SoundEmitted`] of this tick. A
//!   sound counts as the sub's own when it starts within a hull length
//!   ([`MotionTuning::hull_length_m`]) of the sub; that includes an attached
//!   Latcher's scrape, which masks the sweep like the sub's own noise (Q41).
//!   Solid cells (density at or above
//!   [`SOLID_DENSITY_THRESHOLD`]) reflect with their material's palette
//!   `reflection` (`materials.ron`); cells outside the window block the beam
//!   and paint nothing.
//! * [`PassiveRaster`]: the dots as the scope shows them, a square of
//!   [`PASSIVE_TEXEL_M`] texels centred on the sub, each the brightest
//!   Gaussian splat (sigma `dot_blur_m`) of a fading dot, through the CRT
//!   tone curve (`1 − exp(−green_gain · persistence)`, [`crate::crt::mapping::tone`]).
//!   The CRT composite uploads it as a texture and blends it into the green
//!   phosphor by `max` (a ping's glow over a dot does not add up); the CPU
//!   scope raster ([`ScopeObservation::with_passive`](super::ScopeObservation::with_passive))
//!   samples the same raster. [`SweepLine`] is the barely visible beam line
//!   from the centre out to the range.
//! * [`PassiveObservation`]: the fair readout for agents: the beam bearing
//!   (whole degrees), the range (to [`RANGE_QUANTUM_M`]) and the visible dots
//!   relative to the sub (east, north, to [`DOT_QUANTUM_M`]) with their
//!   displayed brightness as a byte. Never the material, never a wall
//!   position without its jitter, never anything beyond the masked range
//!   (dots are only ever painted inside it).
//!
//! The sweep carries history (the dots, the impulses still sounding, the
//! beam), so it is hashed ([`hash_passive`]).

use bevy::prelude::*;
use pinger_acoustics::passive::{PassiveSweep, PassiveTuning, SweepInput, bearing_dir};
use pinger_core::units::{FIXED_TICK_HZ, SOLID_DENSITY_THRESHOLD};
use pinger_core::{CellCoord, Emission, MaterialPalette, Seed};
use pinger_vessel::MotionTuning;

use crate::crt::mapping::tone;
use crate::determinism::StateHash;
use crate::emission::SoundEmitted;
use crate::runtime::RunSeed;
use crate::sim::SimTick;
use crate::trench::SliceStream;
use crate::tuning::Tuned;
use crate::vessel::Vessel;

/// Side of a [`PassiveRaster`] texel, metres (one screen pixel or so at the
/// default scope zoom). Display resolution, not a gameplay value.
pub const PASSIVE_TEXEL_M: f32 = 0.5;

/// Dot positions in the fair readout are rounded to this, metres.
pub const DOT_QUANTUM_M: f32 = 0.5;

/// The range in the fair readout is rounded to this, metres.
pub const RANGE_QUANTUM_M: f32 = 0.5;

/// The tick length, seconds.
fn dt() -> f32 {
    (1.0 / FIXED_TICK_HZ) as f32
}

/// The sweep of the current dive. See the [module docs](self).
#[derive(Resource, Debug, Clone, Default, PartialEq, Deref)]
pub struct AmbientSweep(pub PassiveSweep);

/// How far from the sub dots are still shown, metres: twice the full range
/// (a sub can travel a fair way while a dot fades) plus the grain.
pub fn display_radius_m(tuning: &PassiveTuning) -> f32 {
    2.0 * tuning.full_range_m + tuning.jitter_deaf_m + 3.0 * tuning.dot_blur_m
}

/// One visible dot in the fair readout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DotSeen {
    /// Metres east of the sub, in [`DOT_QUANTUM_M`] steps (as an integer count).
    pub east_q: i32,
    /// Metres north of the sub, in [`DOT_QUANTUM_M`] steps.
    pub north_q: i32,
    /// Displayed brightness, `1..=255` (the CRT tone of its persistence).
    pub intensity: u8,
}

/// What the pilot can read off the sweep. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PassiveObservation {
    /// Beam bearing, whole degrees `0..=359` (0 north, clockwise).
    pub bearing_deg: u16,
    /// The range the beam reaches now, in [`RANGE_QUANTUM_M`] steps.
    pub range_q: u32,
    /// Visible dots, oldest first.
    pub dots: Vec<DotSeen>,
}

impl PassiveObservation {
    /// The readout of `sweep` at fixed tick `tick` for a sub at `sub` (metres),
    /// with the CRT's green tone gain.
    pub fn new(
        sweep: &PassiveSweep,
        sub: Vec2,
        tick: u64,
        tuning: &PassiveTuning,
        green_gain: f32,
    ) -> Self {
        let deg = sweep.bearing().to_degrees().round() as i64;
        let radius = display_radius_m(tuning);
        let dots = sweep
            .dots()
            .filter_map(|d| {
                let rel = d.pos - sub;
                if rel.length() > radius {
                    return None;
                }
                let b = tone(d.persistence(tick, dt(), tuning.fade_s), green_gain);
                let intensity = (b * 255.0).round().clamp(0.0, 255.0) as u8;
                (intensity > 0).then(|| DotSeen {
                    east_q: (rel.x / DOT_QUANTUM_M).round() as i32,
                    north_q: (rel.y / DOT_QUANTUM_M).round() as i32,
                    intensity,
                })
            })
            .collect();
        Self {
            bearing_deg: deg.rem_euclid(360) as u16,
            range_q: (sweep.range_m() / RANGE_QUANTUM_M).round().max(0.0) as u32,
            dots,
        }
    }

    /// The range in metres.
    pub fn range_m(&self) -> f32 {
        self.range_q as f32 * RANGE_QUANTUM_M
    }
}

/// The beam line as drawn: from the sub out to the range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweepLine {
    /// Compass bearing, radians.
    pub bearing: f32,
    /// Length, metres.
    pub range_m: f32,
    /// Displayed brightness `[0, 1]` (after the tone curve).
    pub brightness: f32,
}

impl SweepLine {
    /// The line of `sweep` with the CRT's green tone gain.
    pub fn new(sweep: &PassiveSweep, tuning: &PassiveTuning, green_gain: f32) -> Self {
        Self {
            bearing: sweep.bearing(),
            range_m: sweep.range_m(),
            brightness: tone(tuning.sweep_line_brightness, green_gain),
        }
    }

    /// Brightness at `rel` metres from the sub for a line `half_width_m` wide
    /// on each side (one pixel in all: hard-edged, like the CPU raster).
    pub fn at(&self, rel: Vec2, half_width_m: f32) -> f32 {
        let dir = bearing_dir(self.bearing);
        let along = rel.dot(dir);
        let across = rel.x * dir.y - rel.y * dir.x;
        if along >= 0.0 && along <= self.range_m && across.abs() <= half_width_m {
            self.brightness
        } else {
            0.0
        }
    }
}

/// The dots as the scope shows them: `side × side` texels of
/// [`PASSIVE_TEXEL_M`], centred on the sub (texel `(half, half)` has the sub
/// at its lower-left corner), row-major with row 0 the **southernmost** and
/// `x` east; each a displayed brightness byte (after the tone curve). See
/// the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct PassiveRaster {
    /// Texel side, metres.
    pub texel_m: f32,
    /// Half the side, texels.
    pub half: u32,
    /// World position of the centre (the sub), metres.
    pub centre: Vec2,
    /// Brightness bytes, `side²`.
    pub texels: Vec<u8>,
}

impl PassiveRaster {
    /// Half the side for `tuning` (fixed while the tunables are).
    pub fn half_for(tuning: &PassiveTuning) -> u32 {
        (display_radius_m(tuning) / PASSIVE_TEXEL_M).ceil().max(1.0) as u32
    }

    /// A dark raster for `tuning`.
    pub fn dark(tuning: &PassiveTuning, centre: Vec2) -> Self {
        let half = Self::half_for(tuning);
        Self {
            texel_m: PASSIVE_TEXEL_M,
            half,
            centre,
            texels: vec![0; (2 * half as usize).pow(2)],
        }
    }

    /// Paint the live dots of `sweep` at fixed tick `tick` around `centre`.
    pub fn paint(
        sweep: &PassiveSweep,
        centre: Vec2,
        tick: u64,
        tuning: &PassiveTuning,
        green_gain: f32,
    ) -> Self {
        let mut out = Self::dark(tuning, centre);
        let side = out.side() as i32;
        let mut glow = vec![0.0f32; out.texels.len()];
        let texel = out.texel_m;
        let sigma = tuning.dot_blur_m;
        let reach = if sigma > 0.0 {
            (3.0 * sigma / texel).ceil() as i32
        } else {
            0
        };
        let inv_two_sigma2 = if sigma > 0.0 {
            1.0 / (2.0 * sigma * sigma)
        } else {
            0.0
        };
        for d in sweep.dots() {
            let p = d.persistence(tick, dt(), tuning.fade_s);
            if p <= 0.0 {
                continue;
            }
            // Texel coordinates of the dot (texel `i` spans `[i, i + 1)`).
            let local = (d.pos - centre) / texel + Vec2::splat(out.half as f32);
            let home = local.floor().as_ivec2();
            for ty in home.y - reach..=home.y + reach {
                if !(0..side).contains(&ty) {
                    continue;
                }
                for tx in home.x - reach..=home.x + reach {
                    if !(0..side).contains(&tx) {
                        continue;
                    }
                    let w = if sigma > 0.0 {
                        let c = (IVec2::new(tx, ty).as_vec2() + 0.5 - local) * texel;
                        (-c.length_squared() * inv_two_sigma2).exp()
                    } else {
                        1.0
                    };
                    let i = (ty * side + tx) as usize;
                    glow[i] = glow[i].max(p * w);
                }
            }
        }
        for (b, &g) in out.texels.iter_mut().zip(&glow) {
            if g > 0.0 {
                *b = (tone(g, green_gain) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        out
    }

    /// Side, texels.
    pub fn side(&self) -> u32 {
        2 * self.half
    }

    /// Displayed brightness `[0, 1]` at world point `world` (metres); 0 off the raster.
    pub fn brightness(&self, world: Vec2) -> f32 {
        let t = ((world - self.centre) / self.texel_m).floor().as_ivec2()
            + IVec2::splat(self.half as i32);
        let side = self.side() as i32;
        if t.x < 0 || t.y < 0 || t.x >= side || t.y >= side {
            return 0.0;
        }
        f32::from(self.texels[(t.y * side + t.x) as usize]) / 255.0
    }
}

/// `OnEnter(Dive)`: a fresh sweep, beam at north.
pub(super) fn start_sweep(mut commands: Commands) {
    commands.insert_resource(AmbientSweep::default());
}

/// `OnExit(Dive)`: the sweep goes with the dive.
pub(super) fn stop_sweep(mut commands: Commands) {
    commands.remove_resource::<AmbientSweep>();
}

/// `FixedUpdate` ([`PerceptionSystems::Passive`](super::PerceptionSystems::Passive),
/// in a dive): one [`PassiveSweep::step`] for the sub over the streamed
/// active slice.
#[allow(clippy::too_many_arguments)]
pub(super) fn sweep_passive(
    tick: Res<SimTick>,
    seed: Option<Res<RunSeed>>,
    tuning: Res<Tuned<PassiveTuning>>,
    palette: Res<Tuned<MaterialPalette>>,
    motion: Res<Tuned<MotionTuning>>,
    stream: Res<SliceStream>,
    subs: Query<&Vessel>,
    mut sounds: MessageReader<SoundEmitted>,
    mut sweep: ResMut<AmbientSweep>,
) {
    let now_s = tick.0.saturating_sub(1) as f64 / FIXED_TICK_HZ;
    let all: Vec<Emission> = sounds
        .read()
        .map(|s| s.0)
        .filter(|e| e.t >= now_s)
        .collect();
    let (Ok(sub), Some(active)) = (subs.single(), stream.active()) else {
        return;
    };
    let pos = sub.state.pos;
    let own: Vec<Emission> = all
        .into_iter()
        .filter(|e| {
            let d = Vec3::new(e.pos.x - pos.x, e.pos.y - pos.y, e.pos.z - pos.z);
            d.length() <= motion.hull_length_m
        })
        .collect();
    let n = (active.len() as f64).sqrt() as u32;
    let origin = stream.origin();
    let cell = |c: IVec2| -> Option<f32> {
        let d = c - origin.0;
        let ni = n as i32;
        if d.x < 0 || d.y < 0 || d.x >= ni || d.y >= ni {
            // Outside the window: blocks the beam, paints nothing.
            return Some(0.0);
        }
        let cell = active[CellCoord(c).toroidal_index(n)];
        (cell.density_f32() >= SOLID_DENSITY_THRESHOLD).then(|| {
            cell.material_id()
                .map_or(0.0, |m| palette.get(m).reflection)
        })
    };
    let run = seed.map_or(Seed(0), |s| s.0);
    sweep.0.step(
        &SweepInput {
            tick: tick.0,
            dt: dt(),
            now_s,
            origin: Vec2::new(pos.x, pos.y),
            seed: run,
            own_sounds: &own,
        },
        &cell,
        &tuning,
    );
}

/// Checksum contribution: the whole sweep, in a dive.
pub(super) fn hash_passive(sweep: Option<Res<AmbientSweep>>, mut hash: ResMut<StateHash>) {
    if let Some(s) = sweep {
        hash.add("passive", |h| s.0.hash_into(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sweep that has turned once at `(0.5, 0.5)` inside a rock ring of
    /// radius `r` m.
    fn swept(r: f32, t: &PassiveTuning) -> PassiveSweep {
        let ring = move |c: IVec2| ((c.as_vec2() + 0.5).length() >= r).then_some(0.92);
        let mut s = PassiveSweep::new();
        for tick in 1..=600 {
            s.step(
                &SweepInput {
                    tick,
                    dt: dt(),
                    now_s: (tick - 1) as f64 / FIXED_TICK_HZ,
                    origin: Vec2::splat(0.5),
                    seed: Seed(3),
                    own_sounds: &[],
                },
                &ring,
                t,
            );
        }
        s
    }

    #[test]
    fn an_empty_sweep_paints_a_dark_raster_of_fixed_size() {
        let t = PassiveTuning::default();
        let r = PassiveRaster::paint(&PassiveSweep::new(), Vec2::new(10.0, 20.0), 5, &t, 1.5);
        assert_eq!(r.side(), 2 * PassiveRaster::half_for(&t));
        assert!(r.texels.iter().all(|&b| b == 0));
        assert_eq!(r.brightness(Vec2::new(10.0, 20.0)), 0.0);
    }

    #[test]
    fn dots_paint_faint_blurred_texels_at_the_wall_only() {
        let t = PassiveTuning::default();
        let s = swept(15.0, &t);
        assert!(s.dot_count() > 100);
        let r = PassiveRaster::paint(&s, Vec2::splat(0.5), 600, &t, 1.5);
        let max = r.texels.iter().copied().max().unwrap_or(0);
        assert!(max > 0, "something is lit");
        // Faint: well under a ping's glow (persistence 0.5 shows as 0.53).
        assert!(f32::from(max) / 255.0 < 0.25, "max {max}");
        // Lit texels lie near the wall, never at the sub.
        let side = r.side() as i32;
        for (i, &b) in r.texels.iter().enumerate() {
            if b == 0 {
                continue;
            }
            let t_xy = IVec2::new(i as i32 % side, i as i32 / side) - IVec2::splat(r.half as i32);
            let at = (t_xy.as_vec2() + 0.5) * r.texel_m;
            let d = at.length();
            assert!((12.0..=18.0).contains(&d), "lit texel {d} m from the sub");
        }
        // The readout carries the same dots, quantised, never the material.
        let obs = PassiveObservation::new(&s, Vec2::splat(0.5), 600, &t, 1.5);
        assert_eq!(obs.range_m(), 30.0);
        assert!(!obs.dots.is_empty());
        for d in &obs.dots {
            let rel = Vec2::new(d.east_q as f32, d.north_q as f32) * DOT_QUANTUM_M;
            assert!((13.0..=17.0).contains(&rel.length()), "{d:?}");
            assert!(d.intensity > 0 && d.intensity <= max.saturating_add(1));
        }
    }

    #[test]
    fn the_sweep_line_runs_from_the_sub_to_the_range() {
        let line = SweepLine {
            bearing: std::f32::consts::FRAC_PI_2,
            range_m: 20.0,
            brightness: 0.1,
        };
        assert_eq!(line.at(Vec2::new(10.0, 0.0), 0.5), 0.1, "east, on the line");
        assert_eq!(line.at(Vec2::new(10.0, 1.0), 0.5), 0.0, "beside it");
        assert_eq!(line.at(Vec2::new(-5.0, 0.0), 0.5), 0.0, "behind the sub");
        assert_eq!(line.at(Vec2::new(25.0, 0.0), 0.5), 0.0, "past the range");
    }

    /// Display cost per frame of a full turn's dots.
    /// `cargo test --release -p pinger --lib -- --ignored perf_passive_raster --nocapture`
    #[test]
    #[ignore = "timing; run in --release"]
    fn perf_passive_raster() {
        let t = PassiveTuning::default();
        let s = swept(20.0, &t);
        let start = bevy::platform::time::Instant::now();
        let frames = 200;
        let mut lit = 0;
        for k in 0..frames {
            let r = PassiveRaster::paint(&s, Vec2::splat(0.5), 600 + k, &t, 1.5);
            lit += r.texels.iter().filter(|&&b| b > 0).count();
        }
        let per = start.elapsed().as_secs_f64() / frames as f64;
        println!(
            "passive raster: {:.3} ms per frame, {} dots, {} lit texels",
            per * 1e3,
            s.dot_count(),
            lit / frames as usize
        );
    }
}

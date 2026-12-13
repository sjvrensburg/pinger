//! Seeded 3D gradient noise (Ken Perlin's improved noise) and its fractal
//! sum, for carving (P4-03).
//!
//! Written here rather than taken from the `noise` crate: it is ~60 lines,
//! its permutation comes straight from the stage's `ChaCha8Rng`, and every
//! float operation is spelled out, so the output is the same on every
//! platform and thread.

use glam::Vec3;

use crate::config::NoiseOctave;
use crate::graph::Draw;

/// Improved Perlin noise over one shuffled permutation. Values lie in about
/// `[-1, 1]`.
pub(crate) struct GradientNoise {
    perm: [u8; 512],
}

impl GradientNoise {
    /// A permutation shuffled (Fisher–Yates) from `draw`.
    pub(crate) fn new(draw: &mut Draw) -> Self {
        let mut p: [u8; 256] = std::array::from_fn(|i| i as u8);
        for i in (1..256).rev() {
            p.swap(i, draw.index(i + 1));
        }
        Self {
            perm: std::array::from_fn(|i| p[i & 255]),
        }
    }

    /// Noise at `p` (unit lattice spacing).
    pub(crate) fn sample(&self, p: Vec3) -> f32 {
        let f = p.floor();
        // Two's complement `& 255` wraps negative lattice points too.
        let (xi, yi, zi) = (
            (f.x as i32 & 255) as usize,
            (f.y as i32 & 255) as usize,
            (f.z as i32 & 255) as usize,
        );
        let (x, y, z) = (p.x - f.x, p.y - f.y, p.z - f.z);
        let (u, v, w) = (fade(x), fade(y), fade(z));
        let perm = &self.perm;
        let x0 = perm[xi] as usize + yi;
        let h00 = perm[x0] as usize + zi;
        let h01 = perm[x0 + 1] as usize + zi;
        let x1 = perm[xi + 1] as usize + yi;
        let h10 = perm[x1] as usize + zi;
        let h11 = perm[x1 + 1] as usize + zi;
        lerp(
            w,
            lerp(
                v,
                lerp(u, grad(perm[h00], x, y, z), grad(perm[h10], x - 1.0, y, z)),
                lerp(
                    u,
                    grad(perm[h01], x, y - 1.0, z),
                    grad(perm[h11], x - 1.0, y - 1.0, z),
                ),
            ),
            lerp(
                v,
                lerp(
                    u,
                    grad(perm[h00 + 1], x, y, z - 1.0),
                    grad(perm[h10 + 1], x - 1.0, y, z - 1.0),
                ),
                lerp(
                    u,
                    grad(perm[h01 + 1], x, y - 1.0, z - 1.0),
                    grad(perm[h11 + 1], x - 1.0, y - 1.0, z - 1.0),
                ),
            ),
        )
    }
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

/// Dot product with one of Perlin's 12 edge gradients (16 with repeats).
fn grad(hash: u8, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

/// The configured octaves over one [`GradientNoise`], each at its own random
/// offset so they do not line up.
pub(crate) struct Fractal {
    noise: GradientNoise,
    /// Per octave: scale from metres to lattice units, offset, amplitude.
    octaves: Vec<(Vec3, Vec3, f32)>,
}

impl Fractal {
    /// Draws the permutation, then one offset per octave.
    pub(crate) fn new(draw: &mut Draw, octaves: &[NoiseOctave], vertical_stretch: f32) -> Self {
        let noise = GradientNoise::new(draw);
        let octaves = octaves
            .iter()
            .map(|o| {
                let k = 1.0 / o.wavelength_m;
                let scale = Vec3::new(k, k, k / vertical_stretch);
                let offset = Vec3::new(draw.unit(), draw.unit(), draw.unit()) * 256.0;
                (scale, offset, o.amplitude_m)
            })
            .collect();
        Self { noise, octaves }
    }

    /// Raw noise of the shared permutation at lattice point `p` (for the
    /// domain warp, which brings its own scale and offsets).
    pub(crate) fn raw(&self, p: Vec3) -> f32 {
        self.noise.sample(p)
    }

    /// The sum of the octaves at world point `p` (metres), in metres.
    pub(crate) fn sample(&self, p: Vec3) -> f32 {
        let mut sum = 0.0;
        for &(scale, offset, amplitude) in &self.octaves {
            sum += amplitude * self.noise.sample(p * scale + offset);
        }
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::Seed;

    #[test]
    fn noise_is_bounded_continuous_and_zero_on_the_lattice() {
        let n = GradientNoise::new(&mut Draw::new(Seed(3)));
        let mut max = 0.0f32;
        for i in 0..20_000 {
            let t = i as f32 * 0.0137;
            let p = Vec3::new(t * 1.3, t * 0.7 + 5.0, 3000.0 / 40.0 + t * 0.21);
            let v = n.sample(p);
            max = max.max(v.abs());
            // Lipschitz-ish: a 1e-3 step moves it very little.
            let dv = (n.sample(p + Vec3::splat(1e-3)) - v).abs();
            assert!(dv < 0.02, "jump {dv} at {p}");
        }
        assert!(max <= 1.1, "max {max}");
        assert!(max > 0.5, "suspiciously flat: {max}");
        assert_eq!(n.sample(Vec3::new(3.0, 7.0, 11.0)), 0.0);
    }

    #[test]
    fn same_seed_same_noise_other_seed_other_noise() {
        let p = Vec3::new(12.3, 45.6, 78.9);
        let a = Fractal::new(
            &mut Draw::new(Seed(1)),
            &crate::CarveConfig::default().noise,
            1.5,
        );
        let b = Fractal::new(
            &mut Draw::new(Seed(1)),
            &crate::CarveConfig::default().noise,
            1.5,
        );
        let c = Fractal::new(
            &mut Draw::new(Seed(2)),
            &crate::CarveConfig::default().noise,
            1.5,
        );
        assert_eq!(a.sample(p).to_bits(), b.sample(p).to_bits());
        assert_ne!(a.sample(p), c.sample(p));
    }

    #[test]
    fn fractal_stays_within_the_configured_bound() {
        let cfg = crate::CarveConfig::default();
        let f = Fractal::new(
            &mut Draw::new(Seed(9)),
            &cfg.noise,
            cfg.noise_vertical_stretch,
        );
        let bound = cfg.noise_bound_m();
        for i in 0..50_000 {
            let t = i as f32;
            let p = Vec3::new(
                (t * 7.31) % 640.0,
                (t * 3.17) % 640.0,
                3000.0 + (t * 1.13) % 200.0,
            );
            assert!(f.sample(p).abs() <= bound, "at {p}");
        }
    }
}

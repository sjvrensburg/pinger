//! Confidence intervals for the report: Wilson for rates, a seeded
//! percentile bootstrap for means and medians (deterministic: the same
//! sample and label always give the same interval).

use pinger_core::Seed;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};

/// z for a two-sided 95 % interval.
pub const Z95: f64 = 1.959_963_984_540_054;

/// The root seed of every bootstrap (P6-10).
pub const BOOTSTRAP_SEED: u64 = 0x5EED_0610;

/// Bootstrap resamples per interval.
pub const BOOTSTRAP_RESAMPLES: usize = 2000;

/// A rate with its 95 % Wilson score interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    /// Successes.
    pub k: usize,
    /// Trials.
    pub n: usize,
    /// Lower bound, 0..=1.
    pub lo: f64,
    /// Upper bound, 0..=1.
    pub hi: f64,
}

impl Rate {
    /// `k` of `n`.
    pub fn new(k: usize, n: usize) -> Self {
        let (lo, hi) = wilson(k, n, Z95);
        Self { k, n, lo, hi }
    }

    /// `k / n` (0 with no trials).
    pub fn p(&self) -> f64 {
        if self.n == 0 {
            0.0
        } else {
            self.k as f64 / self.n as f64
        }
    }

    /// The intervals of `self` and `other` do not overlap (a difference
    /// worth a look; not a test of significance).
    pub fn separated(&self, other: &Rate) -> bool {
        self.n > 0 && other.n > 0 && (self.hi < other.lo || other.hi < self.lo)
    }
}

/// The Wilson score interval for `k` successes in `n` trials at `z`;
/// `(0, 1)` with no trials.
pub fn wilson(k: usize, n: usize, z: f64) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let n_f = n as f64;
    let p = k as f64 / n_f;
    let z2 = z * z;
    let denom = 1.0 + z2 / n_f;
    let centre = (p + z2 / (2.0 * n_f)) / denom;
    let half = z * (p * (1.0 - p) / n_f + z2 / (4.0 * n_f * n_f)).sqrt() / denom;
    ((centre - half).max(0.0), (centre + half).min(1.0))
}

/// A statistic of a sample with its 95 % bootstrap interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    /// Sample size.
    pub n: usize,
    /// The statistic.
    pub value: f64,
    /// Lower bound.
    pub lo: f64,
    /// Upper bound.
    pub hi: f64,
}

impl Estimate {
    /// The intervals do not overlap.
    pub fn separated(&self, other: &Estimate) -> bool {
        self.n > 1 && other.n > 1 && (self.hi < other.lo || other.hi < self.lo)
    }
}

/// Arithmetic mean (`None` when empty).
pub fn mean(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

/// Median (`None` when empty).
pub fn median(xs: &[f64]) -> Option<f64> {
    quantile(xs, 0.5)
}

/// The `q` quantile, linear between order statistics (`None` when empty).
pub fn quantile(xs: &[f64], q: f64) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let pos = q.clamp(0.0, 1.0) * (v.len() - 1) as f64;
    let (i, frac) = (pos.floor() as usize, pos.fract());
    let next = v[(i + 1).min(v.len() - 1)];
    Some(v[i] + (next - v[i]) * frac)
}

/// Which statistic to bootstrap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stat {
    /// The mean.
    Mean,
    /// The median.
    Median,
}

impl Stat {
    fn of(self, xs: &[f64]) -> Option<f64> {
        match self {
            Self::Mean => mean(xs),
            Self::Median => median(xs),
        }
    }
}

/// `stat` of `xs` with a 95 % percentile-bootstrap interval
/// ([`BOOTSTRAP_RESAMPLES`] resamples), the resampling seeded from `label`
/// (`pinger_core::Seed` → ChaCha8): deterministic. `None` when empty; a
/// single value has a zero-width interval.
pub fn bootstrap(xs: &[f64], stat: Stat, label: &str) -> Option<Estimate> {
    let value = stat.of(xs)?;
    if xs.len() == 1 {
        return Some(Estimate {
            n: 1,
            value,
            lo: value,
            hi: value,
        });
    }
    let mut rng = ChaCha8Rng::seed_from_u64(Seed(BOOTSTRAP_SEED).derive(label).0);
    let n = xs.len();
    let mut stats = Vec::with_capacity(BOOTSTRAP_RESAMPLES);
    let mut resample = vec![0.0; n];
    for _ in 0..BOOTSTRAP_RESAMPLES {
        for r in &mut resample {
            *r = xs[(rng.next_u64() % n as u64) as usize];
        }
        stats.push(stat.of(&resample).unwrap_or(value));
    }
    Some(Estimate {
        n,
        value,
        lo: quantile(&stats, 0.025).unwrap_or(value),
        hi: quantile(&stats, 0.975).unwrap_or(value),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() < eps
    }

    #[test]
    fn wilson_matches_reference_values() {
        // Reference: Wilson 95 % for 8/10 is [0.4902, 0.9433]; 0/10 is
        // [0, 0.2775]; 10/10 is [0.7225, 1].
        let (lo, hi) = wilson(8, 10, Z95);
        assert!(
            close(lo, 0.4902, 1e-4) && close(hi, 0.9433, 1e-4),
            "{lo} {hi}"
        );
        let (lo, hi) = wilson(0, 10, Z95);
        assert!(
            close(lo, 0.0, 1e-12) && close(hi, 0.2775, 1e-4),
            "{lo} {hi}"
        );
        let (lo, hi) = wilson(10, 10, Z95);
        assert!(
            close(lo, 0.7225, 1e-4) && close(hi, 1.0, 1e-12),
            "{lo} {hi}"
        );
        assert_eq!(wilson(0, 0, Z95), (0.0, 1.0));
        let r = Rate::new(45, 50);
        assert!(r.lo < r.p() && r.p() < r.hi);
        assert!(Rate::new(45, 50).separated(&Rate::new(5, 50)));
        assert!(!Rate::new(25, 50).separated(&Rate::new(27, 50)));
        assert!(!Rate::new(0, 0).separated(&Rate::new(5, 50)));
    }

    #[test]
    fn quantiles_and_means() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(quantile(&[0.0, 10.0], 0.25), Some(2.5));
        assert_eq!(mean(&[1.0, 2.0, 6.0]), Some(3.0));
        assert_eq!(mean(&[]), None);
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn bootstrap_is_deterministic_and_brackets_the_mean() {
        let xs: Vec<f64> = (0..40).map(|i| f64::from(i % 7) * 1.5 + 2.0).collect();
        let a = bootstrap(&xs, Stat::Mean, "cautious/speed=90/battery").expect("a");
        let b = bootstrap(&xs, Stat::Mean, "cautious/speed=90/battery").expect("b");
        assert_eq!(a, b, "same label, same interval");
        assert!(a.lo <= a.value && a.value <= a.hi, "{a:?}");
        assert!(a.hi - a.lo > 0.0 && a.hi - a.lo < 3.0, "{a:?}");
        let m = mean(&xs).expect("mean");
        assert!(close(a.value, m, 1e-12));
        // A different label resamples differently (almost surely another
        // interval), yet still around the same mean.
        let c = bootstrap(&xs, Stat::Mean, "other").expect("c");
        assert!(c.lo <= m && m <= c.hi);
        let one = bootstrap(&[5.0], Stat::Median, "x").expect("one");
        assert_eq!((one.lo, one.value, one.hi), (5.0, 5.0, 5.0));
        assert_eq!(bootstrap(&[], Stat::Mean, "x"), None);
        let far = bootstrap(&[50.0, 51.0, 52.0, 53.0], Stat::Mean, "far").expect("far");
        assert!(a.separated(&far));
    }
}

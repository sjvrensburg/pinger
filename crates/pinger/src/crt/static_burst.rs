//! The CRT side of a thermocline crossing (P5-04): a short burst of static,
//! the composite's settings bent for a moment, like [`super::death`]. No new
//! shader code: the noise floor (per-pixel speckle, hashed per frame) rises
//! and the picture dims a little under a smooth envelope
//! ([`StaticBurstTuning`]), then everything returns.
//!
//! **Static is noise, not flicker** (photosensitivity, review B6):
//! `flicker_intensity` is never touched, the envelope has no steps (one
//! smooth rise and fall, about 0.6 s), the noise is capped
//! ([`StaticBurstTuning::noise_cap`], at most
//! [`MAX_STATIC_NOISE`](crate::perception::thermocline::MAX_STATIC_NOISE)),
//! and the player's `video.static` setting ([`Settings::crt_static`](crate::settings::Settings::crt_static))
//! scales the whole burst, down to nothing at 0. Only the drawn picture
//! changes: [`CrtLayout`](super::CrtLayout) keeps its geometry.

use super::CrtTuning;
use crate::perception::thermocline::StaticBurstTuning;
use pinger_core::units::FIXED_TICK_HZ;

/// The burst's strength `[0, 1]`, `ticks_since` fixed ticks after the
/// crossing (`None`: no crossing; 0 once the burst is over).
pub fn envelope(b: &StaticBurstTuning, ticks_since: Option<u64>) -> f32 {
    let Some(ticks) = ticks_since else {
        return 0.0;
    };
    let t = (ticks as f64 / FIXED_TICK_HZ) as f32;
    if b.duration_s <= 0.0 || t >= b.duration_s {
        return 0.0;
    }
    if t < b.attack_s {
        return smoothstep(t / b.attack_s);
    }
    let fall = (b.duration_s - b.attack_s).max(f32::EPSILON);
    1.0 - smoothstep((t - b.attack_s) / fall)
}

/// `t` as the scope shows it `ticks_since` ticks after a crossing, with the
/// player's static setting `strength` (`[0, 1]`).
pub fn burst_tuning(
    t: &CrtTuning,
    b: &StaticBurstTuning,
    strength: f32,
    ticks_since: Option<u64>,
) -> CrtTuning {
    let strength = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let k = envelope(b, ticks_since) * strength;
    if k <= 0.0 {
        return *t;
    }
    let mut out = *t;
    // Never above the cap, and never below the scope's own noise floor.
    let cap = b.noise_cap.max(t.noise_intensity);
    out.noise_intensity = (t.noise_intensity + b.noise * k).min(cap);
    let dim = 1.0 - b.picture_dim.clamp(0.0, 1.0) * k;
    out.green_gain = t.green_gain * dim;
    out.amber_gain = t.amber_gain * dim;
    out.contact_gain = t.contact_gain * dim;
    out
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticks(s: f32) -> Option<u64> {
        Some((f64::from(s) * FIXED_TICK_HZ).round() as u64)
    }

    #[test]
    fn the_envelope_rises_and_falls_smoothly() {
        let b = StaticBurstTuning::default();
        assert_eq!(envelope(&b, None), 0.0);
        assert_eq!(envelope(&b, Some(0)), 0.0);
        assert!((envelope(&b, ticks(b.attack_s)) - 1.0).abs() < 1e-6);
        assert_eq!(envelope(&b, ticks(b.duration_s)), 0.0);
        assert_eq!(envelope(&b, ticks(10.0)), 0.0);
        // No jumps: neighbouring ticks differ by little (no strobe).
        let mut prev = 0.0;
        for i in 0..60 {
            let e = envelope(&b, Some(i));
            assert!((e - prev).abs() <= 0.25, "tick {i}: {prev} -> {e}");
            prev = e;
        }
    }

    #[test]
    fn static_is_capped_never_flickers_and_follows_the_setting() {
        let t = CrtTuning::default();
        let b = StaticBurstTuning::default();
        let peak = ticks(b.attack_s);
        let full = burst_tuning(&t, &b, 1.0, peak);
        assert!(full.noise_intensity > t.noise_intensity);
        assert!(full.noise_intensity <= b.noise_cap);
        assert!(full.green_gain < t.green_gain);
        assert_eq!(full.flicker_intensity, t.flicker_intensity, "B6");
        // The cap holds even when the burst asks for more.
        let loud = StaticBurstTuning { noise: 0.35, ..b };
        assert_eq!(
            burst_tuning(&t, &loud, 1.0, peak).noise_intensity,
            b.noise_cap
        );
        // Half the setting, half the burst; 0 (or NaN): the plain scope.
        let half = burst_tuning(&t, &b, 0.5, peak);
        let rise = |x: &CrtTuning| x.noise_intensity - t.noise_intensity;
        assert!((rise(&half) - 0.5 * rise(&full)).abs() < 1e-6);
        assert_eq!(burst_tuning(&t, &b, 0.0, peak), t);
        assert_eq!(burst_tuning(&t, &b, f32::NAN, peak), t);
        // Before and after: the plain scope.
        assert_eq!(burst_tuning(&t, &b, 1.0, None), t);
        assert_eq!(burst_tuning(&t, &b, 1.0, ticks(b.duration_s)), t);
        // Every tick of a burst: flicker unchanged, noise within the cap.
        for i in 0..60 {
            let x = burst_tuning(&t, &b, 1.0, Some(i));
            assert_eq!(x.flicker_intensity, t.flicker_intensity);
            assert!(x.noise_intensity <= b.noise_cap);
            assert_eq!((x.ppi_radius, x.curvature), (t.ppi_radius, t.curvature));
        }
    }
}

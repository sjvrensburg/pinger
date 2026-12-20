//! The CRT side of the death sequence (P6-01): the composite's settings
//! bent by a [`DeathSequence`], per [`DeathStyle`]. No new shader code: the
//! existing effects are ramped.
//!
//! * [`DeathStyle::Static`] (hull breach, the Listener): the noise floor
//!   rises to `death_look.static_noise` in the first half while the picture
//!   and the graticule fade under it.
//! * [`DeathStyle::Fade`] (O2, CO2: the pilot passes out): the vignette
//!   closes in to `death_look.fade_vignette` while everything dims.
//! * [`DeathStyle::Collapse`] (battery dead): the PPI shrinks to a dot over
//!   `death_look.collapse_share` of the sequence, like a tube losing power,
//!   and the dot then fades.
//!
//! The static flood follows the player's `video.static` setting
//! ([`look_for_player`], P6-04).
//!
//! `flicker_intensity` is never raised (photosensitivity, review B6). Only
//! the drawn picture changes: [`CrtLayout`](super::CrtLayout) keeps the
//! undamaged geometry.

use super::CrtTuning;
use crate::flow::{DeathLook, DeathSequence, DeathStyle};

/// Smallest PPI radius of a collapsed picture (a dot, not nothing).
const DOT_RADIUS: f32 = 0.01;

/// The death look with the player's `video.static` setting (P6-04, open
/// question Q151): the static flood rises from the picture's own noise
/// floor (`t`) only `crt_static` of the way to `look.static_noise` (0: no
/// flood). Never more than the shipped look.
pub fn look_for_player(look: &DeathLook, t: &CrtTuning, crt_static: f32) -> DeathLook {
    let s = if crt_static.is_finite() {
        crt_static.clamp(0.0, 1.0)
    } else {
        1.0
    };
    DeathLook {
        static_noise: lerp(t.noise_intensity, look.static_noise, s),
        ..*look
    }
}

/// `t` as the death sequence `seq` shows it now.
pub fn death_tuning(t: &CrtTuning, look: &DeathLook, seq: &DeathSequence) -> CrtTuning {
    death_tuning_at(t, look, seq.style, seq.progress())
}

/// `t` for `style` at `progress` (`[0, 1]`) into the sequence.
pub fn death_tuning_at(
    t: &CrtTuning,
    look: &DeathLook,
    style: DeathStyle,
    progress: f32,
) -> CrtTuning {
    let p = progress.clamp(0.0, 1.0);
    let k = smoothstep(p);
    let mut out = *t;
    let dim = |v: f32, by: f32| v * (1.0 - by);
    match style {
        DeathStyle::Static => {
            let rise = smoothstep((2.0 * p).min(1.0));
            out.noise_intensity = lerp(t.noise_intensity, look.static_noise, rise);
            out.green_gain = dim(t.green_gain, k);
            out.amber_gain = dim(t.amber_gain, k);
            out.contact_gain = dim(t.contact_gain, k);
            out.graticule_intensity = dim(t.graticule_intensity, k);
            out.glow_intensity = dim(t.glow_intensity, k);
        }
        DeathStyle::Fade => {
            out.vignette_intensity = lerp(t.vignette_intensity, look.fade_vignette, k);
            out.green_gain = dim(t.green_gain, k);
            out.amber_gain = dim(t.amber_gain, k);
            out.contact_gain = dim(t.contact_gain, k);
            out.graticule_intensity = dim(t.graticule_intensity, k);
            out.noise_intensity = dim(t.noise_intensity, k);
            out.glow_intensity = dim(t.glow_intensity, k);
        }
        DeathStyle::Collapse => {
            let share = look.collapse_share.clamp(f32::EPSILON, 1.0);
            let shrink = smoothstep((p / share).min(1.0));
            let fade = smoothstep(((p - share) / (1.0 - share).max(f32::EPSILON)).clamp(0.0, 1.0));
            out.ppi_radius = lerp(t.ppi_radius, DOT_RADIUS * t.ppi_radius, shrink);
            out.noise_intensity = dim(t.noise_intensity, shrink);
            out.graticule_intensity = dim(t.graticule_intensity, shrink);
            out.green_gain = dim(t.green_gain, fade);
            out.amber_gain = dim(t.amber_gain, fade);
            out.contact_gain = dim(t.contact_gain, fade);
            out.glow_intensity = dim(t.glow_intensity, fade);
        }
    }
    out
}

fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLES: [DeathStyle; 3] = [DeathStyle::Static, DeathStyle::Fade, DeathStyle::Collapse];

    #[test]
    fn it_starts_as_the_scope_and_ends_dark() {
        let t = CrtTuning::default();
        let look = DeathLook::default();
        for style in STYLES {
            assert_eq!(death_tuning_at(&t, &look, style, 0.0), t, "{style:?}");
            let end = death_tuning_at(&t, &look, style, 1.0);
            assert_eq!(end.green_gain, 0.0, "{style:?}: the picture is gone");
            assert_eq!(end.graticule_intensity, 0.0, "{style:?}");
            for p in [0.0, 0.3, 0.7, 1.0] {
                let mid = death_tuning_at(&t, &look, style, p);
                assert_eq!(
                    mid.flicker_intensity, t.flicker_intensity,
                    "{style:?}: flicker never rises (B6)"
                );
            }
        }
        let st = death_tuning_at(&t, &look, DeathStyle::Static, 0.5);
        assert_eq!(
            st.noise_intensity, look.static_noise,
            "static at full by half way"
        );
        let fade = death_tuning_at(&t, &look, DeathStyle::Fade, 1.0);
        assert_eq!(fade.vignette_intensity, look.fade_vignette);
        let dot = death_tuning_at(&t, &look, DeathStyle::Collapse, look.collapse_share);
        assert!((dot.ppi_radius - DOT_RADIUS * t.ppi_radius).abs() < 1e-6);
        assert_eq!(dot.green_gain, t.green_gain, "the dot is still lit");
    }
}

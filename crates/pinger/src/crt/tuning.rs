//! `CrtTuning`: every look-and-layout number of the CRT composite
//! (`assets/tuning/crt.ron`). Read as `Res<Tuned<CrtTuning>>` every frame.

use serde::{Deserialize, Serialize};

/// The CRT composite's tunables (P1-07).
///
/// *Layout* fields place the scope; *tone* fields map phosphor persistence to
/// brightness; *effect* fields are the CRT artefacts. With every effect at 0
/// ([`CrtTuning::effects_off`]) the composite is a clean palette image of the
/// phosphor inside the PPI circle and black elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrtTuning {
    // ---- layout ----
    /// Share of the screen width the scope tube fills, from the left. The rest
    /// (right strip) is left dark for the fathometer (P2-11). GDD: 0.88.
    pub scope_fraction: f32,
    /// Radius of the round PPI display, as a fraction of half the scope height.
    pub ppi_radius: f32,
    /// World cells across the PPI diameter. Keep it inside the wave window
    /// minus its sponge (512 − 2 × 24 = 464 cells, ADR 0003).
    pub view_cells: f32,
    // ---- tone ----
    /// Green persistence → brightness: `1 − exp(−gain · green)`.
    pub green_gain: f32,
    /// Amber persistence → brightness, same curve.
    pub amber_gain: f32,
    /// A creature's outline (the contact colour) → brightness, same curve.
    /// Its input is the display texture's `b` channel (Q303).
    pub contact_gain: f32,
    // ---- effects (0 = off) ----
    /// Barrel distortion of the tube face: 0 = flat.
    pub curvature: f32,
    /// Depth of the dark gaps between scanlines: 0 = none, 1 = black gaps.
    pub scanline_intensity: f32,
    /// Scanline period in output pixels (at least 1).
    pub scanline_period_px: f32,
    /// Darkening towards the tube corners: 0 = none.
    pub vignette_intensity: f32,
    /// Strength of the glow around bright texels: 0 = none.
    pub glow_intensity: f32,
    /// Brightness (0–1, after the tone curve) above which a texel glows.
    pub glow_threshold: f32,
    /// Distance of the glow taps, in cells.
    pub glow_radius_cells: f32,
    /// Faint per-pixel noise floor over the whole tube face: 0 = none.
    pub noise_intensity: f32,
    /// Whole-screen brightness flicker per frame: 0 = none. Photosensitivity
    /// setting (review B6): keep it low; the shipped value dims by at most 3 %.
    pub flicker_intensity: f32,
    /// Brightness of the PPI rim, range rings and centre cross: 0 = none.
    pub graticule_intensity: f32,
    /// Range-ring spacing in metres.
    pub ring_spacing_m: f32,
    // ---- the close range (Q256) ----
    /// World cells across the PPI on the close range (the range switch,
    /// [`ScopeRange`](crate::perception::ScopeRange)).
    pub close_view_cells: f32,
    /// Range-ring spacing on the close range, metres.
    pub close_ring_spacing_m: f32,
    /// Every dive starts on the close range (Q288: the lead flew mostly on
    /// it; `Tab` goes out to the long range). Replays recorded before it
    /// keep their checksums: the switch is hashed only off this start, so a
    /// press is hashed the same either way.
    pub start_close: bool,
    // ---- bearing ticks and the sub (Q256) ----
    /// A tick at the rim every this many degrees of bearing (0 = none) ...
    pub tick_step_deg: f32,
    /// ... a longer one every this many (twice as long) ...
    pub tick_major_deg: f32,
    /// ... the short tick's length as a share of the PPI radius.
    pub tick_length: f32,
    /// Brightness of the sub's hull outline and heading line at the centre
    /// of the scope: 0 = not drawn.
    pub sub_intensity: f32,
}

impl Default for CrtTuning {
    fn default() -> Self {
        Self {
            scope_fraction: 0.88,
            ppi_radius: 0.96,
            view_cells: 440.0,
            green_gain: 1.5,
            amber_gain: 1.5,
            contact_gain: 4.0,
            curvature: 0.06,
            scanline_intensity: 0.3,
            scanline_period_px: 3.0,
            vignette_intensity: 0.35,
            glow_intensity: 0.5,
            glow_threshold: 0.3,
            glow_radius_cells: 1.5,
            noise_intensity: 0.06,
            flicker_intensity: 0.03,
            graticule_intensity: 0.06,
            ring_spacing_m: 50.0,
            close_view_cells: 160.0,
            close_ring_spacing_m: 20.0,
            start_close: true,
            tick_step_deg: 10.0,
            tick_major_deg: 30.0,
            tick_length: 0.02,
            sub_intensity: 0.45,
        }
    }
}

impl CrtTuning {
    /// The same layout and tone with every effect at 0: the clean image.
    pub fn effects_off(&self) -> Self {
        Self {
            curvature: 0.0,
            scanline_intensity: 0.0,
            vignette_intensity: 0.0,
            glow_intensity: 0.0,
            noise_intensity: 0.0,
            flicker_intensity: 0.0,
            graticule_intensity: 0.0,
            sub_intensity: 0.0,
            ..*self
        }
    }

    /// The same look on the range the switch is at: `close` shows
    /// `close_view_cells` across with rings every `close_ring_spacing_m`.
    pub fn for_range(&self, close: bool) -> Self {
        if close {
            Self {
                view_cells: self.close_view_cells,
                ring_spacing_m: self.close_ring_spacing_m,
                ..*self
            }
        } else {
            *self
        }
    }

    /// Radius the scope shows, metres.
    pub fn range_m(&self) -> f32 {
        self.view_cells * 0.5 * pinger_core::units::CELL_SIZE_M
    }

    /// The look for the player's video settings (P6-04, review B6):
    /// `effects` scales the curvature, scanlines, vignette, glow and noise
    /// floor, `flicker` the flicker; both are clamped to `[0, 1]`, so the
    /// result never has more of any effect than `self` (the shipped look).
    /// Layout, tone and the graticule are kept.
    pub fn for_player(&self, effects: f32, flicker: f32) -> Self {
        let unit = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        let (e, f) = (unit(effects), unit(flicker));
        Self {
            curvature: self.curvature * e,
            scanline_intensity: self.scanline_intensity * e,
            vignette_intensity: self.vignette_intensity * e,
            glow_intensity: self.glow_intensity * e,
            noise_intensity: self.noise_intensity * e,
            flicker_intensity: self.flicker_intensity * f,
            ..*self
        }
    }

    /// Reject values the composite cannot draw with.
    pub fn validate(&self) -> Result<(), String> {
        let ranges: [(&str, f32, f32, f32); 23] = [
            ("scope_fraction", self.scope_fraction, 0.1, 1.0),
            ("ppi_radius", self.ppi_radius, 0.05, 1.5),
            ("view_cells", self.view_cells, 1.0, 4096.0),
            ("green_gain", self.green_gain, 0.0, 1000.0),
            ("amber_gain", self.amber_gain, 0.0, 1000.0),
            ("contact_gain", self.contact_gain, 0.0, 1000.0),
            ("curvature", self.curvature, 0.0, 0.5),
            ("scanline_intensity", self.scanline_intensity, 0.0, 1.0),
            ("scanline_period_px", self.scanline_period_px, 1.0, 64.0),
            ("vignette_intensity", self.vignette_intensity, 0.0, 1.0),
            ("glow_intensity", self.glow_intensity, 0.0, 4.0),
            ("glow_threshold", self.glow_threshold, 0.0, 1.0),
            ("glow_radius_cells", self.glow_radius_cells, 0.0, 16.0),
            ("noise_intensity", self.noise_intensity, 0.0, 1.0),
            ("flicker_intensity", self.flicker_intensity, 0.0, 1.0),
            ("graticule_intensity", self.graticule_intensity, 0.0, 1.0),
            ("ring_spacing_m", self.ring_spacing_m, 1.0, 10_000.0),
            ("close_view_cells", self.close_view_cells, 1.0, 4096.0),
            (
                "close_ring_spacing_m",
                self.close_ring_spacing_m,
                1.0,
                10_000.0,
            ),
            ("tick_step_deg", self.tick_step_deg, 0.0, 180.0),
            ("tick_major_deg", self.tick_major_deg, 0.0, 360.0),
            ("tick_length", self.tick_length, 0.0, 0.25),
            ("sub_intensity", self.sub_intensity, 0.0, 1.0),
        ];
        for (name, value, lo, hi) in ranges {
            // `contains` is false for NaN.
            if !(lo..=hi).contains(&value) {
                return Err(format!("{name} {value} outside [{lo}, {hi}]"));
            }
        }
        Ok(())
    }
}

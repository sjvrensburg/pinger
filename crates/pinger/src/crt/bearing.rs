//! The bearing ring and the sweep smear (P5-06) on the CRT scope: the
//! perception module's [`BearingRing`] and [`SweepSmear`] as a uniform for
//! `assets/shaders/crt_composite.wgsl`.
//!
//! Each frame, `paint_bearings` (`PostUpdate`, before the composite's
//! uniforms are rebuilt) fills [`CrtBearings`]. The composite draws:
//!
//! * the **ring**: per fragment, the sector of its compass bearing (from the
//!   PPI offset, so it turns with the view) and its distance from the ring's
//!   radius; an arc covers `arc_fill` of its sector with soft ends, and a
//!   faint `track` ring shows while the setting is on;
//! * the **smear**: up to [`MAX_SMEAR_STREAKS`] streaks from the PPI centre
//!   along their bearing, tapering linearly to dark at their length.
//!
//! Both are persistence values put through the green tone curve and blended
//! into the green channel by `max`, like the passive sweep: phosphor, not a
//! HUD layer. A sound that crossed a thermocline is drawn in the fathometer's
//! tint of the water layer beyond that band instead (`layer_tint`, Q237), and
//! dashed or gapped so it differs by more than hue. Outside a dive everything is 0 and the composite draws exactly
//! what it drew before P5-06.

use bevy::math::Vec4;
use bevy::prelude::*;
use bevy::render::render_resource::ShaderType;
use bytemuck::{Pod, Zeroable};
use pinger_core::units::CELL_SIZE_M;

use crate::palette::Palette;
use crate::perception::bearing::{MAX_RING_SECTORS, MAX_SMEAR_STREAKS};
use crate::perception::{BearingRing, BearingRingTuning, Fathometer, SweepSmear};
use crate::tuning::Tuned;

/// `vec4`s holding the ring's sector persistences (4 per `vec4`).
pub const RING_VEC4S: usize = MAX_RING_SECTORS / 4;

/// The bearing ring's and smear's uniform (`@group(2) @binding(5)`).
///
/// WGSL twin: `struct BearingParams` in `assets/shaders/crt_composite.wgsl`
/// (keep in sync; `tests/crt.rs` compares the layouts with naga). 592 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable, ShaderType)]
pub struct BearingParams {
    /// Ring sector `k`'s persistence is component `k % 4` of `sectors[k / 4]`;
    /// negative: lit by a sound from across a thermocline (drawn in
    /// `layer_tint` with a gap in the middle, at the absolute value).
    pub sectors: [Vec4; RING_VEC4S],
    /// Smear streaks: (compass bearing in radians, length in cells,
    /// persistence at the centre, half-width in pixels). A negative
    /// persistence: from across a thermocline (drawn in `layer_tint` and
    /// dashed, at the absolute value).
    pub smears: [Vec4; MAX_SMEAR_STREAKS],
    /// Ring sectors in a turn (0: no ring).
    pub sector_count: u32,
    /// Streaks in `smears`.
    pub smear_count: u32,
    /// Ring radius, fraction of the PPI radius.
    pub ring_radius: f32,
    /// Ring thickness, pixels.
    pub ring_width_px: f32,
    /// Share of a sector its arc covers.
    pub arc_fill: f32,
    /// The faint whole ring, persistence (0: none).
    pub track: f32,
    /// Padding.
    pub _pad0: u32,
    /// Padding.
    pub _pad1: u32,
    /// Linear RGB of sounds from across a thermocline: the fathometer's tint
    /// of the water layers next to the sub's own.
    pub layer_tint: Vec4,
}

impl Default for BearingParams {
    fn default() -> Self {
        Self::zeroed()
    }
}

impl BearingParams {
    /// The uniform for `ring` and `smear` with `tuning`, for a sub in water
    /// layer `water_layer` (`FathometerState::water_layer`).
    pub fn new(
        ring: &BearingRing,
        smear: &SweepSmear,
        tuning: &BearingRingTuning,
        water_layer: u8,
        palette: &Palette,
    ) -> Self {
        let mut p = Self {
            layer_tint: neighbour_tint(water_layer, palette),
            ..Self::default()
        };
        if ring.on {
            let n = tuning.sectors().min(MAX_RING_SECTORS);
            for (k, (i, across)) in ring.sector_intensities(n).into_iter().enumerate() {
                let sign = if across { -1.0 } else { 1.0 };
                p.sectors[k / 4][k % 4] = sign * i * tuning.arc_brightness;
            }
            p.sector_count = n as u32;
            p.ring_radius = tuning.radius;
            p.ring_width_px = tuning.width_px;
            p.arc_fill = tuning.arc_fill;
            p.track = tuning.track_brightness;
        }
        for (slot, s) in p.smears.iter_mut().zip(&smear.streaks) {
            *slot = Vec4::new(
                f32::from(s.bearing_deg).to_radians(),
                s.length_m / CELL_SIZE_M,
                if s.across { -1.0 } else { 1.0 } * s.intensity * tuning.smear_brightness,
                0.5 * tuning.smear_width_px,
            );
        }
        p.smear_count = smear.streaks.len().min(MAX_SMEAR_STREAKS) as u32;
        p
    }
}

/// The tint of the water layers next to layer `water_layer`: the fathometer
/// draws even layers warm and odd layers cold, so both neighbours share one.
pub fn neighbour_tint(water_layer: u8, palette: &Palette) -> Vec4 {
    let tint = if water_layer.is_multiple_of(2) {
        palette.layer_cold
    } else {
        palette.layer_warm
    };
    tint.linear()
}

/// This frame's [`BearingParams`] for every CRT view.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct CrtBearings(pub BearingParams);

/// `PostUpdate`, before `update_crt`: the ring and smear for this frame.
pub(super) fn paint_bearings(
    ring: Option<Res<BearingRing>>,
    smear: Option<Res<SweepSmear>>,
    fathometer: Option<Res<Fathometer>>,
    tuning: Res<Tuned<BearingRingTuning>>,
    palette: Option<Res<Tuned<Palette>>>,
    mut out: ResMut<CrtBearings>,
) {
    let layer = fathometer.map_or(0, |f| f.state().water_layer);
    let palette = crate::palette::in_force(palette.as_deref());
    let params = match (ring, smear) {
        (Some(ring), Some(smear)) => BearingParams::new(&ring, &smear, &tuning, layer, &palette),
        _ => BearingParams::default(),
    };
    if out.0 != params {
        out.0 = params;
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;
    use crate::perception::{RingArc, Streak};

    #[test]
    fn layout_is_592_bytes_and_matches_encase() {
        assert_eq!(size_of::<BearingParams>(), 592);
        assert_eq!(BearingParams::min_size().get(), 592);
        assert_eq!(offset_of!(BearingParams, layer_tint), 576);
        assert_eq!(offset_of!(BearingParams, smears), 288);
        assert_eq!(offset_of!(BearingParams, sector_count), 544);
    }

    #[test]
    fn the_uniform_carries_the_lit_sectors_and_streaks() {
        let t = BearingRingTuning::default();
        let mut ring = BearingRing::default();
        ring.on = true;
        ring.sector_deg = 30.0;
        ring.arcs = vec![RingArc {
            sector: 5,
            centre_deg: 150.0,
            width_deg: 30.0,
            intensity: 0.5,
            across: false,
        }];
        let mut smear = SweepSmear::default();
        smear.streaks = vec![Streak {
            bearing_deg: 90,
            length_m: 30.0,
            intensity: 1.0,
            across: false,
        }];
        let p = BearingParams::new(&ring, &smear, &t, 0, &Palette::default());
        assert_eq!(p.sector_count, 12);
        assert_eq!(p.sectors[1].y, 0.5 * t.arc_brightness);
        let lit = p
            .sectors
            .iter()
            .flat_map(|v| v.to_array())
            .filter(|&x| x > 0.0)
            .count();
        assert_eq!(lit, 1);
        assert_eq!(p.smear_count, 1);
        assert!((p.smears[0].x - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!(p.smears[0].y, 30.0 / CELL_SIZE_M);
        assert_eq!(p.smears[0].z, t.smear_brightness);

        // From across a thermocline: the same values, negative.
        ring.arcs[0].across = true;
        smear.streaks[0].across = true;
        let a = BearingParams::new(&ring, &smear, &t, 0, &Palette::default());
        assert_eq!(a.sectors[1].y, -p.sectors[1].y);
        // Drawn in the tint of the layer beyond the band: cold from a warm
        // layer, warm from a cold one.
        assert_eq!(a.layer_tint, Palette::default().layer_cold.linear());
        let cold = BearingParams::new(&ring, &smear, &t, 1, &Palette::default());
        assert_eq!(cold.layer_tint, Palette::default().layer_warm.linear());
        assert_eq!(a.smears[0].z, -p.smears[0].z);
        assert_eq!(a.smears[0].w, p.smears[0].w);

        // The setting off: no ring at all (not even the track), the smear stays.
        let off = BearingParams::new(&BearingRing::default(), &smear, &t, 0, &Palette::default());
        assert_eq!(off.sector_count, 0);
        assert_eq!(off.track, 0.0);
        assert_eq!(off.smear_count, 1);
    }
}

//! The strip's uniform, [`FathometerParams`], and its trace texture, built
//! from a [`FathometerState`] (shared with `assets/shaders/fathometer.wgsl`).

use bevy::math::Vec4;
use bevy::render::render_resource::ShaderType;
use bytemuck::{Pod, Zeroable};

use crate::palette::Palette;
use crate::perception::fathometer::{
    EchoSurface, FathometerState, FathometerTuning, MAX_AHEAD_SAMPLES, MAX_THERMOCLINES,
};

/// Most echo blips the strip draws (the newest win).
pub const MAX_BLIPS: usize = 16;

/// Trace texel value for "no ceiling" (far above any scale).
pub const NO_CEILING: f32 = -1.0e9;
/// Trace texel value for "no floor" (far below any scale).
pub const NO_FLOOR: f32 = 1.0e9;

/// Bit of [`FathometerParams::warnings`]: ceiling warning.
pub const WARN_CEILING: u32 = 1;
/// Bit of [`FathometerParams::warnings`]: floor warning.
pub const WARN_FLOOR: u32 = 2;

/// The strip's uniform (`@group(1) @binding(0)`).
///
/// WGSL twin: `struct FathometerParams` in `assets/shaders/fathometer.wgsl`
/// (keep in sync; `tests/fathometer_render.rs` compares the layouts with
/// naga). Every field sits at its natural WGSL uniform alignment: 1264 bytes.
/// The colours come from the [`Palette`] ([`FathometerParams::with_palette`]).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable, ShaderType)]
pub struct FathometerParams {
    /// Linear RGB of the trace colour (`Palette::screen`; the old name).
    pub green: Vec4,
    /// Linear RGB of dim trace (`Palette::screen_dim`).
    pub dim: Vec4,
    /// Linear RGB of amber (`Palette::caution`).
    pub amber: Vec4,
    /// Linear RGB of danger red (`Palette::danger`).
    pub danger: Vec4,
    /// Linear RGB of the even water layers' tint (`Palette::layer_warm`).
    pub warm: Vec4,
    /// Linear RGB of the odd water layers' tint (`Palette::layer_cold`).
    pub cold: Vec4,
    /// Linear RGB of the unlit glass (`Palette::screen_face`).
    pub face: Vec4,
    /// Thermocline depths, metres (the first `thermocline_count`).
    pub thermoclines: Vec4,
    /// Depth at the top of the strip, metres.
    pub range_top_m: f32,
    /// Depth at the bottom of the strip, metres.
    pub range_bottom_m: f32,
    /// Seconds the trace area spans, right (now) to left.
    pub history_s: f32,
    /// Seconds between trace samples.
    pub sample_period_s: f32,
    /// Age of the newest sample, seconds.
    pub newest_age_s: f32,
    /// Trace texels in use (newest first).
    pub sample_count: u32,
    /// The caret depth, metres.
    pub depth_m: f32,
    /// Vertical speed, m/s, positive down.
    pub v_z_mps: f32,
    /// The crush-depth line, metres.
    pub crush_depth_m: f32,
    /// Length of the `v_z` vector, seconds of travel.
    pub vz_vector_s: f32,
    /// Seconds a blip stays visible.
    pub blip_lifetime_s: f32,
    /// Frame counter for shimmer and noise (the fixed tick).
    pub frame: u32,
    /// Entries of `thermoclines` in use.
    pub thermocline_count: u32,
    /// Entries of `blips` in use.
    pub blip_count: u32,
    /// [`WARN_CEILING`] | [`WARN_FLOOR`].
    pub warnings: u32,
    /// Share of the strip's width the trace takes, from the left; the
    /// caret column fills the rest.
    pub trace_fraction: f32,
    /// The water layer the caret is in (thermoclines above the sub).
    pub water_layer: u32,
    /// 1: a thermocline lies above the strip's top (the top edge marker).
    pub marker_above: u32,
    /// 1: a thermocline lies below the strip's bottom.
    pub marker_below: u32,
    /// 1: Moss's current leg has a depth to mark (`leg_depth_m`).
    pub leg_on: u32,
    /// Echo blips: `(depth_m, age_s since heard, surface (0 ceiling, 1 floor),
    /// 1 if soft)`.
    pub blips: [Vec4; MAX_BLIPS],
    /// The look-ahead's samples, nearest first: `(range_m, ceiling_m,
    /// floor_m, 1 if that floor is soft)`; an open ceiling or floor is [`NO_CEILING`] / [`NO_FLOOR`].
    pub ahead: [Vec4; MAX_AHEAD_SAMPLES],
    /// Entries of `ahead` in use.
    pub ahead_count: u32,
    /// Seconds since the look-ahead's ping.
    pub ahead_age_s: f32,
    /// Seconds a look-ahead stays on the strip.
    pub ahead_lifetime_s: f32,
    /// Metres the look-ahead area spans, left (the sub) to right.
    pub ahead_scale_m: f32,
    /// Metres the sub has come along the look-ahead since its ping.
    pub ahead_advanced_m: f32,
    /// Range at which rock closes the way, metres; negative: none.
    pub ahead_blocked_m: f32,
    /// Share of the strip's width at which the look-ahead area begins (it
    /// runs to the right edge); the caret column is between the trace and it.
    pub ahead_fraction: f32,
    /// The depth of Moss's current leg, metres (with `leg_on`).
    pub leg_depth_m: f32,
}

impl Default for FathometerParams {
    /// All zero: an empty strip.
    fn default() -> Self {
        Self::zeroed()
    }
}

/// How the strip's width is shared: the trace from the left edge to
/// `trace`, the caret column from there to `ahead`, the look-ahead from
/// there to the right edge (shares of the width).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripShares {
    /// Where the trace ends.
    pub trace: f32,
    /// Where the look-ahead begins.
    pub ahead: f32,
}

impl FathometerParams {
    /// The same uniform in `palette`'s colours.
    pub fn with_palette(self, palette: &Palette) -> Self {
        Self {
            green: palette.screen.linear(),
            dim: palette.screen_dim.linear(),
            amber: palette.caution.linear(),
            danger: palette.danger.linear(),
            warm: palette.layer_warm.linear(),
            cold: palette.layer_cold.linear(),
            face: palette.screen_face.linear(),
            ..self
        }
    }

    /// The uniform for `state`, at fixed tick `frame`, in the shipped
    /// colours ([`Self::with_palette`] retints it).
    pub fn build(
        state: &FathometerState,
        tuning: &FathometerTuning,
        frame: u32,
        shares: StripShares,
        leg_depth_m: Option<f32>,
    ) -> Self {
        let mut thermoclines = [0.0f32; MAX_THERMOCLINES];
        let bands = state.thermoclines_m.len().min(MAX_THERMOCLINES);
        thermoclines[..bands].copy_from_slice(&state.thermoclines_m[..bands]);
        let mut blips = [Vec4::ZERO; MAX_BLIPS];
        let shown = state.blips.len().min(MAX_BLIPS);
        let newest = &state.blips[state.blips.len() - shown..];
        for (slot, b) in blips.iter_mut().zip(newest) {
            let surface = match b.surface {
                EchoSurface::Ceiling => 0.0,
                EchoSurface::Floor => 1.0,
            };
            *slot = Vec4::new(
                b.depth_m,
                (state.now_s - b.heard_t_s) as f32,
                surface,
                f32::from(u8::from(b.soft)),
            );
        }
        let mut ahead = [Vec4::ZERO; MAX_AHEAD_SAMPLES];
        let profile = state.ahead.as_ref();
        let ahead_count = profile.map_or(0, |a| a.samples.len().min(MAX_AHEAD_SAMPLES));
        if let Some(a) = profile {
            for (slot, s) in ahead.iter_mut().zip(&a.samples) {
                *slot = Vec4::new(
                    s.range_m,
                    s.ceiling_m.unwrap_or(NO_CEILING),
                    s.floor_m.unwrap_or(NO_FLOOR),
                    f32::from(u8::from(s.floor_soft)),
                );
            }
        }
        let mut warnings = 0;
        if state.ceiling_warning {
            warnings |= WARN_CEILING;
        }
        if state.floor_warning {
            warnings |= WARN_FLOOR;
        }
        Self {
            green: Vec4::ZERO,
            dim: Vec4::ZERO,
            amber: Vec4::ZERO,
            danger: Vec4::ZERO,
            warm: Vec4::ZERO,
            cold: Vec4::ZERO,
            face: Vec4::ZERO,
            thermoclines: Vec4::from_array(thermoclines),
            range_top_m: state.range.top_m,
            range_bottom_m: state.range.bottom_m,
            history_s: state.history_s,
            sample_period_s: state.sample_period_s,
            newest_age_s: state.latest().map_or(0.0, |l| (state.now_s - l.t_s) as f32),
            sample_count: state.trace.len() as u32,
            depth_m: state.depth_m,
            v_z_mps: state.v_z_mps,
            crush_depth_m: state.crush_depth_m,
            vz_vector_s: tuning.vz_vector_s,
            blip_lifetime_s: tuning.blip_lifetime_s,
            frame,
            thermocline_count: bands as u32,
            blip_count: shown as u32,
            warnings,
            trace_fraction: shares.trace,
            water_layer: u32::from(state.water_layer),
            marker_above: u32::from(state.layer_above_m.is_some()),
            marker_below: u32::from(state.layer_below_m.is_some()),
            leg_on: u32::from(leg_depth_m.is_some()),
            blips,
            ahead,
            ahead_count: ahead_count as u32,
            ahead_age_s: profile.map_or(0.0, |a| (state.now_s - a.ping_t_s) as f32),
            ahead_lifetime_s: tuning.ahead_lifetime_s,
            ahead_scale_m: tuning.ahead_scale_m(),
            ahead_advanced_m: profile.map_or(0.0, |a| a.advanced_m),
            ahead_blocked_m: profile.and_then(|a| a.blocked_m).unwrap_or(-1.0),
            ahead_fraction: shares.ahead,
            leg_depth_m: leg_depth_m.unwrap_or(0.0),
        }
        .with_palette(&Palette::default())
    }
}

/// Added to a trace texel's age when its floor is soft (silt, Q356): far above
/// any age on the strip. Keep in sync with the shader's `SOFT_FLOOR`.
pub const SOFT_FLOOR: f32 = 4096.0;

/// The trace texture's texels, newest sample first, `width` of them:
/// `(ceiling, floor, sub depth, age_s)`, metres; an open ceiling or floor is
/// [`NO_CEILING`] / [`NO_FLOOR`]; unused texels are open. The age of a sounding
/// over a soft floor is raised by [`SOFT_FLOOR`].
pub fn trace_texels(state: &FathometerState, width: usize) -> Vec<[f32; 4]> {
    let mut out = vec![[NO_CEILING, NO_FLOOR, 0.0, 0.0]; width];
    for (texel, s) in out.iter_mut().zip(state.trace.iter().rev()) {
        *texel = [
            s.ceiling_m.unwrap_or(NO_CEILING),
            s.floor_m.unwrap_or(NO_FLOOR),
            s.depth_m,
            (state.now_s - s.t_s) as f32 + if s.floor_soft { SOFT_FLOOR } else { 0.0 },
        ];
    }
    out
}

#[cfg(test)]
mod tests {
    use std::mem::size_of;

    use super::*;
    use crate::perception::fathometer::{
        AheadProfile, AheadSample, DepthRange, EchoBlip, TraceSample,
    };

    #[test]
    fn layout_is_1264_bytes_and_matches_encase() {
        assert_eq!(size_of::<FathometerParams>(), 1264);
        assert_eq!(
            <FathometerParams as ShaderType>::min_size().get() as usize,
            size_of::<FathometerParams>()
        );
    }

    fn state() -> FathometerState {
        FathometerState {
            now_s: 10.0,
            sample_period_s: 0.1,
            history_s: 60.0,
            trace: [(9.8, Some(3030.0), None), (9.9, Some(3031.0), Some(3090.0))]
                .into_iter()
                .map(|(t_s, ceiling_m, floor_m)| TraceSample {
                    t_s,
                    depth_m: 3050.0,
                    ceiling_m,
                    floor_m,
                    floor_soft: floor_m.is_some(),
                })
                .collect(),
            depth_m: 3050.0,
            v_z_mps: -1.0,
            range: DepthRange {
                top_m: 3000.0,
                bottom_m: 3100.0,
            },
            crush_depth_m: 3150.0,
            thermoclines_m: vec![3080.0],
            water_layer: 1,
            layer_above_m: Some(2990.0),
            layer_below_m: None,
            blips: (0..20)
                .map(|i| EchoBlip {
                    surface: if i % 2 == 0 {
                        EchoSurface::Ceiling
                    } else {
                        EchoSurface::Floor
                    },
                    depth_m: 3000.0 + i as f32,
                    soft: i % 2 == 1,
                    ping_t_s: 8.0,
                    heard_t_s: 9.0,
                })
                .collect(),
            ceiling_warning: true,
            floor_warning: false,
            clearance_up_m: Some(18.5),
            clearance_down_m: Some(38.5),
            ahead: Some(AheadProfile {
                ping_t_s: 7.0,
                bearing_deg: 40.0,
                reach_m: 90.0,
                advanced_m: 6.0,
                samples: vec![
                    AheadSample {
                        range_m: 2.0,
                        ceiling_m: Some(3031.0),
                        floor_m: None,
                        floor_soft: false,
                    },
                    AheadSample {
                        range_m: 4.0,
                        ceiling_m: None,
                        floor_m: Some(3088.0),
                        floor_soft: true,
                    },
                ],
                blocked_m: Some(6.0),
            }),
        }
    }

    const SHARES: StripShares = StripShares {
        trace: 0.5,
        ahead: 0.7,
    };

    #[test]
    fn params_carry_the_state() {
        let p = FathometerParams::build(&state(), &FathometerTuning::default(), 7, SHARES, None);
        assert_eq!((p.range_top_m, p.range_bottom_m), (3000.0, 3100.0));
        assert_eq!(p.sample_count, 2);
        assert!((p.newest_age_s - 0.1).abs() < 1e-6);
        assert_eq!((p.thermocline_count, p.thermoclines.x), (1, 3080.0));
        assert_eq!(p.blip_count as usize, MAX_BLIPS);
        // The newest 16 blips (4..20): the first is depth 3004, a ceiling.
        assert_eq!(p.blips[0], Vec4::new(3004.0, 1.0, 0.0, 0.0));
        assert_eq!((p.blips[1].z, p.blips[1].w), (1.0, 1.0), "a soft floor");
        assert_eq!(p.warnings, WARN_CEILING);
        assert_eq!(p.crush_depth_m, 3150.0);
        assert_eq!(p.frame, 7);
        assert_eq!((p.water_layer, p.marker_above, p.marker_below), (1, 1, 0));
        assert_ne!(p.warm, p.cold);
        assert_eq!((p.trace_fraction, p.ahead_fraction), (0.5, 0.7));
        assert_eq!(p.leg_on, 0);
    }

    #[test]
    fn params_carry_the_look_ahead_and_the_legs_depth() {
        let t = FathometerTuning::default();
        let p = FathometerParams::build(&state(), &t, 7, SHARES, Some(3070.0));
        assert_eq!((p.leg_on, p.leg_depth_m), (1, 3070.0));
        assert_eq!(p.ahead_count, 2);
        assert_eq!(p.ahead[0], Vec4::new(2.0, 3031.0, NO_FLOOR, 0.0));
        assert_eq!(p.ahead[1], Vec4::new(4.0, NO_CEILING, 3088.0, 1.0));
        assert_eq!((p.ahead_age_s, p.ahead_advanced_m), (3.0, 6.0));
        assert_eq!(p.ahead_blocked_m, 6.0);
        assert_eq!((p.ahead_scale_m, p.ahead_lifetime_s), (90.0, 12.0));
        // Without a look-ahead: nothing to draw.
        let bare = FathometerState {
            ahead: None,
            ..state()
        };
        let p = FathometerParams::build(&bare, &t, 7, SHARES, None);
        assert_eq!((p.ahead_count, p.ahead_blocked_m), (0, -1.0));
    }

    #[test]
    fn texels_are_newest_first_with_open_sentinels() {
        let t = trace_texels(&state(), 4);
        assert_eq!(t.len(), 4);
        assert_eq!(t[0][..3], [3031.0, 3090.0, 3050.0]);
        assert_eq!(t[1][..2], [3030.0, NO_FLOOR]);
        assert!((t[1][3] - 0.2).abs() < 1e-6);
        // A soft floor is marked in the age.
        assert!((t[0][3] - SOFT_FLOOR - 0.1).abs() < 1e-3);
        assert_eq!(t[2][..2], [NO_CEILING, NO_FLOOR]);
    }
}

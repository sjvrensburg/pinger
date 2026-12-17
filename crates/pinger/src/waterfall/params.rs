//! The waterfall's uniform, [`WaterfallParams`], and its record texture,
//! built from a [`BearingWaterfall`] (shared with
//! `assets/shaders/waterfall.wgsl`).

use bevy::math::Vec4;
use bevy::render::render_resource::ShaderType;
use bytemuck::{Pod, Zeroable};

use crate::palette;
use crate::perception::waterfall::{
    BearingWaterfall, MAX_WATERFALL_ROWS, WATERFALL_BINS, WaterfallTuning,
};

/// Pixels above the record for the own-heading mark.
pub const HEAD_PX: f32 = 10.0;
/// Pixels below the record for the bearing letters.
pub const FOOT_PX: f32 = 16.0;

/// The instrument's uniform (`@group(1) @binding(0)`).
///
/// WGSL twin: `struct WaterfallParams` in `assets/shaders/waterfall.wgsl`
/// (keep in sync; `tests/waterfall_render.rs` compares the layouts with
/// naga). Every field sits at its natural WGSL uniform alignment: 112 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable, ShaderType)]
pub struct WaterfallParams {
    /// Linear RGB of the green phosphor (`palette::PHOSPHOR`).
    pub green: Vec4,
    /// Linear RGB of dim phosphor (`palette::PHOSPHOR_DIM`).
    pub dim: Vec4,
    /// Linear RGB of amber (`palette::AMBER`).
    pub amber: Vec4,
    /// Linear RGB of danger red (`palette::DANGER`): the strongest sounds.
    pub danger: Vec4,
    /// Rows the record spans, top (now) to bottom (`history_s` ago).
    pub rows: u32,
    /// Rows of the texture that hold data (newest first; the rest is blank).
    pub filled: u32,
    /// Seconds the record spans.
    pub history_s: f32,
    /// The sub's compass heading, degrees.
    pub heading_deg: f32,
    /// A full-intensity trace, persistence units.
    pub brightness: f32,
    /// Share of its brightness the oldest row keeps.
    pub oldest_share: f32,
    /// Background hiss, persistence units.
    pub noise: f32,
    /// Grid and frame, persistence units.
    pub grid_brightness: f32,
    /// Pixels above the record ([`HEAD_PX`]).
    pub head_px: f32,
    /// Pixels below the record ([`FOOT_PX`]).
    pub foot_px: f32,
    /// Frame counter for the hiss (the fixed tick).
    pub frame: u32,
    /// Padding to a multiple of 16 bytes.
    pub _pad0: u32,
}

fn linear(c: bevy::color::Color) -> Vec4 {
    let l = c.to_linear();
    Vec4::new(l.red, l.green, l.blue, 1.0)
}

impl WaterfallParams {
    /// The uniform for this record at fixed tick `frame`.
    pub fn build(record: &BearingWaterfall, tuning: &WaterfallTuning, frame: u32) -> Self {
        Self {
            green: linear(palette::PHOSPHOR),
            dim: linear(palette::PHOSPHOR_DIM),
            amber: linear(palette::AMBER),
            danger: linear(palette::DANGER),
            rows: tuning.rows() as u32,
            filled: record.rows().len().min(MAX_WATERFALL_ROWS) as u32,
            history_s: tuning.history_s,
            heading_deg: record.heading_deg(),
            brightness: tuning.brightness,
            oldest_share: tuning.oldest_share,
            noise: tuning.noise,
            grid_brightness: tuning.grid_brightness,
            head_px: HEAD_PX,
            foot_px: FOOT_PX,
            frame,
            _pad0: 0,
        }
    }
}

/// The record as `WATERFALL_BINS × MAX_WATERFALL_ROWS` `Rgba8Unorm` texels,
/// row-major, the newest row first: red = the bin's strength.
pub fn record_texels(record: &BearingWaterfall) -> Vec<u8> {
    let mut out = vec![0u8; WATERFALL_BINS * MAX_WATERFALL_ROWS * 4];
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    for (r, row) in record.rows().take(MAX_WATERFALL_ROWS).enumerate() {
        for bin in 0..WATERFALL_BINS {
            let i = (r * WATERFALL_BINS + bin) * 4;
            out[i] = byte(row.bins[bin]);
            out[i + 3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use pinger_core::Band;

    use super::*;
    use crate::perception::hearing::{Elevation, HeardCue};

    #[test]
    fn layout_is_112_bytes_and_matches_encase() {
        assert_eq!(std::mem::size_of::<WaterfallParams>(), 112);
        assert_eq!(WaterfallParams::min_size().get(), 112);
    }

    #[test]
    fn texels_carry_the_strength_newest_row_first() {
        let t = WaterfallTuning::default();
        let mut record = BearingWaterfall::default();
        let cue = |bearing: u16, snr_db: i16| HeardCue {
            id: 1,
            signature_id: "impact",
            band: Band::Mid,
            level_db: 90,
            snr_db,
            bearing_deg: Some(bearing),
            elevation: Elevation::Level,
            muffle_db: 0,
            across_layer: false,
            onset_tick: 1,
            duration_ticks: 1,
            is_self: false,
        };
        record.step(&[cue(90, 26)], 30.0, 15, &t);
        record.step(&[cue(180, 60)], 30.0, 30, &t);
        let texels = record_texels(&record);
        let at = |row: usize, bin: usize| &texels[(row * WATERFALL_BINS + bin) * 4..][..4];
        assert_eq!(
            at(0, 36),
            [255, 0, 0, 255],
            "newest row: a strong sound, south"
        );
        let half = (t.intensity(26.0) * 255.0).round() as u8;
        assert_eq!(
            at(1, 18),
            [half, 0, 0, 255],
            "older row: a weaker one, east"
        );
        assert!(half > 100 && half < 200);
        assert_eq!(at(0, 18), [0, 0, 0, 255]);
        assert_eq!(at(2, 18), [0, 0, 0, 0], "rows not yet written are blank");
        let p = WaterfallParams::build(&record, &t, 7);
        assert_eq!((p.rows, p.filled, p.frame), (240, 2, 7));
        assert_eq!(p.heading_deg, 30.0);
    }
}

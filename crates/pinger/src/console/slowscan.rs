//! The comms screen's slow-scan picture (Q270): a still of Moss built line
//! by line over a few seconds, a new scan every [`SCAN_PERIOD_S`], with
//! dropped and torn lines that get worse while the acoustic link is weak,
//! and a frozen picture with "LOST CARRIER" while it is down.
//!
//! The picture is `assets/art/comms/moss.png` when that file exists, else
//! [`placeholder_image`]: a test card built in code, so nothing unlicensed
//! is ever needed.
//!
//! Presentation only. [`SlowScan`] is driven by the fixed tick and the link
//! state the player perceives (`Guidance`'s link, the comms dropout), so a
//! replay shows the same picture; nothing reads the wall clock.
//!
//! # Link quality
//! 1 while the link is steady; 0 while it is down. When it comes back the
//! picture is weak at first ([`RECOVER_FLOOR`]) and clears over
//! [`RECOVER_S`]: the receiver re-locking onto the carrier.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::math::Vec4;
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;
use bytemuck::{Pod, Zeroable};
use pinger_core::units::FIXED_TICK_HZ;

use crate::palette::Palette;

/// The slow-scan shader.
pub const SLOWSCAN_SHADER: &str = "shaders/slowscan.wgsl";
/// The portrait, under `assets/`.
pub const PORTRAIT_PATH: &str = "art/comms/moss.png";
/// Seconds from the start of one scan to the next.
pub const SCAN_PERIOD_S: f32 = 6.0;
/// Seconds a scan takes to build, top to bottom (then it holds).
pub const SCAN_TIME_S: f32 = 3.5;
/// Lines of the picture.
pub const SCAN_LINES: u32 = 120;
/// Seconds the picture takes to clear after the link comes back.
pub const RECOVER_S: f32 = 8.0;
/// Link quality just after the link comes back.
pub const RECOVER_FLOOR: f32 = 0.2;
/// Placeholder size, pixels.
pub const PLACEHOLDER_SIZE: UVec2 = UVec2::new(160, 120);

/// The picture's state at one tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScanFrame {
    /// How far the current scan has been drawn, `[0, 1]`.
    pub progress: f32,
    /// The current scan's number (its seed); the lines below `progress`
    /// still show scan `scan - 1`.
    pub scan: u64,
    /// Link quality while the current scan is drawn, `[0, 1]`.
    pub quality_now: f32,
    /// Link quality the previous scan was drawn with.
    pub quality_prev: f32,
    /// Seconds since the link went down (0 while it is up).
    pub lost_s: f32,
    /// The link is up.
    pub link: bool,
}

/// The slow-scan receiver: advance it once a frame with the fixed tick and
/// the link state ([`SlowScan::step`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SlowScan {
    frame: ScanFrame,
    /// The tick the link last came up (`None`: up since the start).
    up_since: Option<u64>,
    /// The tick the link went down, while it is down.
    down_since: Option<u64>,
    /// The tick the current scan started.
    scan_start: u64,
    /// The worst quality seen while drawing the current scan.
    worst_now: f32,
}

/// Link quality `ticks` after the link came back.
pub fn recovery_quality(ticks: u64) -> f32 {
    let s = ticks as f32 / FIXED_TICK_HZ as f32;
    let k = (s / RECOVER_S).clamp(0.0, 1.0);
    RECOVER_FLOOR + (1.0 - RECOVER_FLOOR) * k * k
}

impl SlowScan {
    /// A receiver whose first scan starts at `tick`.
    pub fn new(tick: u64) -> Self {
        Self {
            frame: ScanFrame {
                quality_now: 1.0,
                quality_prev: 1.0,
                link: true,
                ..ScanFrame::default()
            },
            scan_start: tick,
            worst_now: 1.0,
            ..Self::default()
        }
    }

    /// The picture as of the last [`Self::step`].
    pub fn frame(&self) -> ScanFrame {
        self.frame
    }

    /// The picture at `tick` with the link up or not. Ticks only move
    /// forward; a tick earlier than the last is taken as the last.
    pub fn step(&mut self, tick: u64, link: bool) -> ScanFrame {
        let period = (SCAN_PERIOD_S * FIXED_TICK_HZ as f32) as u64;
        let build = (SCAN_TIME_S * FIXED_TICK_HZ as f32).max(1.0);
        let tick = tick.max(self.scan_start);
        match (link, self.down_since) {
            (false, None) => self.down_since = Some(tick),
            (true, Some(_)) => {
                self.down_since = None;
                self.up_since = Some(tick);
                // A fresh scan as soon as the carrier is back.
                self.start_scan(tick);
            }
            _ => {}
        }
        let quality = if !link {
            0.0
        } else {
            self.up_since
                .map_or(1.0, |t| recovery_quality(tick.saturating_sub(t)))
        };
        if link {
            if tick.saturating_sub(self.scan_start) >= period {
                let next =
                    self.scan_start + period * (tick.saturating_sub(self.scan_start) / period);
                self.start_scan(next);
            }
            self.worst_now = self.worst_now.min(quality);
            self.frame.progress =
                (tick.saturating_sub(self.scan_start) as f32 / build).clamp(0.0, 1.0);
            self.frame.quality_now = self.worst_now;
        }
        // While the link is down the picture freezes where it was.
        self.frame.link = link;
        self.frame.lost_s = self.down_since.map_or(0.0, |d| {
            tick.saturating_sub(d) as f32 / FIXED_TICK_HZ as f32
        });
        self.frame
    }

    fn start_scan(&mut self, tick: u64) {
        self.frame.scan += 1;
        self.frame.quality_prev = self.frame.quality_now;
        self.scan_start = tick;
        self.worst_now = 1.0;
        self.frame.progress = 0.0;
    }
}

/// The slow-scan uniform (`@group(1) @binding(0)`).
///
/// WGSL twin: `struct SlowScanParams` in `assets/shaders/slowscan.wgsl`
/// (keep in sync; `tests/console.rs` compares the layouts with naga): 80
/// bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, Pod, Zeroable, ShaderType)]
pub struct SlowScanParams {
    /// Linear RGB of the picture's bright end (a pale tint of `Palette::screen`).
    pub tint: Vec4,
    /// Linear RGB of the glass (`Palette::screen_face`).
    pub face: Vec4,
    /// Linear RGB of the scan line and the carrier warning (`Palette::caution`).
    pub caution: Vec4,
    /// See [`ScanFrame::progress`].
    pub progress: f32,
    /// See [`ScanFrame::quality_now`].
    pub quality_now: f32,
    /// See [`ScanFrame::quality_prev`].
    pub quality_prev: f32,
    /// See [`ScanFrame::lost_s`].
    pub lost_s: f32,
    /// The current scan's seed.
    pub seed_now: u32,
    /// The previous scan's seed.
    pub seed_prev: u32,
    /// The fixed tick (the receiver's live hiss).
    pub frame: u32,
    /// Lines of the picture.
    pub lines: u32,
}

impl SlowScanParams {
    /// The uniform for `f` at fixed tick `frame`, in `palette`'s colours.
    pub fn build(f: &ScanFrame, frame: u32, palette: &Palette) -> Self {
        let tint = palette.screen.color().mix(&Color::WHITE, 0.55);
        let l = tint.to_linear();
        Self {
            tint: Vec4::new(l.red, l.green, l.blue, 1.0),
            face: palette.screen_face.linear(),
            caution: palette.caution.linear(),
            progress: f.progress,
            quality_now: f.quality_now,
            quality_prev: f.quality_prev,
            lost_s: f.lost_s,
            seed_now: (f.scan as u32).wrapping_mul(0x9e37_79b9),
            seed_prev: (f.scan.wrapping_sub(1) as u32).wrapping_mul(0x9e37_79b9),
            frame,
            lines: SCAN_LINES,
        }
    }
}

/// The comms picture's material.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct SlowScanMaterial {
    /// `@group(1) @binding(0)`.
    #[uniform(0)]
    pub params: SlowScanParams,
    /// `@group(1) @binding(1)`: the still (read with `textureLoad`).
    #[texture(1, sample_type = "float", filterable = false)]
    pub picture: Handle<Image>,
}

impl UiMaterial for SlowScanMaterial {
    fn fragment_shader() -> ShaderRef {
        SLOWSCAN_SHADER.into()
    }
}

/// The placeholder still: a test card built in code (grey steps, a circle
/// and cross, a fine grid, corner blocks and a ramp), shown until the
/// portrait exists.
pub fn placeholder_pixels(size: UVec2) -> Vec<u8> {
    let (w, h) = (size.x.max(8) as f32, size.y.max(8) as f32);
    let mut out = Vec::with_capacity((size.x * size.y * 4) as usize);
    for y in 0..size.y {
        for x in 0..size.x {
            let (u, v) = ((x as f32 + 0.5) / w, (y as f32 + 0.5) / h);
            // Base: a mid grey with a fine grid.
            let gx = (x % 16 == 0) || (y % 16 == 0);
            let mut l: f32 = if gx { 0.62 } else { 0.32 };
            // Grey steps across the top band.
            if v < 0.18 {
                l = (u * 8.0).floor() / 7.0;
            }
            // A ramp across the bottom band.
            if v > 0.84 {
                l = u;
            }
            // Corner blocks.
            let corner = (u < 0.12 || u > 0.88) && (0.22..0.36).contains(&v);
            if corner {
                l = if ((x / 4) + (y / 4)) % 2 == 0 {
                    0.95
                } else {
                    0.05
                };
            }
            // The circle and the cross at the centre.
            let dx = (u - 0.5) * w / h;
            let dy = v - 0.51;
            let r = (dx * dx + dy * dy).sqrt();
            if (r - 0.28).abs() < 0.012 {
                l = 0.95;
            }
            if r < 0.28 && (dx.abs() < 0.006 || dy.abs() < 0.008) {
                l = 0.95;
            }
            // A dark disc in the middle (where a face would be).
            if r < 0.09 {
                l = 0.08;
            }
            let b = (l.clamp(0.0, 1.0) * 255.0).round() as u8;
            out.extend_from_slice(&[b, b, b, 255]);
        }
    }
    out
}

/// [`placeholder_pixels`] as an image the slow-scan material can bind.
pub fn placeholder_image() -> Image {
    let mut image = Image::new(
        Extent3d {
            width: PLACEHOLDER_SIZE.x,
            height: PLACEHOLDER_SIZE.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        placeholder_pixels(PLACEHOLDER_SIZE),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// Whether the portrait file is there.
pub fn portrait_exists() -> bool {
    bevy::asset::io::file::FileAssetReader::get_base_path()
        .join("assets")
        .join(PORTRAIT_PATH)
        .is_file()
}

#[cfg(test)]
mod tests {
    use std::mem::size_of;

    use super::*;

    const HZ: u64 = FIXED_TICK_HZ as u64;

    #[test]
    fn layout_is_80_bytes_and_matches_encase() {
        assert_eq!(size_of::<SlowScanParams>(), 80);
        assert_eq!(SlowScanParams::min_size().get(), 80);
    }

    #[test]
    fn a_scan_builds_line_by_line_and_a_new_one_starts_every_period() {
        let mut s = SlowScan::new(0);
        let f = s.step(0, true);
        assert_eq!((f.progress, f.scan, f.link), (0.0, 0, true));
        let half = (SCAN_TIME_S * 0.5 * FIXED_TICK_HZ as f32) as u64;
        assert!((s.step(half, true).progress - 0.5).abs() < 0.02);
        let held = s.step((SCAN_TIME_S as u64 + 1) * HZ, true);
        assert_eq!(held.progress, 1.0, "built, then held");
        let next = s.step((SCAN_PERIOD_S as u64) * HZ + 1, true);
        assert_eq!(next.scan, 1);
        assert!(next.progress < 0.05);
        assert_eq!(next.quality_now, 1.0);
    }

    #[test]
    fn the_picture_freezes_while_the_link_is_down_and_recovers_weak() {
        let mut s = SlowScan::new(0);
        let before = s.step(HZ, true);
        let down = s.step(2 * HZ, false);
        assert!(!down.link);
        assert_eq!(down.progress, before.progress, "frozen where it was");
        let later = s.step(30 * HZ, false);
        assert_eq!((later.scan, later.progress), (before.scan, before.progress));
        assert!((later.lost_s - 28.0).abs() < 0.1);
        // Back: a fresh scan, weak at first, clear after RECOVER_S.
        let back = s.step(31 * HZ, true);
        assert!(back.link && back.scan == before.scan + 1 && back.lost_s == 0.0);
        assert!(back.quality_now <= RECOVER_FLOOR + 0.01);
        let clear = s.step(31 * HZ + (RECOVER_S as u64 + 7) * HZ, true);
        assert!(clear.quality_now > 0.99, "{clear:?}");
        assert!(
            clear.quality_prev < 1.0,
            "the scan drawn while weak keeps its damage"
        );
    }

    #[test]
    fn recovery_ramps_from_the_floor_to_clear() {
        assert_eq!(recovery_quality(0), RECOVER_FLOOR);
        assert!(recovery_quality(HZ) < recovery_quality(4 * HZ));
        assert_eq!(recovery_quality(60 * HZ), 1.0);
    }

    #[test]
    fn the_placeholder_is_a_grey_test_card() {
        let px = placeholder_pixels(PLACEHOLDER_SIZE);
        assert_eq!(
            px.len(),
            (PLACEHOLDER_SIZE.x * PLACEHOLDER_SIZE.y * 4) as usize
        );
        assert!(
            px.chunks(4)
                .all(|c| c[0] == c[1] && c[1] == c[2] && c[3] == 255)
        );
        let distinct: std::collections::BTreeSet<u8> = px.chunks(4).map(|c| c[0]).collect();
        assert!(distinct.len() > 8, "steps and a ramp, not a flat field");
    }
}

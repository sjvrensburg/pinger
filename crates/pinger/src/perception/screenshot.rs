//! The whole CRT screen as perception data (P1-14): screenshots of the
//! `headless-gpu` render target for vision agents.
//!
//! # What it is
//! In `headless-gpu` every camera that would draw into the (absent) primary
//! window draws into [`OffscreenTarget`] instead (`runtime::retarget_camera`).
//! That includes the default CRT view (`crt::spawn_crt_view` with
//! `RenderTarget::default()`, the same call the windowed game makes), so the
//! target holds the full composite with every effect: scanlines, curvature,
//! vignette, glow, noise, flicker, graticule, and the dark fathometer strip.
//! A screenshot is that image, read back to the CPU: exactly the pixels a
//! window of the same physical size shows ([`crate::crt::CrtLayout`] is
//! computed from the target size alone, and the noise and flicker are hashed
//! from the fixed tick, the run seed and the pixel position, never the wall
//! clock). It is fair data: it is the screen.
//!
//! # Resolution
//! The target size, default [`DEFAULT_SCREEN_SIZE`] (960 × 540), set with the
//! `--screen-size WxH` launch option ([`LaunchOptions::screen_size`]). It is a
//! launch option, not a tunable, because the render target is created at
//! startup and the composite is laid out for its pixel size (scanline period,
//! noise per pixel), so the image must be rendered at the size it is
//! delivered at, not resampled; and because tunables are recorded in replays
//! and checksums, which a presentation-only size must not change.
//!
//! # When it is taken
//! [`ScreenshotCapture`] mirrors [`ScopeCapture`](super::ScopeCapture): `Off`
//! (the default), `Once` (the frame of the next fixed tick) or `EveryTick`.
//! In `Last` of an update with a request, `request_screenshot` spawns a
//! one-shot [`Readback`](bevy::render::gpu_readback::Readback) of the target tagged with the current [`SimTick`];
//! Bevy copies the finished frame (after every camera has drawn) to a buffer
//! at the end of that update's render, and `receive_screenshot` strips the
//! row padding and stores it in [`LatestScreenshot`].
//!
//! # Latency
//! The frame of tick `T` is rendered while update `T + 1` runs (pipelined
//! rendering), its buffer is mapped after that, and Bevy hands the bytes to
//! the main world at the extraction at the end of update `T + 2`. So after
//! `step` returns at tick `N`, [`LatestScreenshot`] holds the frame of tick
//! `N − SCREENSHOT_LAG_TICKS` ([`SCREENSHOT_LAG_TICKS`] = 2), and a
//! `FixedUpdate` system first sees it in tick `T + 3`, the wave texture's
//! [`GPU_READBACK_LAG_TICKS`](crate::wave::GPU_READBACK_LAG_TICKS). Measured
//! in `tests/screenshot.rs` (`gpu_screenshot_lag_is_the_documented_constant`).
//! [`ScreenshotObservation::tick`] (on the wire `ScreenshotFrame::tick`)
//! always says which tick the image shows.
//!
//! # On the wire
//! [`ScreenshotObservation::to_frame`] gives a
//! [`ScreenshotFrame`]: an 8-bit RGB
//! PNG (alpha dropped; the screen is opaque), base64 in JSON, on its own
//! `Observation.screenshot` field (not `ScopeFrame.png`, which is the clean
//! scope raster of the CPU backend, P1-13).

use bevy::prelude::*;
use bevy::render::gpu_readback::{ReadbackComplete, ReadbackOnce};
use bevy::render::renderer::RenderDevice;
use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use pinger_agent_protocol::ScreenshotFrame;

use crate::runtime::OffscreenTarget;
use crate::sim::SimTick;

#[cfg(doc)]
use crate::cli::LaunchOptions;
#[cfg(doc)]
use crate::runtime::DEFAULT_SCREEN_SIZE;

/// Ticks between the tick a screenshot shows and the tick at which it is in
/// [`LatestScreenshot`] after `step` returns (see the [module docs](self#latency)).
pub const SCREENSHOT_LAG_TICKS: u64 = 2;

/// Bytes per pixel of the `Rgba8UnormSrgb` target.
const RGBA: u32 = 4;

/// When `request_screenshot` reads the screen back.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScreenshotCapture {
    /// Never (the default: a readback and a PNG cost time).
    #[default]
    Off,
    /// The frame of the next fixed tick, then back to [`ScreenshotCapture::Off`].
    Once,
    /// The frame of every fixed tick.
    EveryTick,
}

/// One screen image read back from the GPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotObservation {
    /// The fixed tick whose frame this is.
    pub tick: u64,
    /// Size in pixels.
    pub size: UVec2,
    /// `size.x * size.y` sRGB RGBA pixels, row-major from the top-left, no padding.
    pub rgba: Vec<u8>,
}

impl ScreenshotObservation {
    /// The `[r, g, b, a]` pixel at column `x`, row `y` (row 0 at the top).
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.size.x || y >= self.size.y {
            return None;
        }
        let i = ((y * self.size.x + x) * RGBA) as usize;
        self.rgba
            .get(i..i + RGBA as usize)
            .and_then(|p| p.try_into().ok())
    }

    /// The image as an 8-bit RGB PNG (alpha dropped).
    pub fn to_png(&self) -> Result<Vec<u8>, image::ImageError> {
        encode_png_rgb(&self.rgba, self.size.x, self.size.y)
    }

    /// The wire form for a fair [`Observation`](pinger_agent_protocol::Observation).
    pub fn to_frame(&self) -> Result<ScreenshotFrame, image::ImageError> {
        Ok(ScreenshotFrame {
            tick: self.tick,
            width: self.size.x,
            height: self.size.y,
            png: self.to_png()?,
        })
    }
}

/// The newest screenshot received (`None` before the first, and always in
/// `headless-cpu`, which renders nothing).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq, Deref)]
pub struct LatestScreenshot(pub Option<ScreenshotObservation>);

/// Tags a pending screenshot readback with the frame it reads.
#[derive(Component, Debug, Clone, Copy)]
pub struct ScreenshotRequest {
    /// [`SimTick`] of the frame.
    pub tick: u64,
    /// Size of the target when requested.
    pub size: UVec2,
}

/// Bytes per row of a texture readback of `width` pixels: rows are padded to
/// wgpu's `COPY_BYTES_PER_ROW_ALIGNMENT` (256 bytes), as `Readback` copies them.
pub fn padded_bytes_per_row(width: u32, bytes_per_pixel: u32) -> usize {
    RenderDevice::align_copy_bytes_per_row((width * bytes_per_pixel) as usize)
}

/// Strip the row padding of a texture readback: `data` holds `height` rows of
/// [`padded_bytes_per_row`] bytes; the result holds `height` rows of
/// `width * bytes_per_pixel`. `None` if `data` has another length.
pub fn unpad_rows(data: &[u8], width: u32, height: u32, bytes_per_pixel: u32) -> Option<Vec<u8>> {
    let padded = padded_bytes_per_row(width, bytes_per_pixel);
    let row = (width * bytes_per_pixel) as usize;
    if data.len() != padded * height as usize {
        return None;
    }
    if padded == row {
        return Some(data.to_vec());
    }
    let mut out = Vec::with_capacity(row * height as usize);
    for chunk in data.chunks_exact(padded) {
        out.extend_from_slice(&chunk[..row]);
    }
    Some(out)
}

/// Encode `width × height` RGBA8 pixels (row-major, no padding) as an 8-bit
/// RGB PNG, dropping alpha. Deterministic: the same pixels give the same bytes.
/// A pixel count that does not match the size is an error.
pub fn encode_png_rgb(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, image::ImageError> {
    if rgba.len() as u64 != u64::from(width) * u64::from(height) * u64::from(RGBA) {
        return Err(image::ImageError::Parameter(
            image::error::ParameterError::from_kind(
                image::error::ParameterErrorKind::DimensionMismatch,
            ),
        ));
    }
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Default, FilterType::Adaptive)
        .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)?;
    Ok(png)
}

/// Run condition: a screenshot is wanted and there is a target to take it of.
pub(super) fn screenshot_requested(
    capture: Res<ScreenshotCapture>,
    target: Option<Res<OffscreenTarget>>,
) -> bool {
    *capture != ScreenshotCapture::Off && target.is_some()
}

/// `Last`: read back the frame this update renders, tagged with its tick.
pub(super) fn request_screenshot(
    mut commands: Commands,
    mut capture: ResMut<ScreenshotCapture>,
    target: Res<OffscreenTarget>,
    tick: Res<SimTick>,
) {
    if *capture == ScreenshotCapture::Once {
        *capture = ScreenshotCapture::Off;
    }
    commands.spawn((
        ReadbackOnce::texture(target.image.clone()),
        ScreenshotRequest {
            tick: tick.0,
            size: target.size,
        },
    ));
}

/// Observer: a screenshot readback arrived; keep it if it is the newest.
/// Other readbacks (no [`ScreenshotRequest`]) are left alone.
pub(super) fn receive_screenshot(
    done: On<ReadbackComplete>,
    requests: Query<&ScreenshotRequest>,
    mut latest: ResMut<LatestScreenshot>,
    mut commands: Commands,
) {
    let Ok(&ScreenshotRequest { tick, size }) = requests.get(done.entity) else {
        return;
    };
    commands.entity(done.entity).despawn();
    let Some(rgba) = unpad_rows(&done.data, size.x, size.y, RGBA) else {
        warn!(
            "screenshot of tick {tick}: {} bytes do not fit {}x{} RGBA8",
            done.data.len(),
            size.x,
            size.y
        );
        return;
    };
    if latest.0.as_ref().is_some_and(|l| l.tick > tick) {
        return;
    }
    latest.0 = Some(ScreenshotObservation { tick, size, rgba });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_pad_to_256_bytes() {
        assert_eq!(padded_bytes_per_row(960, 4), 3840);
        assert_eq!(padded_bytes_per_row(1600, 4), 6400);
        assert_eq!(padded_bytes_per_row(1, 4), 256);
        assert_eq!(padded_bytes_per_row(65, 4), 512);
        assert_eq!(padded_bytes_per_row(1366, 4), 5632);
    }

    #[test]
    fn unpad_removes_exactly_the_padding() {
        // 3 × 2 RGBA: 12 bytes per row, padded to 256.
        let (w, h) = (3u32, 2u32);
        let mut data = vec![0xEEu8; 256 * 2];
        for y in 0..h as usize {
            for b in 0..12 {
                data[y * 256 + b] = (y * 12 + b) as u8;
            }
        }
        let out = unpad_rows(&data, w, h, 4).expect("fits");
        assert_eq!(out, (0..24u8).collect::<Vec<_>>());
        // Already aligned rows pass through unchanged.
        let aligned: Vec<u8> = (0..64 * 4 * 3).map(|i| (i % 251) as u8).collect();
        assert_eq!(unpad_rows(&aligned, 64, 3, 4).as_ref(), Some(&aligned));
        // Wrong lengths are rejected, not misread.
        assert_eq!(unpad_rows(&data[..300], w, h, 4), None);
        assert_eq!(unpad_rows(&data, w, 3, 4), None);
    }

    fn sample(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| [(i * 7) as u8, (i * 13) as u8, (i * 29) as u8, 255 - i as u8])
            .collect()
    }

    #[test]
    fn png_round_trips_rgb_and_drops_alpha() {
        let (w, h) = (17u32, 5u32);
        let rgba = sample(w, h);
        let png = encode_png_rgb(&rgba, w, h).expect("encode");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let back =
            image::load_from_memory_with_format(&png, image::ImageFormat::Png).expect("decode");
        assert_eq!(back.color(), image::ColorType::Rgb8);
        assert_eq!((back.width(), back.height()), (w, h));
        let want: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        assert_eq!(back.into_rgb8().into_raw(), want);
        // Deterministic.
        assert_eq!(encode_png_rgb(&rgba, w, h).expect("again"), png);
        // A size that does not match the pixels is an error.
        assert!(encode_png_rgb(&rgba, w + 1, h).is_err());
    }

    #[test]
    fn observation_pixels_and_wire_frame() {
        let (w, h) = (4u32, 3u32);
        let obs = ScreenshotObservation {
            tick: 9,
            size: UVec2::new(w, h),
            rgba: sample(w, h),
        };
        let i = 2 * w + 1;
        assert_eq!(
            obs.pixel(1, 2),
            Some([(i * 7) as u8, (i * 13) as u8, (i * 29) as u8, 255 - i as u8])
        );
        assert_eq!(obs.pixel(4, 0), None);
        assert_eq!(obs.pixel(0, 3), None);
        let frame = obs.to_frame().expect("frame");
        assert_eq!((frame.tick, frame.width, frame.height), (9, w, h));
        assert_eq!(frame.png, obs.to_png().expect("png"));
    }
}

//! The whole CRT screen as a fair observation image (P1-14, ADR 0008 R4).
//!
//! A [`ScreenshotFrame`] is exactly what a human sees on the monitor: the
//! full CRT composite (scope tube with scanlines, curvature, glow, noise,
//! flicker and graticule, plus the dark fathometer strip on the right),
//! rendered by the real shaders on the GPU (`headless-gpu`). It is fair data
//! (it is the screen), so it lives on [`Observation`](crate::Observation),
//! never on the oracle.
//!
//! It is a separate field from [`ScopeFrame`](crate::ScopeFrame) on purpose:
//! a scope frame is the PPI disc as quantised persistence (and its optional
//! `png` is a clean software raster of that disc, without CRT effects), while
//! a screenshot is the whole screen with every effect, in screen pixels.
//!
//! # Layout
//! `png` is an 8-bit RGB PNG (sRGB), `width × height` pixels, row 0 at the
//! top, the same pixels a window of that size shows (default 960 × 540, the
//! `--screen-size` launch option). Where the scope sits on it is described by
//! `pinger::crt::CrtLayout` (the scope tube fills the left 88 % of the width,
//! the round PPI is centred in it, north up in phase 1).
//!
//! # Timing
//! GPU readback is asynchronous: an observation at tick `N` carries the frame
//! rendered at tick `tick` (a fixed number of ticks earlier, documented in
//! `pinger::perception::screenshot`). `tick` always says which simulation
//! tick the image shows.
//!
//! # Encoding
//! `png` is base64 ([`crate::bytes`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One full-screen CRT image. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ScreenshotFrame {
    /// Fixed tick whose frame this is (at most the observation's tick).
    pub tick: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// 8-bit RGB PNG of the screen, base64.
    #[serde(with = "crate::bytes::base64")]
    #[schemars(with = "String")]
    pub png: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{decode_line, encode_line};

    #[test]
    fn frame_round_trips_as_base64() {
        let frame = ScreenshotFrame {
            tick: 42,
            width: 960,
            height: 540,
            png: vec![0x89, b'P', b'N', b'G'],
        };
        let line = encode_line(&frame).expect("encode");
        assert!(line.contains(r#""png":"iVBORw==""#), "{line}");
        assert!(line.contains(r#""tick":42"#), "{line}");
        let back: ScreenshotFrame = decode_line(&line).expect("decode");
        assert_eq!(back, frame);
        // Missing fields take defaults.
        let empty: ScreenshotFrame = decode_line("{}").expect("defaults");
        assert_eq!(empty, ScreenshotFrame::default());
    }
}

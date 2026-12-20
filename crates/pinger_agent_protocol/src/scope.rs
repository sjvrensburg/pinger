//! The sonar scope as fair observation data (P1-13, ADR 0008 R3).
//!
//! A [`ScopeFrame`] is the phosphor persistence a player sees on the scope:
//! the round PPI display (the same disc as the human scope, centred on the
//! sub), downsampled by max-pooling to `size × size` pixels, in sub-relative
//! orientation, quantised to bytes. It is fair data (what is on the screen),
//! so it lives on [`Observation`](crate::Observation), never on the oracle.
//!
//! # Layout
//! `green` and `amber` are `size * size` bytes each, row-major, **row 0 at the
//! top** of the scope and column 0 at the left. Up is north
//! ([`ScopeOrientation::NorthUp`]) or the sub's heading
//! ([`ScopeOrientation::HeadingUp`]); `up_deg` says which compass bearing
//! points up. The image centre is the sub (to the nearest cell corner, ½ m);
//! one pixel spans `metres_per_px` metres, so the disc is
//! `size · metres_per_px` metres across. Pixels outside the disc are 0.
//!
//! `contact` (Q303) is the part of the green that the scope shows in its
//! contact colour: the outline a ping drew round a creature's body (the
//! Listener, a Latcher, the fish of a shoal). Same layout; left out (empty)
//! while no such outline glows. `green` holds those pixels too, so a reader
//! that only wants "something reflects here" needs no change; a pixel is a
//! creature's where `contact` is at least `green`.
//!
//! # Quantisation
//! A byte `q` stands for the persistence `v ≈ saturation · (q / 255)^gamma`
//! (`gamma` 1 is linear). Exactly: `q` is the number of thresholds
//! `saturation · ((k − ½) / 255)^gamma`, `k = 1..=255`, that `v` reaches, so
//! values at or above `saturation` are 255 and values at or below 0 are 0.
//!
//! # Encoding
//! The byte planes are base64 strings ([`crate::bytes`]): a fixed size of
//! `4 · ceil(size² / 3)` characters per plane (21 848 for 128²), decodable in
//! one call in any language (`numpy.frombuffer(base64.b64decode(s), np.uint8)`).
//! `png`, when present, is a base64 PNG of the same frame in the CRT palette
//! without CRT effects (the CPU backend's software raster).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Which way is up on the scope (sub-relative orientation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScopeOrientation {
    /// North at the top, east at the right.
    #[default]
    NorthUp,
    /// The focus heading at the top; the image turns with the sub about the
    /// window centre.
    HeadingUp,
}

/// One scope image: quantised green (primary) and amber (ghost) phosphor
/// persistence. See the [module docs](self) for layout and quantisation.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ScopeFrame {
    /// Side in pixels; each plane is `size * size` bytes.
    pub size: u32,
    /// Orientation the frame was made in.
    pub orientation: ScopeOrientation,
    /// Compass bearing of the image's up direction, degrees clockwise from
    /// north in `[0, 360)` (0 when north-up).
    pub up_deg: f32,
    /// Metres of world per pixel side.
    pub metres_per_px: f32,
    /// Persistence that maps to byte 255.
    pub saturation: f32,
    /// Exponent of the quantisation curve (1 = linear).
    pub gamma: f32,
    /// Green persistence, row-major from the top-left, base64.
    #[serde(with = "crate::bytes::base64")]
    #[schemars(with = "String")]
    pub green: Vec<u8>,
    /// Amber (ghost) persistence, same layout, base64.
    #[serde(with = "crate::bytes::base64")]
    #[schemars(with = "String")]
    pub amber: Vec<u8>,
    /// The green persistence of creatures' outlines (the contact colour on
    /// the scope, Q303), same layout, base64. Empty while none glows.
    #[serde(with = "crate::bytes::base64", skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "String")]
    pub contact: Vec<u8>,
    /// Optional PNG of the frame (CRT palette, no CRT effects), base64.
    #[serde(
        with = "crate::bytes::base64_opt",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub png: Option<Vec<u8>>,
}

impl ScopeFrame {
    /// Whether the planes hold `size * size` bytes each (`contact` may be
    /// empty).
    pub fn is_consistent(&self) -> bool {
        let len = (self.size as usize).pow(2);
        self.green.len() == len
            && self.amber.len() == len
            && (self.contact.is_empty() || self.contact.len() == len)
    }

    /// Green byte at column `x`, row `y` (row 0 at the top).
    pub fn green_at(&self, x: u32, y: u32) -> Option<u8> {
        self.index(x, y).and_then(|i| self.green.get(i).copied())
    }

    /// Amber byte at column `x`, row `y` (row 0 at the top).
    pub fn amber_at(&self, x: u32, y: u32) -> Option<u8> {
        self.index(x, y).and_then(|i| self.amber.get(i).copied())
    }

    /// Creature-outline byte at column `x`, row `y` (0 while the plane is
    /// empty).
    pub fn contact_at(&self, x: u32, y: u32) -> Option<u8> {
        self.index(x, y)
            .map(|i| self.contact.get(i).copied().unwrap_or(0))
    }

    fn index(&self, x: u32, y: u32) -> Option<usize> {
        (x < self.size && y < self.size).then(|| (y * self.size + x) as usize)
    }

    /// The persistence byte `q` stands for (`saturation · (q / 255)^gamma`).
    pub fn dequantise(&self, q: u8) -> f32 {
        self.saturation * (f32::from(q) / 255.0).powf(self.gamma)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{decode_line, encode_line};

    #[test]
    fn frame_round_trips_as_base64() {
        let frame = ScopeFrame {
            size: 2,
            orientation: ScopeOrientation::HeadingUp,
            up_deg: 90.0,
            metres_per_px: 4.0,
            saturation: 1.0,
            gamma: 1.0,
            green: vec![0, 255, 7, 128],
            amber: vec![1, 2, 3, 4],
            contact: Vec::new(),
            png: None,
        };
        let line = encode_line(&frame).expect("encode");
        assert!(line.contains(r#""green":"AP8HgA==""#), "{line}");
        // No creature's outline on the scope: the plane is left out.
        assert!(!line.contains("contact"), "{line}");
        assert_eq!(frame.contact_at(1, 0), Some(0));
        let outlined = ScopeFrame {
            contact: vec![0, 255, 0, 0],
            ..frame.clone()
        };
        let line = encode_line(&outlined).expect("encode");
        assert!(line.contains(r#""contact":"AP8AAA==""#), "{line}");
        let back: ScopeFrame = decode_line(&line).expect("decode");
        assert_eq!(back, outlined);
        assert!(back.is_consistent());
        assert_eq!(back.contact_at(1, 0), Some(255));
        let line = encode_line(&frame).expect("encode");
        assert!(line.contains(r#""orientation":"heading_up""#), "{line}");
        assert!(!line.contains("png"), "{line}");
        let back: ScopeFrame = decode_line(&line).expect("decode");
        assert_eq!(back, frame);
        assert!(back.is_consistent());
        assert_eq!(back.green_at(1, 0), Some(255));
        assert_eq!(back.amber_at(0, 1), Some(3));
        assert_eq!(back.green_at(2, 0), None);

        let with_png = ScopeFrame {
            png: Some(vec![0x89, b'P', b'N', b'G']),
            ..frame
        };
        let back: ScopeFrame = decode_line(&encode_line(&with_png).expect("encode")).expect("dec");
        assert_eq!(back, with_png);
    }

    #[test]
    fn bad_base64_is_a_decode_error() {
        let err = decode_line::<ScopeFrame>(r#"{"size":1,"green":"!!","amber":""}"#);
        assert!(err.is_err());
        let ok: ScopeFrame = decode_line(r#"{"size":1,"green":"AA","amber":"AA=="}"#).expect("ok");
        assert!(ok.is_consistent());
        assert_eq!(ok.orientation, ScopeOrientation::NorthUp);
    }

    #[test]
    fn dequantise_inverts_the_curve() {
        let f = ScopeFrame {
            saturation: 2.0,
            gamma: 2.0,
            ..Default::default()
        };
        assert_eq!(f.dequantise(0), 0.0);
        assert_eq!(f.dequantise(255), 2.0);
        assert!((f.dequantise(51) - 2.0 * 0.04).abs() < 1e-6);
    }
}

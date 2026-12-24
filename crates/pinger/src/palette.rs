//! The colour vocabulary of the cockpit console (Q270), in one place:
//! [`Palette`], loaded from `assets/tuning/palette.ron` and hot-reloaded
//! under `cargo dev`, so the tint can be tuned live.
//!
//! The scheme (the user's mockup, 2026-12-18): the screens are cyan-teal
//! traces on deep navy glass; contacts and highlights are yellow-amber,
//! cautions amber, danger red, "OK" lamps green; the console is dark
//! painted metal with pale engraved labels. Ghost contours stay amber (GDD 14),
//! red only for real danger.
//!
//! Every renderer reads `Res<Tuned<Palette>>` (shaders get the colours
//! through their uniforms). Presentation only: the palette is **not hashed**
//! ([`Tunable::HASHED`](crate::tuning::Tunable::HASHED)), so tinting the
//! screens never changes a checksum and old replays keep theirs.

use bevy::color::{Color, LinearRgba, Srgba};
use bevy::math::Vec4;
use serde::{Deserialize, Serialize};

/// An sRGB colour written as `"#rrggbb"` in RON.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hex(pub Srgba);

impl Hex {
    /// From 8-bit sRGB channels.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(Srgba::rgb(
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
        ))
    }

    /// As a Bevy colour.
    pub fn color(self) -> Color {
        Color::Srgba(self.0)
    }

    /// Linear RGB with `w` = 1, as the shaders' uniforms take it.
    pub fn linear(self) -> Vec4 {
        let l = LinearRgba::from(self.0);
        Vec4::new(l.red, l.green, l.blue, 1.0)
    }

    /// Relative luminance (WCAG), `[0, 1]`.
    pub fn luminance(self) -> f32 {
        let l = LinearRgba::from(self.0);
        0.2126 * l.red + 0.7152 * l.green + 0.0722 * l.blue
    }
}

impl TryFrom<String> for Hex {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        Srgba::hex(s.trim())
            .map(|c| Self(Srgba { alpha: 1.0, ..c }))
            .map_err(|e| format!("{s:?} is not a colour (#rrggbb): {e}"))
    }
}

impl From<Hex> for String {
    fn from(h: Hex) -> String {
        h.0.to_hex()[..7].to_string()
    }
}

/// The console's colours. See the [module docs](self) and
/// `assets/tuning/palette.ron`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Palette {
    /// Traces, graticule and lit text on every screen (cyan-teal).
    pub screen: Hex,
    /// Secondary text and faded returns on the screens.
    pub screen_dim: Hex,
    /// The glass of every screen (deep navy).
    pub screen_face: Hex,
    /// Contacts and highlights (yellow-amber).
    pub contact: Hex,
    /// Cautions and ghost contours (amber).
    pub caution: Hex,
    /// Real danger only: crush depth, hull breach, critical alarms.
    pub danger: Hex,
    /// "OK" lamps.
    pub ok: Hex,
    /// A lamp that is off.
    pub lamp_off: Hex,
    /// The console's panels (matte grey-green paint).
    pub console: Hex,
    /// Lit edges of the panels' bevels and screw heads.
    pub console_edge: Hex,
    /// Gaps between panels and the bevels' shadows.
    pub console_shadow: Hex,
    /// Engraved label text.
    pub label: Hex,
    /// Engraved label plates.
    pub plate: Hex,
    /// The fathometer's tint for even water layers (above the first
    /// thermocline, below the second, ...).
    pub layer_warm: Hex,
    /// The fathometer's tint for odd water layers. The strip also hatches
    /// these, and the two differ in brightness too, not by hue alone.
    pub layer_cold: Hex,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            screen: Hex::rgb(0x5c, 0xe4, 0xe8),
            screen_dim: Hex::rgb(0x40, 0x9c, 0xa8),
            screen_face: Hex::rgb(0x07, 0x16, 0x20),
            contact: Hex::rgb(0xec, 0xd3, 0x5c),
            caution: Hex::rgb(0xff, 0xa2, 0x1f),
            danger: Hex::rgb(0xff, 0x48, 0x3a),
            ok: Hex::rgb(0x6c, 0xf0, 0x8a),
            lamp_off: Hex::rgb(0x1d, 0x26, 0x28),
            console: Hex::rgb(0x3e, 0x46, 0x44),
            console_edge: Hex::rgb(0x78, 0x82, 0x7c),
            console_shadow: Hex::rgb(0x07, 0x0c, 0x0e),
            label: Hex::rgb(0xb8, 0xc1, 0xbc),
            plate: Hex::rgb(0x18, 0x1f, 0x21),
            layer_warm: Hex::rgb(0xc2, 0xe6, 0x8a),
            layer_cold: Hex::rgb(0x76, 0x62, 0xf0),
        }
    }
}

/// The palette in force: the tuned one, or the defaults where the tunables
/// are not loaded (bare test apps).
pub fn in_force(tuned: Option<&crate::tuning::Tuned<Palette>>) -> Palette {
    tuned.map_or_else(Palette::default, |t| t.0)
}

/// The layer tints must differ in luminance by at least this much (not by
/// hue alone; colour-blind players).
pub const MIN_LAYER_LUMINANCE_GAP: f32 = 0.15;

/// Lit screen colours must stand this far above the glass (luminance ratio,
/// WCAG style).
pub const MIN_SCREEN_CONTRAST: f32 = 3.0;

/// WCAG contrast ratio of two colours.
pub fn contrast(a: Hex, b: Hex) -> f32 {
    let (la, lb) = (a.luminance(), b.luminance());
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

impl Palette {
    /// Reject a palette that would hide information.
    pub fn check(&self) -> Result<(), String> {
        let gap = (self.layer_warm.luminance() - self.layer_cold.luminance()).abs();
        if gap < MIN_LAYER_LUMINANCE_GAP {
            return Err(format!(
                "layer_warm and layer_cold differ in luminance by {gap:.2}, below {MIN_LAYER_LUMINANCE_GAP} (they must not differ by hue alone)"
            ));
        }
        for (name, c) in [
            ("screen", self.screen),
            ("contact", self.contact),
            ("caution", self.caution),
            ("danger", self.danger),
        ] {
            let k = contrast(c, self.screen_face);
            if k < MIN_SCREEN_CONTRAST {
                return Err(format!(
                    "{name} stands only {k:.1}:1 above screen_face (at least {MIN_SCREEN_CONTRAST}:1)"
                ));
            }
        }
        let k = contrast(self.label, self.plate);
        if k < MIN_SCREEN_CONTRAST {
            return Err(format!(
                "label stands only {k:.1}:1 above plate (at least {MIN_SCREEN_CONTRAST}:1)"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_and_rejects_junk() {
        let h = Hex::try_from("#4ad8dc".to_string()).expect("hex");
        assert_eq!(h, Hex::rgb(0x4a, 0xd8, 0xdc));
        assert_eq!(String::from(h), "#4AD8DC");
        assert!(Hex::try_from("green".to_string()).is_err());
    }

    #[test]
    fn the_default_palette_passes_its_own_checks() {
        Palette::default().check().expect("valid");
        // The screens are cyan-teal: green and blue well above red.
        let s = Palette::default().screen.0;
        assert!(s.green > 2.0 * s.red && s.blue > 2.0 * s.red);
    }

    #[test]
    fn layers_differing_by_hue_alone_are_refused() {
        let p = Palette {
            layer_cold: Hex::rgb(0x8a, 0xe6, 0xc2),
            ..Palette::default()
        };
        assert!(p.check().is_err());
        let p = Palette {
            screen: Hex::rgb(0x0a, 0x1a, 0x22),
            ..Palette::default()
        };
        assert!(p.check().is_err(), "an invisible trace");
    }
}

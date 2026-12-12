//! `HudTuning`: the cockpit HUD's numbers (`assets/tuning/hud.ron`). Read as
//! `Res<Tuned<HudTuning>>` every frame.

use serde::{Deserialize, Serialize};

/// The cockpit HUD's tunables (P2-12).
///
/// `impact_window_s` shapes the [`HudState`](crate::perception::HudState)
/// (so it is perception, recorded in replays like every tunable); the rest
/// only place and style the readouts. Sizes are fractions of the screen
/// height, so the HUD scales with the window like the scope does. Colours
/// are the [`palette`](crate::palette)'s.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HudTuning {
    /// How long the impact lamp stays lit after a hit, seconds.
    pub impact_window_s: f32,
    /// Font size, fraction of the screen height.
    pub font_height: f32,
    /// Smallest font size, logical pixels.
    pub min_font_px: f32,
    /// Line pitch, multiple of the font size.
    pub line_spacing: f32,
    /// Gap between the screen edge (or the scope tube's right edge) and the
    /// readouts, fraction of the screen height.
    pub margin: f32,
    /// Phosphor halo behind the text: its opacity (0 = none).
    pub glow_alpha: f32,
    /// Phosphor halo offset, logical pixels.
    pub glow_offset_px: f32,
}

impl Default for HudTuning {
    fn default() -> Self {
        Self {
            impact_window_s: 3.0,
            font_height: 0.024,
            min_font_px: 12.0,
            line_spacing: 1.15,
            margin: 0.022,
            glow_alpha: 0.25,
            glow_offset_px: 1.0,
        }
    }
}

impl HudTuning {
    /// Reject values the HUD cannot use.
    pub fn validate(&self) -> Result<(), String> {
        let pos = |name: &str, v: f32| {
            if v > 0.0 && v.is_finite() {
                Ok(())
            } else {
                Err(format!("{name} {v} must be > 0"))
            }
        };
        let non_neg = |name: &str, v: f32| {
            if v >= 0.0 && v.is_finite() {
                Ok(())
            } else {
                Err(format!("{name} {v} must be >= 0"))
            }
        };
        non_neg("impact_window_s", self.impact_window_s)?;
        pos("font_height", self.font_height)?;
        pos("min_font_px", self.min_font_px)?;
        non_neg("margin", self.margin)?;
        non_neg("glow_offset_px", self.glow_offset_px)?;
        if self.font_height > 0.1 {
            return Err(format!("font_height {} must be <= 0.1", self.font_height));
        }
        if !(1.0..=3.0).contains(&self.line_spacing) {
            return Err(format!("line_spacing {} outside 1..=3", self.line_spacing));
        }
        if self.margin > 0.2 {
            return Err(format!("margin {} must be <= 0.2", self.margin));
        }
        if !(0.0..=1.0).contains(&self.glow_alpha) {
            return Err(format!("glow_alpha {} outside 0..=1", self.glow_alpha));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_hud_ron_parses_as_default() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/tuning/hud.ron");
        let text = std::fs::read_to_string(path).expect("shipped hud.ron");
        let shipped: HudTuning = ron::from_str(&text).expect("parse hud.ron");
        assert_eq!(shipped, HudTuning::default());
        assert_eq!(shipped.validate(), Ok(()));
    }

    #[test]
    fn rejects_nonsense() {
        let bad = [
            HudTuning {
                font_height: 0.0,
                ..Default::default()
            },
            HudTuning {
                line_spacing: 0.5,
                ..Default::default()
            },
            HudTuning {
                impact_window_s: f32::NAN,
                ..Default::default()
            },
            HudTuning {
                glow_alpha: 2.0,
                ..Default::default()
            },
        ];
        for t in bad {
            assert!(t.validate().is_err(), "{t:?}");
        }
    }
}

//! The CRT colour vocabulary (GDD section 14): monochrome green phosphor,
//! amber for ghost contours and warnings, red only for real danger.

use bevy::color::Color;

/// Primary phosphor green (P1-style phosphor).
pub const PHOSPHOR: Color = Color::srgb(0.20, 1.00, 0.40);
/// Dim phosphor for secondary text and faded returns.
pub const PHOSPHOR_DIM: Color = Color::srgb(0.08, 0.40, 0.16);
/// Amber: ghost contours, cautions.
pub const AMBER: Color = Color::srgb(1.00, 0.69, 0.00);
/// Red: crush depth line, hull breach. Use sparingly.
pub const DANGER: Color = Color::srgb(1.00, 0.18, 0.12);

/// The fathometer's tint for even water layers (above the first
/// thermocline, below the second, ...): a warm yellow-green.
pub const LAYER_WARM: Color = Color::srgb(0.62, 0.85, 0.15);
/// The fathometer's tint for odd water layers (below the first
/// thermocline, ...): a cold cyan. The strip also hatches these layers, so
/// the two do not differ by hue alone.
pub const LAYER_COLD: Color = Color::srgb(0.10, 0.70, 1.00);

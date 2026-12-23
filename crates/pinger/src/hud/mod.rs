//! The cockpit readouts' model (P2-12): what each row says and how it is
//! lit, and the full-screen layout kept for the sandbox-style screens.
//!
//! The rows are drawn on the cockpit console ([`crate::console`], Q270),
//! which replaced this module's own panels around the scope.
//!
//! * [`layout`]: what each row says (`panel_lines`, pure, tested) and the
//!   full-screen panel geometry ([`HudLayout`]), which the bearing-time
//!   display and the scope lettering still use off the console.
//! * [`tuning`]: [`HudTuning`] (`assets/tuning/hud.ron`).
//! * [`loading`], [`screens`]: the loading card and the menu screens.
//! * [`briefing_map`]: the wireframe map on the briefing's card (Q324).

pub mod briefing_map;
pub mod layout;
pub mod loading;
pub mod screens;
pub mod tuning;

pub use briefing_map::{MapPanel, MapView};
pub use layout::{
    HudLayout, HudLine, HudPanel, Tone, ask, cargo_prompt, panel_lines, prompt_offers_air,
    prompt_wants_arm,
};
pub use loading::{LOADING_TEXT, LoadingScreen, LoadingScreenPlugin};
pub use screens::{MenuCard, MenuScreenPlugin};
pub use tuning::HudTuning;

/// The HUD font (SIL OFL 1.1, see `assets/LICENSES.md`).
pub const HUD_FONT: &str = "fonts/VT323-Regular.ttf";

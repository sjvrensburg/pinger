//! The console itself, drawn by the game (Q270, Q334): matte painted panels
//! under one overhead lamp, the upper row upright and the desk sloping away,
//! screens in cast frames that glow onto the paint, engraved title plates. One `Material2d` on a full-screen quad seen by its own camera
//! ([`BACKDROP_CAMERA_ORDER`], before the CRT), so everything is drawn
//! from the [`ConsoleLayout`](super::ConsoleLayout)'s rects at the
//! target's resolution, sharp at any size, with no image files.
//!
//! The instruments draw over it: the CRT composite into the scope's rect
//! (its camera's viewport), the UI materials and text into theirs.

use bevy::math::{Rect, Vec2, Vec4};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use bevy::sprite_render::Material2d;
use bytemuck::{Pod, Zeroable};

use super::layout::{ConsoleLayout, bezel_px};
use crate::palette::Palette;

/// The backdrop shader.
pub const CONSOLE_SHADER: &str = "shaders/console.wgsl";
/// Most panels drawn (five instruments and the CONSOLE tile).
pub const MAX_PANELS: usize = 8;
/// Most screens drawn.
pub const MAX_SCREENS: usize = 24;
/// Most title plates drawn.
pub const MAX_PLATES: usize = 8;

/// The backdrop's uniform (`@group(2) @binding(0)`).
///
/// WGSL twin: `struct ConsoleParams` in `assets/shaders/console.wgsl`
/// (keep in sync; `tests/console.rs` compares the layouts with naga): 976
/// bytes. Rects are `(min.x, min.y, max.x, max.y)` in physical pixels of
/// the target, `y` down.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable, ShaderType)]
pub struct ConsoleParams {
    /// Linear RGB of the panels (`Palette::console`).
    pub console: Vec4,
    /// Linear RGB of lit bevels and screw heads (`Palette::console_edge`).
    pub edge: Vec4,
    /// Linear RGB of gaps and shadows (`Palette::console_shadow`).
    pub shadow: Vec4,
    /// Linear RGB of the title plates (`Palette::plate`).
    pub plate: Vec4,
    /// Linear RGB of the screens' glass (`Palette::screen_face`).
    pub face: Vec4,
    /// Target size, physical pixels.
    pub resolution: Vec2,
    /// Panels in use.
    pub panel_count: u32,
    /// Screens in use.
    pub screen_count: u32,
    /// Plates in use.
    pub plate_count: u32,
    /// Physical pixels per logical pixel (grain and line widths).
    pub scale: f32,
    /// Unused.
    pub _pad0: u32,
    /// Unused.
    pub _pad1: u32,
    /// Panel rects.
    pub panels: [Vec4; MAX_PANELS],
    /// Per panel: corner radius, bevel width, screw radius (physical px), unused.
    pub panel_sizes: [Vec4; MAX_PANELS],
    /// Screen rects (the glass; the bezel is drawn outside).
    pub screens: [Vec4; MAX_SCREENS],
    /// Bezel width of screen `i` at `[i / 4][i % 4]`, physical px.
    pub screen_bezels: [Vec4; MAX_SCREENS / 4],
    /// Title plate rects.
    pub plates: [Vec4; MAX_PLATES],
}

impl Default for ConsoleParams {
    fn default() -> Self {
        Self::zeroed()
    }
}

fn r4(r: Rect, scale: f32) -> Vec4 {
    Vec4::new(r.min.x, r.min.y, r.max.x, r.max.y) * scale
}

/// The small screens of the CONSOLE tile's map of the console: the console
/// view's screens, shrunk into `area`.
pub fn console_map(area: Rect, console: &ConsoleLayout) -> Vec<Rect> {
    let full = Rect::new(
        console.annunciator.min.x,
        console.annunciator.min.y,
        console.annunciator.max.x,
        console
            .slots
            .iter()
            .map(|s| s.panel.max.y)
            .fold(0.0, f32::max),
    );
    let k = (area.width() / full.width()).min(area.height() / full.height());
    let off = area.center() - full.center() * k;
    console
        .slots
        .iter()
        .map(|s| Rect::from_corners(s.panel.min * k + off, s.panel.max * k + off))
        .collect()
}

impl ConsoleParams {
    /// The uniform for `layout` on a target `scale` physical pixels per
    /// logical one, in `palette`'s colours. `map` is the console the
    /// CONSOLE tile shows in miniature.
    pub fn build(
        layout: &ConsoleLayout,
        map: &ConsoleLayout,
        scale: f32,
        palette: &Palette,
    ) -> Self {
        let mut p = Self {
            console: palette.console.linear(),
            edge: palette.console_edge.linear(),
            shadow: palette.console_shadow.linear(),
            plate: palette.plate.linear(),
            face: palette.screen_face.linear(),
            resolution: layout.viewport * scale,
            scale,
            ..Self::default()
        };
        let mut panels = Vec::new();
        let mut screens: Vec<(Rect, f32)> =
            vec![(layout.annunciator, bezel_px(layout.annunciator_font_px))];
        let mut plates = Vec::new();
        for s in &layout.slots {
            panels.push((s.panel, s.font_px));
            plates.push(s.title);
            let bezel = bezel_px(s.font_px);
            screens.push((s.screen, bezel));
            screens.extend(super::readout_glass(s).map(|g| (g, bezel)));
        }
        // A phone's view leaves out instruments, titles and pictures (Q332).
        panels.retain(|(r, _)| !r.is_empty());
        plates.retain(|r| !r.is_empty());
        screens.retain(|(r, _)| !r.is_empty());
        if let (Some((panel, title)), Some((area, _))) =
            (layout.console_tile, layout.console_tile_parts())
        {
            let font = layout
                .slots
                .iter()
                .filter(|s| s.tile)
                .map(|s| s.font_px)
                .next()
                .unwrap_or(10.0);
            panels.push((panel, font));
            plates.push(title);
            // Apart, so the map reads as five panels.
            let gap = (0.15 * font).max(1.0);
            for r in console_map(area, map) {
                screens.push((Rect::from_corners(r.min + gap, r.max - gap), 1.0));
            }
        }
        p.panel_count = panels.len().min(MAX_PANELS) as u32;
        for (k, (r, font)) in panels.iter().take(MAX_PANELS).enumerate() {
            p.panels[k] = r4(*r, scale);
            let corner = (0.35 * font).max(2.0);
            let bevel = (0.22 * font).max(1.5);
            let screw = (0.24 * font).max(1.5);
            p.panel_sizes[k] = Vec4::new(corner, bevel, screw, 0.0) * scale;
        }
        p.screen_count = screens.len().min(MAX_SCREENS) as u32;
        for (k, (r, bezel)) in screens.iter().take(MAX_SCREENS).enumerate() {
            p.screens[k] = r4(*r, scale);
            p.screen_bezels[k / 4][k % 4] = bezel * scale;
        }
        p.plate_count = plates.len().min(MAX_PLATES) as u32;
        for (k, r) in plates.iter().take(MAX_PLATES).enumerate() {
            p.plates[k] = r4(*r, scale);
        }
        p
    }
}

/// The backdrop's material: its uniform only.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct ConsoleMaterial {
    /// `@group(2) @binding(0)`.
    #[uniform(0)]
    pub params: ConsoleParams,
}

impl Material2d for ConsoleMaterial {
    fn fragment_shader() -> ShaderRef {
        CONSOLE_SHADER.into()
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use pinger_agent_protocol::ConsoleView;

    use super::*;

    #[test]
    fn layout_is_976_bytes_and_matches_encase() {
        assert_eq!(size_of::<ConsoleParams>(), 976);
        assert_eq!(ConsoleParams::min_size().get(), 976);
        assert_eq!(offset_of!(ConsoleParams, resolution), 80);
        assert_eq!(offset_of!(ConsoleParams, scale), 100);
        assert_eq!(offset_of!(ConsoleParams, panels), 112);
        assert_eq!(offset_of!(ConsoleParams, screens), 368);
        assert_eq!(offset_of!(ConsoleParams, plates), 848);
    }

    #[test]
    fn every_panel_screen_and_plate_of_every_view_fits_the_uniform() {
        for view in ConsoleView::ALL {
            let l = ConsoleLayout::new(Vec2::new(1920.0, 1080.0), view);
            let c = ConsoleLayout::new(Vec2::new(1920.0, 1080.0), ConsoleView::Console);
            let p = ConsoleParams::build(&l, &c, 2.0, &Palette::default());
            let want_panels = 5 + usize::from(l.console_tile.is_some());
            assert_eq!(p.panel_count as usize, want_panels, "{view:?}");
            assert_eq!(p.plate_count as usize, want_panels);
            assert!(
                (p.screen_count as usize) < MAX_SCREENS,
                "{view:?}: {}",
                p.screen_count
            );
            // Physical pixels: the scale applies.
            assert_eq!(p.resolution, Vec2::new(3840.0, 2160.0));
            assert_eq!(p.panels[0].x, l.slots[0].panel.min.x * 2.0);
        }
    }

    #[test]
    fn the_console_tile_map_shrinks_the_console_into_its_area() {
        let c = ConsoleLayout::new(Vec2::new(1920.0, 1080.0), ConsoleView::Console);
        let area = Rect::new(1600.0, 900.0, 1880.0, 1040.0);
        let map = console_map(area, &c);
        assert_eq!(map.len(), 5);
        for r in map {
            assert!(r.min.x >= area.min.x - 0.01 && r.max.x <= area.max.x + 0.01);
            assert!(r.min.y >= area.min.y - 0.01 && r.max.y <= area.max.y + 0.01);
        }
    }
}

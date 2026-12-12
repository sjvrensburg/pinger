//! Developer-only tooling, compiled in with `--features dev` (`cargo dev`), windowed mode only (P0-06).
//!
//! | Key | Panel |
//! |---|---|
//! | F1 | world inspector (`bevy-inspector-egui`) |
//! | F2 | frame rate / frame time, wave GPU timings ([`crate::wave::diagnostics`]) |
//! | F3 | cycle the registered [`DebugOverlays`] (none → first → … → none): `ai` ([`crate::ai_overlay`], P3-08) |
//! | F4 | playtest tuning: sound speed (with 60 / 90 / 120 m/s presets), Courant number, material reflection and absorption; "save to RON" writes `assets/tuning/*.ron` keeping comments |
//!
//! This file may read the keyboard directly (it is exempt from the command-stream
//! rule, ADR 0008 R1) because nothing here is gameplay: the tuning panel edits
//! tunables, which a replay records in its header.

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};
use bevy_inspector_egui::quick::WorldInspectorPlugin;
use pinger_acoustics::timing::{COURANT_LIMIT_2D, PLAYTEST_RANGE_MPS, WaveTiming};
use pinger_core::{MaterialId, MaterialPalette};

use crate::ai_overlay::{AI_OVERLAY_NAME, AiOverlay};
use crate::tuning::{Tunable, TunablesInForce, Tuned, TuningDir, rewrite_ron_numbers};

/// Named debug overlays. Plugins register theirs (behind `feature = "dev"`) and
/// draw only while [`DebugOverlays::is_on`]. F3 cycles through them.
#[derive(Resource, Debug, Default)]
pub struct DebugOverlays {
    names: Vec<String>,
    /// 0 = none; k = the k-th registered overlay.
    active: usize,
}

impl DebugOverlays {
    /// Register an overlay by name (idempotent).
    pub fn register(&mut self, name: impl Into<String>) {
        let name = name.into();
        if !self.names.contains(&name) {
            self.names.push(name);
        }
    }

    /// Whether overlay `name` is the active one.
    pub fn is_on(&self, name: &str) -> bool {
        self.active > 0 && self.names.get(self.active - 1).is_some_and(|n| n == name)
    }

    /// Name of the active overlay, if any.
    pub fn active(&self) -> Option<&str> {
        self.active
            .checked_sub(1)
            .and_then(|i| self.names.get(i))
            .map(String::as_str)
    }

    fn cycle(&mut self) {
        self.active = (self.active + 1) % (self.names.len() + 1);
    }
}

#[derive(Resource, Debug, Default)]
struct DevPanels {
    inspector: bool,
    perf: bool,
    tuning: bool,
}

/// Dev tooling. Added by `build_app` in windowed mode with `--features dev`.
pub struct DevPlugin;

impl Plugin for DevPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            FrameTimeDiagnosticsPlugin::default(),
            crate::wave::diagnostics::WaveDiagnosticsPlugin,
            EguiPlugin::default(),
            WorldInspectorPlugin::new().run_if(|p: Res<DevPanels>| p.inspector),
        ))
        .init_resource::<DevPanels>()
        .init_resource::<DebugOverlays>()
        .add_plugins(crate::ai_overlay::AiOverlayPlugin)
        .add_systems(Update, (toggle_panels, show_ai_overlay).chain())
        .add_systems(EguiPrimaryContextPass, (perf_panel, tuning_panel));
        app.world_mut()
            .resource_mut::<DebugOverlays>()
            .register(AI_OVERLAY_NAME);
    }
}

/// The AI overlay is shown while it is the active F3 overlay.
fn show_ai_overlay(overlays: Res<DebugOverlays>, mut ai: ResMut<AiOverlay>) {
    let on = overlays.is_on(AI_OVERLAY_NAME);
    if ai.visible != on {
        ai.visible = on;
    }
}

fn toggle_panels(
    keys: Res<ButtonInput<KeyCode>>,
    mut panels: ResMut<DevPanels>,
    mut overlays: ResMut<DebugOverlays>,
) {
    if keys.just_pressed(KeyCode::F1) {
        panels.inspector = !panels.inspector;
    }
    if keys.just_pressed(KeyCode::F2) {
        panels.perf = !panels.perf;
    }
    if keys.just_pressed(KeyCode::F3) {
        overlays.cycle();
        info!("debug overlay: {}", overlays.active().unwrap_or("none"));
    }
    if keys.just_pressed(KeyCode::F4) {
        panels.tuning = !panels.tuning;
    }
}

fn perf_panel(
    mut contexts: EguiContexts,
    panels: Res<DevPanels>,
    diagnostics: Res<DiagnosticsStore>,
    overlays: Res<DebugOverlays>,
) -> Result {
    if !panels.perf {
        return Ok(());
    }
    let value = |path: &bevy::diagnostic::DiagnosticPath| {
        diagnostics
            .get(path)
            .and_then(|d| d.smoothed())
            .unwrap_or(f64::NAN)
    };
    let fps = value(&FrameTimeDiagnosticsPlugin::FPS);
    let ms = value(&FrameTimeDiagnosticsPlugin::FRAME_TIME);
    egui::Window::new("Performance (F2)")
        .default_pos([12.0, 12.0])
        .show(contexts.ctx_mut()?, |ui| {
            ui.monospace(format!("{fps:6.1} fps"));
            ui.monospace(format!("{ms:6.2} ms / frame"));
            for line in crate::wave::diagnostics::overlay_lines(&diagnostics) {
                ui.monospace(line);
            }
            ui.monospace(format!(
                "overlay (F3): {}",
                overlays.active().unwrap_or("none")
            ));
        });
    Ok(())
}

fn tuning_panel(
    mut contexts: EguiContexts,
    panels: Res<DevPanels>,
    mut wave: ResMut<Tuned<WaveTiming>>,
    mut materials: ResMut<Tuned<MaterialPalette>>,
    mut force: ResMut<TunablesInForce>,
    dir: Res<TuningDir>,
) -> Result {
    if !panels.tuning {
        return Ok(());
    }
    let mut w = wave.0;
    let mut m = materials.0.clone();
    let mut save = false;
    egui::Window::new("Playtest tuning (F4)")
        .default_pos([12.0, 120.0])
        .show(contexts.ctx_mut()?, |ui| {
            ui.heading("Wave (ADR 0004)");
            ui.add(
                egui::Slider::new(&mut w.sound_speed_mps, PLAYTEST_RANGE_MPS)
                    .text("sound speed m/s"),
            );
            ui.horizontal(|ui| {
                for preset in [60.0, 90.0, 120.0] {
                    if ui.button(format!("{preset} m/s")).clicked() {
                        w.sound_speed_mps = preset;
                    }
                }
            });
            ui.add(
                egui::Slider::new(&mut w.courant, 0.1..=COURANT_LIMIT_2D - 0.01)
                    .text("Courant number"),
            );
            ui.monospace(format!(
                "{:.2} substeps/tick, 256 m in {:.2} s",
                (1.0 / 60.0) / w.substep_dt(),
                w.travel_time(256.0)
            ));
            ui.separator();
            ui.collapsing("Materials", |ui| {
                for (i, entry) in m.entries.iter_mut().enumerate() {
                    let name = MaterialId::from_u8(i as u8)
                        .map_or_else(|| format!("#{i}"), |id| format!("{id:?}"));
                    ui.label(name);
                    ui.add(egui::Slider::new(&mut entry.reflection, 0.0..=1.0).text("reflection"));
                    ui.add(
                        egui::Slider::new(&mut entry.absorption, 0.0..=0.5)
                            .logarithmic(true)
                            .text("absorption"),
                    );
                }
            });
            ui.separator();
            save = ui.button(format!("Save to {}", dir.0.display())).clicked();
        });

    if w != wave.0 && w.validate().is_ok() {
        wave.0 = w;
        record(&mut force, &w);
    }
    if m != materials.0 && m.validate().is_ok() {
        materials.0 = m;
        record(&mut force, &materials.0);
    }
    if save {
        save_wave(&dir, &wave.0);
        save_materials(&dir, &materials.0);
    }
    Ok(())
}

/// Keep the in-force text in step with panel edits (replays, checksums).
fn record<T: Tunable>(force: &mut TunablesInForce, value: &T) {
    if let Ok(text) = ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default()) {
        force.0.insert(T::NAME.to_string(), text);
    }
}

fn save_wave(dir: &TuningDir, w: &WaveTiming) {
    save_with(dir, w, |text| {
        rewrite_ron_numbers(text, "sound_speed_mps", &[w.sound_speed_mps])
            .and_then(|t| rewrite_ron_numbers(&t, "courant", &[w.courant]))
    });
}

fn save_materials(dir: &TuningDir, m: &MaterialPalette) {
    let refl: Vec<f32> = m.entries.iter().map(|e| e.reflection).collect();
    let abs: Vec<f32> = m.entries.iter().map(|e| e.absorption).collect();
    save_with(dir, m, |text| {
        rewrite_ron_numbers(text, "reflection", &refl)
            .and_then(|t| rewrite_ron_numbers(&t, "absorption", &abs))
    });
}

/// Rewrite the numbers in the existing file (keeping comments); if that fails,
/// write the value pretty-printed instead.
fn save_with<T: Tunable + PartialEq>(
    dir: &TuningDir,
    value: &T,
    rewrite: impl Fn(&str) -> Option<String>,
) {
    let path = dir.0.join(format!("{}.ron", T::NAME));
    let rewritten = std::fs::read_to_string(&path)
        .ok()
        .and_then(|old| rewrite(&old))
        .filter(|new| ron::from_str::<T>(new).ok().as_ref() == Some(value));
    let text = match rewritten {
        Some(text) => text,
        None => {
            warn!("tunables: could not keep comments in {}", path.display());
            match ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default()) {
                Ok(text) => text,
                Err(err) => {
                    error!("tunables: cannot serialise {}: {err}", T::NAME);
                    return;
                }
            }
        }
    };
    match std::fs::write(&path, text) {
        Ok(()) => info!("tunables: saved {}", path.display()),
        Err(err) => error!("tunables: cannot write {}: {err}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlays_cycle_through_none() {
        let mut o = DebugOverlays::default();
        o.cycle();
        assert_eq!(o.active(), None);
        o.register("listeners");
        o.register("wave_window");
        o.register("listeners");
        o.cycle();
        assert!(o.is_on("listeners"));
        o.cycle();
        assert_eq!(o.active(), Some("wave_window"));
        o.cycle();
        assert_eq!(o.active(), None);
    }
}

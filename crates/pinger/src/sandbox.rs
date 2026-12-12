//! The phase-1 wave/phosphor sandbox (P1-08b): the test cavern, a movable
//! focus, pings, pause and single-step. A developer scene, and the scene the
//! phase-1 agent gate drives.
//!
//! # Entering
//! [`AppState::Sandbox`] is entered from the title screen by
//! `UiCommand::Select { id: "sandbox" }` ([`SANDBOX_SELECT_ID`]). `F5` on the
//! title pushes that command; `--sandbox` ([`EnterSandboxOnTitle`]) pushes it
//! on reaching the title. The entry is therefore in the command log, and a
//! `.pingrec` of a sandbox run replays without any flag.
//!
//! On entry the sandbox loads `fixtures::test_cavern()` into
//! [`WaveWorldSource`] and spawns a [`WaveFocus`] (marked [`SandboxFocus`]) at
//! `TestCavern::START`, facing east. The wave window centres on it.
//!
//! # Rules (every mode, `FixedUpdate`)
//! Before [`WaveSystems::Commands`], `UiCommand::Sandbox { action }` in
//! [`CurrentCommands`] is applied ([`SandboxAction`]):
//!
//! | Action | Effect |
//! |---|---|
//! | `pan { dx_m, dy_m }` | moves the focus, so the window scrolls this tick |
//! | `set_paused { paused }` | freezes / resumes [`WaveClock`] (resuming drops queued single steps) |
//! | `step { substeps }` | pauses the clock and queues `substeps` single steps |
//! | `ping_at { kind, x_m, y_m }` | queues a ping at that point, facing the focus heading |
//!
//! Pings from the focus are ordinary `PilotAction::Ping`s (handled by
//! `wave::emission::fire_pings`, after the pan of the same tick). Sandbox
//! commands are ignored outside the sandbox. The focus is hashed into the
//! determinism checksum.
//!
//! # Human controls (windowed only, [`input`])
//! Keys and mouse are only translated into commands in [`PendingCommands`]
//! (ADR 0008 R1). Only `sandbox/` is exempt from the raw-input grep; this
//! file, with the rules, is not.
//!
//! | Input | Command |
//! |---|---|
//! | `1` / `2` / `3` | `PilotAction::Ping` Tick / Sweep / Pulse from the focus |
//! | left mouse | `ping_at` Pulse at the cursor (inside the scope square) |
//! | arrows (`Shift`: ×4) | `pan` by [`PAN_SPEED_MPS`] × frame time |
//! | `Space` | `set_paused` (toggle) |
//! | `.` | `step { substeps: 1 }` |
//! | `Tab` | material overlay on/off: **presentation only**, no command |
//!
//! # Material overlay ([`overlay`]) and the scope mapping
//! The overlay is a semi-transparent sprite of the window's materials (rock,
//! silt, metal, vent), drawn above everything in windowed mode. It assumes
//! the CRT composite (P1-07) draws the **logical window** (origin
//! [`WaveWindow::origin`], `n` = [`WaveSimSettings::grid_size`] cells) as the
//! largest square centred on the screen, north up ([`scope_side_px`],
//! [`scope_to_world`]). The left-click mapping uses the same functions. If
//! the CRT maps the window differently, change those two functions and both
//! follow.

pub mod input;
pub mod overlay;

use bevy::prelude::*;
use pinger_acoustics::fixtures::{TestCavern, test_cavern};
use pinger_acoustics::waveform::{PingSchedule, PingTuning};
use pinger_agent_protocol::{SandboxAction, UiCommand};
use pinger_core::CellCoord;
use pinger_core::units::CELL_SIZE_M;

use crate::command::{CurrentCommands, PendingCommands};
use crate::determinism::{DeterminismSystems, StateHash};
use crate::runtime::RuntimeMode;
use crate::state::AppState;
use crate::tuning::Tuned;
use crate::wave::{
    MAX_EMITTERS_PER_SUBSTEP, PendingEmissions, WaveClock, WaveFocus, WaveSystems, WaveWorldSource,
    acoustic_kind, aimed_heading,
};

/// The title-screen item id that enters the sandbox.
pub const SANDBOX_SELECT_ID: &str = "sandbox";

/// Human pan speed in metres per second (arrows; `Shift` multiplies by 4).
/// Dev tooling, not a gameplay value; agents pan by any offset.
pub const PAN_SPEED_MPS: f32 = 96.0;

/// Present when the app was launched with `--sandbox`: on reaching the title,
/// push `Select { id: "sandbox" }` once (then this is removed).
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct EnterSandboxOnTitle;

/// Marks the sandbox's [`WaveFocus`] (the movable view point).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct SandboxFocus;

/// The sandbox: rules in every mode, controls and overlay in windowed mode.
/// Part of [`PingerCorePlugin`](crate::PingerCorePlugin).
pub struct SandboxPlugin;

impl Plugin for SandboxPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(AppState::Title), push_launch_select)
            .add_systems(OnEnter(AppState::Sandbox), enter_sandbox)
            .add_systems(
                FixedUpdate,
                (
                    select_from_title.run_if(in_state(AppState::Title)),
                    apply_sandbox_commands
                        .before(WaveSystems::Commands)
                        .run_if(in_state(AppState::Sandbox)),
                ),
            )
            .add_systems(
                FixedLast,
                hash_sandbox.in_set(DeterminismSystems::Contribute),
            );

        // Windowed with the real plugins only (tests build windowed-mode
        // cores on `MinimalPlugins`, without input or a window).
        let windowed = app.world().get_resource::<RuntimeMode>() == Some(&RuntimeMode::Windowed)
            && app.is_plugin_added::<bevy::input::InputPlugin>()
            && app.is_plugin_added::<bevy::window::WindowPlugin>()
            && app.is_plugin_added::<ImagePlugin>();
        if windowed {
            app.init_resource::<overlay::MaterialOverlay>()
                .add_systems(OnEnter(AppState::Sandbox), overlay::spawn_overlay)
                .add_systems(
                    Update,
                    (
                        input::title_keys.run_if(in_state(AppState::Title)),
                        (
                            input::sandbox_keys,
                            input::sandbox_mouse,
                            input::toggle_overlay,
                            overlay::draw_overlay,
                        )
                            .chain()
                            .run_if(in_state(AppState::Sandbox)),
                    ),
                );
        }
    }
}

// ---------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------

/// `OnEnter(Title)`: `--sandbox` selects the sandbox through the command stream.
fn push_launch_select(
    mut commands: Commands,
    launch: Option<Res<EnterSandboxOnTitle>>,
    mut pending: ResMut<PendingCommands>,
) {
    if launch.is_some() {
        pending.push_ui(UiCommand::Select {
            id: SANDBOX_SELECT_ID.into(),
        });
        commands.remove_resource::<EnterSandboxOnTitle>();
    }
}

/// `FixedUpdate` (title): `Select { id: "sandbox" }` enters the sandbox.
fn select_from_title(cmds: Res<CurrentCommands>, mut next: ResMut<NextState<AppState>>) {
    if cmds
        .ui
        .iter()
        .any(|c| matches!(c, UiCommand::Select { id } if id == SANDBOX_SELECT_ID))
    {
        next.set(AppState::Sandbox);
    }
}

/// `OnEnter(Sandbox)`: load the test cavern and spawn the focus at its start.
fn enter_sandbox(mut commands: Commands, mut source: ResMut<WaveWorldSource>) {
    source.set(test_cavern());
    commands.spawn((
        SandboxFocus,
        WaveFocus::at(TestCavern::START.center()),
        DespawnOnExit(AppState::Sandbox),
    ));
}

/// `FixedUpdate` (sandbox, before [`WaveSystems::Commands`]): apply this
/// tick's [`SandboxAction`]s in order.
fn apply_sandbox_commands(
    cmds: Res<CurrentCommands>,
    tuning: Res<Tuned<PingTuning>>,
    mut clock: ResMut<WaveClock>,
    mut pending: ResMut<PendingEmissions>,
    mut focus: Query<&mut WaveFocus, With<SandboxFocus>>,
) {
    for cmd in &cmds.ui {
        let UiCommand::Sandbox { action } = cmd else {
            continue;
        };
        match *action {
            SandboxAction::Pan { dx_m, dy_m } => {
                let d = Vec2::new(dx_m, dy_m);
                if !d.is_finite() {
                    warn!("sandbox: non-finite pan {d} ignored");
                    continue;
                }
                for mut f in &mut focus {
                    f.pos += d;
                }
            }
            SandboxAction::SetPaused { paused } => {
                clock.paused = paused;
                if !paused {
                    clock.single_steps = 0;
                }
            }
            SandboxAction::Step { substeps } => {
                clock.paused = true;
                clock.single_steps = clock.single_steps.saturating_add(substeps);
            }
            SandboxAction::PingAt { kind, x_m, y_m } => {
                let pos = Vec2::new(x_m, y_m);
                if !pos.is_finite() {
                    warn!("sandbox: non-finite ping position {pos} ignored");
                    continue;
                }
                let heading = focus.iter().next().map_or(Vec2::X, |f| f.heading);
                let ping = PingSchedule::new(
                    &tuning,
                    acoustic_kind(kind),
                    pos,
                    aimed_heading(heading, None),
                    clock.substep,
                );
                if !pending.push(ping) {
                    warn!(
                        "sandbox: {kind:?} ping dropped: more than {MAX_EMITTERS_PER_SUBSTEP} emitters in flight"
                    );
                }
            }
        }
    }
}

/// Checksum contribution: the sandbox focus (by bit pattern).
fn hash_sandbox(focus: Query<&WaveFocus, With<SandboxFocus>>, mut hash: ResMut<StateHash>) {
    let mut all: Vec<[f32; 4]> = focus
        .iter()
        .map(|f| [f.pos.x, f.pos.y, f.heading.x, f.heading.y])
        .collect();
    if all.is_empty() {
        return;
    }
    all.sort_by(|a, b| a.map(f32::to_bits).cmp(&b.map(f32::to_bits)));
    hash.add("sandbox", |h| {
        h.write_u64(all.len() as u64);
        for f in &all {
            h.write_f32s(f);
        }
    });
}

// ---------------------------------------------------------------------------
// Scope mapping (shared by the overlay and the mouse)
// ---------------------------------------------------------------------------

/// Side in logical pixels of the square the logical wave window fills: the
/// largest square centred on a `window_size` screen (assumed to match the
/// CRT composite, P1-07).
pub fn scope_side_px(window_size: Vec2) -> f32 {
    window_size.x.min(window_size.y)
}

/// World metres under `p`, a point in scope coordinates (logical pixels from
/// the screen centre, `y` up, as `Camera2d` world space at scale 1), for a
/// scope of side `side` showing the `n`-cell window at `origin`, north up.
/// `None` outside the scope square.
pub fn scope_to_world(p: Vec2, side: f32, origin: CellCoord, n: u32) -> Option<Vec2> {
    if side <= 0.0 {
        return None;
    }
    let uv = p / side + Vec2::splat(0.5);
    if !(0.0..1.0).contains(&uv.x) || !(0.0..1.0).contains(&uv.y) {
        return None;
    }
    Some((origin.0.as_vec2() + uv * n as f32) * CELL_SIZE_M)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_maps_corners_and_centre() {
        let origin = CellCoord::new(-10, 20);
        let n = 512;
        let side = 900.0;
        // Bottom-left corner is the window origin (south-west).
        let sw = scope_to_world(Vec2::splat(-450.0), side, origin, n).expect("inside");
        assert!((sw - Vec2::new(-10.0, 20.0)).length() < 1e-3, "{sw}");
        // Centre is the window centre.
        let c = scope_to_world(Vec2::ZERO, side, origin, n).expect("inside");
        assert_eq!(c, Vec2::new(-10.0 + 256.0, 20.0 + 256.0));
        // North is up: a point above the centre is further north.
        let up = scope_to_world(Vec2::new(0.0, 100.0), side, origin, n).expect("inside");
        assert!(up.y > c.y && up.x == c.x);
        // Outside the square: nothing.
        assert_eq!(scope_to_world(Vec2::new(451.0, 0.0), side, origin, n), None);
        assert_eq!(scope_to_world(Vec2::ZERO, 0.0, origin, n), None);
        assert_eq!(scope_side_px(Vec2::new(1600.0, 900.0)), 900.0);
    }
}

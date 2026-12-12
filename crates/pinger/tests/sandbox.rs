//! P1-08b: the sandbox scene, driven headlessly through `build_app` and
//! `PendingCommands` only (the phase-1 agent gate, CPU side).
//!
//! The `gpu_` test fires a Pulse in `headless-gpu` and reads the phosphor
//! display texture back to check that the cavern walls near the start light up.

use bevy::prelude::*;
use pinger::command::{PendingCommands, RecordedCommands};
use pinger::determinism::{ChecksumSettings, WorldChecksum, install_replay, recording};
use pinger::perception::{LatestScope, ScopeCapture};
use pinger::runtime::RuntimeMode;
use pinger::sandbox::{SANDBOX_SELECT_ID, SandboxFocus};
use pinger::testing::{headless_app_with, run_until, step_fixed};
use pinger::wave::{
    PendingEmissions, PhosphorField, WaveClock, WaveFocus, WaveTick, WaveWindow, WaveWorldSource,
};
use pinger::{AppState, LaunchOptions};
use pinger_acoustics::fixtures::{TestCavern, test_cavern};
use pinger_acoustics::gpu::ClearRect;
use pinger_acoustics::waveform;
use pinger_agent_protocol::{PilotAction, PingKind, SandboxAction, UiCommand};
use pinger_core::CellCoord;

fn launch(mode: RuntimeMode, sandbox: bool) -> App {
    headless_app_with(&LaunchOptions {
        mode,
        sandbox,
        ..Default::default()
    })
}

fn state(app: &App) -> AppState {
    *app.world().resource::<State<AppState>>().get()
}

fn in_sandbox(w: &World) -> bool {
    *w.resource::<State<AppState>>().get() == AppState::Sandbox
}

/// Step until the sandbox is entered and its focus exists.
fn enter(app: &mut App) {
    run_until(app, in_sandbox, 10).expect("sandbox entered");
    // The OnEnter spawn is applied in the transition; one tick runs with it.
    step_fixed(app, 1);
    assert_eq!(focus(app).pos, TestCavern::START.center());
}

fn focus(app: &mut App) -> WaveFocus {
    let mut q = app
        .world_mut()
        .query_filtered::<&WaveFocus, With<SandboxFocus>>();
    *q.single(app.world()).expect("one sandbox focus")
}

fn ui(app: &mut App, action: SandboxAction) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Sandbox { action });
}

fn ping(app: &mut App, kind: PingKind) {
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_action(PilotAction::Ping {
            kind,
            aim_deg: None,
        });
}

fn clock(app: &App) -> WaveClock {
    app.world().resource::<WaveClock>().clone()
}

fn select_sandbox() -> UiCommand {
    UiCommand::Select {
        id: SANDBOX_SELECT_ID.into(),
    }
}

#[test]
fn launch_flag_enters_the_sandbox_through_the_command_log() {
    let mut app = launch(RuntimeMode::HeadlessCpu, true);
    enter(&mut app);
    let n = 512;
    let w = app.world();
    assert_eq!(
        w.resource::<WaveWindow>().origin,
        WaveWindow::origin_for(TestCavern::START.center(), n)
    );
    // The cavern was (re)loaded: generation bumped, and it is the test cavern.
    let source = w.resource::<WaveWorldSource>();
    assert_eq!(source.generation(), 1);
    let cavern = test_cavern();
    for c in [
        TestCavern::START,
        TestCavern::WRECK,
        TestCavern::VENT,
        CellCoord::new(3, 3),
    ] {
        assert_eq!(source.cell(c), cavern(c), "{c:?}");
    }
    // The entry is a recorded UI command, so replays need no flag.
    let log = &w.resource::<RecordedCommands>().0;
    let selects = (log.first_tick..log.next_tick())
        .filter(|&t| log.get(t).is_some_and(|c| c.ui.contains(&select_sandbox())))
        .count();
    assert_eq!(selects, 1);
}

#[test]
fn title_select_enters_and_sandbox_commands_are_ignored_elsewhere() {
    let mut app = launch(RuntimeMode::HeadlessCpu, false);
    step_fixed(&mut app, 3);
    assert_eq!(state(&app), AppState::Title);
    // Outside the sandbox, sandbox commands do nothing.
    ui(&mut app, SandboxAction::SetPaused { paused: true });
    ui(&mut app, SandboxAction::Step { substeps: 3 });
    ui(
        &mut app,
        SandboxAction::PingAt {
            kind: PingKind::Pulse,
            x_m: 10.0,
            y_m: 10.0,
        },
    );
    step_fixed(&mut app, 2);
    assert!(!clock(&app).paused);
    assert_eq!(clock(&app).single_steps, 0);
    assert_eq!(app.world().resource::<PendingEmissions>().fired, 0);
    assert_eq!(state(&app), AppState::Title);
    // An unrelated select does not enter it either.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(UiCommand::Select {
            id: "start_dive".into(),
        });
    step_fixed(&mut app, 2);
    assert_eq!(state(&app), AppState::Title);
    // F5's command does.
    app.world_mut()
        .resource_mut::<PendingCommands>()
        .push_ui(select_sandbox());
    enter(&mut app);
}

/// Phase-1 agent gate (CPU side): pings, ping-at, pan, pause and single
/// steps, all through `PendingCommands`, change the main-world state as the
/// controls promise.
// The CPU phosphor field and the scope observation after a Pulse:
// `cpu_sandbox_pulse_lights_the_walls_near_start` (P1-12, P1-13).
// TODO(P1-14): compare with the headless-gpu (screenshot) observation.
#[test]
fn agent_gate_cpu_drives_the_sandbox_through_commands() {
    let mut app = launch(RuntimeMode::HeadlessCpu, true);
    enter(&mut app);
    let start = TestCavern::START.center();

    // 1 / 2 / 3: Tick, Sweep, Pulse from the focus, this tick.
    let substep = clock(&app).substep;
    ping(&mut app, PingKind::Tick);
    ping(&mut app, PingKind::Sweep);
    ping(&mut app, PingKind::Pulse);
    step_fixed(&mut app, 1);
    let pings = app.world().resource::<PendingEmissions>().pings.clone();
    let kinds: Vec<_> = pings.iter().map(|p| p.kind()).collect();
    assert_eq!(
        kinds,
        [
            waveform::PingKind::Tick,
            waveform::PingKind::Sweep,
            waveform::PingKind::Pulse
        ]
    );
    for p in &pings {
        assert_eq!(p.origin(), start);
        assert_eq!(p.heading(), Vec2::X);
        assert_eq!(p.start_substep(), substep);
    }
    assert!(
        app.world()
            .resource::<WaveTick>()
            .emitters
            .iter()
            .any(|e| e.is_active())
    );

    // LMB: a Pulse at a point.
    let target = Vec2::new(300.5, 240.5);
    ui(
        &mut app,
        SandboxAction::PingAt {
            kind: PingKind::Pulse,
            x_m: target.x,
            y_m: target.y,
        },
    );
    step_fixed(&mut app, 1);
    let at = app.world().resource::<PendingEmissions>();
    assert_eq!(at.fired, 4);
    let last = at.pings.last().expect("ping_at queued");
    assert_eq!(last.kind(), waveform::PingKind::Pulse);
    assert_eq!(last.origin(), target);

    // Arrows: pan moves the focus; the window scrolls by whole cells and
    // refills exactly the strips that entered (no tearing, no wrap).
    let before = app.world().resource::<WaveWindow>().origin;
    ui(
        &mut app,
        SandboxAction::Pan {
            dx_m: 7.0,
            dy_m: -3.0,
        },
    );
    ui(
        &mut app,
        SandboxAction::Pan {
            dx_m: 0.25,
            dy_m: 0.0,
        },
    );
    step_fixed(&mut app, 1);
    assert_eq!(focus(&mut app).pos, start + Vec2::new(7.25, -3.0));
    let after = app.world().resource::<WaveWindow>().origin;
    assert_eq!(
        after,
        WaveWindow::origin_for(start + Vec2::new(7.25, -3.0), 512)
    );
    assert_eq!(after.0 - before.0, IVec2::new(7, -3));
    let pos = focus(&mut app).pos;
    let tick = app.world().resource::<WaveTick>();
    assert_eq!(tick.window_origin, after);
    assert_eq!(tick.entered, ClearRect::scroll_strips(before, after, 512));
    assert_eq!(tick.listener_pos, pos);
    // A pan in the same tick as a ping moves the ping too.
    ui(
        &mut app,
        SandboxAction::Pan {
            dx_m: -7.25,
            dy_m: 3.0,
        },
    );
    ping(&mut app, PingKind::Tick);
    step_fixed(&mut app, 1);
    assert_eq!(focus(&mut app).pos, start);
    let last = *app
        .world()
        .resource::<PendingEmissions>()
        .pings
        .last()
        .expect("ping");
    assert_eq!(last.origin(), start);

    // Space: pause. Nothing advances; pings in flight wait.
    ui(&mut app, SandboxAction::SetPaused { paused: true });
    step_fixed(&mut app, 1);
    let frozen = clock(&app);
    assert!(frozen.paused);
    step_fixed(&mut app, 20);
    assert_eq!(clock(&app).substep, frozen.substep);
    assert_eq!(app.world().resource::<WaveTick>().substeps, 0);
    assert!(!app.world().resource::<PendingEmissions>().pings.is_empty());

    // '.': one substep per command.
    for k in 1..=3u64 {
        ui(&mut app, SandboxAction::Step { substeps: 1 });
        step_fixed(&mut app, 1);
        assert_eq!(clock(&app).substep, frozen.substep + k);
        assert_eq!(app.world().resource::<WaveTick>().substeps, 1);
        step_fixed(&mut app, 2);
        assert_eq!(clock(&app).substep, frozen.substep + k);
    }
    // Larger steps run at most 16 a tick and stay paused.
    ui(&mut app, SandboxAction::Step { substeps: 20 });
    step_fixed(&mut app, 3);
    assert_eq!(clock(&app).substep, frozen.substep + 23);
    assert!(clock(&app).paused);

    // Space again: resume.
    ui(&mut app, SandboxAction::SetPaused { paused: false });
    step_fixed(&mut app, 10);
    assert!(!clock(&app).paused);
    assert!(clock(&app).substep > frozen.substep + 23 + 20);

    // '.' while running pauses and steps once.
    ui(&mut app, SandboxAction::Step { substeps: 1 });
    let s = clock(&app).substep;
    step_fixed(&mut app, 5);
    assert!(clock(&app).paused);
    assert_eq!(clock(&app).substep, s + 1);

    // Long pans: past a whole window the window is refilled once, whole.
    let before = app.world().resource::<WaveWindow>().origin;
    ui(
        &mut app,
        SandboxAction::Pan {
            dx_m: 2000.0,
            dy_m: 0.0,
        },
    );
    step_fixed(&mut app, 1);
    let tick = app.world().resource::<WaveTick>();
    assert_eq!(tick.window_origin.0, before.0 + IVec2::new(2000, 0));
    assert_eq!(tick.entered.len(), 1);
    assert_eq!(tick.entered[0].size, UVec2::splat(512));

    // Garbage is ignored, not applied.
    let pos = focus(&mut app).pos;
    ui(
        &mut app,
        SandboxAction::Pan {
            dx_m: f32::NAN,
            dy_m: 1.0,
        },
    );
    ui(
        &mut app,
        SandboxAction::PingAt {
            kind: PingKind::Tick,
            x_m: f32::INFINITY,
            y_m: 0.0,
        },
    );
    let fired = app.world().resource::<PendingEmissions>().fired;
    step_fixed(&mut app, 1);
    assert_eq!(focus(&mut app).pos, pos);
    assert_eq!(app.world().resource::<PendingEmissions>().fired, fired);
}

fn scripted_run(sub_cell_pan: f32) -> (Vec<pinger_agent_protocol::Checkpoint>, App) {
    let mut app = launch(RuntimeMode::HeadlessCpu, true);
    app.insert_resource(ChecksumSettings { every: 10 });
    for t in 0..80u64 {
        match t {
            12 => ping(&mut app, PingKind::Sweep),
            20 => ui(
                &mut app,
                SandboxAction::Pan {
                    dx_m: 5.0,
                    dy_m: 2.0,
                },
            ),
            25 => ui(
                &mut app,
                SandboxAction::Pan {
                    dx_m: sub_cell_pan,
                    dy_m: 0.0,
                },
            ),
            30 => ui(&mut app, SandboxAction::SetPaused { paused: true }),
            35 => ui(&mut app, SandboxAction::Step { substeps: 2 }),
            40 => ui(
                &mut app,
                SandboxAction::PingAt {
                    kind: PingKind::Pulse,
                    x_m: 200.5,
                    y_m: 200.5,
                },
            ),
            45 => ui(&mut app, SandboxAction::SetPaused { paused: false }),
            _ => {}
        }
        step_fixed(&mut app, 1);
    }
    let history = app.world().resource::<WorldChecksum>().history().to_vec();
    (history, app)
}

/// A sandbox run replays bit-exact from its `.pingrec` without `--sandbox`,
/// and the focus position is in the checksum (a sub-cell pan, which moves no
/// window cell, still changes it).
#[test]
fn sandbox_runs_replay_and_the_focus_is_hashed() {
    let (a, app) = scripted_run(0.25);
    let (b, _) = scripted_run(0.25);
    assert_eq!(a.len(), 8);
    assert_eq!(a, b);
    let (c, _) = scripted_run(0.5);
    assert_eq!(a[..2], c[..2]);
    assert_ne!(a[2], c[2], "a sub-cell pan must change the checksum");

    let rec = recording(app.world());
    let mut play = launch(RuntimeMode::HeadlessCpu, false);
    let ticks = install_replay(&mut play, &rec).expect("install");
    step_fixed(&mut play, ticks);
    assert_eq!(state(&play), AppState::Sandbox);
    assert_eq!(
        rec.first_divergence(play.world().resource::<WorldChecksum>().history()),
        None
    );
}

// ---------------------------------------------------------------------------
// GPU (needs an adapter: PINGER_GPU_TESTS=1 scripts/check.sh)
// ---------------------------------------------------------------------------

/// `f16` bits to `f32` (the display texture is `rgba16float`).
fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1f);
    let frac = f32::from(bits & 0x3ff);
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 => f32::NAN,
        _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

#[derive(Resource, Default, Clone)]
struct ReadbackData(std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>);

/// Green persistence of every display texel (storage order), read back.
fn read_green(app: &mut App) -> Vec<f32> {
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    let image = app
        .world()
        .resource::<pinger::wave::WavePhosphorImage>()
        .0
        .clone();
    let slot = ReadbackData::default();
    let sink = slot.0.clone();
    let reader = app
        .world_mut()
        .spawn(Readback::texture(image))
        .observe(move |event: On<ReadbackComplete>| {
            *sink.lock().expect("lock") = Some(event.data.clone());
        })
        .id();
    for _ in 0..20 {
        step_fixed(app, 1);
        if let Some(bytes) = slot.0.lock().expect("lock").take() {
            app.world_mut().despawn(reader);
            return bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|t| f16_to_f32(u16::from_le_bytes([t[0], t[1]])))
                .collect();
        }
    }
    panic!("display texture readback never completed");
}

/// Water cells along a wall within 80 m of START, and how many of them glow
/// above `0.05` in `green_at`.
fn walls_near_start_lit(green_at: impl Fn(CellCoord) -> f32) -> (usize, usize) {
    let world = test_cavern();
    let solid = |c: CellCoord| world(c).density >= 128;
    let s = TestCavern::START.0;
    let mut wall = 0;
    let mut lit = 0;
    for y in s.y - 80..=s.y + 80 {
        for x in s.x - 80..=s.x + 80 {
            let c = CellCoord::new(x, y);
            if (c.0 - s).length_squared() > 80 * 80 || solid(c) {
                continue;
            }
            let edge = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(dx, dy)| solid(CellCoord::new(x + dx, y + dy)));
            if edge {
                wall += 1;
                if green_at(c) > 0.05 {
                    lit += 1;
                }
            }
        }
    }
    (wall, lit)
}

/// Phase-1 agent gate (CPU side, P1-12): in `headless-cpu`, a Pulse fired
/// through `PendingCommands` in the sandbox lights the cavern walls around
/// the start in the CPU backend's phosphor field (same criterion as the GPU
/// test below).
#[test]
fn cpu_sandbox_pulse_lights_the_walls_near_start() {
    let mut app = launch(RuntimeMode::HeadlessCpu, true);
    enter(&mut app);
    let field = app.world().resource::<PhosphorField>();
    assert!(
        field.texels().iter().all(|t| t.green == 0.0),
        "lit before any ping"
    );

    ping(&mut app, PingKind::Pulse);
    step_fixed(&mut app, 80);
    let field = app.world().resource::<PhosphorField>();
    assert_eq!(
        field.origin(),
        WaveWindow::origin_for(TestCavern::START.center(), 512)
    );
    let (wall, lit) = walls_near_start_lit(|c| field.green_at(c));
    let peak = field.texels().iter().fold(0.0f32, |m, t| m.max(t.green));
    eprintln!("sandbox cpu: {lit} of {wall} wall cells within 80 m lit, peak {peak}");
    assert!(wall > 100, "the fixture has walls near START ({wall})");
    assert!(
        lit * 2 > wall,
        "only {lit} of {wall} wall cells near START lit"
    );

    // P1-13: the scope observation (what an agent gets) shows the same
    // walls: the pixels over the wall cells near START are lit, and the
    // corners of the window, beyond the Pulse's reach, are dark.
    app.world_mut().insert_resource(ScopeCapture::Once);
    step_fixed(&mut app, 1);
    let obs = app
        .world()
        .resource::<LatestScope>()
        .0
        .clone()
        .expect("scope observation on the CPU backend");
    assert_eq!(obs.size, 128);
    let field = app.world().resource::<PhosphorField>();
    let wall_px = std::cell::RefCell::new(std::collections::BTreeSet::new());
    walls_near_start_lit(|c| {
        if let Some(p) = obs.pixel_of(c) {
            wall_px.borrow_mut().insert((p.x, p.y));
        }
        field.green_at(c)
    });
    let wall_px = wall_px.into_inner();
    let lit_px = wall_px
        .iter()
        .filter(|&&(x, y)| obs.green_at(x, y).is_some_and(|g| g > 0))
        .count();
    eprintln!(
        "sandbox scope: {lit_px} of {} wall pixels near START lit",
        wall_px.len()
    );
    assert!(wall_px.len() > 25, "{} wall pixels", wall_px.len());
    assert!(
        lit_px * 10 > wall_px.len() * 9,
        "only {lit_px} of {} wall pixels near START lit",
        wall_px.len()
    );
    // Far regions: every pixel whose cells are all > 180 m from START is
    // dark (the disc reaches 220 m; the Pulse has gone ~120 m).
    let centre = obs.geometry.centre.as_vec2();
    let start = TestCavern::START.center();
    let k = obs.cells_per_px();
    let half = obs.geometry.span_cells * 0.5;
    let mut far = 0;
    for y in 0..obs.size {
        for x in 0..obs.size {
            // North-up: column x spans x·k.., row y spans half − (y+1)·k.. from the centre.
            let lo = centre + Vec2::new(x as f32 * k - half, half - (y + 1) as f32 * k);
            let nearest = start.clamp(lo, lo + Vec2::splat(k));
            if nearest.distance(start) > 180.0 {
                far += 1;
                assert_eq!(obs.green_at(x, y), Some(0), "far pixel ({x}, {y}) lit");
            }
        }
    }
    assert!(far > 1000, "{far} far pixels");
}

/// Phase-1 agent gate (GPU side): in `headless-gpu`, a Pulse fired through
/// `PendingCommands` in the sandbox lights the cavern walls around the start
/// (the water cells along the rock face, Q12) on the phosphor display.
#[test]
#[ignore = "needs a GPU"]
fn gpu_sandbox_pulse_lights_the_walls_near_start() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let built = catch_unwind(AssertUnwindSafe(|| launch(RuntimeMode::HeadlessGpu, true)));
    let mut app = match built {
        Ok(app)
            if app
                .world()
                .contains_resource::<bevy::render::renderer::RenderDevice>() =>
        {
            app
        }
        _ => {
            eprintln!("gpu_sandbox_pulse_lights_the_walls_near_start: no GPU adapter; skipped");
            return;
        }
    };
    enter(&mut app);
    let n = 512u32;
    let dark = read_green(&mut app);
    assert!(dark.iter().all(|&g| g == 0.0), "lit before any ping");

    ping(&mut app, PingKind::Pulse);
    // ~1.3 s: the Pulse reaches ~120 m at 90 m/s and back.
    step_fixed(&mut app, 80);
    let green = read_green(&mut app);
    let origin = app.world().resource::<WaveWindow>().origin;
    assert_eq!(
        origin,
        WaveWindow::origin_for(TestCavern::START.center(), n)
    );

    // Water cells along a wall within 80 m of START.
    let (wall, lit) = walls_near_start_lit(|c| green[c.toroidal_index(n)]);
    let peak = green.iter().fold(0.0f32, |m, &g| m.max(g));
    eprintln!("sandbox gpu: {lit} of {wall} wall cells within 80 m lit, peak {peak}");
    assert!(wall > 100, "the fixture has walls near START ({wall})");
    assert!(
        lit * 2 > wall,
        "only {lit} of {wall} wall cells near START lit"
    );
}

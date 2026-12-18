//! P1-08b: the sandbox scene, driven headlessly through `build_app` and
//! `PendingCommands` only (the phase-1 agent gate).
//!
//! The `gpu_` tests fire a ping in `headless-gpu`: one reads the phosphor
//! display texture back, one takes the agent's screenshot observation (P1-14)
//! and finds the walls near the start lit on it, and one checks that the GPU
//! screenshot and the `headless-cpu` scope observation agree.

use bevy::prelude::*;
use pinger::command::{PendingCommands, RecordedCommands};
use pinger::crt::{CrtLayout, CrtTuning};
use pinger::determinism::{ChecksumSettings, WorldChecksum, install_replay, recording};
use pinger::perception::{
    LatestScope, LatestScreenshot, SCREENSHOT_LAG_TICKS, ScopeCapture, ScreenshotCapture,
    ScreenshotObservation,
};
use pinger::runtime::RuntimeMode;
use pinger::sandbox::{SANDBOX_SELECT_ID, SandboxFocus};
use pinger::testing::{headless_app_with, run_until, sim_tick, step_fixed};
use pinger::tuning::Tuned;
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
            kind: PingKind::Sweep,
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
// The CPU phosphor field and the scope observation after a ping:
// `cpu_sandbox_pulse_lights_the_walls_near_start` (P1-12, P1-13); the GPU
// screenshot observation: `gpu_agent_gate_screenshot_shows_the_lit_walls`,
// and the two compared: `gpu_agent_gate_cpu_and_gpu_observations_agree` (P1-14).
#[test]
fn agent_gate_cpu_drives_the_sandbox_through_commands() {
    let mut app = launch(RuntimeMode::HeadlessCpu, true);
    enter(&mut app);
    let start = TestCavern::START.center();

    // 1 / 2 / 3: Tick, Sweep, ping from the focus, this tick.
    let substep = clock(&app).substep;
    ping(&mut app, PingKind::Tick);
    ping(&mut app, PingKind::Sweep);
    ping(&mut app, PingKind::Sweep);
    step_fixed(&mut app, 1);
    let pings = app.world().resource::<PendingEmissions>().pings.clone();
    let kinds: Vec<_> = pings.iter().map(|p| p.kind()).collect();
    assert_eq!(
        kinds,
        [
            waveform::PingKind::Tick,
            waveform::PingKind::Sweep,
            waveform::PingKind::Sweep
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

    // LMB: a ping at a point.
    let target = Vec2::new(300.5, 240.5);
    ui(
        &mut app,
        SandboxAction::PingAt {
            kind: PingKind::Sweep,
            x_m: target.x,
            y_m: target.y,
        },
    );
    step_fixed(&mut app, 1);
    let at = app.world().resource::<PendingEmissions>();
    assert_eq!(at.fired, 4);
    let last = at.pings.last().expect("ping_at queued");
    assert_eq!(last.kind(), waveform::PingKind::Sweep);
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
    // At least one substep per tick (1.875 at the default 90 m/s, Courant 0.8).
    assert!(clock(&app).substep >= frozen.substep + 23 + 10);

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
                    kind: PingKind::Sweep,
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

/// Phase-1 agent gate (CPU side, P1-12): in `headless-cpu`, a ping fired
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

    ping(&mut app, PingKind::Sweep);
    // 80 ticks (1.33 s): at 90 m/s the ping has gone ~120 m (its open-water
    // reach is ~130 m, P1-17).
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
    // corners of the window, beyond the ping's reach, are dark.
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
    // dark (the disc reaches 220 m; the ping has gone ~120 m in 80 ticks).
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

/// Phase-1 agent gate (GPU side): in `headless-gpu`, a ping fired through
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

    ping(&mut app, PingKind::Sweep);
    // 80 ticks (1.33 s): at 90 m/s the ping has gone ~120 m (its open-water
    // reach is ~130 m, P1-17).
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

// ---------------------------------------------------------------------------
// Phase-1 agent gate, GPU half (P1-14): the screenshot observation
// ---------------------------------------------------------------------------

/// A `headless-gpu` sandbox app (GPU wave backend), entered, or `None`
/// without an adapter.
fn gpu_sandbox(name: &str, crt: Option<CrtTuning>) -> Option<App> {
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
            eprintln!("{name}: no GPU adapter; skipped");
            return None;
        }
    };
    if let Some(crt) = crt {
        app.world_mut().insert_resource(Tuned(crt));
    }
    enter(&mut app);
    Some(app)
}

/// Ask for the screen of the next tick and step until it has arrived (the
/// documented lag). Returns the observation's tick and the screenshot.
fn screenshot(app: &mut App) -> (u64, ScreenshotObservation) {
    app.world_mut().insert_resource(ScreenshotCapture::Once);
    step_fixed(app, 1);
    let shown = sim_tick(app);
    step_fixed(app, SCREENSHOT_LAG_TICKS);
    let shot = app
        .world()
        .resource::<LatestScreenshot>()
        .0
        .clone()
        .expect("screenshot arrived");
    assert_eq!(shot.tick, shown, "the screenshot shows the requested tick");
    (sim_tick(app), shot)
}

/// The screenshot as an agent receives it: in a JSON-lines `observation`,
/// base64 PNG, decoded back to RGB.
fn through_the_wire(now: u64, shot: &ScreenshotObservation) -> image::RgbImage {
    use pinger_agent_protocol::codec::{decode_line, encode_line};
    use pinger_agent_protocol::{Observation, Response};
    let line = encode_line(&Response::Observation(Box::new(
        Observation {
            tick: now,
            time_s: now as f64 / 60.0,
            screen: "sandbox".into(),
            screenshot: Some(shot.to_frame().expect("png")),
            ..Default::default()
        }
        .into(),
    )))
    .expect("encode");
    eprintln!(
        "screenshot observation: {} bytes of JSON for {}x{}",
        line.len(),
        shot.size.x,
        shot.size.y
    );
    let Response::Observation(obs) = decode_line::<Response>(&line).expect("decode") else {
        panic!("not an observation");
    };
    let frame = obs.fair.screenshot.expect("screenshot on the wire");
    assert_eq!(
        (frame.tick, frame.width, frame.height),
        (shot.tick, shot.size.x, shot.size.y)
    );
    image::load_from_memory_with_format(&frame.png, image::ImageFormat::Png)
        .expect("PNG")
        .into_rgb8()
}

/// Screen pixels (deduplicated) of the water cells along a wall within 80 m
/// of START, through the composite's own mapping (curvature included).
fn wall_pixels(layout: &CrtLayout) -> Vec<UVec2> {
    let px = std::cell::RefCell::new(std::collections::BTreeSet::new());
    walls_near_start_lit(|c| {
        if let Some(p) = layout.world_to_screen(c.center()) {
            px.borrow_mut().insert((p.x as u32, p.y as u32));
        }
        0.0
    });
    px.into_inner()
        .into_iter()
        .map(|(x, y)| UVec2::new(x, y))
        .collect()
}

/// The lit trace on screen: the palette's cyan-teal, bright
/// (the noise floor stays under 80 in `g`).
fn green_lit(p: &image::Rgb<u8>) -> bool {
    // The trace is cyan-teal (Q270): green and blue both well above red.
    let [r, g, b] = p.0;
    g >= 100 && u16::from(g) > 2 * u16::from(r) && u16::from(b) > 2 * u16::from(r)
}

/// Phase-1 agent gate (GPU half): in `headless-gpu`, a ping fired through
/// `PendingCommands` in the sandbox lights the cavern walls near START on the
/// agent's screenshot observation, the full CRT screen with every effect on,
/// received as a PNG in a JSON observation. The fathometer strip is black.
#[test]
#[ignore = "needs a GPU"]
fn gpu_agent_gate_screenshot_shows_the_lit_walls() {
    let Some(mut app) = gpu_sandbox("gpu_agent_gate_screenshot_shows_the_lit_walls", None) else {
        return;
    };
    assert_eq!(
        app.world().resource::<Tuned<CrtTuning>>().0,
        CrtTuning::default(),
        "effects on"
    );
    let (now, dark) = screenshot(&mut app);
    let dark = through_the_wire(now, &dark);

    // The long omni survey wavelet as the Tick (the Pulse until Q258):
    // scenario setup only, to light the whole scope.
    app.world_mut()
        .resource_mut::<pinger::tuning::Tuned<pinger_acoustics::waveform::PingTuning>>()
        .0
        .tick = pinger_acoustics::waveform::PingSpec::SURVEY;
    ping(&mut app, PingKind::Tick);
    // 80 ticks (1.33 s): at 90 m/s the ping has gone ~120 m (its open-water
    // reach is ~130 m, P1-17).
    step_fixed(&mut app, 80);
    let (now, shot) = screenshot(&mut app);
    let img = through_the_wire(now, &shot);
    assert_eq!(img.dimensions(), (960, 540));

    let layout = *app.world().resource::<CrtLayout>();
    let crt = app.world().resource::<Tuned<CrtTuning>>().0;
    assert_eq!(layout.viewport, Vec2::new(960.0, 540.0));
    let wall = wall_pixels(&layout);
    let lit = |img: &image::RgbImage| {
        wall.iter()
            .filter(|p| green_lit(img.get_pixel(p.x, p.y)))
            .count()
    };
    let (lit_before, lit_after) = (lit(&dark), lit(&img));
    // The fathometer strip (right of the scope tube) is black, before and after.
    let strip = (960.0 * crt.scope_fraction).ceil() as u32 + 1;
    let strip_max = |img: &image::RgbImage| {
        (0..540)
            .flat_map(|y| (strip..960).map(move |x| (x, y)))
            .map(|(x, y)| img.get_pixel(x, y).0.into_iter().max().unwrap_or(0))
            .max()
            .unwrap_or(0)
    };
    eprintln!(
        "sandbox screenshot: {lit_after} of {} wall pixels near START lit at tick {} ({lit_before} before the ping); strip max {}",
        wall.len(),
        shot.tick,
        strip_max(&img)
    );
    assert!(wall.len() > 200, "{} wall pixels", wall.len());
    assert!(
        lit_before * 50 < wall.len(),
        "{lit_before} lit before any ping"
    );
    assert!(
        lit_after * 10 > wall.len() * 9,
        "only {lit_after} of {} wall pixels near START lit",
        wall.len()
    );
    assert_eq!(strip_max(&dark), 0, "fathometer strip must be black");
    assert_eq!(strip_max(&img), 0, "fathometer strip must be black");
}

/// Phase-1 agent gate ("CPU and GPU observations agree"): the same commands
/// in `headless-cpu` (CPU wave backend, the P1-13 scope observation: 128²,
/// max-pooled, quantised) and in `headless-gpu` (GPU wave backend, the
/// screenshot with `CrtTuning::effects_off`), at the same tick. The
/// screenshot is pooled onto the observation's pixels the same way (max of
/// the green of every screen pixel whose cell falls in the pixel, through the
/// composite's mapping) and compared with the observation's raster (the CRT
/// tone curve, P1-13), in sRGB green bytes.
#[test]
#[ignore = "needs a GPU"]
fn gpu_agent_gate_cpu_and_gpu_observations_agree() {
    use pinger::crt::mapping::{ppi_offset, scope_coords};
    let name = "gpu_agent_gate_cpu_and_gpu_observations_agree";
    let crt = CrtTuning::default().effects_off();
    let Some(mut gpu) = gpu_sandbox(name, Some(crt)) else {
        return;
    };
    let mut cpu = launch(RuntimeMode::HeadlessCpu, true);
    enter(&mut cpu);
    assert_eq!(sim_tick(&cpu), sim_tick(&gpu));
    for app in [&mut cpu, &mut gpu] {
        // The long omni survey wavelet as the Tick (the Pulse until Q258):
        // scenario setup only, to light the whole scope.
        app.world_mut()
            .resource_mut::<pinger::tuning::Tuned<pinger_acoustics::waveform::PingTuning>>()
            .0
            .tick = pinger_acoustics::waveform::PingSpec::SURVEY;
        ping(app, PingKind::Tick);
        // ~120 m at 90 m/s.
        step_fixed(app, 80);
    }
    cpu.world_mut().insert_resource(ScopeCapture::Once);
    step_fixed(&mut cpu, 1);
    let obs = cpu
        .world()
        .resource::<LatestScope>()
        .0
        .clone()
        .expect("CPU scope observation");
    let (_, shot) = screenshot(&mut gpu);
    assert_eq!(obs.tick, shot.tick, "same tick");
    assert!(
        gpu.world().resource::<LatestScope>().0.is_none(),
        "the GPU backend has no CPU scope"
    );

    let layout = *gpu.world().resource::<CrtLayout>();
    let size = shot.size;
    assert_eq!(layout.viewport, size.as_vec2());
    let aspect = layout.aspect();
    // The green each world cell shows on screen (max over its screen pixels;
    // at ~1.2 px per cell every cell inside the PPI has at least one).
    let mut shown = std::collections::BTreeMap::<(i32, i32), u8>::new();
    for y in 0..size.y {
        for x in 0..size.x {
            let uv = (Vec2::new(x as f32, y as f32) + 0.5) / size.as_vec2();
            let Some(c) = scope_coords(uv, layout.scope_fraction) else {
                continue;
            };
            let Some(off) = ppi_offset(c, aspect, layout.ppi_radius, layout.view_cells, 0.0) else {
                continue;
            };
            let cell = layout.origin.0 + (layout.view_centre + off).floor().as_ivec2();
            let g = shot.pixel(x, y).expect("in the image")[1];
            let m = shown.entry((cell.x, cell.y)).or_insert(g);
            *m = (*m).max(g);
        }
    }
    // Pool the screen onto the observation's pixels exactly as the
    // observation pools the phosphor (P1-13: max over the cells under an
    // `s × s` grid of sample points per pixel, north-up).
    let n = obs.size as usize;
    let k = obs.cells_per_px();
    let s = k.ceil() as i64;
    let step = obs.geometry.span_cells / (2 * i64::from(obs.size) * s) as f32;
    let offset =
        |x: u32, a: i64| (2 * (i64::from(x) * s + a) + 1 - i64::from(obs.size) * s) as f32 * step;
    let pooled_at = |px: u32, py: u32| -> Option<u8> {
        let mut m: Option<u8> = None;
        for b in 0..s {
            for a in 0..s {
                let v = Vec2::new(offset(px, a), -offset(py, b));
                let cell = obs.geometry.centre + v.floor().as_ivec2();
                let g = *shown.get(&(cell.x, cell.y))?;
                m = Some(m.map_or(g, |m| m.max(g)));
            }
        }
        m
    };
    let raster = obs.raster_rgb(&crt);
    let half = obs.size as f32 * 0.5;
    let (mut compared, mut lit, mut sum, mut worst, mut flips) = (0u64, 0u64, 0u64, 0u8, 0u64);
    let mut diffs = Vec::new();
    for py in 0..obs.size {
        for px in 0..obs.size {
            // Inside 90 % of the disc: the rim pixels are partly outside it.
            let r = (Vec2::new(px as f32, py as f32) + 0.5 - half).length();
            if r > 0.9 * half {
                continue;
            }
            let i = py as usize * n + px as usize;
            let gpu_g = pooled_at(px, py).expect("every inner pixel's cells are on screen");
            let cpu_g = raster[i * 3 + 1];
            let d = cpu_g.abs_diff(gpu_g);
            compared += 1;
            sum += u64::from(d);
            worst = worst.max(d);
            diffs.push(d);
            if cpu_g > 40 || gpu_g > 40 {
                lit += 1;
            }
            // Lit on one side, dark on the other.
            if (cpu_g >= 64 && gpu_g <= 16) || (gpu_g >= 64 && cpu_g <= 16) {
                flips += 1;
            }
        }
    }
    diffs.sort_unstable();
    let pct = |q: f64| diffs[((diffs.len() - 1) as f64 * q) as usize];
    let mean = sum as f64 / compared as f64;
    eprintln!(
        "cpu scope vs gpu screenshot at tick {}: {compared} pixels, {lit} lit, mean |dg| {mean:.2}, p50 {} p90 {} p99 {} worst {worst}, lit/dark flips {flips}",
        obs.tick,
        pct(0.5),
        pct(0.9),
        pct(0.99)
    );
    // Tolerance: with one field (P1-13, `gpu_cpu_raster_matches_the_crt_composite`)
    // the raster and the composite differ by at most 2/255 (quantisation and
    // the f16 display texture); 2 more for the two solvers (GPU vs CPU wave
    // within the P1-09 parity tolerance). Measured: mean 0.14, worst 2, no flips.
    assert!(compared > 9_000, "{compared}");
    assert!(lit > 1_000, "the ping is on both ({lit})");
    assert!(mean < 0.5, "mean |dg| {mean}");
    assert!(worst <= 4, "worst |dg| {worst}");
    assert_eq!(flips, 0, "lit on one backend, dark on the other");
}

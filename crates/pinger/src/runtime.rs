//! Runtime modes (P0-08, ADR 0008 R5): one function builds the app for humans,
//! tests and agents alike.
//!
//! | Mode | Plugins |
//! |---|---|
//! | [`RuntimeMode::Windowed`] | `DefaultPlugins` (winit) + core + presentation + audio (+ dev) |
//! | [`RuntimeMode::HeadlessCpu`] | `MinimalPlugins` + `StatesPlugin` + core. No render, window or audio code runs. |
//! | [`RuntimeMode::HeadlessGpu`] | `DefaultPlugins` without winit, rendering offscreen into [`OffscreenTarget`], pumped by the caller |
//!
//! In both headless modes the harness owns time: one [`update_once`] is one
//! fixed tick. Plugins that need a window or renderer are only added when
//! [`RuntimeMode::renders`] says so; later plugins must follow the same rule.

use bevy::app::PluginsState;
use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::render_resource::{PollType, TextureFormat, TextureUsages};
use bevy::render::renderer::RenderDevice;
use bevy::state::app::StatesPlugin;
use bevy::time::TimeUpdateStrategy;
use bevy::window::{ExitCondition, WindowRef, WindowResolution};
use bevy::winit::WinitPlugin;
use pinger_core::Seed;

use pinger_agent_protocol::PingRec;

use crate::cli::LaunchOptions;
use crate::determinism::{WorldChecksum, install_replay, recording};
use crate::flow::FlowTuning;
use crate::sim::SimTick;
use crate::trench::{SectorChoice, SectorLoadMode};
use crate::tuning::{Tunable, Tuned, TuningDir, pin_tunable_text};
use crate::vessel::DiveTuning;
use crate::wave::backend::{run_label, wave_backend_of_label};
use crate::wave::{CpuWaveSettings, WaveBackend};
use crate::{PingerCorePlugin, PingerPresentationPlugin};

/// Which kind of process this is. Inserted as a resource so plugins can ask.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RuntimeMode {
    /// A window, real-time clock, audio: for humans.
    #[default]
    Windowed,
    /// No GPU, no window, no audio; CPU wave backend. Batches, CI, LLM agents.
    HeadlessCpu,
    /// Offscreen GPU rendering with the real shaders; no window or audio.
    HeadlessGpu,
}

impl RuntimeMode {
    /// No window; the caller pumps `update()` and owns time.
    pub fn is_headless(self) -> bool {
        !matches!(self, Self::Windowed)
    }

    /// A renderer exists (windowed or offscreen), so presentation plugins may be added.
    pub fn renders(self) -> bool {
        !matches!(self, Self::HeadlessCpu)
    }

    /// Short name, as used on the command line and in logs and replays.
    pub fn label(self) -> &'static str {
        match self {
            Self::Windowed => "windowed",
            Self::HeadlessCpu => "headless-cpu",
            Self::HeadlessGpu => "headless-gpu",
        }
    }
}

/// This app plays a replay (`--replay`, the viewer, an export): the rules
/// read the recorded commands only, so no human input plugin is built, and
/// the replay's tunables stay in force (no hot reload).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReplayRun;

/// The run seed from `--seed`; all run randomness derives from it.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunSeed(pub Seed);

/// Default window size (logical pixels) in `windowed` mode.
pub const WINDOW_SIZE: UVec2 = UVec2::new(1600, 900);

/// Default size of the offscreen render target in `headless-gpu` mode, and so
/// of its screenshots (P1-14). `--screen-size` changes it.
pub const DEFAULT_SCREEN_SIZE: UVec2 = UVec2::new(960, 540);

/// Largest `--screen-size` side accepted (wgpu's guaranteed 2D texture limit).
pub const MAX_SCREEN_SIDE: u32 = 8192;

/// The image every camera renders into in `headless-gpu` mode: the screen a
/// human would see, which [`crate::perception::screenshot`] reads back.
///
/// `Rgba8UnormSrgb` with `COPY_SRC`, so `Readback::texture(image)` works on it.
#[derive(Resource, Debug, Clone)]
pub struct OffscreenTarget {
    /// The render target image (render world only: no main-world pixels).
    pub image: Handle<Image>,
    /// Its size in pixels (`--screen-size`, default [`DEFAULT_SCREEN_SIZE`]).
    pub size: UVec2,
}

/// The most game time one frame of the browser version catches up on (Q329).
/// Everything there runs on one thread: below 20 frames a second the game
/// slows down, instead of falling further behind with every frame.
#[cfg(target_arch = "wasm32")]
const WEB_MAX_FRAME: std::time::Duration = std::time::Duration::from_millis(50);

/// Build the app for `opts.mode`. Headless apps must then go through
/// [`HeadlessRunner`] (or [`prepare_manual`] + [`update_once`]); windowed apps call `run()`.
///
/// # Panics
/// If `opts` asks for a wave backend the mode cannot run (`--wave-backend gpu`
/// in `headless-cpu`); [`LaunchOptions::parse`] rejects that already.
pub fn build_app(opts: &LaunchOptions) -> App {
    let mode = opts.mode;
    let backend = match opts.wave_backend() {
        Ok(b) => b,
        Err(err) => panic!("build_app: {err}"),
    };
    let mut app = App::new();
    match mode {
        RuntimeMode::Windowed => {
            app.insert_resource(ClearColor(Color::BLACK))
                .add_plugins(windowed_plugins(opts.screen_size))
                .add_plugins(crate::window::GameWindowPlugin {
                    fixed_size: opts.screen_size.is_some(),
                });
        }
        RuntimeMode::HeadlessCpu => {
            app.add_plugins((MinimalPlugins, StatesPlugin));
        }
        RuntimeMode::HeadlessGpu => {
            app.insert_resource(ClearColor(Color::BLACK))
                .add_plugins(offscreen_plugins())
                .add_plugins(OffscreenPlugin {
                    size: opts.screen_size.unwrap_or(DEFAULT_SCREEN_SIZE),
                });
        }
    }
    if mode.is_headless() {
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
    }
    #[cfg(target_arch = "wasm32")]
    app.world_mut()
        .resource_mut::<Time<Virtual>>()
        .set_max_delta(WEB_MAX_FRAME);
    if let Some(dir) = &opts.tunables {
        let dir = std::env::current_dir()
            .map(|cwd| cwd.join(dir))
            .unwrap_or_else(|_| dir.clone());
        app.insert_resource(TuningDir(dir));
    }
    if opts.replay.is_some() {
        app.insert_resource(ReplayRun);
    }
    app.insert_resource(sector_load_mode(opts));
    if opts.touch {
        app.insert_resource(crate::touch::TouchControls::shown());
    }
    app.insert_resource(mode)
        .insert_resource(RunSeed(Seed(opts.seed)))
        .insert_resource(backend)
        .insert_resource(CpuWaveSettings {
            threads: opts.wave_threads.unwrap_or(0),
            ..default()
        })
        .add_plugins(PingerCorePlugin);
    if opts.sandbox {
        app.insert_resource(crate::sandbox::EnterSandboxOnTitle);
    }
    if opts.dive {
        app.insert_resource(crate::vessel::EnterDiveOnTitle);
    }
    if let Some(sector) = opts.sector
        && let Err(err) = pin_sector(app.world_mut(), sector)
    {
        error!("--sector: {err}");
    }
    if opts.demo
        && let Err(err) = pin_demo(app.world_mut())
    {
        error!("--demo: {err}");
    }
    if mode.renders() {
        app.add_plugins(PingerPresentationPlugin);
    }
    // Audio presents only and never runs headless (P5-01, ADR 0008).
    if crate::audio::audio_enabled(opts) {
        app.add_plugins(crate::audio::PingerAudioPlugin {
            audio_test: opts.audio_test,
            bearing_test: opts.audio_bearing_test,
            ..default()
        });
    }
    #[cfg(feature = "dev")]
    if mode == RuntimeMode::Windowed {
        app.add_plugins(crate::dev::DevPlugin);
    }
    // Playtest telemetry (P6-05): the windowed game records the player's
    // session only when asked (`--record-dir`, opt-in, local files only).
    if let Some(dir) = crate::telemetry::record::human_recording_dir(opts) {
        app.add_plugins(crate::telemetry::record::HumanRecordingPlugin {
            dir: dir.to_path_buf(),
        });
    }
    // The player's settings file (P6-04): only the windowed game and
    // `--settings` read one.
    crate::settings::store::install(&mut app, opts);
    // The campaign save (Q248): queued as a command for the first tick.
    crate::campaign::store::install(&mut app, opts);
    // Performance and soak log (P6-07): measures only, never feeds back.
    // Pacing first, so the perf log's frame starts after the sleep.
    if let Some(hz) = opts.pace_hz.filter(|_| mode.is_headless()) {
        app.add_plugins(crate::perf::PacePlugin { hz });
    }
    if let Some(path) = &opts.perf_log {
        app.add_plugins(crate::perf::PerfLogPlugin { path: path.clone() });
    }
    app
}

/// How a generated sector is made in a run of `opts`: off the main thread
/// (the fixed clock held) only in the windowed game; everywhere else (headless,
/// agents, replays and the replay viewer) between ticks
/// ([`crate::trench::sector`]).
pub fn sector_load_mode(opts: &LaunchOptions) -> SectorLoadMode {
    if opts.mode == RuntimeMode::Windowed && opts.replay.is_none() {
        SectorLoadMode::Async
    } else {
        SectorLoadMode::Sync
    }
}

/// Pin `flow.ron` to the browser edition for this run (`--demo`, Q338): the
/// campaign's first dive only, and it can be tried again.
pub fn pin_demo(world: &mut World) -> Result<(), String> {
    let mut flow = world
        .get_resource::<Tuned<FlowTuning>>()
        .map(|t| t.0)
        .unwrap_or_default();
    flow.demo_sectors = 1;
    flow.loss_ends_campaign = false;
    let text = ron::ser::to_string_pretty(&flow, ron::ser::PrettyConfig::default())
        .map_err(|e| e.to_string())?;
    pin_tunable_text(world, FlowTuning::NAME, &text)
}

/// Pin `dive.ron`'s `sector` to `sector` for this run (`--sector`): the
/// tunable's text in force (recorded and hashed) says it, so a recording
/// replays the same sector.
pub fn pin_sector(world: &mut World, sector: SectorChoice) -> Result<(), String> {
    let mut dive = world
        .get_resource::<Tuned<DiveTuning>>()
        .map(|d| d.0)
        .unwrap_or_default();
    dive.sector = sector;
    let text = ron::ser::to_string_pretty(&dive, ron::ser::PrettyConfig::default())
        .map_err(|e| e.to_string())?;
    pin_tunable_text(world, DiveTuning::NAME, &text)
}

/// `screen_size` (`--screen-size`) asks for exactly that many physical
/// pixels (scale factor 1), the size a `headless-gpu` screenshot of the same
/// size is laid out for; otherwise [`WINDOW_SIZE`] logical pixels.
fn windowed_plugins(screen_size: Option<UVec2>) -> impl PluginGroup {
    let resolution = match screen_size {
        Some(size) => WindowResolution::from(size).with_scale_factor_override(1.0),
        None => WINDOW_SIZE.into(),
    };
    DefaultPlugins
        .set(WindowPlugin {
            primary_window: Some(Window {
                title: "PINGER".into(),
                name: Some(crate::window::APP_ID.into()),
                // In a browser (Q329): the page's canvas, at the page's size.
                canvas: Some("#game".into()),
                fit_canvas_to_parent: true,
                resolution,
                ..default()
            }),
            ..default()
        })
        // The CRT look is built from crisp texels; never filter them.
        .set(ImagePlugin::default_nearest())
}

fn offscreen_plugins() -> impl PluginGroup {
    let plugins = DefaultPlugins
        // Bevy expects WindowPlugin to exist even with no windows.
        .set(WindowPlugin {
            primary_window: None,
            exit_condition: ExitCondition::DontExit,
            ..default()
        })
        // Every pipeline is ready on the first frame, so frame N is reproducible.
        .set(RenderPlugin {
            synchronous_pipeline_compilation: true,
            ..default()
        })
        .set(ImagePlugin::default_nearest())
        // We own the update loop.
        .disable::<WinitPlugin>();
    // An agent server (P2-15) installs the process logger once and builds a
    // game per session; another LogPlugin could only complain that one is set.
    if bevy::log::tracing::dispatcher::has_been_set() {
        plugins.disable::<bevy::log::LogPlugin>()
    } else {
        plugins
    }
}

/// Creates [`OffscreenTarget`] and points every camera that would render to
/// the (absent) primary window at it.
struct OffscreenPlugin {
    size: UVec2,
}

impl Plugin for OffscreenPlugin {
    fn build(&self, app: &mut App) {
        let mut image = Image::new_target_texture(
            self.size.x,
            self.size.y,
            TextureFormat::Rgba8UnormSrgb,
            None,
        );
        // Screenshots read it back (`Readback::texture` copies texture → buffer).
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        image.asset_usage = RenderAssetUsages::RENDER_WORLD;
        let handle = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.insert_resource(OffscreenTarget {
            image: handle,
            size: self.size,
        })
        .add_observer(retarget_camera);
    }
}

/// A camera spawned with the default target (the primary window, which does
/// not exist offscreen) renders into [`OffscreenTarget`] instead. Cameras that
/// chose their own target (an image, another window, a texture view) keep it.
fn retarget_camera(
    add: On<Add<Camera>>,
    targets: Query<&RenderTarget>,
    target: Res<OffscreenTarget>,
    mut commands: Commands,
) {
    if !targets
        .get(add.entity)
        .is_ok_and(|t| matches!(t, RenderTarget::Window(WindowRef::Primary)))
    {
        return;
    }
    commands
        .entity(add.entity)
        .insert(RenderTarget::from(target.image.clone()));
}

/// Finish plugin setup for an app that is pumped manually instead of `run()`.
/// Idempotent.
pub fn prepare_manual(app: &mut App) {
    if app.plugins_state() == PluginsState::Cleaned {
        return;
    }
    while app.plugins_state() == PluginsState::Adding {
        #[cfg(not(target_arch = "wasm32"))]
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
}

/// One `update()`; in `headless-gpu` mode also waits for the GPU to finish the frame.
pub fn update_once(app: &mut App) {
    app.update();
    if let Some(device) = app.world().get_resource::<RenderDevice>()
        && let Err(err) = device.wgpu_device().poll(PollType::Wait {
            submission_index: None,
            timeout: None,
        })
    {
        error!("GPU poll failed: {err}");
    }
}

/// Drives a headless app tick by tick.
pub struct HeadlessRunner {
    app: App,
}

impl HeadlessRunner {
    /// Take ownership of a built headless app and finish its setup.
    pub fn new(mut app: App) -> Self {
        prepare_manual(&mut app);
        Self { app }
    }

    /// Advance exactly `n` fixed ticks, or fewer if the app asks to exit
    /// or a menu holds the clock ([`crate::flow::menu`], P6-04: then one
    /// update runs, which handles the menu's commands, and no tick, unless
    /// that update closed the menu). Returns the exit request, if any.
    pub fn step(&mut self, n: u64) -> Option<AppExit> {
        let target = self.tick() + n;
        let mut stalled = 0;
        while self.tick() < target {
            let before = self.tick();
            update_once(&mut self.app);
            if let Some(exit) = self.app.should_exit() {
                return Some(exit);
            }
            if self.tick() == before && crate::flow::clock_held(self.app.world()) {
                return None;
            }
            // The very first update only starts the clock; more than that is a bug.
            stalled = if self.tick() == before {
                stalled + 1
            } else {
                0
            };
            assert!(stalled < 3, "fixed loop stalled at tick {before}");
        }
        None
    }

    /// Fixed ticks completed so far.
    pub fn tick(&self) -> u64 {
        self.app.world().resource::<SimTick>().0
    }

    /// The app, for inspection.
    pub fn app(&self) -> &App {
        &self.app
    }

    /// The app, for injecting commands or resources.
    pub fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }
}

/// Run a headless process to completion as described by `opts` (the `pinger --headless` entry point).
/// With `--agent` it serves agent sessions instead ([`crate::agent::transport::run_agent`]).
///
/// stdout gets one machine-readable result line; diagnostics go to stderr.
/// Exit codes: 0 success, 1 replay divergence or failed write, 2 bad input.
pub fn run_headless(opts: &LaunchOptions) -> AppExit {
    if opts.agent.is_some() {
        return crate::agent::transport::run_agent(opts);
    }
    if opts.export.is_some() {
        return crate::viewer::export::run_export(opts);
    }
    if opts.summary.is_some() {
        return crate::telemetry::summary::run_summary(opts);
    }
    let replay = match &opts.replay {
        None => None,
        Some(path) => match PingRec::load(path) {
            Ok(rec) => Some(rec),
            Err(err) => {
                eprintln!("pinger: cannot read replay {}: {err}", path.display());
                return AppExit::from_code(2);
            }
        },
    };
    let mut opts = opts.clone();
    if let Some(rec) = &replay {
        opts.seed = rec.header.seed;
        // Checksums depend on the wave backend: replay on the recorded one
        // unless the command line picks one.
        if opts.wave_backend.is_none()
            && let Some(b) = wave_backend_of_label(&rec.header.backend)
            && WaveBackend::resolve(opts.mode, Some(b)).is_ok()
        {
            opts.wave_backend = Some(b);
        }
        let here = match opts.wave_backend() {
            Ok(b) => run_label(opts.mode, b),
            Err(err) => {
                eprintln!("pinger: {err}");
                return AppExit::from_code(2);
            }
        };
        if rec.header.backend != here {
            eprintln!(
                "pinger: warning: replay was recorded on {}, playing on {here}",
                rec.header.backend,
            );
        }
    }

    let mut app = build_app(&opts);
    if opts.mode == RuntimeMode::HeadlessCpu {
        // DefaultPlugins bring their own logger; MinimalPlugins do not. Logs go to stderr.
        app.add_plugins(bevy::log::LogPlugin::default());
    }
    let ticks = match &replay {
        Some(rec) => match install_replay(&mut app, rec) {
            Ok(ticks) => ticks,
            Err(err) => {
                eprintln!("pinger: cannot apply replay: {err}");
                return AppExit::from_code(2);
            }
        },
        None => opts.ticks.unwrap_or(0),
    };
    let mut runner = HeadlessRunner::new(app);
    let exit = runner.step(ticks).unwrap_or(AppExit::Success);
    let world = runner.app().world();
    let checksum = world.resource::<WorldChecksum>();
    println!(
        "mode={} seed={} ticks={} checksum={}",
        opts.mode.label(),
        opts.seed,
        runner.tick(),
        checksum.chain()
    );

    if let Some(path) = &opts.record
        && let Err(err) = recording(world).save(path)
    {
        eprintln!("pinger: cannot write replay {}: {err}", path.display());
        return AppExit::from_code(1);
    }
    if let Some(rec) = &replay {
        match rec.first_divergence(checksum.history()) {
            None => println!("replay ok checkpoints={}", rec.checkpoints.len()),
            Some((tick, want, got)) => {
                let got = got.map_or_else(|| "nothing".to_string(), |g| g.to_string());
                println!("replay diverged tick={tick} expected={want} got={got}");
                return AppExit::from_code(1);
            }
        }
    }
    exit
}

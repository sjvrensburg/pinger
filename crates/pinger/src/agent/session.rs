//! [`AgentSession`] (P2-14, ADR 0008 decision 2): the whole game, driven
//! in-process through commands, observed as data.
//!
//! ```no_run
//! use pinger::agent::{AgentSession, SessionConfig, SessionMode};
//! use pinger_agent_protocol::{PilotCommand, TrimSetting, UiCommand, WaitEvent};
//!
//! let mut s = AgentSession::new(SessionConfig::new(SessionMode::HeadlessCpu, 42))?;
//! s.act(UiCommand::Select { id: "dive".into() });
//! s.step(3);
//! assert_eq!(s.observe().screen, "dive");
//! s.act(PilotCommand { trim: TrimSetting::Negative, ..Default::default() });
//! let out = s.wait_until(WaitEvent::ArrivedAtDepth { depth_m: 3055.0, tolerance_m: 1.0 }, 120.0)?;
//! println!("{:?} after {} ticks: {:?}", out.result.stop, out.result.ticks, out.events);
//! s.save_replay("out/run.pingrec")?;
//! # Ok::<(), pinger::agent::SessionError>(())
//! ```
//!
//! # Time (ADR 0008 R6)
//! The simulation is paused between calls. Only [`step`](AgentSession::step),
//! the macros and [`reset`](AgentSession::reset) run it; one tick is one
//! fixed tick (60 per game second) on both backends.
//!
//! # Commands (ADR 0008 R1)
//! [`act`](AgentSession::act) writes the command stream the rules read
//! (`PendingCommands`, exactly as human input does). A [`PilotCommand`]'s
//! levers stay in force until the next pilot command; its `actions` fire on
//! the next tick only. [`UiCommand`]s go to the next tick. After a macro the
//! levers it set stay in force.
//!
//! # Macros and salient events
//! [`hold`](AgentSession::hold), [`wait_until`](AgentSession::wait_until) and
//! [`ping_and_listen`](AgentSession::ping_and_listen) run tick by tick and
//! return the [`GameEvent`]s that fired. After every tick they stop early:
//!
//! 1. `wait_until`: when its condition holds ([`MacroStop::UntilMet`]).
//!    State conditions (`arrived_at_depth`, `arrived_at_heading`,
//!    `ping_faded`) are also checked before the first tick, so a met
//!    condition returns at once; event conditions (`warning_raised`,
//!    `screen_changed`, `impact`, `heard_new_cue`) wait for a new event.
//! 2. any macro: when an event of a kind in the session's salient set fires
//!    ([`MacroStop::Salient`], default [`SalientEvent::ALL`]: screen changes,
//!    warnings, impacts, new heard cues (P3-10; not the sub's own sounds),
//!    the arm's results (Q311), and from phase 3 contacts).
//!
//! Otherwise they run their time out ([`MacroStop::Elapsed`]). The event that
//! stopped a macro is its `trigger`.
//!
//! # Observations
//! [`observe`](AgentSession::observe) takes `&self` and reads the world only
//! (see [`super::observe`]): it never changes the game. It returns the fair
//! [`Observation`]: what a player perceives. [`Channel::Oracle`] adds the
//! true state ([`oracle`](AgentSession::oracle), [`super::oracle`]), sent
//! beside the fair part ([`observe_msg`](AgentSession::observe_msg),
//! [`ObservationMsg`]); the channel is stamped into every observation and
//! replay.
//!
//! # Replays
//! [`save_replay`](AgentSession::save_replay) writes the run's `.pingrec`
//! (commands, checksums, tunables, channel, notes). `pinger --headless cpu
//! --replay FILE` reproduces its checksums bit for bit on the backend it was
//! recorded on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bevy::app::AppExit;
use bevy::prelude::*;
use pinger_acoustics::phosphor::PhosphorTuning;
use pinger_acoustics::timing::WaveTiming;
use pinger_agent_protocol::{
    Backend, Channel, Checkpoint, Checksum, GameEvent, GameEventKind, MacroAction, MacroResult,
    MacroStop, Note, ObsConfig, Observation, ObservationMsg, OracleObservation, PilotAction,
    PilotCommand, PingKind, PingRec, SalientEvent, UiCommand, WaitEvent,
};
use pinger_core::MaterialPalette;
use pinger_core::units::FIXED_TICK_HZ;

use super::events::{AgentEvents, AgentEventsPlugin};
use super::observe::{message, observation, the_sub};
use crate::cli::LaunchOptions;
use crate::command::PendingCommands;
use crate::crt::CrtTuning;
use crate::determinism::{WorldChecksum, recording};
use crate::perception::ScreenshotCapture;
use crate::runtime::{HeadlessRunner, RuntimeMode, build_app};
use crate::sim::SimTick;
use crate::tuning::{Tuned, apply_tunable_text};

/// Which headless runtime a session runs (ADR 0008 R5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SessionMode {
    /// No GPU: the CPU wave backend, bit-exact, many in parallel.
    #[default]
    HeadlessCpu,
    /// Offscreen GPU rendering: real shaders, screenshots. Needs a GPU.
    HeadlessGpu,
}

impl SessionMode {
    /// The runtime mode it builds.
    pub fn runtime(self) -> RuntimeMode {
        match self {
            Self::HeadlessCpu => RuntimeMode::HeadlessCpu,
            Self::HeadlessGpu => RuntimeMode::HeadlessGpu,
        }
    }
}

impl From<Backend> for SessionMode {
    fn from(b: Backend) -> Self {
        match b {
            Backend::Cpu => Self::HeadlessCpu,
            Backend::Gpu => Self::HeadlessGpu,
        }
    }
}

/// Everything that decides how a session starts.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionConfig {
    /// Headless CPU or GPU.
    pub mode: SessionMode,
    /// Run seed.
    pub seed: u64,
    /// Tunables directory (`--tunables`); `None`: `assets/tuning`.
    pub tunables_dir: Option<PathBuf>,
    /// Tunables overrides on top: file stem (`"wave"`) → RON text. Recorded
    /// in replays with everything else in force.
    pub tunables: BTreeMap<String, String>,
    /// Fair (default) or oracle.
    pub channel: Channel,
    /// What observations include.
    pub obs: ObsConfig,
    /// Event kinds that stop macros early.
    pub salient: Vec<SalientEvent>,
    /// CPU wave solver threads (`None`: all cores; 1 for one session per core).
    pub wave_threads: Option<usize>,
    /// Screenshot size in `headless-gpu` (`None`: 960×540).
    pub screen_size: Option<UVec2>,
    /// `--perf-log`: append the game's performance rows here (P6-07).
    pub perf_log: Option<PathBuf>,
    /// `--pace-hz`: cap the game's updates per wall-clock second (P6-07).
    pub pace_hz: Option<u32>,
}

impl SessionConfig {
    /// Defaults for `mode` and `seed`: fair channel, default observation and
    /// salient set, shipped tunables.
    pub fn new(mode: SessionMode, seed: u64) -> Self {
        Self {
            mode,
            seed,
            tunables_dir: None,
            tunables: BTreeMap::new(),
            channel: Channel::Fair,
            obs: ObsConfig::default(),
            salient: SalientEvent::default_set(),
            wave_threads: None,
            screen_size: None,
            perf_log: None,
            pace_hz: None,
        }
    }

    /// The same with `channel`.
    pub fn with_channel(mut self, channel: Channel) -> Self {
        self.channel = channel;
        self
    }

    /// The launch options of the app it builds.
    pub fn launch_options(&self) -> LaunchOptions {
        LaunchOptions {
            mode: self.mode.runtime(),
            seed: self.seed,
            tunables: self.tunables_dir.clone(),
            wave_threads: self.wave_threads,
            screen_size: self.screen_size,
            perf_log: self.perf_log.clone(),
            pace_hz: self.pace_hz,
            ..Default::default()
        }
    }
}

/// A session call failed.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// A tunables override did not apply.
    #[error("tunables: {0}")]
    Tunable(String),
    /// An argument is out of range (e.g. NaN seconds).
    #[error("bad argument: {0}")]
    BadArgument(String),
    /// Writing the replay failed.
    #[error("replay: {0}")]
    Replay(#[from] pinger_agent_protocol::PingRecError),
}

/// A command for [`AgentSession::act`].
#[derive(Debug, Clone, PartialEq)]
pub enum AgentCommand {
    /// New levers (held) and one-shot actions (next tick).
    Pilot(PilotCommand),
    /// A menu action (next tick).
    Ui(UiCommand),
}

impl From<PilotCommand> for AgentCommand {
    fn from(c: PilotCommand) -> Self {
        Self::Pilot(c)
    }
}

impl From<UiCommand> for AgentCommand {
    fn from(c: UiCommand) -> Self {
        Self::Ui(c)
    }
}

/// What a macro did: the events that fired while it ran (oldest first) and
/// how it ended.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroOutcome {
    /// Events of the ticks it ran.
    pub events: Vec<GameEvent>,
    /// Ticks run, why it stopped, and the event that stopped it.
    pub result: MacroResult,
}

/// One game, driven by an agent. See the [module docs](self).
pub struct AgentSession {
    config: SessionConfig,
    runner: HeadlessRunner,
    notes: Vec<Note>,
    exit: Option<AppExit>,
}

impl AgentSession {
    /// Build the game for `config`, paused at tick 0.
    pub fn new(config: SessionConfig) -> Result<Self, SessionError> {
        let runner = Self::build(&config)?;
        Ok(Self {
            config,
            runner,
            notes: Vec::new(),
            exit: None,
        })
    }

    fn build(config: &SessionConfig) -> Result<HeadlessRunner, SessionError> {
        if config.screen_size.is_some() && config.mode != SessionMode::HeadlessGpu {
            return Err(SessionError::BadArgument(
                "screen_size needs the GPU mode".into(),
            ));
        }
        let mut app = build_app(&config.launch_options());
        app.add_plugins(AgentEventsPlugin);
        for (name, text) in &config.tunables {
            apply_tunable_text(app.world_mut(), name, text).map_err(SessionError::Tunable)?;
        }
        if config.obs.screenshot && config.mode == SessionMode::HeadlessGpu {
            app.insert_resource(ScreenshotCapture::EveryTick);
        }
        Ok(HeadlessRunner::new(app))
    }

    /// Start over with the same configuration (a fresh game at tick 0; notes
    /// cleared).
    pub fn reset(&mut self) -> Result<(), SessionError> {
        self.reset_with(self.config.clone())
    }

    /// Start over with a new configuration. On error the old game is kept.
    pub fn reset_with(&mut self, config: SessionConfig) -> Result<(), SessionError> {
        self.runner = Self::build(&config)?;
        self.config = config;
        self.notes.clear();
        self.exit = None;
        Ok(())
    }

    /// The configuration in force.
    pub fn config(&self) -> &SessionConfig {
        &self.config
    }

    /// Replace the salient set (takes effect with the next macro).
    pub fn set_salient(&mut self, salient: Vec<SalientEvent>) {
        self.config.salient = salient;
    }

    /// Fixed ticks run so far.
    pub fn tick(&self) -> u64 {
        self.world().resource::<SimTick>().0
    }

    /// Game seconds run so far.
    pub fn time_s(&self) -> f64 {
        self.tick() as f64 / FIXED_TICK_HZ
    }

    /// The app asked to exit (no more ticks run).
    pub fn exited(&self) -> Option<&AppExit> {
        self.exit.as_ref()
    }

    /// The game world, read-only (tests, tools).
    pub fn world(&self) -> &World {
        self.runner.app().world()
    }

    /// The current fair observation (what a player perceives, on either
    /// channel). Never changes the game.
    pub fn observe(&self) -> Observation {
        observation(self.world(), self.config.channel, &self.config.obs)
    }

    /// The current observation as the session sends it: the fair part and,
    /// on the oracle channel only, the oracle part. Never changes the game.
    pub fn observe_msg(&self) -> ObservationMsg {
        message(self.world(), self.config.channel, &self.config.obs)
    }

    /// The current true world state ([`super::oracle`]), only on the oracle
    /// channel (`None` on the fair one). Never changes the game.
    pub fn oracle(&self) -> Option<OracleObservation> {
        (self.config.channel == Channel::Oracle)
            .then(|| super::oracle::oracle(self.world(), &self.config.obs))
    }

    /// Every event of the run so far, oldest first.
    pub fn events(&self) -> &[GameEvent] {
        self.world().resource::<AgentEvents>().all()
    }

    /// Set the commands for the next ticks (time does not advance).
    pub fn act(&mut self, cmd: impl Into<AgentCommand>) {
        let mut pending = self
            .runner
            .app_mut()
            .world_mut()
            .resource_mut::<PendingCommands>();
        match cmd.into() {
            AgentCommand::Pilot(c) => pending.set_pilot(c),
            AgentCommand::Ui(c) => pending.push_ui(c),
        }
    }

    /// The levers in force (what the next ticks run with).
    pub fn levers(&self) -> PilotCommand {
        self.world().resource::<PendingCommands>().levers().clone()
    }

    /// Run `ticks` fixed ticks with the current commands; returns their
    /// events. Fewer if the app exits, or if a menu holds the clock (the
    /// pause menu, P6-04: then one update handles the menu's commands and
    /// no tick runs unless they close it).
    pub fn step(&mut self, ticks: u64) -> Vec<GameEvent> {
        let start = self.event_count();
        for _ in 0..ticks {
            let before = self.tick();
            if !self.step_one() || self.tick() == before {
                break;
            }
        }
        self.events_since(start)
    }

    /// Hold `cmd` (its actions fire on the first tick) for `secs` game
    /// seconds, stopping early on a salient event. The levers stay set.
    pub fn hold(&mut self, cmd: PilotCommand, secs: f32) -> Result<MacroOutcome, SessionError> {
        let ticks = secs_to_ticks(secs)?;
        self.act(cmd);
        Ok(self.run(ticks, None))
    }

    /// Keep the current commands until `until` holds (see the
    /// [module docs](self#macros-and-salient-events)), a salient event fires,
    /// or `max_secs` game seconds pass. `WaitEvent::Timeout` just waits.
    pub fn wait_until(
        &mut self,
        until: WaitEvent,
        max_secs: f32,
    ) -> Result<MacroOutcome, SessionError> {
        let ticks = secs_to_ticks(max_secs)?;
        Ok(self.run(ticks, Some(&until)))
    }

    /// Fire a `kind` ping (aimed `aim_deg` clockwise from the heading, for
    /// the Sweep) with the current levers, then listen for `secs` game
    /// seconds, stopping early on a salient event.
    pub fn ping_and_listen(
        &mut self,
        kind: PingKind,
        aim_deg: Option<f32>,
        secs: f32,
    ) -> Result<MacroOutcome, SessionError> {
        let ticks = secs_to_ticks(secs)?;
        self.runner
            .app_mut()
            .world_mut()
            .resource_mut::<PendingCommands>()
            .push_action(PilotAction::Ping { kind, aim_deg });
        Ok(self.run(ticks, None))
    }

    /// Run a protocol [`MacroAction`].
    pub fn run_macro(&mut self, action: &MacroAction) -> Result<MacroOutcome, SessionError> {
        match action {
            MacroAction::Hold { pilot, seconds } => self.hold(pilot.clone(), *seconds),
            MacroAction::WaitUntil { until, max_seconds } => {
                self.wait_until(until.clone(), *max_seconds)
            }
            MacroAction::PingAndListen {
                ping,
                aim_deg,
                seconds,
            } => self.ping_and_listen(*ping, *aim_deg, *seconds),
        }
    }

    /// A think-aloud note, stored in the replay at the current tick.
    pub fn note(&mut self, text: impl Into<String>) {
        let tick = self.tick();
        self.notes.push(Note {
            tick,
            text: text.into(),
        });
    }

    /// The notes so far.
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// Checksums so far (one per checkpoint, every 60 ticks by default).
    pub fn checkpoints(&self) -> &[Checkpoint] {
        self.world().resource::<WorldChecksum>().history()
    }

    /// One checksum over every checkpoint so far.
    pub fn checksum(&self) -> Checksum {
        self.world().resource::<WorldChecksum>().chain()
    }

    /// The `.pingrec` of the run so far: header (seed, backend, tunables in
    /// force, channel), commands, checksums, notes.
    pub fn recording(&self) -> PingRec {
        let mut rec = recording(self.world());
        rec.header.channel = match self.config.channel {
            Channel::Fair => "fair",
            Channel::Oracle => "oracle",
        }
        .into();
        rec.notes = self.notes.clone();
        rec
    }

    /// Write [`recording`](Self::recording) to `path`.
    pub fn save_replay(&self, path: impl AsRef<Path>) -> Result<(), SessionError> {
        self.recording().save(path.as_ref())?;
        Ok(())
    }

    // --- internals ------------------------------------------------------

    fn event_count(&self) -> usize {
        self.world().resource::<AgentEvents>().len()
    }

    fn events_since(&self, start: usize) -> Vec<GameEvent> {
        self.world().resource::<AgentEvents>().since(start).to_vec()
    }

    /// One fixed tick; `false` if the app has exited.
    fn step_one(&mut self) -> bool {
        if self.exit.is_some() {
            return false;
        }
        self.exit = self.runner.step(1);
        self.exit.is_none()
    }

    /// The macro loop (see the [module docs](self#macros-and-salient-events)).
    fn run(&mut self, max_ticks: u64, until: Option<&WaitEvent>) -> MacroOutcome {
        let start = self.event_count();
        let done = |s: &Self, stop, ticks, trigger| MacroOutcome {
            events: s.events_since(start),
            result: MacroResult {
                ticks,
                stop,
                trigger,
            },
        };
        if until.is_some_and(|u| self.condition_holds(u)) {
            return done(self, MacroStop::UntilMet, 0, None);
        }
        for ticks in 1..=max_ticks {
            let before = self.event_count();
            let tick_before = self.tick();
            if !self.step_one() {
                return done(self, MacroStop::Exited, ticks - 1, None);
            }
            if self.tick() == tick_before {
                // A menu holds the clock (P6-04): no time passes.
                return done(self, MacroStop::Elapsed, ticks - 1, None);
            }
            let new = self.events_since(before);
            if let Some(u) = until {
                if let Some(e) = new.iter().find(|e| until_matches(u, &e.kind)) {
                    return done(self, MacroStop::UntilMet, ticks, Some(e.clone()));
                }
                if self.condition_holds(u) {
                    return done(self, MacroStop::UntilMet, ticks, None);
                }
            }
            if let Some(e) = new
                .iter()
                .find(|e| self.config.salient.iter().any(|s| s.matches(&e.kind)))
            {
                return done(self, MacroStop::Salient, ticks, Some(e.clone()));
            }
        }
        done(self, MacroStop::Elapsed, max_ticks, None)
    }

    /// Whether a state condition holds now (event conditions never do).
    fn condition_holds(&self, until: &WaitEvent) -> bool {
        let world = self.world();
        match *until {
            WaitEvent::ArrivedAtDepth {
                depth_m,
                tolerance_m,
            } => the_sub(world).is_some_and(|v| (v.state.pos.z - depth_m).abs() <= tolerance_m),
            WaitEvent::ArrivedAtHeading {
                heading_deg,
                tolerance_deg,
            } => the_sub(world).is_some_and(|v| {
                angle_between_deg(v.state.heading_deg(), heading_deg) <= tolerance_deg
            }),
            WaitEvent::PingFaded => self.ping_faded(),
            WaitEvent::Timeout
            | WaitEvent::HeardNewCue
            | WaitEvent::WarningRaised
            | WaitEvent::ScreenChanged
            | WaitEvent::Impact => false,
        }
    }

    /// The last own ping's returns are gone from the scope: its front has
    /// crossed the scope's edge (`view_cells / 2` at the sound speed now) and
    /// the longest glow (`glow_lifetime_s` × the largest material hold) has
    /// run out. Values are read now, never cached (ADR 0004).
    fn ping_faded(&self) -> bool {
        let world = self.world();
        let Some(pinged) = world.resource::<AgentEvents>().last_ping_tick() else {
            return true;
        };
        let elapsed_s = (self.tick().saturating_sub(pinged)) as f64 / FIXED_TICK_HZ;
        let c = world
            .get_resource::<Tuned<WaveTiming>>()
            .map_or(90.0, |t| t.sound_speed_mps);
        let close = world
            .get_resource::<crate::perception::ScopeRange>()
            .is_some_and(|r| r.close);
        let radius_m = world
            .get_resource::<Tuned<CrtTuning>>()
            .map_or(220.0, |t| t.for_range(close).range_m());
        let glow_s = world
            .get_resource::<Tuned<PhosphorTuning>>()
            .map_or(1.5, |t| t.glow_lifetime_s);
        let hold = world
            .get_resource::<Tuned<MaterialPalette>>()
            .map_or(1.0, |p| {
                p.entries
                    .iter()
                    .map(|e| e.phosphor_hold)
                    .fold(1.0, f32::max)
            });
        elapsed_s >= f64::from(radius_m / c.max(1e-3) + glow_s * hold)
    }
}

/// An event condition of `wait_until` matched by `event`.
fn until_matches(until: &WaitEvent, event: &GameEventKind) -> bool {
    matches!(
        (until, event),
        (WaitEvent::WarningRaised, GameEventKind::Warning { .. })
            | (
                WaitEvent::ScreenChanged,
                GameEventKind::ScreenChanged { .. }
            )
            | (WaitEvent::Impact, GameEventKind::Impact { .. })
            | (WaitEvent::HeardNewCue, GameEventKind::Heard { .. })
    )
}

/// Smallest angle between two compass headings, degrees `[0, 180]`.
pub fn angle_between_deg(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// Game seconds → whole fixed ticks (rounded). Negative or non-finite is an
/// error.
pub fn secs_to_ticks(secs: f32) -> Result<u64, SessionError> {
    if !(secs.is_finite() && secs >= 0.0) {
        return Err(SessionError::BadArgument(format!(
            "seconds must be finite and >= 0, got {secs}"
        )));
    }
    Ok((f64::from(secs) * FIXED_TICK_HZ).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_round_to_ticks() {
        assert_eq!(secs_to_ticks(0.0).expect("ok"), 0);
        assert_eq!(secs_to_ticks(1.0).expect("ok"), 60);
        assert_eq!(secs_to_ticks(0.51 / 60.0).expect("ok"), 1);
        assert!(secs_to_ticks(f32::NAN).is_err());
        assert!(secs_to_ticks(-1.0).is_err());
        assert!(secs_to_ticks(f32::INFINITY).is_err());
    }

    #[test]
    fn headings_wrap() {
        assert_eq!(angle_between_deg(350.0, 10.0), 20.0);
        assert_eq!(angle_between_deg(10.0, 350.0), 20.0);
        assert_eq!(angle_between_deg(90.0, 270.0), 180.0);
        assert_eq!(angle_between_deg(0.0, 360.0), 0.0);
    }
}

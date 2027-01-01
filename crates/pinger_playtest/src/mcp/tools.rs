//! The MCP tools themselves (P6-09), engine- and transport-free: each takes
//! its arguments ([`super::params`]) and returns a [`ToolOutput`] (text, an
//! optional PNG, and whether it is an error). `pinger-mcp` only wraps them
//! for `rmcp`.
//!
//! Every session resets on the **fair** channel; there is no way to ask
//! for another (ADR 0008 R4).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};

use pinger_agent_protocol::client::ProcessClient;
use pinger_agent_protocol::{
    Backend, Channel, GameEventKind, MacroAction, MacroStop, ObsConfig, Observation,
    PROTOCOL_VERSION, PingRec, Request, Response, SalientEvent,
};

use super::params::{
    ActArgs, EndSessionArgs, HoldArgs, NoteArgs, ObserveArgs, PingAndListenArgs, StartSessionArgs,
    StepArgs, TICKS_PER_S, TURN_TO_S, TurnToArgs, WaitUntilArgs, turn_deg,
};
use super::render::{event_text, image_png, ping_line};
use super::session::{GAME_LOG, GameLink, Session, SessionTable, SharedSession, lock};
use crate::SectorKind;

/// What the server was started with (`pinger-mcp` options).
#[derive(Debug, Clone)]
pub struct McpConfig {
    /// The game binary.
    pub game: PathBuf,
    /// Where sessions keep their logs and recordings (one directory each).
    pub out: PathBuf,
    /// `BEVY_ASSET_ROOT` for the games (the directory holding `assets/`);
    /// `None`: inherited.
    pub asset_root: Option<PathBuf>,
    /// `--tunables DIR` for every game.
    pub tunables_dir: Option<PathBuf>,
    /// Tunables overrides for every reset (file stem → RON).
    pub overrides: BTreeMap<String, String>,
    /// The sector every dive is in.
    pub sector: SectorKind,
    /// The seed of a `start_session` without one.
    pub default_seed: u64,
    /// `--pin-seed`: every session gets `default_seed`, whatever seed the
    /// client asks for (a playtest round's dives stay comparable).
    pub pin_seed: bool,
    /// `--wave-threads` for every game (`None`: the game's default).
    pub wave_threads: Option<u32>,
    /// Sessions open at once.
    pub max_sessions: usize,
    /// How much the scope image is scaled up.
    pub image_scale: u32,
    /// Never attach an image (`--text-only`): for a model that takes none,
    /// whose provider would end the conversation at the first one.
    pub text_only: bool,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            game: PathBuf::from("pinger"),
            out: PathBuf::from("out/mcp-sessions"),
            asset_root: None,
            tunables_dir: None,
            overrides: BTreeMap::new(),
            sector: SectorKind::Test,
            default_seed: 0,
            pin_seed: false,
            wave_threads: None,
            max_sessions: 4,
            image_scale: 4,
            text_only: false,
        }
    }
}

/// One tool's answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolOutput {
    /// What the LLM reads.
    pub text: String,
    /// A PNG and its caption.
    pub image: Option<(Vec<u8>, String)>,
    /// The call failed (the text says why).
    pub is_error: bool,
}

impl ToolOutput {
    /// A plain answer.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }

    /// A failed call.
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
            ..Default::default()
        }
    }
}

impl From<Result<ToolOutput, String>> for ToolOutput {
    fn from(r: Result<ToolOutput, String>) -> Self {
        r.unwrap_or_else(ToolOutput::error)
    }
}

/// Starts a game for a session: (config, session directory, backend) →
/// its link.
pub type Spawner =
    Box<dyn Fn(&McpConfig, &Path, Backend) -> Result<Box<dyn GameLink>, String> + Send + Sync>;

/// The real spawner: `GAME --agent stdio --headless cpu|gpu --record-dir
/// DIR [--tunables T] [--wave-threads N]`, stderr into `DIR/game.log`.
pub fn spawn_process(
    cfg: &McpConfig,
    dir: &Path,
    backend: Backend,
) -> Result<Box<dyn GameLink>, String> {
    if !cfg.game.exists() {
        return Err(format!(
            "the game binary {} does not exist: build it (cargo build --release -p pinger) or \
             start pinger-mcp with --game PATH",
            cfg.game.display()
        ));
    }
    let log = std::fs::File::create(dir.join(GAME_LOG))
        .map_err(|e| format!("{}: {e}", dir.join(GAME_LOG).display()))?;
    let mut cmd = Command::new(&cfg.game);
    cmd.args(["--agent", "stdio", "--headless"])
        .arg(match backend {
            Backend::Cpu => "cpu",
            Backend::Gpu => "gpu",
        })
        .arg("--record-dir")
        .arg(dir);
    if let Some(t) = &cfg.tunables_dir {
        cmd.arg("--tunables").arg(t);
    }
    if let Some(n) = cfg.wave_threads {
        cmd.arg("--wave-threads").arg(n.to_string());
    }
    if let Some(root) = &cfg.asset_root {
        cmd.env("BEVY_ASSET_ROOT", root);
    }
    if backend == Backend::Cpu {
        cmd.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    }
    cmd.stderr(Stdio::from(log));
    let client = ProcessClient::spawn(cmd).map_err(|e| format!("{}: {e}", cfg.game.display()))?;
    Ok(Box::new(client))
}

/// The server's state: its configuration and the open sessions.
pub struct McpServer {
    cfg: McpConfig,
    table: Mutex<SessionTable>,
    spawner: Spawner,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

/// `20261213T101500Z`, for directory names only (never a game input).
pub fn utc_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

fn backend_name(b: Backend) -> &'static str {
    match b {
        Backend::Cpu => "cpu",
        Backend::Gpu => "gpu",
    }
}

/// What every session's observations include: the scope with its PNG on
/// the CPU backend (cheap), the GPU screenshot only when asked for (a
/// readback every tick), the fathometer trace, the passive dots, a minute
/// of events. Never oracle data.
pub fn obs_config(backend: Backend, image: bool) -> ObsConfig {
    ObsConfig {
        scope: true,
        scope_png: backend == Backend::Cpu,
        screenshot: backend == Backend::Gpu && image,
        fathometer_trace: true,
        recent_events_s: 60.0,
        max_events: 64,
        passive_dots: true,
        oracle_nav: false,
    }
}

/// How long after a ping its picture is clearest, game seconds: the front has
/// reached the walls, and the glow has not faded yet.
const PING_SHOWS_S: f32 = 1.0;

/// The reset of a new session: always the fair channel.
pub fn reset_request(cfg: &McpConfig, seed: u64, backend: Backend, image: bool) -> Request {
    let mut tunables = cfg.overrides.clone();
    if let Some(dive) = cfg.sector.dive_override(seed) {
        tunables.insert("dive".into(), dive);
    }
    Request::Reset {
        seed: Some(seed),
        tunables,
        backend: Some(backend),
        channel: Channel::Fair,
        obs: obs_config(backend, image),
        salient: SalientEvent::default_set(),
    }
}

impl McpServer {
    /// A server starting games with `spawner`.
    pub fn new(cfg: McpConfig, spawner: Spawner) -> Self {
        let max = cfg.max_sessions;
        Self {
            cfg,
            table: Mutex::new(SessionTable::new(max)),
            spawner,
        }
    }

    /// Its configuration.
    pub fn config(&self) -> &McpConfig {
        &self.cfg
    }

    fn table(&self) -> std::sync::MutexGuard<'_, SessionTable> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn session(&self, id: Option<&str>) -> Result<SharedSession, String> {
        self.table().resolve(id)
    }

    /// `start_session`.
    pub fn start_session(&self, args: StartSessionArgs) -> ToolOutput {
        let id = match self.table().reserve() {
            Ok(id) => id,
            Err(e) => return ToolOutput::error(e),
        };
        match self.start(&id, &args) {
            Ok((session, text, image)) => {
                self.table().insert(session);
                ToolOutput {
                    text,
                    image,
                    is_error: false,
                }
            }
            Err(e) => {
                self.table().release();
                ToolOutput::error(e)
            }
        }
    }

    fn start(
        &self,
        id: &str,
        args: &StartSessionArgs,
    ) -> Result<(Session, String, Option<(Vec<u8>, String)>), String> {
        let seed = if self.cfg.pin_seed {
            self.cfg.default_seed
        } else {
            args.seed.unwrap_or(self.cfg.default_seed)
        };
        let backend = args.backend.unwrap_or_default();
        let image = args.image.unwrap_or(false) && !self.cfg.text_only;
        let dir = self.cfg.out.join(format!(
            "{}-pid{}-{id}-seed{seed}",
            utc_stamp(),
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let dir = dir.canonicalize().unwrap_or(dir);
        let link = (self.spawner)(&self.cfg, &dir, backend)?;
        let mut s = Session::new(id, seed, backend, image, &dir, link);
        match s.call(&Request::Hello {
            protocol_version: PROTOCOL_VERSION,
            client: "pinger-mcp".into(),
        })? {
            Response::Hello { capabilities, .. } => {
                if backend == Backend::Gpu && !capabilities.iter().any(|c| c == "gpu") {
                    s.close();
                    return Err("this game cannot run the gpu backend here".into());
                }
            }
            other => {
                s.close();
                return Err(format!("unexpected answer to hello: {other:?}"));
            }
        }
        let mut obs = s.observe(&reset_request(&self.cfg, seed, backend, image))?;
        if obs.screen == "boot" {
            obs = s.observe(&Request::Step { ticks: 1 })?;
        }
        let mut text = format!(
            "Session {id} started: seed {seed}, backend {}, sector {}. Its folder: {}\n",
            backend_name(backend),
            self.cfg.sector.name(),
            dir.display()
        );
        if let Some(asked) = args.seed.filter(|&a| a != seed) {
            text.push_str(&format!(
                "(Seed {asked} was asked for; this server's seed is fixed at {seed}.)\n"
            ));
        }
        text.push_str(&s.render(&obs, false));
        let img = image
            .then(|| image_png(&obs, self.cfg.image_scale))
            .flatten();
        Ok((s, text, img))
    }

    /// The common tail of the tools that answer with an observation.
    fn answer(
        &self,
        s: &mut Session,
        obs: &Observation,
        image: Option<bool>,
        grid: bool,
    ) -> ToolOutput {
        self.answer_with_picture_of(s, obs, obs, image, grid)
    }

    /// [`answer`](Self::answer) whose picture is of an earlier observation.
    fn answer_with_picture_of(
        &self,
        s: &mut Session,
        obs: &Observation,
        pictured: &Observation,
        image: Option<bool>,
        grid: bool,
    ) -> ToolOutput {
        let mut text = s.render(obs, grid);
        let want = image.unwrap_or(s.image);
        let img = if want && self.cfg.text_only {
            text.push_str("(no image: this server is text only)\n");
            None
        } else if want {
            let img = image_png(pictured, self.cfg.image_scale);
            if img.is_none() {
                text.push_str(if s.backend == Backend::Gpu && !s.image {
                    "(no image: on gpu the screen is captured only for sessions started with image: true)\n"
                } else {
                    "(no image in this observation)\n"
                });
            }
            img
        } else {
            None
        };
        ToolOutput {
            text,
            image: img,
            is_error: false,
        }
    }

    /// `observe`.
    pub fn observe(&self, args: ObserveArgs) -> ToolOutput {
        self.with_session(args.session.as_deref(), |s| {
            let obs = s.observe(&Request::Observe)?;
            Ok(self.answer(s, &obs, args.image, args.grid.unwrap_or(false)))
        })
    }

    /// `act`.
    pub fn act(&self, args: ActArgs) -> ToolOutput {
        if let Err(e) = args.validate() {
            return ToolOutput::error(e);
        }
        self.with_session(args.session.as_deref(), |s| {
            let req = args.request(s.levers());
            let tick = s.ok(&req)?;
            let mut text = format!("ok at tick {tick}.");
            if let Request::Act {
                pilot: Some(cmd), ..
            } = &req
            {
                s.set_levers(cmd);
                if !cmd.actions.is_empty() {
                    let names: Vec<String> = cmd
                        .actions
                        .iter()
                        .map(|a| {
                            serde_json::to_string(a).unwrap_or_else(|_| format!("{a:?}"))
                        })
                        .collect();
                    text.push_str(&format!(" Fires on the next tick: {}.", names.join(", ")));
                }
            }
            if !args.ui.is_empty() {
                text.push_str(
                    " Menu commands apply on the next tick; the new screen shows a tick or two later.",
                );
            }
            text.push_str(&format!(" Levers: {}.", levers_text(s)));
            text.push_str(" Time passes only with step, hold, wait_until or ping_and_listen.");
            Ok(ToolOutput::text(text))
        })
    }

    /// `step`.
    pub fn step(&self, args: StepArgs) -> ToolOutput {
        if let Err(e) = args.validate() {
            return ToolOutput::error(e);
        }
        self.with_session(args.session.as_deref(), |s| {
            let obs = s.observe(&Request::Step { ticks: args.ticks })?;
            Ok(self.answer(s, &obs, args.image, false))
        })
    }

    /// `hold`.
    pub fn hold(&self, args: HoldArgs) -> ToolOutput {
        if let Err(e) = args.validate() {
            return ToolOutput::error(e);
        }
        self.with_session(args.session.as_deref(), |s| {
            let req = args.request(s.levers());
            let obs = s.observe(&req)?;
            if let Request::Macro {
                action: pinger_agent_protocol::MacroAction::Hold { pilot, .. },
            } = &req
            {
                s.set_levers(pilot);
            }
            Ok(self.answer(s, &obs, args.image, false))
        })
    }

    /// `wait_until`.
    pub fn wait_until(&self, args: WaitUntilArgs) -> ToolOutput {
        if let Err(e) = args.validate() {
            return ToolOutput::error(e);
        }
        self.with_session(args.session.as_deref(), |s| {
            let obs = s.observe(&args.request())?;
            Ok(self.answer(s, &obs, args.image, false))
        })
    }

    /// `ping_and_listen`.
    pub fn ping_and_listen(&self, args: PingAndListenArgs) -> ToolOutput {
        if let Err(e) = args.validate() {
            return ToolOutput::error(e);
        }
        self.with_session(args.session.as_deref(), |s| {
            let heading = match (args.bearing_deg, s.heading_deg()) {
                (None, _) => 0.0,
                (Some(_), Some(h)) => h,
                (Some(_), None) => return Err("bearing_deg needs a compass: start a dive".into()),
            };
            // The glow is gone about three seconds after the ping. Somebody
            // at the screen watches it come and go, so the answer says what it
            // showed at its clearest, not only what is left after the wait.
            let first = args.seconds.min(PING_SHOWS_S);
            let shown = s.observe(&args.request_for(heading, first))?;
            let rest = args.seconds - first;
            let went_on = rest > 0.0
                && shown
                    .macro_result
                    .as_ref()
                    .is_some_and(|m| m.stop == MacroStop::Elapsed);
            let mut out = if went_on {
                let mut obs = s.observe(&Request::Macro {
                    action: MacroAction::Hold {
                        pilot: s.levers().clone(),
                        seconds: rest,
                    },
                })?;
                if let (Some(a), Some(b)) = (&shown.macro_result, &mut obs.macro_result) {
                    b.ticks += a.ticks;
                }
                self.answer_with_picture_of(s, &obs, &shown, args.image, false)
            } else {
                self.answer(s, &shown, args.image, false)
            };
            if let Some(walls) = shown.scope.as_ref().and_then(ping_line) {
                out.text.push_str(&walls);
                out.text.push('\n');
            }
            Ok(out)
        })
    }

    /// `turn_to`: a helmsman's turn, steering by the compass the pilot reads
    /// (nothing hidden): the yaw lever hard over, easing off near the
    /// heading, then let go.
    pub fn turn_to(&self, args: TurnToArgs) -> ToolOutput {
        if let Err(e) = args.validate() {
            return ToolOutput::error(e);
        }
        self.with_session(args.session.as_deref(), |s| {
            let (how, obs) = turn(s, &args)?;
            let mut out = self.answer(s, &obs, args.image, false);
            out.text.insert_str(0, &how);
            Ok(out)
        })
    }

    /// `note`.
    pub fn note(&self, args: NoteArgs) -> ToolOutput {
        let text = match args.text() {
            Ok(t) => t,
            Err(e) => return ToolOutput::error(e),
        };
        self.with_session(args.session.as_deref(), |s| {
            let tick = s.ok(&Request::Note { text })?;
            Ok(ToolOutput::text(format!(
                "noted at tick {tick} ({:.1} s); it is in the replay.",
                tick as f64 / TICKS_PER_S as f64
            )))
        })
    }

    /// `end_session`.
    pub fn end_session(&self, args: EndSessionArgs) -> ToolOutput {
        let shared = match self.table().remove(args.session.as_deref()) {
            Ok(s) => s,
            Err(e) => return ToolOutput::error(e),
        };
        let mut s = lock(&shared);
        ToolOutput::text(self.end(&mut s, args.save_replay.unwrap_or(true)))
    }

    /// End `s` and report on its recording.
    fn end(&self, s: &mut Session, save: bool) -> String {
        let how = s.close();
        let mut text = format!("Session {} ended (game process: {how}).", s.id);
        let rec = find_recording(&s.dir);
        match (rec, save) {
            (Some(path), true) => match PingRec::load(&path) {
                Ok(r) => text.push_str(&format!(
                    " Replay: {} ({} ticks, {:.1} s, {} notes). Watch it: {} --replay {}",
                    path.display(),
                    r.commands.len(),
                    r.commands.len() as f64 / TICKS_PER_S as f64,
                    r.notes.len(),
                    self.cfg.game.display(),
                    path.display()
                )),
                Err(e) => text.push_str(&format!(
                    " Replay: {} (it does not load: {e})",
                    path.display()
                )),
            },
            (Some(path), false) => {
                let _ = std::fs::remove_file(&path);
                text.push_str(" Replay discarded (save_replay: false).");
            }
            (None, _) => text.push_str(" No replay was written (the game never ran a tick)."),
        }
        text
    }

    /// End every session (server shutdown), keeping their replays.
    pub fn shutdown(&self) -> Vec<String> {
        let all = self.table().drain();
        all.iter().map(|s| self.end(&mut lock(s), true)).collect()
    }

    fn with_session(
        &self,
        id: Option<&str>,
        f: impl FnOnce(&mut Session) -> Result<ToolOutput, String>,
    ) -> ToolOutput {
        let shared = match self.session(id) {
            Ok(s) => s,
            Err(e) => return ToolOutput::error(e),
        };
        let mut s = lock(&shared);
        f(&mut s).into()
    }
}

/// Ticks between two looks at the compass in a `turn_to`.
const TURN_LOOK_TICKS: u64 = 6;
/// Ticks the compass must rest on the heading before a turn is done.
const TURN_REST_TICKS: u64 = 18;
/// Degrees off the heading within which the yaw lever eases off.
const TURN_EASE_DEG: f32 = 20.0;

/// Steer `s` to the heading. Returns a line that says how it went, and the
/// last observation. The yaw lever is at 0 afterwards, however it ends.
fn turn(s: &mut Session, args: &TurnToArgs) -> Result<(String, Observation), String> {
    let target = args.heading_deg.rem_euclid(360.0);
    let max_yaw = args.max_yaw.unwrap_or(1.0);
    let max_ticks = (args.max_seconds.unwrap_or(TURN_TO_S) * TICKS_PER_S as f32).ceil() as u64;
    let mut obs = s.observe(&Request::Observe)?;
    let start_tick = obs.tick;
    let from = s
        .heading_deg()
        .ok_or("there is no compass on this screen: turn_to works in a dive")?;
    let mut rested = 0;
    let end = loop {
        let ran = obs.tick - start_tick;
        // A hit, a warning or the end of the dive is for the pilot to see.
        let stop = obs.events.iter().filter(|e| e.tick > start_tick).find(|e| {
            matches!(
                e.kind,
                GameEventKind::Impact { .. }
                    | GameEventKind::Warning { .. }
                    | GameEventKind::ScreenChanged { .. }
                    | GameEventKind::Arm { .. }
                    | GameEventKind::DiveEnded { .. }
            )
        });
        if let Some(e) = stop {
            break format!("stopped early: {}", event_text(e, obs.heard.as_ref()));
        }
        let Some(heading) = s.heading_deg() else {
            break "stopped early: the compass is gone".into();
        };
        let off = turn_deg(heading, target);
        // The compass shows whole degrees.
        let there = off.abs() <= 1.0;
        rested = if there { rested + 1 } else { 0 };
        if rested > TURN_REST_TICKS / TURN_LOOK_TICKS {
            break "done".into();
        }
        if ran >= max_ticks {
            break "out of time".into();
        }
        let yaw = if there {
            0.0
        } else {
            (off / TURN_EASE_DEG).clamp(-1.0, 1.0) * max_yaw
        };
        set_yaw(s, yaw)?;
        let next = s.observe(&Request::Step {
            ticks: TURN_LOOK_TICKS,
        })?;
        if next.tick == obs.tick {
            obs = next;
            break "stopped early: the game's clock is standing still (a menu is open)".into();
        }
        obs = next;
    };
    set_yaw(s, 0.0)?;
    let line = format!(
        "TURN {:03} -> {:03}: {end}, {:.1} s, compass now {}; yaw lever at 0\n",
        from as i32,
        target.round() as i32 % 360,
        (obs.tick - start_tick) as f64 / TICKS_PER_S as f64,
        s.heading_deg()
            .map_or("off".into(), |h| format!("{:03}", h as i32)),
    );
    Ok((line, obs))
}

/// Move the yaw lever only (nothing is sent if it is there already).
fn set_yaw(s: &mut Session, yaw: f32) -> Result<(), String> {
    if s.levers().yaw == yaw {
        return Ok(());
    }
    let mut cmd = s.levers().clone();
    cmd.yaw = yaw;
    s.ok(&Request::Act {
        pilot: Some(cmd.clone()),
        ui: Vec::new(),
    })?;
    s.set_levers(&cmd);
    Ok(())
}

/// The levers as one line.
fn levers_text(s: &Session) -> String {
    let l = s.levers();
    let on = |b: bool| if b { "on" } else { "off" };
    format!(
        "throttle {:.2}, yaw {:.2}, trim {}, scrubber {}, thrusters {}, silent running {}",
        l.throttle,
        l.yaw,
        serde_json::to_value(l.trim)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
        on(l.scrubber),
        on(l.thrusters),
        on(l.silent_running)
    )
}

/// The `.pingrec` the game recorded into `dir` (the newest, if several).
pub fn find_recording(dir: &Path) -> Option<PathBuf> {
    let mut recs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "pingrec"))
        .collect();
    recs.sort();
    recs.pop()
}

#[cfg(test)]
mod tests;

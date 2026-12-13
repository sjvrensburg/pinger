//! The JSON-lines transport (P2-15, ADR 0008): `pinger --agent stdio` and
//! `pinger --agent tcp:PORT` serve the protocol of
//! [`pinger_agent_protocol::session`] by driving an [`AgentSession`].
//!
//! * One request per line in, one response per line out, in order. Each
//!   message is an [`Envelope`]: the response carries the request's `id`.
//! * **stdio:** requests on stdin, responses on stdout, logs on stderr only
//!   (the process logger writes to stderr, and nothing on this path prints).
//!   End of input or `close` ends the process with exit code 0.
//! * **tcp:** one independent session per connection, each on its own
//!   thread. Binds `127.0.0.1` unless `--agent-bind ADDR` is given. Prints
//!   `listening=ADDR:PORT` on stdout once bound (`tcp:0` picks a free
//!   port). `close` or end of input ends that connection only.
//! * **Order:** `hello` first, then `reset` before anything that needs a
//!   game. A request out of order is answered `not_ready`; a line that is
//!   not a request `bad_request`. Neither ends the session, and neither does
//!   a panic inside the game (`internal`; the game is dropped, so the agent
//!   must `reset`).
//! * **Launch options are defaults:** `--headless cpu|gpu` is the backend of
//!   a `reset` without `backend` (a CPU server refuses `gpu` with
//!   `unsupported`); `--seed` is the seed of a `reset` without `seed`;
//!   `--tunables`, `--wave-threads` and `--screen-size` apply to every game.
//! * **Automatic recording (P2-19):** every game writes its `.pingrec` when
//!   it ends: on `close`, on a `reset` (the game being replaced), at end of
//!   input or when the client goes away, and, if at all possible, after a
//!   panic. Into [`DEFAULT_RECORD_DIR`] or `--record-dir DIR`, as
//!   `<UTC time>-seed<N>-pid<P>-s<K>.pingrec` ([`session_file_name`]; the
//!   wall-clock time is only in the name, never in the game). The path goes
//!   to stderr. `--no-record` turns it off; `save_replay` works either way.
//!   A game that never ran a tick is not written.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::app::AppExit;
use bevy::log::{info, warn};
use bevy::math::UVec2;
use pinger_agent_protocol::codec::{CodecError, check_hello, decode_envelope, write_message};
use pinger_agent_protocol::{Envelope, ErrorCode, PROTOCOL_VERSION, Request, Response};

use super::session::{AgentSession, SessionConfig, SessionError, SessionMode};
use crate::cli::{AgentTransport, LaunchOptions};
use crate::runtime::RuntimeMode;

/// Where agent sessions write their `.pingrec` by default (`--record-dir`
/// changes it; git-ignored under `/out/`).
pub const DEFAULT_RECORD_DIR: &str = "out/agent-sessions";

/// Games recorded by this process so far (the `s<K>` of file names).
static SESSIONS_RECORDED: AtomicU64 = AtomicU64::new(0);

/// `YYYYMMDDTHHMMSSZ` of `secs` since the Unix epoch (UTC).
pub fn utc_stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil_from_days.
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
        rem % 3600 / 60,
        rem % 60
    )
}

/// The file name of a recorded game: `<UTC stamp>-seed<N>-pid<P>-s<K>.pingrec`.
pub fn session_file_name(stamp: &str, seed: u64, pid: u32, k: u64) -> String {
    format!("{stamp}-seed{seed}-pid{pid}-s{k}.pingrec")
}

/// Write `session`'s replay into `dir` under a new unique name. `None` (and
/// nothing written) for a game that never ran a tick.
pub fn record_session(session: &AgentSession, dir: &Path) -> Option<Result<PathBuf, String>> {
    if session.tick() == 0 {
        return None;
    }
    let k = SESSIONS_RECORDED.fetch_add(1, Ordering::Relaxed) + 1;
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = session_file_name(
        &utc_stamp(secs),
        session.config().seed,
        std::process::id(),
        k,
    );
    let path = dir.join(name);
    let result = std::fs::create_dir_all(dir)
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))
        .and_then(|()| {
            session
                .save_replay(&path)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))
        })
        .map(|()| path);
    Some(result)
}

/// What the launch options decide for every game a server starts.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerDefaults {
    /// The process's mode: the backend of a `reset` without one. A CPU
    /// server runs CPU games only.
    pub mode: SessionMode,
    /// The seed of a `reset` without one (`--seed`).
    pub seed: u64,
    /// `--tunables`: the base every game's tunables load from.
    pub tunables_dir: Option<PathBuf>,
    /// `--wave-threads`.
    pub wave_threads: Option<usize>,
    /// `--screen-size` (GPU games).
    pub screen_size: Option<UVec2>,
    /// Where every game writes its `.pingrec` when it ends (`None`:
    /// `--no-record`).
    pub record_dir: Option<PathBuf>,
    /// `--perf-log`: every game appends to it ([`crate::perf`], P6-07).
    pub perf_log: Option<PathBuf>,
    /// `--pace-hz`: every game's update rate cap (P6-07).
    pub pace_hz: Option<u32>,
}

impl ServerDefaults {
    /// The defaults `opts` give (a windowed `opts` counts as headless CPU).
    pub fn from_launch(opts: &LaunchOptions) -> Self {
        Self {
            mode: match opts.mode {
                RuntimeMode::HeadlessGpu => SessionMode::HeadlessGpu,
                RuntimeMode::HeadlessCpu | RuntimeMode::Windowed => SessionMode::HeadlessCpu,
            },
            seed: opts.seed,
            tunables_dir: opts.tunables.clone(),
            wave_threads: opts.wave_threads,
            screen_size: opts.screen_size,
            record_dir: if opts.no_record {
                None
            } else {
                Some(
                    opts.record_dir
                        .clone()
                        .unwrap_or_else(|| PathBuf::from(DEFAULT_RECORD_DIR)),
                )
            },
            perf_log: opts.perf_log.clone(),
            pace_hz: opts.pace_hz,
        }
    }

    /// What the server announces in `hello`.
    pub fn capabilities(&self) -> Vec<String> {
        let mut caps = vec!["fair".to_string(), "oracle".into(), "cpu".into()];
        if self.mode == SessionMode::HeadlessGpu {
            caps.push("gpu".into());
        }
        caps
    }

    /// The session configuration of a `reset`.
    fn session_config(&self, reset: Request) -> Result<SessionConfig, Failure> {
        let Request::Reset {
            seed,
            tunables,
            backend,
            channel,
            obs,
            salient,
        } = reset
        else {
            return Err(Failure::internal("not a reset"));
        };
        let mode = backend.map_or(self.mode, SessionMode::from);
        if mode == SessionMode::HeadlessGpu && self.mode != SessionMode::HeadlessGpu {
            return Err(Failure::new(
                ErrorCode::Unsupported,
                "backend gpu needs a game started with --headless gpu",
            ));
        }
        let mut cfg = SessionConfig::new(mode, seed.unwrap_or(self.seed)).with_channel(channel);
        cfg.tunables_dir = self.tunables_dir.clone();
        cfg.tunables = tunables;
        cfg.obs = obs;
        cfg.salient = salient;
        cfg.wave_threads = self.wave_threads;
        cfg.screen_size = self
            .screen_size
            .filter(|_| mode == SessionMode::HeadlessGpu);
        cfg.perf_log = self.perf_log.clone();
        cfg.pace_hz = self.pace_hz;
        Ok(cfg)
    }
}

impl Drop for Server {
    /// The connection ends (end of input, client gone, I/O error): the game
    /// it still holds is recorded.
    fn drop(&mut self) {
        self.record_ended();
    }
}

/// Whether the connection goes on after a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// Read the next request.
    Continue,
    /// `close` was answered: end the connection.
    Close,
}

/// An error response, before it is sent.
#[derive(Debug, Clone, PartialEq)]
struct Failure {
    code: ErrorCode,
    message: String,
}

impl Failure {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    fn into_response(self) -> Response {
        Response::Error {
            code: self.code,
            message: self.message,
        }
    }
}

impl From<SessionError> for Failure {
    fn from(err: SessionError) -> Self {
        let code = match err {
            SessionError::Tunable(_) | SessionError::BadArgument(_) => ErrorCode::BadRequest,
            SessionError::Replay(_) => ErrorCode::Internal,
        };
        Self::new(code, err.to_string())
    }
}

/// One connection's protocol state: the handshake and the game. Transport
/// free, so tests can drive it line by line.
pub struct Server {
    defaults: ServerDefaults,
    greeted: bool,
    session: Option<AgentSession>,
}

impl Server {
    /// A connection that has not said hello yet.
    pub fn new(defaults: ServerDefaults) -> Self {
        Self {
            defaults,
            greeted: false,
            session: None,
        }
    }

    /// The game, once a `reset` started one.
    pub fn session(&self) -> Option<&AgentSession> {
        self.session.as_ref()
    }

    /// The game ends: write its replay into the record directory, if
    /// recording. Errors are logged, never sent to the agent.
    fn record_ended(&self) {
        let (Some(session), Some(dir)) = (&self.session, &self.defaults.record_dir) else {
            return;
        };
        let written = catch_unwind(AssertUnwindSafe(|| record_session(session, dir)));
        match written {
            Ok(Some(Ok(path))) => eprintln!("pinger: session recorded to {}", path.display()),
            Ok(Some(Err(e))) => warn!("agent: session not recorded: {e}"),
            Ok(None) => {}
            Err(_) => warn!("agent: session not recorded: the game was too broken to save"),
        }
    }

    /// Answer one raw line (without or with its `\n`). `None` for a blank
    /// line, which is skipped.
    pub fn handle_line(&mut self, line: &[u8]) -> Option<(Envelope<Response>, Flow)> {
        let Ok(text) = std::str::from_utf8(line) else {
            let resp = Response::Error {
                code: ErrorCode::BadRequest,
                message: "bad message: the line is not UTF-8".into(),
            };
            return Some((Envelope::new(None, resp), Flow::Continue));
        };
        if text.trim().is_empty() {
            return None;
        }
        Some(match decode_envelope::<Request>(text) {
            Ok(Envelope { id, msg }) => {
                let (resp, flow) = self.handle(msg);
                (Envelope::new(id, resp), flow)
            }
            Err(bad) => (bad.to_response(), Flow::Continue),
        })
    }

    /// Answer one request. A panic inside the game is answered `internal`
    /// and drops the game (the agent must `reset`).
    pub fn handle(&mut self, req: Request) -> (Response, Flow) {
        let flow = if req == Request::Close {
            Flow::Close
        } else {
            Flow::Continue
        };
        let result = catch_unwind(AssertUnwindSafe(|| self.dispatch(req)));
        let resp = match result {
            Ok(Ok(resp)) => resp,
            Ok(Err(failure)) => failure.into_response(),
            Err(panic) => {
                self.record_ended();
                self.session = None;
                let what = panic
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".into());
                Failure::internal(format!(
                    "the game panicked ({what}); it was dropped, send reset"
                ))
                .into_response()
            }
        };
        (resp, flow)
    }

    fn dispatch(&mut self, req: Request) -> Result<Response, Failure> {
        match req {
            Request::Hello { .. } => {
                check_hello(&req).map_err(|e| match e.to_response() {
                    Response::Error { code, message } => Failure::new(code, message),
                    _ => Failure::internal("hello check"),
                })?;
                self.greeted = true;
                return Ok(Response::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    build: env!("CARGO_PKG_VERSION").into(),
                    capabilities: self.defaults.capabilities(),
                });
            }
            Request::Close => {
                self.record_ended();
                self.session = None;
                return Ok(Response::Closed);
            }
            _ if !self.greeted => {
                return Err(Failure::new(
                    ErrorCode::NotReady,
                    format!("{} before hello", kind(&req)),
                ));
            }
            Request::Reset { .. } => {
                let cfg = self.defaults.session_config(req.clone())?;
                // On error the old game is kept; otherwise it ends here.
                let new = AgentSession::new(cfg)?;
                self.record_ended();
                self.session = Some(new);
            }
            _ => {}
        }
        let what = kind(&req);
        let Some(s) = self.session.as_mut() else {
            return Err(Failure::new(
                ErrorCode::NotReady,
                format!("{what} before reset"),
            ));
        };
        Ok(match req {
            Request::Reset { .. } | Request::Observe => observation(s, None),
            Request::Act { pilot, ui } => {
                if let Some(p) = pilot {
                    s.act(p);
                }
                for u in ui {
                    s.act(u);
                }
                Response::Ok { tick: s.tick() }
            }
            Request::Step { ticks } => {
                s.step(ticks);
                observation(s, None)
            }
            Request::Macro { action } => {
                let out = s.run_macro(&action)?;
                observation(s, Some(out.result))
            }
            Request::Note { text } => {
                s.note(text);
                Response::Ok { tick: s.tick() }
            }
            Request::SaveReplay { path } => {
                s.save_replay(&path)?;
                Response::Ok { tick: s.tick() }
            }
            Request::Hello { .. } | Request::Close => {
                return Err(Failure::internal(format!("{what} fell through")));
            }
        })
    }
}

fn observation(s: &AgentSession, result: Option<pinger_agent_protocol::MacroResult>) -> Response {
    let mut obs = s.observe_msg();
    obs.fair.macro_result = result;
    Response::Observation(Box::new(obs))
}

/// The request's wire `type`.
fn kind(req: &Request) -> &'static str {
    match req {
        Request::Hello { .. } => "hello",
        Request::Reset { .. } => "reset",
        Request::Observe => "observe",
        Request::Act { .. } => "act",
        Request::Step { .. } => "step",
        Request::Macro { .. } => "macro",
        Request::Note { .. } => "note",
        Request::SaveReplay { .. } => "save_replay",
        Request::Close => "close",
    }
}

/// Serve one connection until end of input or `close`. Errors are I/O
/// errors of the connection itself.
pub fn serve(
    defaults: ServerDefaults,
    mut reader: impl BufRead,
    mut writer: impl Write,
) -> std::io::Result<()> {
    let mut server = Server::new(defaults);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let Some((resp, flow)) = server.handle_line(&line) else {
            continue;
        };
        write_message(&mut writer, &resp).map_err(|e| match e {
            CodecError::Io(io) => io,
            other => std::io::Error::other(other),
        })?;
        if flow == Flow::Close {
            return Ok(());
        }
    }
}

/// The `pinger --agent ...` entry point. Exit codes: 0 when the session
/// ended (end of input, `close`, or the client went away), 1 on an I/O
/// error, 2 if the TCP port cannot be bound.
pub fn run_agent(opts: &LaunchOptions) -> AppExit {
    install_stderr_logger();
    let defaults = ServerDefaults::from_launch(opts);
    match opts.agent {
        None => {
            eprintln!("pinger: run_agent needs --agent");
            AppExit::from_code(2)
        }
        Some(AgentTransport::Stdio) => {
            info!("agent: serving stdio ({:?})", defaults.mode);
            let stdin = std::io::stdin().lock();
            // Locked per write only: a lock held for the session could
            // block another thread's print forever.
            match serve(defaults, stdin, StdoutLines) {
                Ok(()) => AppExit::Success,
                Err(e) if e.kind() == ErrorKind::BrokenPipe => AppExit::Success,
                Err(e) => {
                    eprintln!("pinger: agent stdio: {e}");
                    AppExit::from_code(1)
                }
            }
        }
        Some(AgentTransport::Tcp(port)) => {
            let ip = opts.agent_bind.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
            serve_tcp(defaults, SocketAddr::new(ip, port))
        }
    }
}

/// stdout, locked for each write.
struct StdoutLines;

impl Write for StdoutLines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        std::io::stdout().lock().write(buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        std::io::stdout().lock().write_all(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stdout().lock().flush()
    }
}

fn serve_tcp(defaults: ServerDefaults, addr: SocketAddr) -> AppExit {
    let listener = match TcpListener::bind(addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("pinger: cannot listen on {addr}: {e}");
            return AppExit::from_code(2);
        }
    };
    let local = listener.local_addr().unwrap_or(addr);
    println!("listening={local}");
    if let Err(e) = std::io::stdout().flush() {
        warn!("agent: stdout: {e}");
    }
    info!("agent: serving tcp on {local} ({:?})", defaults.mode);
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => spawn_connection(defaults.clone(), stream),
            Err(e) => warn!("agent: accept failed: {e}"),
        }
    }
    AppExit::Success
}

fn spawn_connection(defaults: ServerDefaults, stream: TcpStream) {
    let peer = stream
        .peer_addr()
        .map_or_else(|_| "?".to_string(), |a| a.to_string());
    let spawned = std::thread::Builder::new()
        .name(format!("agent {peer}"))
        .spawn(move || {
            info!("agent: {peer} connected");
            let reader = match stream.try_clone() {
                Ok(s) => BufReader::new(s),
                Err(e) => {
                    warn!("agent: {peer}: {e}");
                    return;
                }
            };
            if let Err(e) = stream.set_nodelay(true) {
                warn!("agent: {peer}: {e}");
            }
            match serve(defaults, reader, &stream) {
                Ok(()) => info!("agent: {peer} done"),
                Err(e) => warn!("agent: {peer}: {e}"),
            }
        });
    if let Err(e) = spawned {
        warn!("agent: cannot start a thread for a connection: {e}");
    }
}

/// Logs to stderr for the whole process (the per-session games are built
/// without a logger of their own, see `runtime::offscreen_plugins`).
fn install_stderr_logger() {
    if bevy::log::tracing::dispatcher::has_been_set() {
        return;
    }
    // Bevy's logger (its filters, `RUST_LOG`) writes to stderr; building it
    // once in a throwaway app installs it globally.
    let mut app = bevy::app::App::new();
    app.add_plugins(bevy::log::LogPlugin::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> ServerDefaults {
        ServerDefaults {
            mode: SessionMode::HeadlessCpu,
            seed: 5,
            tunables_dir: None,
            wave_threads: Some(1),
            screen_size: Some(UVec2::new(4, 4)),
            record_dir: None,
            perf_log: Some(PathBuf::from("perf.csv")),
            pace_hz: Some(60),
        }
    }

    fn reset(backend: Option<pinger_agent_protocol::Backend>, seed: Option<u64>) -> Request {
        Request::Reset {
            seed,
            tunables: Default::default(),
            backend,
            channel: Default::default(),
            obs: Default::default(),
            salient: Vec::new(),
        }
    }

    #[test]
    fn launch_options_are_reset_defaults() {
        use pinger_agent_protocol::Backend;
        let d = defaults();
        let cfg = d.session_config(reset(None, None)).expect("cfg");
        assert_eq!((cfg.mode, cfg.seed), (SessionMode::HeadlessCpu, 5));
        assert_eq!(cfg.screen_size, None, "CPU games have no screen");
        assert_eq!(cfg.wave_threads, Some(1));
        assert_eq!(cfg.perf_log, Some(PathBuf::from("perf.csv")));
        assert_eq!(cfg.pace_hz, Some(60));
        let cfg = d
            .session_config(reset(Some(Backend::Cpu), Some(9)))
            .expect("cfg");
        assert_eq!(cfg.seed, 9);
        let err = d
            .session_config(reset(Some(Backend::Gpu), None))
            .expect_err("cpu server");
        assert_eq!(err.code, ErrorCode::Unsupported);

        let gpu = ServerDefaults {
            mode: SessionMode::HeadlessGpu,
            ..defaults()
        };
        assert!(gpu.capabilities().contains(&"gpu".to_string()));
        assert!(!d.capabilities().contains(&"gpu".to_string()));
        let cfg = gpu.session_config(reset(None, None)).expect("cfg");
        assert_eq!(cfg.mode, SessionMode::HeadlessGpu);
        assert_eq!(cfg.screen_size, Some(UVec2::new(4, 4)));
        let cfg = gpu
            .session_config(reset(Some(Backend::Cpu), None))
            .expect("cfg");
        assert_eq!(cfg.mode, SessionMode::HeadlessCpu);
    }

    fn answer(server: &mut Server, line: &str) -> Envelope<Response> {
        server.handle_line(line.as_bytes()).expect("not blank").0
    }

    fn code(resp: &Envelope<Response>) -> Option<ErrorCode> {
        match resp.msg {
            Response::Error { code, .. } => Some(code),
            _ => None,
        }
    }

    #[test]
    fn recorded_file_names() {
        assert_eq!(utc_stamp(0), "19700101T000000Z");
        assert_eq!(utc_stamp(951_782_400), "20000229T000000Z");
        assert_eq!(utc_stamp(1_797_102_245), "20261212T190405Z");
        assert_eq!(
            session_file_name("20261212T190405Z", 16, 4242, 3),
            "20261212T190405Z-seed16-pid4242-s3.pingrec"
        );
        let d = ServerDefaults::from_launch(
            &LaunchOptions::parse(["--headless", "cpu", "--agent", "stdio"]).expect("opts"),
        );
        assert_eq!(d.record_dir, Some(PathBuf::from(DEFAULT_RECORD_DIR)));
        let d = ServerDefaults::from_launch(
            &LaunchOptions::parse(["--headless", "cpu", "--agent", "stdio", "--no-record"])
                .expect("opts"),
        );
        assert_eq!(d.record_dir, None);
    }

    #[test]
    fn order_and_errors_without_a_game() {
        let mut s = Server::new(defaults());
        assert!(s.handle_line(b"  \n").is_none());
        let r = answer(&mut s, r#"{"id":1,"type":"observe"}"#);
        assert_eq!((r.id, code(&r)), (Some(1), Some(ErrorCode::NotReady)));
        let r = answer(&mut s, r#"{"id":2,"type":"hello","protocol_version":99}"#);
        assert_eq!(
            (r.id, code(&r)),
            (Some(2), Some(ErrorCode::VersionMismatch))
        );
        let r = answer(&mut s, r#"{"id":3,"type":"hello","protocol_version":1}"#);
        assert!(matches!(r.msg, Response::Hello { .. }), "{r:?}");
        let r = answer(&mut s, r#"{"id":4,"type":"step","ticks":1}"#);
        assert_eq!((r.id, code(&r)), (Some(4), Some(ErrorCode::NotReady)));
        let r = answer(&mut s, "{not json");
        assert_eq!((r.id, code(&r)), (None, Some(ErrorCode::BadRequest)));
        let (r, _) = s.handle_line(b"\xff\xfe\n").expect("answered");
        assert_eq!(code(&r), Some(ErrorCode::BadRequest));
        let r = answer(&mut s, r#"{"id":5,"type":"teleport"}"#);
        assert_eq!((r.id, code(&r)), (Some(5), Some(ErrorCode::BadRequest)));
        let r = answer(&mut s, r#"{"id":6,"type":"reset","backend":"gpu"}"#);
        assert_eq!((r.id, code(&r)), (Some(6), Some(ErrorCode::Unsupported)));
        let (r, flow) = s
            .handle_line(br#"{"id":7,"type":"close"}"#)
            .expect("answered");
        assert_eq!(
            (r, flow),
            (Envelope::new(Some(7), Response::Closed), Flow::Close)
        );
    }

    #[test]
    fn serve_answers_every_line_in_order() {
        let input = "{\"id\":1,\"type\":\"hello\",\"protocol_version\":1}\n\n\
                     {\"id\":2,\"type\":\"note\",\"text\":\"x\"}\n\
                     {\"id\":3,\"type\":\"close\"}\n\
                     {\"id\":4,\"type\":\"observe\"}\n";
        let mut out = Vec::new();
        serve(defaults(), input.as_bytes(), &mut out).expect("serve");
        let lines: Vec<Envelope<Response>> = String::from_utf8(out)
            .expect("utf8")
            .lines()
            .map(|l| decode_envelope(l).expect("response"))
            .collect();
        let ids: Vec<_> = lines.iter().map(|r| r.id).collect();
        assert_eq!(
            ids,
            [Some(1), Some(2), Some(3)],
            "close ends the connection"
        );
        assert_eq!(code(&lines[1]), Some(ErrorCode::NotReady));
        assert_eq!(lines[2].msg, Response::Closed);
    }
}

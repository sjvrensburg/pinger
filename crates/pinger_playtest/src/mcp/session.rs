//! Sessions of the MCP server (P6-09): each one game in its own
//! `pinger --agent stdio` process, and the table of open sessions.
//!
//! A session talks to its game through a [`GameLink`] (the real one is a
//! [`ProcessClient`]; tests use fakes). When the process dies, the session
//! is marked dead and every later call on it answers with what happened;
//! the server and the other sessions go on (crash isolation). The levers a
//! session last commanded are kept here, so tools can change one lever and
//! leave the others as they are.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use pinger_agent_protocol::client::{ClientError, ProcessClient};
use pinger_agent_protocol::{
    Backend, Channel, Observation, ObservationMsg, PilotCommand, Request, Response,
};

use super::render::{RenderOpts, render};

/// How a session reaches its game.
pub trait GameLink: Send {
    /// Send one request and return its response.
    fn request(&mut self, req: &Request) -> Result<Response, ClientError>;
    /// End the game cleanly (`close`, then wait for the process); how it
    /// ended, for the report.
    fn close(&mut self) -> String;
    /// How the process ended, if it has (`None`: still running).
    fn exit_status(&mut self) -> Option<String>;
}

impl GameLink for ProcessClient {
    fn request(&mut self, req: &Request) -> Result<Response, ClientError> {
        (**self).request(req)
    }

    fn close(&mut self) -> String {
        match ProcessClient::close(self) {
            Ok(status) => status.to_string(),
            Err(e) => format!("not cleanly: {e}"),
        }
    }

    fn exit_status(&mut self) -> Option<String> {
        match self.child().try_wait() {
            Ok(Some(status)) => Some(status.to_string()),
            Ok(None) => None,
            Err(e) => Some(format!("unknown ({e})")),
        }
    }
}

/// The game's log file in a session's directory (the child's stderr).
pub const GAME_LOG: &str = "game.log";

/// One game.
pub struct Session {
    /// Its id (`s1`, ...).
    pub id: String,
    /// Run seed.
    pub seed: u64,
    /// Wave backend.
    pub backend: Backend,
    /// Attach the image to every result.
    pub image: bool,
    /// Its directory: the game's log and the automatic recording.
    pub dir: PathBuf,
    link: Option<Box<dyn GameLink>>,
    levers: PilotCommand,
    last_tick: Option<u64>,
    heading_deg: Option<u16>,
    dead: Option<String>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("id", &self.id)
            .field("seed", &self.seed)
            .field("backend", &self.backend)
            .field("dir", &self.dir)
            .field("dead", &self.dead)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// A session on `link`, levers at their defaults.
    pub fn new(
        id: impl Into<String>,
        seed: u64,
        backend: Backend,
        image: bool,
        dir: impl Into<PathBuf>,
        link: Box<dyn GameLink>,
    ) -> Self {
        Self {
            id: id.into(),
            seed,
            backend,
            image,
            dir: dir.into(),
            link: Some(link),
            levers: PilotCommand::default(),
            last_tick: None,
            heading_deg: None,
            dead: None,
        }
    }

    /// The levers as last commanded (no actions).
    pub fn levers(&self) -> &PilotCommand {
        &self.levers
    }

    /// The levers are now `cmd` (its actions fired once).
    pub fn set_levers(&mut self, cmd: &PilotCommand) {
        self.levers = cmd.held();
    }

    /// What the compass showed in the last observation (`None` outside a
    /// dive). Time passes only with a request that answers one, so it is
    /// what the compass shows now.
    pub fn heading_deg(&self) -> Option<f32> {
        self.heading_deg.map(f32::from)
    }

    /// Why the session is dead, if it is.
    pub fn dead(&self) -> Option<&str> {
        self.dead.as_deref()
    }

    /// Send `req`. A game error is an `Err` and the session goes on; a
    /// broken link marks the session dead.
    pub fn call(&mut self, req: &Request) -> Result<Response, String> {
        if let Some(why) = &self.dead {
            return Err(why.clone());
        }
        let Some(link) = self.link.as_mut() else {
            return Err(format!("session {} has ended", self.id));
        };
        match link.request(req) {
            Ok(Response::Error { code, message }) => Err(format!(
                "the game refused the request ({}): {message}",
                serde_json::to_value(code)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default()
            )),
            Ok(resp) => Ok(resp),
            Err(ClientError::Game { message, .. }) => {
                Err(format!("the game refused the request: {message}"))
            }
            Err(e) => Err(self.mark_dead(&e)),
        }
    }

    /// The game is gone: say so, once and for every later call.
    fn mark_dead(&mut self, cause: &ClientError) -> String {
        let status = self
            .link
            .as_mut()
            .and_then(|l| l.exit_status())
            .unwrap_or_else(|| "still running, not answering; stopped".into());
        // Dropping the link kills the process if it still runs.
        self.link = None;
        let log = self.dir.join(GAME_LOG);
        let tail = log_tail(&log, 8);
        let mut why = format!(
            "session {}: the game process failed ({cause}); exit status: {status}. Game log: {}",
            self.id,
            log.display()
        );
        if !tail.is_empty() {
            why.push_str("\nlast log lines:\n");
            why.push_str(&tail);
        }
        why.push_str(
            "\nThis session is over: call end_session to clear it (it returns any recording), \
             then start_session for a new game.",
        );
        self.dead = Some(why.clone());
        why
    }

    /// Send a request answered by an observation and return its fair part.
    /// An observation with oracle data is refused (ADR 0008 R4): this
    /// server never asks for any, so it would be a bug in the game.
    pub fn observe(&mut self, req: &Request) -> Result<Observation, String> {
        match self.call(req)? {
            Response::Observation(msg) => {
                let obs = fair_only(*msg)?;
                self.heading_deg = obs.hud.as_ref().map(|h| h.heading_deg);
                Ok(obs)
            }
            other => Err(format!("unexpected answer from the game: {other:?}")),
        }
    }

    /// Send a request answered by `ok` and return the tick.
    pub fn ok(&mut self, req: &Request) -> Result<u64, String> {
        match self.call(req)? {
            Response::Ok { tick } => Ok(tick),
            other => Err(format!("unexpected answer from the game: {other:?}")),
        }
    }

    /// The text of `obs`, listing only the events since the previous
    /// rendered observation.
    pub fn render(&mut self, obs: &Observation, grid: bool) -> String {
        let text = render(
            obs,
            &RenderOpts {
                session: &self.id,
                events_after: self.last_tick,
                grid,
            },
        );
        self.last_tick = Some(obs.tick);
        text
    }

    /// End the game (if it still runs) and wait for its process; how it
    /// ended.
    pub fn close(&mut self) -> String {
        match self.link.take() {
            Some(mut link) => link.close(),
            None => self
                .dead
                .as_ref()
                .map_or("already ended".into(), |_| "it had failed".into()),
        }
    }
}

/// The fair part of `msg`, or an error if it carries any oracle data.
pub fn fair_only(msg: ObservationMsg) -> Result<Observation, String> {
    if msg.oracle.is_some() || msg.fair.channel != Channel::Fair {
        return Err(
            "refused: the game sent oracle data on an MCP session (ADR 0008 R4); nothing of it \
             is shown"
                .into(),
        );
    }
    Ok(msg.fair)
}

/// The last `n` lines of the file at `path` (empty if unreadable).
pub fn log_tail(path: &Path, n: usize) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// A session shared between tool calls.
pub type SharedSession = Arc<Mutex<Session>>;

/// Lock a session (a panic in another call does not lock it for good).
pub fn lock(s: &SharedSession) -> std::sync::MutexGuard<'_, Session> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The open sessions, by id.
#[derive(Debug)]
pub struct SessionTable {
    next: u64,
    max: usize,
    reserved: usize,
    sessions: BTreeMap<String, SharedSession>,
}

impl SessionTable {
    /// An empty table holding at most `max` sessions.
    pub fn new(max: usize) -> Self {
        Self {
            next: 1,
            max: max.max(1),
            reserved: 0,
            sessions: BTreeMap::new(),
        }
    }

    /// A fresh id for a session about to start, if there is room. Pair it
    /// with [`insert`](Self::insert) or [`release`](Self::release).
    pub fn reserve(&mut self) -> Result<String, String> {
        if self.sessions.len() + self.reserved >= self.max {
            return Err(format!(
                "{} sessions are open (at most {}): end one first ({})",
                self.sessions.len(),
                self.max,
                self.ids().join(", ")
            ));
        }
        let id = format!("s{}", self.next);
        self.next += 1;
        self.reserved += 1;
        Ok(id)
    }

    /// A reserved id that did not become a session.
    pub fn release(&mut self) {
        self.reserved = self.reserved.saturating_sub(1);
    }

    /// Add a session started under a reserved id.
    pub fn insert(&mut self, session: Session) -> SharedSession {
        self.release();
        let shared = Arc::new(Mutex::new(session));
        let id = lock(&shared).id.clone();
        self.sessions.insert(id, shared.clone());
        shared
    }

    /// Open session ids, in order.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.sessions.keys().cloned().collect();
        ids.sort_by_key(|id| (id.len(), id.clone()));
        ids
    }

    /// The session `id`, or the only open one when `id` is `None`.
    pub fn resolve(&self, id: Option<&str>) -> Result<SharedSession, String> {
        match id {
            Some(id) => self.sessions.get(id.trim()).cloned().ok_or_else(|| {
                if self.sessions.is_empty() {
                    format!("no session `{id}`: none is open; call start_session")
                } else {
                    format!(
                        "no session `{id}`; open sessions: {}",
                        self.ids().join(", ")
                    )
                }
            }),
            None => match self.sessions.len() {
                0 => Err("no session is open: call start_session first".into()),
                1 => Ok(self.sessions.values().next().cloned().expect("one session")),
                _ => Err(format!(
                    "several sessions are open ({}): pass `session`",
                    self.ids().join(", ")
                )),
            },
        }
    }

    /// Take the session `id` (or the only open one) out of the table.
    pub fn remove(&mut self, id: Option<&str>) -> Result<SharedSession, String> {
        let shared = self.resolve(id)?;
        let key = lock(&shared).id.clone();
        self.sessions.remove(&key);
        Ok(shared)
    }

    /// Take every session out (server shutdown).
    pub fn drain(&mut self) -> Vec<SharedSession> {
        std::mem::take(&mut self.sessions).into_values().collect()
    }

    /// Open sessions.
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    /// No session is open.
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use pinger_agent_protocol::{OracleObservation, codec::encode_line};
    use std::collections::VecDeque;
    use std::sync::Mutex as StdMutex;

    /// A scripted game: answers from a list, records what it was sent.
    pub(crate) struct FakeLink {
        pub answers: VecDeque<Result<Response, ClientError>>,
        pub sent: Arc<StdMutex<Vec<String>>>,
        pub status: Option<String>,
    }

    impl FakeLink {
        pub(crate) fn new(answers: Vec<Result<Response, ClientError>>) -> Self {
            Self {
                answers: answers.into(),
                sent: Arc::new(StdMutex::new(Vec::new())),
                status: None,
            }
        }
    }

    impl GameLink for FakeLink {
        fn request(&mut self, req: &Request) -> Result<Response, ClientError> {
            self.sent
                .lock()
                .expect("sent")
                .push(encode_line(req).expect("encode").trim_end().to_owned());
            match self.answers.pop_front() {
                Some(a) => a,
                None => {
                    self.status = Some("exit status: 101".into());
                    Err(ClientError::Closed)
                }
            }
        }

        fn close(&mut self) -> String {
            "exit status: 0".into()
        }

        fn exit_status(&mut self) -> Option<String> {
            self.status.clone()
        }
    }

    pub(crate) fn obs_at(tick: u64, screen: &str) -> Response {
        Response::Observation(Box::new(ObservationMsg::fair(Observation {
            tick,
            time_s: tick as f64 / 60.0,
            screen: screen.into(),
            ..Default::default()
        })))
    }

    fn session(answers: Vec<Result<Response, ClientError>>) -> Session {
        Session::new(
            "s1",
            7,
            Backend::Cpu,
            false,
            std::env::temp_dir().join("pinger-mcp-no-such-dir"),
            Box::new(FakeLink::new(answers)),
        )
    }

    #[test]
    fn table_resolves_ids() {
        let mut t = SessionTable::new(2);
        assert!(t.resolve(None).unwrap_err().contains("start_session"));
        let a = t.reserve().expect("room");
        let b = t.reserve().expect("room");
        assert_eq!((a.as_str(), b.as_str()), ("s1", "s2"));
        assert!(t.reserve().is_err(), "two reserved fill a table of two");
        t.insert(session(vec![]));
        t.release();
        assert_eq!(t.ids(), vec!["s1".to_string()]);
        assert_eq!(lock(&t.resolve(None).expect("the only one")).id, "s1");
        assert!(t.resolve(Some("s9")).unwrap_err().contains("s1"));
        let mut s2 = session(vec![]);
        s2.id = "s2".into();
        assert_eq!(t.reserve().expect("room again"), "s3");
        t.insert(s2);
        assert_eq!(t.len(), 2);
        assert!(t.resolve(None).unwrap_err().contains("several"));
        assert_eq!(lock(&t.resolve(Some(" s2 ")).expect("by id")).id, "s2");
        assert!(t.reserve().is_err(), "full");
        let gone = t.remove(Some("s1")).expect("remove");
        assert_eq!(lock(&gone).id, "s1");
        assert_eq!(t.ids(), vec!["s2".to_string()]);
        assert_eq!(t.drain().len(), 1);
        assert!(t.is_empty());
    }

    #[test]
    fn ids_sort_numerically() {
        let mut t = SessionTable::new(20);
        for n in [10, 2, 1] {
            let mut s = session(vec![]);
            s.id = format!("s{n}");
            t.insert(s);
        }
        assert_eq!(t.ids(), vec!["s1", "s2", "s10"]);
    }

    #[test]
    fn a_dead_game_ends_the_session_not_the_server() {
        let mut s = session(vec![Ok(obs_at(5, "dive"))]);
        assert_eq!(s.observe(&Request::Observe).expect("alive").tick, 5);
        let err = s.observe(&Request::Step { ticks: 1 }).unwrap_err();
        assert!(err.contains("the game process failed"), "{err}");
        assert!(err.contains("exit status: 101"), "{err}");
        assert!(err.contains("end_session"), "{err}");
        assert!(s.dead().is_some());
        // Every later call says the same, without touching a link.
        assert_eq!(s.observe(&Request::Observe).unwrap_err(), err);
        assert_eq!(s.close(), "it had failed");
    }

    #[test]
    fn game_errors_keep_the_session() {
        let mut s = session(vec![
            Ok(Response::Error {
                code: pinger_agent_protocol::ErrorCode::BadRequest,
                message: "bad tunables".into(),
            }),
            Ok(Response::Ok { tick: 3 }),
        ]);
        let err = s.ok(&Request::Observe).unwrap_err();
        assert!(
            err.contains("bad_request") && err.contains("bad tunables"),
            "{err}"
        );
        assert!(s.dead().is_none());
        assert_eq!(s.ok(&Request::Note { text: "x".into() }), Ok(3));
    }

    #[test]
    fn oracle_data_is_refused() {
        let leaky = ObservationMsg {
            fair: Observation {
                tick: 1,
                ..Default::default()
            },
            oracle: Some(OracleObservation::default()),
        };
        let mut s = session(vec![Ok(Response::Observation(Box::new(leaky)))]);
        assert!(s.observe(&Request::Observe).unwrap_err().contains("oracle"));
        let oracle_channel = ObservationMsg::fair(Observation {
            channel: Channel::Oracle,
            ..Default::default()
        });
        assert!(fair_only(oracle_channel).is_err());
        assert!(fair_only(ObservationMsg::default()).is_ok());
    }

    #[test]
    fn events_are_shown_once() {
        use pinger_agent_protocol::{GameEvent, GameEventKind};
        let mut s = session(vec![]);
        let mut obs = Observation {
            tick: 10,
            screen: "title".into(),
            events: vec![GameEvent {
                tick: 1,
                kind: GameEventKind::ScreenChanged {
                    screen: "title".into(),
                },
            }],
            ..Default::default()
        };
        assert!(s.render(&obs, false).contains("screen -> title"));
        obs.tick = 20;
        assert!(!s.render(&obs, false).contains("EVENTS"), "already shown");
    }

    #[test]
    fn levers_are_kept_without_actions() {
        let mut s = session(vec![]);
        let cmd = PilotCommand {
            throttle: 0.5,
            actions: vec![pinger_agent_protocol::PilotAction::Blow],
            ..Default::default()
        };
        s.set_levers(&cmd);
        assert_eq!(s.levers().throttle, 0.5);
        assert!(s.levers().actions.is_empty());
    }
}

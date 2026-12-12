//! A blocking JSON-lines client for the agent protocol (P2-15).
//!
//! [`Client`] speaks the protocol over any reader/writer pair: it numbers its
//! requests, sends each as one [`Envelope`] line and reads the response with
//! the same id. [`ProcessClient`] runs the game as a child process
//! (`pinger --agent stdio --headless cpu`) and talks to its stdin/stdout;
//! [`TcpClient`] connects to `pinger --agent tcp:PORT`.
//!
//! ```no_run
//! use std::process::Command;
//! use pinger_agent_protocol::client::ProcessClient;
//! use pinger_agent_protocol::{PilotCommand, Request};
//!
//! let mut cmd = Command::new("pinger");
//! cmd.args(["--agent", "stdio", "--headless", "cpu"]);
//! let mut game = ProcessClient::spawn(cmd)?;
//! game.hello("my-bot")?;
//! let obs = game.request_observation(&Request::Reset {
//!     seed: Some(42),
//!     tunables: Default::default(),
//!     backend: None,
//!     channel: Default::default(),
//!     obs: Default::default(),
//!     salient: pinger_agent_protocol::SalientEvent::default_set(),
//! })?;
//! assert_eq!(obs.tick, 0);
//! game.request_ok(&Request::Act { pilot: Some(PilotCommand::default()), ui: vec![] })?;
//! let obs = game.request_observation(&Request::Step { ticks: 60 })?;
//! assert_eq!(obs.tick, 60);
//! game.close()?;
//! # Ok::<(), pinger_agent_protocol::client::ClientError>(())
//! ```
//!
//! Std only (no async runtime): calls block until the game answers. The
//! game never answers out of order, so one request is in flight at a time.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::ops::{Deref, DerefMut};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};

use crate::PROTOCOL_VERSION;
use crate::codec::{BadLine, CodecError, decode_envelope, encode_line};
use crate::session::{Envelope, ErrorCode, ObservationMsg, Request, Response};

/// A client call failed.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Transport error (or the game could not be started).
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// A request could not be encoded.
    #[error("{0}")]
    Codec(#[from] CodecError),
    /// The game sent a line that is not a response.
    #[error("bad response line: {0}")]
    BadResponse(#[from] BadLine),
    /// The game closed the connection (or exited).
    #[error("the game closed the connection")]
    Closed,
    /// The response does not answer the request just sent.
    #[error("response id {got:?} does not match request id {expected}")]
    IdMismatch {
        /// The request's id.
        expected: u64,
        /// The response's.
        got: Option<u64>,
    },
    /// The game answered with an error.
    #[error("game error ({code:?}): {message}")]
    Game {
        /// Kind.
        code: ErrorCode,
        /// Detail.
        message: String,
    },
    /// The game answered with another kind of response than the call expects.
    #[error("expected {expected}, got {got:?}")]
    Unexpected {
        /// What the call expected.
        expected: &'static str,
        /// What came.
        got: Box<Response>,
    },
}

impl ClientError {
    /// `resp` as an error: [`ClientError::Game`] for an error response, else
    /// [`ClientError::Unexpected`].
    fn from_response(expected: &'static str, resp: Response) -> Self {
        match resp {
            Response::Error { code, message } => Self::Game { code, message },
            other => Self::Unexpected {
                expected,
                got: Box::new(other),
            },
        }
    }
}

/// A protocol client over a line reader and a writer. See the
/// [module docs](self).
pub struct Client<R, W> {
    reader: R,
    writer: W,
    next_id: u64,
}

impl<R: BufRead, W: Write> Client<R, W> {
    /// A client reading responses from `reader` and writing requests to
    /// `writer`. Ids start at 1.
    pub fn new(reader: R, writer: W) -> Self {
        Self {
            reader,
            writer,
            next_id: 1,
        }
    }

    /// Send `req` with the next id and return the response with that id.
    /// An error response is returned as `Ok(Response::Error { .. })`.
    pub fn request(&mut self, req: &Request) -> Result<Response, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let line = encode_line(&Envelope::new(Some(id), req))?;
        self.write(line.as_bytes())?;
        let resp = self.read_response()?;
        if resp.id != Some(id) {
            return Err(ClientError::IdMismatch {
                expected: id,
                got: resp.id,
            });
        }
        Ok(resp.msg)
    }

    /// Send `line` as it is (a newline is added if missing) and return the
    /// next response, whatever its id. For testing the game's error
    /// handling with malformed requests.
    pub fn send_line(&mut self, line: &str) -> Result<Envelope<Response>, ClientError> {
        let mut line = line.to_owned();
        if !line.ends_with('\n') {
            line.push('\n');
        }
        self.write(line.as_bytes())?;
        self.read_response()
    }

    /// Read the next response line (blank lines are skipped).
    pub fn read_response(&mut self) -> Result<Envelope<Response>, ClientError> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line).map_err(io_error)? == 0 {
                return Err(ClientError::Closed);
            }
            if !line.trim().is_empty() {
                return Ok(decode_envelope(&line)?);
            }
        }
    }

    /// The handshake with this build's [`PROTOCOL_VERSION`]; returns the
    /// game's capabilities.
    pub fn hello(&mut self, client: &str) -> Result<Vec<String>, ClientError> {
        match self.request(&Request::Hello {
            protocol_version: PROTOCOL_VERSION,
            client: client.to_owned(),
        })? {
            Response::Hello { capabilities, .. } => Ok(capabilities),
            other => Err(ClientError::from_response("hello", other)),
        }
    }

    /// Send a request answered by an observation (`reset`, `observe`,
    /// `step`, `macro`) and return it; an error response is an `Err`.
    pub fn request_observation(&mut self, req: &Request) -> Result<ObservationMsg, ClientError> {
        match self.request(req)? {
            Response::Observation(obs) => Ok(*obs),
            other => Err(ClientError::from_response("observation", other)),
        }
    }

    /// Send a request answered by `ok` (`act`, `note`, `save_replay`) and
    /// return the tick; an error response is an `Err`.
    pub fn request_ok(&mut self, req: &Request) -> Result<u64, ClientError> {
        match self.request(req)? {
            Response::Ok { tick } => Ok(tick),
            other => Err(ClientError::from_response("ok", other)),
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), ClientError> {
        self.writer
            .write_all(bytes)
            .and_then(|()| self.writer.flush())
            .map_err(io_error)
    }
}

/// A peer that went away is [`ClientError::Closed`]; anything else is I/O.
fn io_error(e: std::io::Error) -> ClientError {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset};
    match e.kind() {
        BrokenPipe | ConnectionReset | ConnectionAborted => ClientError::Closed,
        _ => ClientError::Io(e),
    }
}

/// A client of `pinger --agent tcp:PORT`.
pub type TcpClient = Client<BufReader<TcpStream>, TcpStream>;

impl TcpClient {
    /// Connect to a game serving TCP at `addr`.
    pub fn connect(addr: impl ToSocketAddrs) -> Result<Self, ClientError> {
        let stream = TcpStream::connect(addr)?;
        stream.set_nodelay(true)?;
        Ok(Self::new(BufReader::new(stream.try_clone()?), stream))
    }
}

/// The game as a child process, spoken to over its stdin/stdout
/// (`pinger --agent stdio`). Derefs to its [`Client`].
///
/// Dropping it kills the game if it is still running (and waits for it);
/// [`close`](Self::close) ends it cleanly.
pub struct ProcessClient {
    client: Client<BufReader<ChildStdout>, ChildStdin>,
    child: Child,
}

impl ProcessClient {
    /// Start `cmd` with piped stdin and stdout. stderr (the game's logs) is
    /// left as `cmd` has it: inherited unless set.
    pub fn spawn(mut cmd: Command) -> Result<Self, ClientError> {
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            // Both were requested as pipes just above.
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("child has no stdin/stdout pipe").into());
        };
        Ok(Self {
            client: Client::new(BufReader::new(stdout), stdin),
            child,
        })
    }

    /// The child process (its id, or to wait for it).
    pub fn child(&mut self) -> &mut Child {
        &mut self.child
    }

    /// Send `close`, then wait for the game to exit.
    pub fn close(&mut self) -> Result<ExitStatus, ClientError> {
        match self.client.request(&Request::Close) {
            Ok(Response::Closed) | Err(ClientError::Closed) => {}
            Ok(other) => return Err(ClientError::from_response("closed", other)),
            Err(e) => return Err(e),
        }
        Ok(self.child.wait()?)
    }
}

impl Deref for ProcessClient {
    type Target = Client<BufReader<ChildStdout>, ChildStdin>;

    fn deref(&self) -> &Self::Target {
        &self.client
    }
}

impl DerefMut for ProcessClient {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.client
    }
}

impl Drop for ProcessClient {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{decode_line, write_message};

    /// A fake game: answers a scripted list of response lines.
    fn client_with(responses: &[&str]) -> Client<std::io::Cursor<Vec<u8>>, Vec<u8>> {
        let text: String = responses.iter().map(|l| format!("{l}\n")).collect();
        Client::new(std::io::Cursor::new(text.into_bytes()), Vec::new())
    }

    #[test]
    fn requests_are_numbered_and_matched() {
        let mut c = client_with(&[
            r#"{"id":1,"type":"hello","protocol_version":1,"build":"t","capabilities":["fair"]}"#,
            "",
            r#"{"id":2,"type":"observation","tick":0,"screen":"title"}"#,
            r#"{"id":3,"type":"ok","tick":0}"#,
            r#"{"id":4,"type":"error","code":"not_ready","message":"no"}"#,
            r#"{"id":9,"type":"ok","tick":0}"#,
        ]);
        assert_eq!(c.hello("t").expect("hello"), vec!["fair".to_string()]);
        assert_eq!(
            c.request_observation(&Request::Observe)
                .expect("obs")
                .screen,
            "title"
        );
        assert_eq!(
            c.request_ok(&Request::Note { text: "n".into() })
                .expect("ok"),
            0
        );
        assert!(matches!(
            c.request_ok(&Request::Step { ticks: 1 }),
            Err(ClientError::Game {
                code: ErrorCode::NotReady,
                ..
            })
        ));
        assert!(matches!(
            c.request(&Request::Observe),
            Err(ClientError::IdMismatch {
                expected: 5,
                got: Some(9)
            })
        ));
        assert!(matches!(
            c.request(&Request::Observe),
            Err(ClientError::Closed)
        ));

        let sent = String::from_utf8(c.writer.clone()).expect("utf8");
        let ids: Vec<Option<u64>> = sent
            .lines()
            .map(|l| decode_line::<Envelope<Request>>(l).expect("request").id)
            .collect();
        assert_eq!(ids, (1..=6).map(Some).collect::<Vec<_>>());
    }

    #[test]
    fn raw_lines_and_bad_responses() {
        let mut buf = Vec::new();
        write_message(&mut buf, &Envelope::new(None, Response::Closed)).expect("write");
        buf.extend_from_slice(b"garbage\n");
        let mut c = Client::new(buf.as_slice(), Vec::new());
        let resp = c.send_line("not json").expect("resp");
        assert_eq!(resp, Envelope::new(None, Response::Closed));
        assert_eq!(c.writer, b"not json\n");
        assert!(matches!(
            c.read_response(),
            Err(ClientError::BadResponse(_))
        ));
    }
}

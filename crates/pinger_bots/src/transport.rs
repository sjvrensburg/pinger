//! Where a bot's requests go: anything that answers a [`Request`] with a
//! [`Response`].
//!
//! * out of process: the protocol [`Client`] (a `pinger --agent stdio` child
//!   through [`ProcessClient`], or a TCP connection);
//! * in process: [`FnTransport`] around any closure, e.g. the game crate's
//!   `agent::transport::Server::handle` (this crate cannot name it: it is
//!   engine-free).

use std::io::{BufRead, Write};

use pinger_agent_protocol::client::{Client, ClientError, ProcessClient};
use pinger_agent_protocol::{Request, Response};

/// A transport failed (not an error *response*: those come back as
/// [`Response::Error`]).
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    /// The JSON-lines client failed (I/O, closed pipe, bad line).
    #[error("{0}")]
    Client(#[from] ClientError),
    /// Anything else (in-process adapters).
    #[error("{0}")]
    Other(String),
}

/// Sends one request and returns its response.
pub trait Transport {
    /// Send `req`, wait for the answer.
    fn send(&mut self, req: &Request) -> Result<Response, TransportError>;
}

impl<R: BufRead, W: Write> Transport for Client<R, W> {
    fn send(&mut self, req: &Request) -> Result<Response, TransportError> {
        Ok(self.request(req)?)
    }
}

impl Transport for ProcessClient {
    fn send(&mut self, req: &Request) -> Result<Response, TransportError> {
        Ok(self.request(req)?)
    }
}

impl<T: Transport + ?Sized> Transport for &mut T {
    fn send(&mut self, req: &Request) -> Result<Response, TransportError> {
        (**self).send(req)
    }
}

/// A transport from a closure (in-process sessions, test doubles).
pub struct FnTransport<F>(pub F);

impl<F: FnMut(&Request) -> Result<Response, TransportError>> Transport for FnTransport<F> {
    fn send(&mut self, req: &Request) -> Result<Response, TransportError> {
        (self.0)(req)
    }
}

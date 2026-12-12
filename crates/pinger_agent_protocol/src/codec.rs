//! JSON-lines codec: one JSON value per `\n`-terminated line (ADR 0008).
//!
//! Compact JSON never contains a raw newline (newlines inside strings are
//! escaped), so a line is always exactly one message. Transports wrap each
//! message in an [`Envelope`] (request id + message, P2-15):
//! [`decode_envelope`] reads one and keeps the id even when the message
//! itself is bad, so the error response can carry it.

use std::io::{BufRead, Write};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::PROTOCOL_VERSION;
use crate::session::{Envelope, ErrorCode, Request, Response};

/// A codec failure.
#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    /// Transport error.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// The line is not a valid message.
    #[error("bad message: {0}")]
    Json(#[from] serde_json::Error),
    /// The `id` is not a non-negative integer.
    #[error("bad id {0}: expected a non-negative integer")]
    BadId(String),
    /// The peer speaks another protocol version.
    #[error("protocol version {found}, this build speaks {expected}")]
    Version {
        /// The peer's version.
        found: u32,
        /// [`PROTOCOL_VERSION`].
        expected: u32,
    },
}

impl CodecError {
    /// The error response to send back for this failure.
    pub fn to_response(&self) -> Response {
        let code = match self {
            Self::Version { .. } => ErrorCode::VersionMismatch,
            Self::Json(_) | Self::BadId(_) => ErrorCode::BadRequest,
            Self::Io(_) => ErrorCode::Internal,
        };
        Response::Error {
            code,
            message: self.to_string(),
        }
    }
}

/// Encode a message as one line, including the trailing `\n`.
pub fn encode_line<T: Serialize>(msg: &T) -> Result<String, CodecError> {
    let mut line = serde_json::to_string(msg)?;
    line.push('\n');
    Ok(line)
}

/// Decode one line (trailing whitespace allowed).
pub fn decode_line<T: DeserializeOwned>(line: &str) -> Result<T, CodecError> {
    Ok(serde_json::from_str(line.trim_end())?)
}

/// A line that is not a valid message, with the id it carried if that much
/// could be read.
#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct BadLine {
    /// The line's `id`, if it was a JSON object with a valid one.
    pub id: Option<u64>,
    /// What was wrong.
    pub error: CodecError,
}

impl BadLine {
    /// The error response to send back, with the id.
    pub fn to_response(&self) -> Envelope<Response> {
        Envelope::new(self.id, self.error.to_response())
    }
}

/// Decode one enveloped line (`{"id":7,"type":...}`; trailing whitespace
/// allowed). The id is read first, so a bad message with a good id still
/// reports the id; a missing or `null` id is `None`.
pub fn decode_envelope<T: DeserializeOwned>(line: &str) -> Result<Envelope<T>, BadLine> {
    let bad = |id, error| BadLine { id, error };
    let mut value: serde_json::Value =
        serde_json::from_str(line.trim_end()).map_err(|e| bad(None, e.into()))?;
    let id = match value.as_object_mut().and_then(|m| m.remove("id")) {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => match v.as_u64() {
            Some(id) => Some(id),
            None => return Err(bad(None, CodecError::BadId(v.to_string()))),
        },
    };
    let msg = T::deserialize(value).map_err(|e| bad(id, e.into()))?;
    Ok(Envelope { id, msg })
}

/// Write one message and flush.
pub fn write_message<T: Serialize>(w: &mut impl Write, msg: &T) -> Result<(), CodecError> {
    w.write_all(encode_line(msg)?.as_bytes())?;
    w.flush()?;
    Ok(())
}

/// Read the next non-empty line and decode it. `Ok(None)` at end of input.
pub fn read_message<T: DeserializeOwned>(r: &mut impl BufRead) -> Result<Option<T>, CodecError> {
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if !line.trim().is_empty() {
            return decode_line(&line).map(Some);
        }
    }
}

/// Check a `hello` from a client against this build's version.
pub fn check_hello(req: &Request) -> Result<(), CodecError> {
    match req {
        Request::Hello {
            protocol_version, ..
        } if *protocol_version != PROTOCOL_VERSION => Err(CodecError::Version {
            found: *protocol_version,
            expected: PROTOCOL_VERSION,
        }),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Observation;

    #[test]
    fn lines_round_trip_and_skip_blank_lines() {
        let reqs = vec![
            Request::Note {
                text: "two\nlines".into(),
            },
            Request::Step { ticks: 60 },
            Request::Close,
        ];
        let mut buf = Vec::new();
        for r in &reqs {
            write_message(&mut buf, r).expect("write");
        }
        let text = String::from_utf8(buf).expect("utf8");
        assert_eq!(text.lines().count(), 3, "one line per message: {text}");
        let mut input = format!("\n{text}\n").into_bytes();
        let mut reader = std::io::BufReader::new(input.as_slice());
        let mut got = Vec::new();
        while let Some(r) = read_message::<Request>(&mut reader).expect("read") {
            got.push(r);
        }
        assert_eq!(got, reqs);
        input.clear();
    }

    #[test]
    fn unknown_fields_are_ignored_unknown_types_are_bad_requests() {
        let r: Request = decode_line(r#"{"type":"step","ticks":5,"hurry":true}"#).expect("parse");
        assert_eq!(r, Request::Step { ticks: 5 });
        let o: Observation =
            decode_line(r#"{"tick":3,"screen":"title","from_the_future":{"x":1}}"#).expect("parse");
        assert_eq!(o.tick, 3);
        let err = decode_line::<Request>(r#"{"type":"teleport"}"#).expect_err("unknown");
        assert!(matches!(
            err.to_response(),
            Response::Error {
                code: ErrorCode::BadRequest,
                ..
            }
        ));
    }

    #[test]
    fn envelopes_keep_the_id_even_when_the_message_is_bad() {
        let ok: Envelope<Request> =
            decode_envelope(r#"{"id":7,"type":"step","ticks":5}"#).expect("ok");
        assert_eq!(ok, Envelope::new(Some(7), Request::Step { ticks: 5 }));
        let line = encode_line(&ok).expect("encode");
        assert_eq!(line, "{\"id\":7,\"type\":\"step\",\"ticks\":5}\n");
        // The derived (flatten) decoder agrees.
        assert_eq!(decode_line::<Envelope<Request>>(&line).expect("decode"), ok);
        let no_id: Envelope<Request> =
            decode_envelope(r#"{"type":"observe","id":null}"#).expect("ok");
        assert_eq!(no_id, Envelope::new(None, Request::Observe));

        let cases = [
            (r#"{"id":3,"type":"teleport"}"#, Some(3)),
            (r#"{"id":4,"type":"step"}"#, Some(4)),
            (r#"{"id":5,"Hello":{}}"#, Some(5)),
            (r#"{"id":"x","type":"observe"}"#, None),
            (r#"{"id":-1,"type":"observe"}"#, None),
            (r#"{"id":1,"type":"#, None),
            ("[1,2]", None),
            ("not json", None),
        ];
        for (line, id) in cases {
            let err = decode_envelope::<Request>(line).expect_err(line);
            assert_eq!(err.id, id, "{line}");
            let resp = err.to_response();
            assert_eq!(resp.id, id);
            assert!(
                matches!(
                    resp.msg,
                    Response::Error {
                        code: ErrorCode::BadRequest,
                        ..
                    }
                ),
                "{line}: {resp:?}"
            );
        }
    }

    #[test]
    fn version_mismatch_is_a_clean_error() {
        let ok = Request::Hello {
            protocol_version: PROTOCOL_VERSION,
            client: "t".into(),
        };
        assert!(check_hello(&ok).is_ok());
        let old = Request::Hello {
            protocol_version: PROTOCOL_VERSION + 1,
            client: "t".into(),
        };
        let err = check_hello(&old).expect_err("mismatch");
        assert!(matches!(
            err.to_response(),
            Response::Error {
                code: ErrorCode::VersionMismatch,
                ..
            }
        ));
    }
}

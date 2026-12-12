//! `.pingrec` replays (ADR 0008 R7): everything needed to re-run a session
//! and check that it came out the same.
//!
//! A `.pingrec` is one JSON document: a [`PingRecHeader`], the run-length
//! encoded [`CommandLog`], the [`Checkpoint`] checksums the game computed while
//! recording, and the agent's think-aloud [`Note`]s.

use std::fmt;
use std::io::{Read, Write};
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::PROTOCOL_VERSION;
use crate::log::CommandLog;

/// Value of [`PingRecHeader::format`].
pub const PINGREC_FORMAT: &str = "pingrec";

/// A 64-bit checksum, written as a `"0x…"` hex string so JSON tools that use
/// doubles do not round it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Checksum(pub u64);

impl fmt::Display for Checksum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:016x}", self.0)
    }
}

impl JsonSchema for Checksum {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Checksum".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "pattern": "^0x[0-9a-f]{1,16}$",
            "description": "64-bit checksum as 0x-prefixed lowercase hex"
        })
    }
}

impl Serialize for Checksum {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Checksum {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let hex = s
            .strip_prefix("0x")
            .ok_or_else(|| serde::de::Error::custom("checksum must start with 0x"))?;
        u64::from_str_radix(hex, 16)
            .map(Checksum)
            .map_err(serde::de::Error::custom)
    }
}

/// The world checksum after tick `tick`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Checkpoint {
    /// Fixed tick (1-based).
    pub tick: u64,
    /// `WorldChecksum` at the end of that tick.
    pub checksum: Checksum,
}

/// Think-aloud text from the agent, stamped with the tick it was written at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Note {
    /// Fixed tick.
    pub tick: u64,
    /// Free text.
    pub text: String,
}

/// Everything that must match for a replay to reproduce the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PingRecHeader {
    /// Always [`PINGREC_FORMAT`].
    pub format: String,
    /// [`PROTOCOL_VERSION`] of the writer.
    pub protocol_version: u32,
    /// Game version (`CARGO_PKG_VERSION`) of the writer.
    pub build: String,
    /// Git commit of the writer, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_sha: Option<String>,
    /// Run seed.
    pub seed: u64,
    /// Runtime mode / wave backend: `headless-cpu`, `headless-gpu` or `windowed`.
    pub backend: String,
    /// Observation channel: `fair` or `oracle` (ADR 0008 R4).
    pub channel: String,
    /// Fixed ticks between checkpoints.
    pub checksum_every: u64,
    /// Full tunables in force, by file name (P0-05 fills this in).
    #[serde(default)]
    pub tunables: std::collections::BTreeMap<String, String>,
}

/// A whole replay file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PingRec {
    /// Run identity.
    pub header: PingRecHeader,
    /// Every tick's commands.
    pub commands: CommandLog,
    /// Checksums taken while recording.
    #[serde(default)]
    pub checkpoints: Vec<Checkpoint>,
    /// Agent notes.
    #[serde(default)]
    pub notes: Vec<Note>,
}

/// Reading or writing a `.pingrec` failed.
#[derive(Debug, thiserror::Error)]
pub enum PingRecError {
    /// File system error.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// Not valid JSON for a `PingRec`.
    #[error("parse: {0}")]
    Json(#[from] serde_json::Error),
    /// The file is not a `.pingrec`.
    #[error("not a pingrec (format {0:?})")]
    Format(String),
    /// Written by an incompatible protocol version.
    #[error("pingrec protocol version {found}, this build reads {expected}")]
    Version {
        /// In the file.
        found: u32,
        /// [`PROTOCOL_VERSION`].
        expected: u32,
    },
}

impl PingRec {
    /// Serialise to a writer (pretty JSON, so diffs of replays are readable).
    pub fn write_to(&self, w: impl Write) -> Result<(), PingRecError> {
        serde_json::to_writer_pretty(w, self)?;
        Ok(())
    }

    /// Parse from a reader and check the format and version.
    pub fn read_from(r: impl Read) -> Result<Self, PingRecError> {
        let rec: Self = serde_json::from_reader(r)?;
        if rec.header.format != PINGREC_FORMAT {
            return Err(PingRecError::Format(rec.header.format));
        }
        if rec.header.protocol_version != PROTOCOL_VERSION {
            return Err(PingRecError::Version {
                found: rec.header.protocol_version,
                expected: PROTOCOL_VERSION,
            });
        }
        Ok(rec)
    }

    /// Write to `path`.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), PingRecError> {
        let file = std::fs::File::create(path)?;
        self.write_to(std::io::BufWriter::new(file))
    }

    /// Read from `path`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, PingRecError> {
        let file = std::fs::File::open(path)?;
        Self::read_from(std::io::BufReader::new(file))
    }

    /// The first checkpoint where `actual` disagrees with this recording:
    /// `(tick, expected, actual)`; `actual` is `None` if the run never reached it.
    pub fn first_divergence(
        &self,
        actual: &[Checkpoint],
    ) -> Option<(u64, Checksum, Option<Checksum>)> {
        self.checkpoints.iter().find_map(|want| {
            let got = actual
                .iter()
                .find(|c| c.tick == want.tick)
                .map(|c| c.checksum);
            (got != Some(want.checksum)).then_some((want.tick, want.checksum, got))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{PilotCommand, TickCommands};

    fn sample() -> PingRec {
        let mut commands = CommandLog::starting_at(1);
        for i in 0..120 {
            commands.push(&TickCommands {
                pilot: PilotCommand {
                    throttle: if i < 60 { 0.0 } else { 1.0 },
                    ..Default::default()
                },
                ui: vec![],
            });
        }
        PingRec {
            header: PingRecHeader {
                format: PINGREC_FORMAT.into(),
                protocol_version: PROTOCOL_VERSION,
                build: "0.1.0".into(),
                git_sha: None,
                seed: 42,
                backend: "headless-cpu".into(),
                channel: "fair".into(),
                checksum_every: 60,
                tunables: Default::default(),
            },
            commands,
            checkpoints: vec![
                Checkpoint {
                    tick: 60,
                    checksum: Checksum(u64::MAX),
                },
                Checkpoint {
                    tick: 120,
                    checksum: Checksum(7),
                },
            ],
            notes: vec![Note {
                tick: 61,
                text: "full ahead".into(),
            }],
        }
    }

    #[test]
    fn round_trip_keeps_full_u64() {
        let rec = sample();
        let mut buf = Vec::new();
        rec.write_to(&mut buf).expect("write");
        let text = String::from_utf8(buf.clone()).expect("utf8");
        assert!(
            text.contains(r#""checksum": "0xffffffffffffffff""#),
            "{text}"
        );
        assert_eq!(PingRec::read_from(buf.as_slice()).expect("read"), rec);
    }

    #[test]
    fn rejects_wrong_format_and_version() {
        let mut rec = sample();
        rec.header.protocol_version = PROTOCOL_VERSION + 1;
        let mut buf = Vec::new();
        rec.write_to(&mut buf).expect("write");
        assert!(matches!(
            PingRec::read_from(buf.as_slice()),
            Err(PingRecError::Version { .. })
        ));
        let mut rec = sample();
        rec.header.format = "nope".into();
        let mut buf = Vec::new();
        rec.write_to(&mut buf).expect("write");
        assert!(matches!(
            PingRec::read_from(buf.as_slice()),
            Err(PingRecError::Format(_))
        ));
    }

    #[test]
    fn divergence_names_first_bad_tick() {
        let rec = sample();
        assert_eq!(rec.first_divergence(&rec.checkpoints), None);
        let mut bad = rec.checkpoints.clone();
        bad[1].checksum = Checksum(8);
        assert_eq!(
            rec.first_divergence(&bad),
            Some((120, Checksum(7), Some(Checksum(8))))
        );
        assert_eq!(
            rec.first_divergence(&bad[..1]),
            Some((120, Checksum(7), None))
        );
    }
}

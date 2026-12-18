//! Refused pings as the pilot perceives them (P2-17), as data.
//!
//! A ping commanded without enough capacitor charge does not fire: the pilot
//! hears a soft "dry click" from the sonar instead (the
//! [`DryClick`](crate::vessel::DryClick) message, for the audio in P5).
//! [`SonarObservation`] holds the last refusal of the dive (when, which
//! kind) and a running count, so a consumer that samples now and then does
//! not miss refusals in between. It carries nothing about the charge: the
//! gauge is [`HudState::sonar`](super::HudState::sonar) (lit segments and
//! ready lamps only).
//!
//! Updated in `FixedUpdate` right after the vessel step
//! ([`PerceptionSystems::Sonar`](super::PerceptionSystems::Sonar)); reset on
//! entering a dive. Derived from the command log and hashed vessel state, so
//! it adds nothing to the checksum.

use bevy::prelude::*;
use pinger_agent_protocol::PingKind;
use serde::{Deserialize, Serialize};

use crate::vessel::{DryClick, wire_ping_kind};

/// One refused ping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingRefused {
    /// The fixed tick of the refusal.
    pub tick: u64,
    /// The ping kind that did not fire.
    pub kind: PingKind,
}

/// The refused pings of the current dive. See the [module docs](self).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SonarObservation {
    /// The most recent refusal, if any this dive.
    pub last_refused: Option<PingRefused>,
    /// Pings refused this dive.
    pub refused_count: u32,
}

impl SonarObservation {
    /// Record one refusal.
    pub fn refuse(&mut self, refused: PingRefused) {
        self.last_refused = Some(refused);
        self.refused_count = self.refused_count.saturating_add(1);
    }
}

/// `FixedUpdate`, after the vessel step: fold this tick's [`DryClick`]s into
/// the [`SonarObservation`].
pub(super) fn hear_dry_clicks(
    mut clicks: MessageReader<DryClick>,
    mut obs: ResMut<SonarObservation>,
) {
    for c in clicks.read() {
        obs.refuse(PingRefused {
            tick: c.tick,
            kind: wire_ping_kind(c.kind),
        });
    }
}

/// `OnEnter(Dive)`: a fresh dive has refused nothing yet.
pub(super) fn reset_sonar(mut obs: ResMut<SonarObservation>) {
    *obs = SonarObservation::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_count_and_serialise_without_charge() {
        let mut obs = SonarObservation::default();
        assert_eq!(obs.last_refused, None);
        obs.refuse(PingRefused {
            tick: 10,
            kind: PingKind::Sweep,
        });
        obs.refuse(PingRefused {
            tick: 12,
            kind: PingKind::Tick,
        });
        assert_eq!(obs.refused_count, 2);
        assert_eq!(
            obs.last_refused,
            Some(PingRefused {
                tick: 12,
                kind: PingKind::Tick
            })
        );
        let text = serde_json::to_string(&obs).expect("json");
        assert_eq!(
            text,
            r#"{"last_refused":{"tick":12,"kind":"tick"},"refused_count":2}"#
        );
        let back: SonarObservation = serde_json::from_str(&text).expect("parse");
        assert_eq!(back, obs);
    }
}

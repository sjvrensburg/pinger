//! Game events for agents (P2-14): screen changes, cockpit warnings, felt
//! impacts and newly heard sounds (P3-10), as protocol [`GameEvent`]s.
//!
//! [`collect_events`] runs once per fixed tick in `FixedLast` and appends what
//! happened in that tick to [`AgentEvents`]. It reads only perception and
//! cockpit data (the screen, the resource alarms the gauges light, the
//! fathometer's warnings, the [`ImpactObservation`]), never world truth, so
//! every event is fair. It writes nothing but [`AgentEvents`], which is not
//! hashed: adding [`AgentEventsPlugin`] does not change a run's checksums.
//!
//! | Event | Source | Fires |
//! |---|---|---|
//! | `screen_changed` | `State<AppState>` | on the first tick in a new state (tick 1 reports the title) |
//! | `warning` `<kind>_<severity>` | [`ResourceAlarm`] | when the alarm crosses (edge-triggered, P2-06) |
//! | `warning` `over_depth` (critical, as on the HUD) | the hull's depth rating | when the sub goes below it |
//! | `warning` `ceiling_proximity` / `floor_proximity` | [`Fathometer`] warnings | on the rising edge |
//! | `impact` | [`ImpactObservation`] | on the tick of the hit |
//! | `heard` | [`HearingState`] (P3-10) | on the onset tick of each new cue that is not one of the sub's own (`is_self` cues never fire) |
//! | `thermocline_crossed` | [`ThermoclineCrossed`] (P5-04) | on the tick the sub crosses a layer (one per layer, in travel order) |
//! | `arm` | the arm's [`ArmNotice`](crate::recorders::ArmNotice), which its lamp shows (Q311) | on the tick an attempt ends: recovered, cancelled or nothing in reach |
//! | `dive_ended` | [`DiveEnded`] (P3-06) | once, when the dive ends (the hull breached) |
//!
//! It also remembers the tick of the last own ping (from [`CurrentCommands`]:
//! the agent's own command), for `wait_until(ping_faded)`.

use bevy::prelude::*;
use pinger_agent_protocol::{
    GameEvent, GameEventKind, PilotAction, SandboxAction, Severity, UiCommand, WarningKind,
};
use pinger_vessel::{ResourceKind, ResourceTuning};

use super::observe::{
    cue_elevation, hull_side, impact_severity, screen_id, severity, warning_kind,
};
use crate::command::CurrentCommands;
use crate::perception::{
    CrossingDirection, Fathometer, HearingState, ImpactObservation, ThermoclineCrossed,
};
use crate::recorders::{ArmOutcome, RecorderState};
use crate::sim::SimTick;
use crate::state::AppState;
use crate::tuning::Tuned;
use crate::vessel::impact::ImpactSeen;
use crate::vessel::{DiveEnded, ResourceAlarm, Vessel};

/// Every agent event of the run, oldest first, plus the edge detectors.
#[derive(Resource, Debug, Default)]
pub struct AgentEvents {
    log: Vec<GameEvent>,
    screen: Option<AppState>,
    impact_seen: ImpactSeen,
    over_depth: bool,
    ceiling_warning: bool,
    floor_warning: bool,
    last_ping_tick: Option<u64>,
    dive_ended: bool,
}

impl AgentEvents {
    /// Every event so far, oldest first.
    pub fn all(&self) -> &[GameEvent] {
        &self.log
    }

    /// Number of events so far.
    pub fn len(&self) -> usize {
        self.log.len()
    }

    /// No event yet.
    pub fn is_empty(&self) -> bool {
        self.log.is_empty()
    }

    /// The events from index `start` on.
    pub fn since(&self, start: usize) -> &[GameEvent] {
        self.log.get(start..).unwrap_or(&[])
    }

    /// The events of the last `window_ticks` ticks before `now` (inclusive),
    /// at most `max` (the newest).
    pub fn recent(&self, now: u64, window_ticks: u64, max: usize) -> &[GameEvent] {
        let from = now.saturating_sub(window_ticks);
        let first = self.log.partition_point(|e| e.tick < from);
        let first = first.max(self.log.len().saturating_sub(max));
        &self.log[first..]
    }

    /// The fixed tick of the last own ping, if any.
    pub fn last_ping_tick(&self) -> Option<u64> {
        self.last_ping_tick
    }

    fn push(&mut self, tick: u64, kind: GameEventKind) {
        self.log.push(GameEvent { tick, kind });
    }

    fn warning(&mut self, tick: u64, id: String, text: String, severity: Severity) {
        self.push(tick, GameEventKind::Warning { id, text, severity });
    }
}

/// Collects [`AgentEvents`]. Added by the agent session; not part of the core
/// plugin (it costs nothing the rules need).
pub struct AgentEventsPlugin;

impl Plugin for AgentEventsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AgentEvents>()
            .add_systems(FixedLast, collect_events);
    }
}

/// The text a gauge alarm shows.
fn alarm_text(kind: ResourceKind, sev: pinger_vessel::Severity) -> String {
    let gauge = match kind {
        ResourceKind::Battery => "BATTERY",
        ResourceKind::Oxygen => "O2",
        ResourceKind::Co2 => "CO2",
        ResourceKind::Hull => "HULL",
        ResourceKind::Temperature => "TEMP",
    };
    let level = match sev {
        pinger_vessel::Severity::Warning => "LOW",
        pinger_vessel::Severity::Critical => "CRITICAL",
        pinger_vessel::Severity::Failure => "FAILURE",
    };
    let level = if kind == ResourceKind::Co2 && sev == pinger_vessel::Severity::Warning {
        "HIGH"
    } else {
        level
    };
    format!("{gauge} {level}")
}

/// The wire id of a gauge alarm, `<gauge>_<severity>`.
fn alarm_id(kind: ResourceKind, sev: pinger_vessel::Severity) -> String {
    let gauge = match warning_kind(kind) {
        WarningKind::Battery => "battery",
        WarningKind::Oxygen => "oxygen",
        WarningKind::Co2 => "co2",
        WarningKind::Hull => "hull",
        WarningKind::Temperature => "temperature",
        WarningKind::OverDepth => "over_depth",
        WarningKind::SonarFault => "sonar",
        WarningKind::ThrusterFault => "thrusters",
        WarningKind::ScrubberFault => "scrubber",
    };
    let level = match severity(sev) {
        Severity::Warning => "warning",
        Severity::Critical => "critical",
        Severity::Failure => "failure",
    };
    format!("{gauge}_{level}")
}

/// `FixedLast`: append this tick's events (see the [module docs](self)).
#[allow(clippy::too_many_arguments)]
pub fn collect_events(
    tick: Res<SimTick>,
    state: Res<State<AppState>>,
    cmds: Res<CurrentCommands>,
    mut alarms: MessageReader<ResourceAlarm>,
    mut crossings: MessageReader<ThermoclineCrossed>,
    impacts: Res<ImpactObservation>,
    fathometer: Option<Res<Fathometer>>,
    hearing: Option<Res<HearingState>>,
    subs: Query<&Vessel>,
    resources: Res<Tuned<ResourceTuning>>,
    ended: Option<Res<DiveEnded>>,
    moss: Option<Res<crate::perception::MossComms>>,
    recorders: Option<Res<RecorderState>>,
    mut events: ResMut<AgentEvents>,
) {
    let t = tick.0;
    let screen = *state.get();
    if events.screen != Some(screen) {
        events.screen = Some(screen);
        events.push(
            t,
            GameEventKind::ScreenChanged {
                screen: screen_id(screen).into(),
            },
        );
    }

    let pinged = cmds
        .pilot
        .actions
        .iter()
        .any(|a| matches!(a, PilotAction::Ping { .. }))
        || cmds.ui.iter().any(|c| {
            matches!(
                c,
                UiCommand::Sandbox {
                    action: SandboxAction::PingAt { .. }
                }
            )
        });
    if pinged {
        events.last_ping_tick = Some(t);
    }

    for alarm in alarms.read() {
        let (kind, sev) = (alarm.kind, alarm.severity);
        events.warning(t, alarm_id(kind, sev), alarm_text(kind, sev), severity(sev));
    }

    let sub = subs.iter().next();
    let over = sub.is_some_and(|v| resources.over_depth(v.state.pos.z) > 0.0);
    if over && !events.over_depth {
        events.warning(
            t,
            "over_depth".into(),
            "OVER DEPTH".into(),
            Severity::Critical,
        );
    }
    events.over_depth = over;

    let (ceiling, floor) = fathometer.as_deref().map_or((false, false), |f| {
        (f.state().ceiling_warning, f.state().floor_warning)
    });
    if ceiling && !events.ceiling_warning {
        events.warning(
            t,
            "ceiling_proximity".into(),
            "CEILING".into(),
            Severity::Warning,
        );
    }
    if floor && !events.floor_warning {
        events.warning(
            t,
            "floor_proximity".into(),
            "FLOOR".into(),
            Severity::Warning,
        );
    }
    events.ceiling_warning = ceiling;
    events.floor_warning = floor;

    if let Some(h) = hearing.as_deref() {
        for c in h.started_on(t).filter(|c| !c.is_self) {
            events.push(
                t,
                GameEventKind::Heard {
                    cue_id: c.id,
                    signature_id: c.signature_id.into(),
                    bearing_deg: c.bearing_deg,
                    elevation: cue_elevation(c.elevation),
                },
            );
        }
    }

    if let Some(feel) = events.impact_seen.take_new(&impacts) {
        events.push(
            feel.tick,
            GameEventKind::Impact {
                speed_mps: feel.speed_mps,
                severity: impact_severity(feel.severity),
                side: hull_side(feel.side),
            },
        );
    }

    for c in crossings.read() {
        events.push(
            c.tick,
            GameEventKind::ThermoclineCrossed {
                direction: crossing_direction(c.direction),
                depth_m: c.depth_m,
            },
        );
    }

    if let Some(said) = moss.as_deref().and_then(|m| m.started_on(t)) {
        events.push(
            t,
            GameEventKind::MossSaid {
                line: said.id.clone(),
                text: said.text.clone(),
            },
        );
    }

    if let Some(n) = recorders.as_deref().and_then(|r| r.notice)
        && n.tick == t
    {
        events.push(
            t,
            GameEventKind::Arm {
                outcome: arm_outcome(n.outcome),
            },
        );
    }

    if let Some(end) = ended.as_deref()
        && !events.dive_ended
    {
        events.push(end.tick, GameEventKind::DiveEnded { cause: end.cause });
    }
    events.dive_ended = ended.is_some();
}

/// The arm's result as the protocol names it.
fn arm_outcome(o: ArmOutcome) -> pinger_agent_protocol::ArmOutcome {
    match o {
        ArmOutcome::Recovered => pinger_agent_protocol::ArmOutcome::Recovered,
        ArmOutcome::Cancelled => pinger_agent_protocol::ArmOutcome::Cancelled,
        ArmOutcome::NothingInReach => pinger_agent_protocol::ArmOutcome::NothingInReach,
        ArmOutcome::AirAboard => pinger_agent_protocol::ArmOutcome::AirAboard,
    }
}

/// A crossing's direction as the protocol names it.
pub fn crossing_direction(d: CrossingDirection) -> pinger_agent_protocol::CrossingDirection {
    match d {
        CrossingDirection::Down => pinger_agent_protocol::CrossingDirection::Down,
        CrossingDirection::Up => pinger_agent_protocol::CrossingDirection::Up,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alarm_ids_and_texts() {
        use pinger_vessel::Severity as S;
        assert_eq!(alarm_id(ResourceKind::Co2, S::Warning), "co2_warning");
        assert_eq!(alarm_id(ResourceKind::Hull, S::Critical), "hull_critical");
        assert_eq!(
            alarm_id(ResourceKind::Battery, S::Failure),
            "battery_failure"
        );
        assert_eq!(alarm_text(ResourceKind::Co2, S::Warning), "CO2 HIGH");
        assert_eq!(alarm_text(ResourceKind::Oxygen, S::Warning), "O2 LOW");
    }

    #[test]
    fn recent_takes_the_window_and_the_newest() {
        let mut ev = AgentEvents::default();
        for t in [1, 5, 9, 10] {
            ev.warning(t, "x".into(), "X".into(), Severity::Warning);
        }
        let ticks = |s: &[GameEvent]| s.iter().map(|e| e.tick).collect::<Vec<_>>();
        assert_eq!(ticks(ev.recent(10, 5, 64)), [5, 9, 10]);
        assert_eq!(ticks(ev.recent(10, 100, 2)), [9, 10]);
        assert_eq!(ticks(ev.recent(10, 0, 64)), [10]);
        assert_eq!(ticks(ev.since(3)), [10]);
        assert!(ev.since(9).is_empty());
    }
}

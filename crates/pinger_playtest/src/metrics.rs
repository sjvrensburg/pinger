//! The GDD section 12 proxies of one dive (P6-10), from its telemetry
//! summary (`DiveTelemetry`, P6-05) and its command log (the `.pingrec`).
//! Nothing here is agent-specific: a human's recording gives the same
//! numbers (P6-08 compares them).
//!
//! # Definitions (P6-06's protocol, section 5.5; open questions Q181, Q182)
//! The human protocol (`docs/playtests/protocol.md`) scores C2 and C3 from
//! the same recordings; these are its definitions, computed.
//! * **Threat cue**: the onset of a world sound the hydrophone heard
//!   (`DiveTelemetry::cues`, never the sub's own) with a creature signature,
//!   [`THREAT_SIGNATURES`] (`latcher.scrape`, `listener.presence`). The
//!   **first threat cue** is the earliest in the dive.
//! * **Systems-off**: the first tick at or after the first threat cue on
//!   which the pilot's command has the thrusters idle (switched off, or
//!   throttle 0) **and** the scrubber off (GDD 12: "cut thrusters,
//!   scrubber, and active pings"). The **latency** is the time between the
//!   two; none if it never happened before the dive ended.
//! * **C2 verdict** of the first threat cue ([`C2Verdict`]): **meets** when
//!   within [`MetricRules::quiet_first_s`] (5 s) there is no ping (a ping
//!   command) and at least one quieting change (thrusters off, throttle to 0,
//!   scrubber off, silent running on), and systems-off within
//!   [`MetricRules::quiet_full_s`] (15 s); **partly** when there is a
//!   quieting change within 15 s otherwise; **misses** without one. A sub
//!   already quiet at the cue meets if it stays quiet with no ping for
//!   [`MetricRules::already_quiet_s`] (10 s), and partly meets otherwise.
//! * **Thermocline drop**: a downward crossing of a thermocline by the true
//!   track with a flood (a `Flood` action or the trim lever at negative) in
//!   the [`MetricRules::flood_lookback_s`] (30 s) before it. It is **under
//!   threat** (the protocol's drop) when a Listener was investigating or
//!   hunting the sub (not prey, P6-12) at the crossing, or a `listener.presence` cue began within
//!   [`MetricRules::cue_lookback_s`] (30 s) before it. It **shook** the
//!   Listener when, within [`MetricRules::shake_window_s`] (60 s) after the
//!   crossing, the dive went on, no Listener attacked, and every Listener
//!   engaged at the crossing left the investigate/hunt states or turned to
//!   prey. `silent`
//!   notes whether the thrusters were idle at the crossing (the GDD's
//!   "drop silently"; not required). Crossings within
//!   [`MetricRules::drop_gap_s`] of the last counted drop are the same drop.
//!   The **drop success rate** is shook / under threat.

use pinger_agent_protocol::telemetry::{
    CreatureStateChange, CreatureTrace, DiveTelemetry, DiveTelemetryOutcome, ResourceTrace,
};
use pinger_agent_protocol::{CommandLog, PilotAction, PilotCommand, PingKind, TrimSetting};
use serde::{Deserialize, Serialize};

/// Fixed ticks per game second.
pub const TICK_HZ: f64 = 60.0;

/// The windows of the definitions (module docs). Defaults: the P6-06
/// protocol (open questions Q181, Q182).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MetricRules {
    /// C2: no ping and a quieting change within this of the cue, s.
    pub quiet_first_s: f64,
    /// C2: systems-off within this of the cue, s.
    pub quiet_full_s: f64,
    /// C2, already quiet at the cue: stay quiet, no ping, this long, s.
    pub already_quiet_s: f64,
    /// A flood this long before a crossing makes it a drop, s.
    pub flood_lookback_s: f64,
    /// A `listener.presence` cue this long before a drop puts it under
    /// threat, s.
    pub cue_lookback_s: f64,
    /// The Listener must give up within this after the drop, s.
    pub shake_window_s: f64,
    /// Crossings this close after a counted drop are the same drop, s.
    pub drop_gap_s: f64,
}

impl Default for MetricRules {
    fn default() -> Self {
        Self {
            quiet_first_s: 5.0,
            quiet_full_s: 15.0,
            already_quiet_s: 10.0,
            flood_lookback_s: 30.0,
            cue_lookback_s: 30.0,
            shake_window_s: 60.0,
            drop_gap_s: 30.0,
        }
    }
}

/// Creature signatures: the threat cues of C2.
pub const THREAT_SIGNATURES: [&str; 2] = ["latcher.scrape", "listener.presence"];

/// How the pilot answered the first threat cue (protocol C2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum C2Verdict {
    /// Quiet at once, fully within 15 s, no ping.
    Meets,
    /// Some quieting, late or incomplete, or after a ping.
    Partly,
    /// No quieting within 15 s.
    Misses,
}

/// Pings by kind.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PingUse {
    /// Ticks.
    pub tick: u32,
    /// Sweeps.
    pub sweep: u32,
    /// Pulses.
    pub pulse: u32,
    /// Refused for lack of charge.
    pub dry_clicks: u32,
}

impl PingUse {
    /// Every kind.
    pub fn total(&self) -> u32 {
        self.tick + self.sweep + self.pulse
    }
}

/// The response to the first threat cue.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ThreatResponse {
    /// When the first threat cue began, s into the dive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_cue_s: Option<f64>,
    /// Its signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Seconds from it to systems-off (none: never, or no cue).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub systems_off_s: Option<f64>,
    /// Seconds from it to the first quieting change (none: none within
    /// [`MetricRules::quiet_full_s`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_quieting_s: Option<f64>,
    /// Already quiet (thrusters idle, scrubber off) at the cue.
    #[serde(default)]
    pub quiet_at_cue: bool,
    /// Pings commanded within [`MetricRules::quiet_first_s`] of it.
    pub pings_after_cue: u32,
    /// The protocol's C2 verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<C2Verdict>,
}

/// One thermocline drop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DropEvent {
    /// The crossing, s into the dive.
    pub at_s: f64,
    /// The thermocline, m.
    pub thermocline_m: f32,
    /// A Listener was after the sub (the protocol's drop).
    pub under_threat: bool,
    /// It shook the Listener (meaningful under threat).
    pub shook: bool,
    /// The thrusters were idle at the crossing.
    #[serde(default)]
    pub silent: bool,
}

/// What one dive came to, as the report reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiveMetrics {
    /// `lost`, `extracted`, `abandoned`, `quit`, `unfinished`.
    pub outcome: DiveTelemetryOutcome,
    /// Why the sub was lost (wire name: `hull_breached`, `listener`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub death_cause: Option<String>,
    /// Dive length, game s.
    pub dive_s: f64,
    /// Chambers visited.
    pub chambers_visited: u32,
    /// Chambers lost in (P6-05).
    pub rooms_lost: u32,
    /// Lost / visited.
    pub lost_share: f64,
    /// Over the 20 % line.
    pub lost_over_share: bool,
    /// Pings.
    pub pings: PingUse,
    /// Hull impacts.
    pub impacts: u32,
    /// Threat response.
    pub threat: ThreatResponse,
    /// Thermocline drops.
    pub drops: Vec<DropEvent>,
    /// Consumables (none in summaries made before P6-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceTrace>,
    /// Recorders recovered.
    pub recorders_recovered: u32,
    /// Recorders in the sector.
    pub recorders_total: u32,
    /// The sub docked for the extraction.
    pub extracted: bool,
    /// What the Listeners went after (P6-12; zero in summaries made before).
    #[serde(default)]
    pub hunts: HuntTrace,
}

/// What the Listeners went after over a dive (P6-12): time investigating or
/// hunting, and hunts, per quarry (`sub`: anything not prey), and catches.
/// From the creatures' state changes (a summary made before P6-12 has no
/// quarry: all of it counts as the sub).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HuntTrace {
    /// Game seconds investigating or hunting, all Listeners.
    pub engaged_s: f64,
    /// ... of which on prey.
    pub engaged_prey_s: f64,
    /// Hunts (entering `hunt`, or a hunt switching quarry).
    pub hunts: u32,
    /// ... of which on prey.
    pub prey_hunts: u32,
    /// Prey caught (entering `feed`).
    pub catches: u32,
}

impl HuntTrace {
    /// The share of engaged time spent on prey, if it was ever engaged.
    pub fn prey_time_share(&self) -> Option<f64> {
        (self.engaged_s > 0.0).then(|| self.engaged_prey_s / self.engaged_s)
    }

    /// The share of hunts on prey, if it ever hunted.
    pub fn prey_hunt_share(&self) -> Option<f64> {
        (self.hunts > 0).then(|| f64::from(self.prey_hunts) / f64::from(self.hunts))
    }
}

/// [`HuntTrace`] of the Listeners among `creatures`, up to `end_tick`.
pub fn hunt_trace(creatures: &[CreatureTrace], end_tick: u64) -> HuntTrace {
    let mut h = HuntTrace::default();
    for c in creatures.iter().filter(|c| c.species == "listener") {
        for (i, s) in c.states.iter().enumerate() {
            if s.tick > end_tick {
                break;
            }
            let until = c
                .states
                .get(i + 1)
                .map_or(end_tick, |n| n.tick)
                .min(end_tick);
            let secs = until.saturating_sub(s.tick) as f64 / TICK_HZ;
            let prey = s.quarry.as_deref() == Some("prey");
            if engaged(&s.state) {
                h.engaged_s += secs;
                if prey {
                    h.engaged_prey_s += secs;
                }
            }
            if s.state == "hunt" {
                h.hunts += 1;
                h.prey_hunts += u32::from(prey);
            }
            h.catches += u32::from(s.state == "feed");
        }
    }
    h
}

impl DiveMetrics {
    /// Drops under threat.
    pub fn drops_under_threat(&self) -> usize {
        self.drops.iter().filter(|d| d.under_threat).count()
    }

    /// Drops under threat that shook it.
    pub fn drops_shook(&self) -> usize {
        self.drops
            .iter()
            .filter(|d| d.under_threat && d.shook)
            .count()
    }

    /// Pings per minute of dive.
    pub fn pings_per_min(&self) -> f64 {
        if self.dive_s > 0.0 {
            f64::from(self.pings.total()) * 60.0 / self.dive_s
        } else {
            0.0
        }
    }
}

/// A threat cue's signature ([`THREAT_SIGNATURES`]).
pub fn is_threat_signature(signature_id: &str) -> bool {
    THREAT_SIGNATURES.contains(&signature_id)
}

/// After the sub: investigating or hunting.
fn engaged(state: &str) -> bool {
    matches!(state, "investigate" | "hunt")
}

/// After the sub itself: engaged, and not on prey (P6-12; telemetry
/// without a quarry is from before prey and means the sub).
fn on_sub(s: &CreatureStateChange) -> bool {
    engaged(&s.state) && s.quarry.as_deref() != Some("prey")
}

/// Systems-off: thrusters idle and the scrubber off.
fn quiet(p: &PilotCommand) -> bool {
    thrusters_idle(p) && !p.scrubber
}

/// `now` is quieter than `before` in one lever.
fn quieting_change(before: &PilotCommand, now: &PilotCommand) -> bool {
    (before.thrusters && !now.thrusters)
        || (before.throttle != 0.0 && now.throttle == 0.0)
        || (before.scrubber && !now.scrubber)
        || (!before.silent_running && now.silent_running)
}

fn pings(p: &PilotCommand) -> u32 {
    p.actions
        .iter()
        .filter(|a| matches!(a, PilotAction::Ping { .. }))
        .count() as u32
}

/// `c`'s state at `tick` (its last change at or before it).
fn state_at(c: &CreatureTrace, tick: u64) -> Option<&CreatureStateChange> {
    c.states.iter().take_while(|s| s.tick <= tick).last()
}

/// Thrusters idle: switched off or no throttle.
fn thrusters_idle(p: &PilotCommand) -> bool {
    !p.thrusters || p.throttle == 0.0
}

fn flooding(p: &PilotCommand) -> bool {
    p.trim == TrimSetting::Negative || p.actions.contains(&PilotAction::Flood)
}

/// The response to a threat cue at `cue` (module docs, C2).
fn threat_response(
    cue: u64,
    signature: &str,
    dive: &DiveTelemetry,
    log: &CommandLog,
    rules: &MetricRules,
    secs: &dyn Fn(u64) -> f64,
) -> ThreatResponse {
    let ticks = |s: f64| (s * TICK_HZ).round() as u64;
    let since = |t: u64| (t - cue) as f64 / TICK_HZ;
    let off = log
        .iter_ticks()
        .skip_while(|(t, _)| *t < cue)
        .take_while(|(t, _)| *t <= dive.end_tick)
        .find(|(_, c)| quiet(&c.pilot))
        .map(|(t, _)| since(t));
    let full_end = (cue + ticks(rules.quiet_full_s)).min(dive.end_tick);
    let mut before = log.get(cue.saturating_sub(1)).map(|c| c.pilot.clone());
    let mut first_quieting = None;
    let mut pings_first = 0;
    let mut pings_already = 0;
    let mut stayed_quiet = true;
    let quiet_at_cue =
        log.get(cue).is_some_and(|c| quiet(&c.pilot)) && before.as_ref().is_none_or(quiet);
    let window_end = full_end.max((cue + ticks(rules.already_quiet_s)).min(dive.end_tick));
    for (t, c) in log
        .iter_ticks()
        .skip_while(|(t, _)| *t < cue)
        .take_while(|(t, _)| *t <= window_end)
    {
        let p = &c.pilot;
        if t <= cue + ticks(rules.quiet_first_s) {
            pings_first += pings(p);
        }
        if t <= cue + ticks(rules.already_quiet_s) {
            pings_already += pings(p);
            stayed_quiet &= quiet(p);
        }
        if t <= full_end
            && first_quieting.is_none()
            && before.as_ref().is_some_and(|b| quieting_change(b, p))
        {
            first_quieting = Some(since(t));
        }
        before = Some(p.clone());
    }
    let verdict = if quiet_at_cue {
        if stayed_quiet && pings_already == 0 {
            C2Verdict::Meets
        } else {
            C2Verdict::Partly
        }
    } else {
        match first_quieting {
            Some(q)
                if q <= rules.quiet_first_s
                    && pings_first == 0
                    && off.is_some_and(|o| o <= rules.quiet_full_s) =>
            {
                C2Verdict::Meets
            }
            Some(_) => C2Verdict::Partly,
            None => C2Verdict::Misses,
        }
    };
    ThreatResponse {
        first_cue_s: Some(secs(cue)),
        signature: Some(signature.to_owned()),
        systems_off_s: off,
        first_quieting_s: first_quieting,
        quiet_at_cue,
        pings_after_cue: pings_first,
        verdict: Some(verdict),
    }
}

/// The metrics of `dive`, its commands from `log` (the recording's).
pub fn dive_metrics(dive: &DiveTelemetry, log: &CommandLog, rules: &MetricRules) -> DiveMetrics {
    let start = dive.start_tick;
    let secs = |tick: u64| tick.saturating_sub(start) as f64 / TICK_HZ;
    let ticks = |s: f64| (s * TICK_HZ).round() as u64;
    let dead_at = dive.death_cause.map(|_| dive.end_tick);

    let pings = PingUse {
        tick: dive.pings_of(PingKind::Tick) as u32,
        sweep: dive.pings_of(PingKind::Sweep) as u32,
        pulse: dive.pings_of(PingKind::Pulse) as u32,
        dry_clicks: dive.dry_clicks.len() as u32,
    };

    // Threat response.
    let threat_cues: Vec<_> = dive
        .cues
        .iter()
        .filter(|c| is_threat_signature(&c.signature_id) && c.tick <= dive.end_tick)
        .collect();
    let first = threat_cues.iter().min_by_key(|c| c.tick);
    let threat = match first {
        None => ThreatResponse::default(),
        Some(cue) => threat_response(cue.tick, &cue.signature_id, dive, log, rules, &secs),
    };

    // Thermocline drops.
    let listeners: Vec<&CreatureTrace> = dive
        .creatures
        .iter()
        .filter(|c| c.species == "listener")
        .collect();
    let presence: Vec<u64> = threat_cues
        .iter()
        .filter(|c| c.signature_id == "listener.presence")
        .map(|c| c.tick)
        .collect();
    let mut drops: Vec<DropEvent> = Vec::new();
    let mut last_drop: Option<u64> = None;
    for pair in dive.samples.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        for &t in &dive.thermoclines_m {
            if !(a.depth < t && b.depth >= t) {
                continue;
            }
            let cross = b.tick;
            if last_drop.is_some_and(|l| cross < l + ticks(rules.drop_gap_s)) {
                continue;
            }
            let from = cross.saturating_sub(ticks(rules.flood_lookback_s));
            let flooded = log
                .iter_ticks()
                .skip_while(|(t, _)| *t < from)
                .take_while(|(t, _)| *t <= cross)
                .any(|(_, c)| flooding(&c.pilot));
            if !flooded {
                continue;
            }
            last_drop = Some(cross);
            let look = cross.saturating_sub(ticks(rules.cue_lookback_s));
            let cue_before = presence.iter().any(|&c| c >= look && c <= cross);
            let hunters: Vec<&&CreatureTrace> = listeners
                .iter()
                .filter(|l| state_at(l, cross).is_some_and(on_sub))
                .collect();
            let end = cross + ticks(rules.shake_window_s);
            let survived = dead_at.is_none_or(|d| d > end);
            let attacked = listeners.iter().any(|l| {
                l.states
                    .iter()
                    .any(|s| s.tick > cross && s.tick <= end && s.state == "attack")
            });
            let gave_up = hunters.iter().all(|l| {
                l.states
                    .iter()
                    .any(|s| s.tick > cross && s.tick <= end && !on_sub(s))
            });
            drops.push(DropEvent {
                at_s: secs(cross),
                thermocline_m: t,
                under_threat: cue_before || !hunters.is_empty(),
                shook: survived && !attacked && gave_up,
                silent: log.get(cross).is_some_and(|c| thrusters_idle(&c.pilot)),
            });
        }
    }

    let recovered = dive
        .recorders
        .iter()
        .filter(|r| r.recovered_tick.is_some())
        .count() as u32;
    DiveMetrics {
        outcome: dive.outcome,
        death_cause: dive.death_cause.map(|c| {
            serde_json::to_value(c)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| format!("{c:?}"))
        }),
        dive_s: secs(dive.end_tick),
        chambers_visited: dive.lost_rooms.chambers_visited,
        rooms_lost: dive.lost_rooms.lost,
        lost_share: dive.lost_rooms.share,
        lost_over_share: dive.lost_rooms.over_share,
        pings,
        impacts: dive.impacts.len() as u32,
        threat,
        drops,
        resources: dive.resources,
        recorders_recovered: recovered,
        recorders_total: dive.recorders.len() as u32,
        extracted: dive.extracted_tick.is_some(),
        hunts: hunt_trace(&dive.creatures, dive.end_tick),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use pinger_agent_protocol::telemetry::{
        CreatureStateChange, CueRecord, LostRoomsRule, PingRecord, SectorRef, TrackSample,
        lost_rooms,
    };
    use pinger_agent_protocol::{DiveEndCause, TickCommands};
    use std::collections::BTreeMap;

    /// An empty test-sector dive from tick 100 to `end`.
    pub(crate) fn dive(end: u64) -> DiveTelemetry {
        DiveTelemetry {
            index: 0,
            start_tick: 100,
            end_tick: end,
            outcome: DiveTelemetryOutcome::Unfinished,
            death_cause: None,
            debrief: None,
            sector: SectorRef::Test,
            chambers: vec![],
            sample_every_ticks: 30,
            samples: vec![],
            pings: vec![],
            dry_clicks: vec![],
            impacts: vec![],
            recorders: vec![],
            extracted_tick: None,
            visits: vec![],
            chamber_time: vec![],
            passage_ticks: 0,
            creatures: vec![],
            progress: vec![],
            lost_rooms: lost_rooms(&[], &[], &LostRoomsRule::default()),
            thermoclines_m: vec![3100.0],
            cues: vec![],
            listener_triggers: vec![],
            resources: None,
        }
    }

    pub(crate) fn cue(tick: u64, sig: &str) -> CueRecord {
        CueRecord {
            tick,
            signature_id: sig.into(),
            level_db: 70,
            snr_db: 5,
            bearing_deg: Some(10),
        }
    }

    /// A log from tick 1: `segments` of `(ticks, command)`.
    pub(crate) fn log(segments: &[(u64, PilotCommand)]) -> CommandLog {
        let mut log = CommandLog::starting_at(1);
        for (n, p) in segments {
            for _ in 0..*n {
                log.push(&TickCommands {
                    pilot: p.clone(),
                    ui: vec![],
                });
            }
        }
        log
    }

    fn cruising() -> PilotCommand {
        PilotCommand {
            throttle: 0.5,
            ..PilotCommand::default()
        }
    }

    fn dark() -> PilotCommand {
        PilotCommand {
            throttle: 0.0,
            thrusters: false,
            scrubber: false,
            heater: false,
            ..PilotCommand::default()
        }
    }

    fn listener(states: &[(u64, &str)]) -> CreatureTrace {
        CreatureTrace {
            id: 2,
            species: "listener".into(),
            states: states
                .iter()
                .map(|(t, s)| CreatureStateChange {
                    tick: *t,
                    state: (*s).into(),
                    pos: [0.0, 0.0],
                    depth: 3090.0,
                    quarry: None,
                })
                .collect(),
            state_ticks: BTreeMap::new(),
            closest_m: None,
            closest_tick: None,
        }
    }

    fn track(points: &[(u64, f32)]) -> Vec<TrackSample> {
        points
            .iter()
            .map(|(t, d)| TrackSample {
                tick: *t,
                pos: [0.0, 0.0],
                depth: *d,
                chamber: None,
            })
            .collect()
    }

    fn ping() -> PilotCommand {
        PilotCommand {
            actions: vec![PilotAction::Ping {
                kind: PingKind::Tick,
                aim_deg: None,
            }],
            ..cruising()
        }
    }

    #[test]
    fn c2_response_to_the_first_threat_cue() {
        let mut d = dive(5000);
        // A beacon first (not a threat), then the Listener at tick 1000.
        d.cues = vec![cue(500, "recorder.beacon"), cue(1000, "listener.presence")];
        let rules = MetricRules::default();
        // Cruising until 1299, then dark: off 300 ticks (5 s) after the cue.
        let l = log(&[(1299, cruising()), (4000, dark())]);
        let t = dive_metrics(&d, &l, &rules).threat;
        assert_eq!(t.signature.as_deref(), Some("listener.presence"));
        assert_eq!(t.first_cue_s, Some(900.0 / 60.0));
        assert_eq!(t.systems_off_s, Some(5.0));
        assert_eq!(t.first_quieting_s, Some(5.0));
        assert_eq!((t.pings_after_cue, t.quiet_at_cue), (0, false));
        assert_eq!(t.verdict, Some(C2Verdict::Meets));
        // A ping right after the cue, then dark: partly.
        let l = log(&[
            (1099, cruising()),
            (1, ping()),
            (199, cruising()),
            (4000, dark()),
        ]);
        let t = dive_metrics(&d, &l, &rules).threat;
        assert_eq!((t.pings_after_cue, t.verdict), (1, Some(C2Verdict::Partly)));
        // Dark only after 10 s: partly.
        let l = log(&[(1599, cruising()), (4000, dark())]);
        let t = dive_metrics(&d, &l, &rules).threat;
        assert_eq!(
            (t.systems_off_s, t.verdict),
            (Some(10.0), Some(C2Verdict::Partly))
        );
        // Thrusters off but the scrubber on, all along: no systems-off, no
        // quieting change: misses.
        let half = PilotCommand {
            thrusters: false,
            ..PilotCommand::default()
        };
        let t = dive_metrics(&d, &log(&[(5000, half)]), &rules).threat;
        assert_eq!(
            (t.systems_off_s, t.verdict),
            (None, Some(C2Verdict::Misses))
        );
        // Already dark at the cue, and staying so: meets; a ping: partly.
        let t = dive_metrics(&d, &log(&[(5000, dark())]), &rules).threat;
        assert!(t.quiet_at_cue);
        assert_eq!(
            (t.systems_off_s, t.verdict),
            (Some(0.0), Some(C2Verdict::Meets))
        );
        let dark_ping = PilotCommand {
            actions: ping().actions,
            ..dark()
        };
        let l = log(&[(1199, dark()), (1, dark_ping), (4000, dark())]);
        let t = dive_metrics(&d, &l, &rules).threat;
        assert_eq!(t.verdict, Some(C2Verdict::Partly));
        // A scrape is a threat too; no threat cue at all: nothing.
        d.cues = vec![cue(800, "latcher.scrape")];
        let t = dive_metrics(&d, &log(&[(5000, dark())]), &rules).threat;
        assert_eq!(t.signature.as_deref(), Some("latcher.scrape"));
        d.cues = vec![cue(500, "buoy.beacon"), cue(600, "ping.tick")];
        let m = dive_metrics(&d, &log(&[(5000, dark())]), &rules);
        assert_eq!(m.threat, ThreatResponse::default());
    }

    #[test]
    fn a_silent_drop_under_threat_that_shakes_the_listener() {
        let mut d = dive(20_000);
        d.samples = track(&[
            (1000, 3080.0),
            (2000, 3095.0),
            (2030, 3101.0),
            (3000, 3120.0),
        ]);
        d.cues = vec![cue(1500, "listener.presence")];
        d.creatures = vec![listener(&[
            (100, "patrol"),
            (1400, "hunt"),
            (3000, "lose_interest"),
            (3600, "patrol"),
        ])];
        let flood = PilotCommand {
            actions: vec![PilotAction::Flood],
            ..dark()
        };
        // Dark from 1600, a flood at 1700, still dark at the crossing (2030).
        let l = log(&[
            (1599, cruising()),
            (100, dark()),
            (1, flood),
            (20_000, dark()),
        ]);
        let m = dive_metrics(&d, &l, &MetricRules::default());
        assert_eq!(m.drops.len(), 1, "{:?}", m.drops);
        let drop = m.drops[0];
        assert!(drop.under_threat && drop.shook, "{drop:?}");
        assert_eq!(drop.thermocline_m, 3100.0);
        assert_eq!((m.drops_under_threat(), m.drops_shook()), (1, 1));

        // Still hunting at the end of the window: not shaken.
        d.creatures = vec![listener(&[(100, "patrol"), (1400, "hunt")])];
        let m = dive_metrics(&d, &l, &MetricRules::default());
        assert!(m.drops[0].under_threat && !m.drops[0].shook);

        // It attacked in the window: not shaken.
        d.creatures = vec![listener(&[
            (1400, "hunt"),
            (2500, "attack"),
            (2600, "lose_interest"),
        ])];
        assert!(!dive_metrics(&d, &l, &MetricRules::default()).drops[0].shook);

        // The dive ended in the window: not shaken.
        d.creatures = vec![listener(&[(1400, "hunt"), (2500, "lose_interest")])];
        d.death_cause = Some(DiveEndCause::Listener);
        d.end_tick = 3000;
        let m = dive_metrics(&d, &l, &MetricRules::default());
        assert!(!m.drops[0].shook);
        assert_eq!(m.death_cause.as_deref(), Some("listener"));

        // P6-12: a Listener hunting prey at the crossing is no threat (the
        // presence cue still is), and one that turns from the sub to prey
        // in the window was shaken off the sub.
        d.death_cause = None;
        d.end_tick = 20_000;
        d.cues = Vec::new();
        d.creatures = vec![with_quarry(
            listener(&[(1400, "hunt"), (3000, "patrol")]),
            &[None, None],
        )];
        d.creatures[0].states[0].quarry = Some("prey".into());
        assert!(!dive_metrics(&d, &l, &MetricRules::default()).drops[0].under_threat);
        d.creatures = vec![with_quarry(
            listener(&[(1400, "hunt"), (2500, "hunt")]),
            &[Some("sub"), Some("prey")],
        )];
        let drop = dive_metrics(&d, &l, &MetricRules::default()).drops[0];
        assert!(drop.under_threat && drop.shook, "{drop:?}");
    }

    fn with_quarry(mut c: CreatureTrace, quarries: &[Option<&str>]) -> CreatureTrace {
        for (s, q) in c.states.iter_mut().zip(quarries) {
            s.quarry = q.map(String::from);
        }
        c
    }

    #[test]
    fn hunt_trace_splits_the_listeners_time_by_quarry() {
        // 60 ticks a second: 10 s investigating the sub, 20 s hunting prey,
        // then a catch (feed), 5 s hunting the sub to the end at 3000.
        let l = with_quarry(
            listener(&[
                (0, "patrol"),
                (600, "investigate"),
                (1200, "hunt"),
                (2400, "feed"),
                (2700, "hunt"),
                (5000, "patrol"),
            ]),
            &[None, Some("sub"), Some("prey"), None, Some("sub"), None],
        );
        let mut latcher = l.clone();
        latcher.species = "latcher".into();
        let h = hunt_trace(&[l, latcher], 3000);
        assert!((h.engaged_s - 35.0).abs() < 1e-9, "{h:?}");
        assert!((h.engaged_prey_s - 20.0).abs() < 1e-9);
        assert_eq!((h.hunts, h.prey_hunts, h.catches), (2, 1, 1));
        assert_eq!(h.prey_hunt_share(), Some(0.5));
        assert_eq!(h.prey_time_share(), Some(20.0 / 35.0));
        assert_eq!(hunt_trace(&[], 3000).prey_time_share(), None);
    }

    #[test]
    fn only_flooded_downward_crossings_are_drops() {
        let mut d = dive(10_000);
        d.samples = track(&[
            (1000, 3095.0),
            (1030, 3105.0),
            (5000, 3090.0),
            (5030, 3102.0),
        ]);
        // Dark but never flooded: drifting, not a drop.
        let l = log(&[(10_000, dark())]);
        assert!(
            dive_metrics(&d, &l, &MetricRules::default())
                .drops
                .is_empty()
        );
        // Sinking under power with the trim negative: a drop, not silent.
        let powered = PilotCommand {
            trim: TrimSetting::Negative,
            ..cruising()
        };
        let m = dive_metrics(&d, &log(&[(10_000, powered)]), &MetricRules::default());
        assert_eq!(m.drops.len(), 2);
        assert!(m.drops.iter().all(|d| !d.silent && !d.under_threat));
        // Flooded and dark: silent; no Listener about: not under threat.
        let sinking = PilotCommand {
            trim: TrimSetting::Negative,
            ..dark()
        };
        let l = log(&[(10_000, sinking)]);
        let m = dive_metrics(&d, &l, &MetricRules::default());
        assert_eq!(m.drops.len(), 2);
        assert!(m.drops.iter().all(|d| d.silent && !d.under_threat));
        assert_eq!(m.drops_under_threat(), 0);
        // A Listener hunting at the crossing puts it under threat.
        d.creatures = vec![listener(&[(900, "hunt"), (1500, "lose_interest")])];
        let m = dive_metrics(&d, &l, &MetricRules::default());
        assert!(m.drops[0].under_threat && m.drops[0].shook);
        assert!(!m.drops[1].under_threat);
        // Upward crossings are never drops; repeated crossings within the
        // gap are one.
        d.samples = track(&[
            (1000, 3105.0),
            (1030, 3095.0),
            (1060, 3101.0),
            (1090, 3099.0),
            (1120, 3101.0),
        ]);
        assert_eq!(dive_metrics(&d, &l, &MetricRules::default()).drops.len(), 1);
    }

    #[test]
    fn counts_pings_recorders_and_lost_rooms() {
        let mut d = dive(3700);
        d.pings = [
            PingKind::Tick,
            PingKind::Tick,
            PingKind::Sweep,
            PingKind::Pulse,
        ]
        .into_iter()
        .map(|kind| PingRecord {
            tick: 200,
            kind,
            pos: [0.0, 0.0],
            depth: 3000.0,
            chamber: None,
        })
        .collect();
        let m = dive_metrics(&d, &log(&[]), &MetricRules::default());
        assert_eq!(
            (m.pings.tick, m.pings.sweep, m.pings.pulse, m.pings.total()),
            (2, 1, 1, 4)
        );
        assert_eq!(m.dive_s, 60.0);
        assert!((m.pings_per_min() - 4.0).abs() < 1e-9);
        assert_eq!(m.recorders_total, 0);
        assert!(!m.extracted);
        assert!(is_threat_signature("latcher.scrape"));
        assert!(!is_threat_signature("buoy.beacon"));
        assert!(!is_threat_signature("clatter.click"));
    }
}

//! Local playtest telemetry (P6-05, ADR 0008 R7): one event log for humans
//! and agents, the `.pingrec`, and a JSON summary derived from it.
//!
//! ```text
//! pinger --record-dir out/playtests                  # windowed: record your dives (opt-in)
//! pinger --headless cpu --replay FILE --summary OUT.json   # derive the summary
//! cargo trenchgen --heatmap OUT.json --out DIR        # draw it over the sector's slices
//! ```
//!
//! # What is written, and where
//! * **Agents**: every session writes its `.pingrec` as before
//!   (`out/agent-sessions/`, `--record-dir`, `--no-record`; P2-19).
//! * **Humans**: nothing, unless asked. `pinger --record-dir DIR` (windowed)
//!   writes the session's `.pingrec` into `DIR` after every dive and when
//!   the game closes ([`record`]). Off by default; open question Q170.
//! * **Nothing leaves the machine.** There is no upload, no network code:
//!   the files stay where they are written until someone copies them.
//!
//! # The summary is derived ([`summary`])
//! `--summary OUT.json` re-runs a recording headlessly (deterministic, so
//! the recording is the single source of truth) with the [`TelemetryPlugin`]
//! watching, and writes a
//! [`TelemetrySummary`](pinger_agent_protocol::telemetry::TelemetrySummary):
//! per dive the pings by kind and position, the true track every
//! `sample_every_s` (depth over time), chamber visits and time per chamber,
//! creature state changes, recorders, the death cause and debrief, progress
//! events and the lost-rooms metric. Same recording, same bytes. Its
//! settings come from `telemetry.ron` in the tuning directory (analysis
//! settings: not a game tunable, never recorded or hashed; Q173).
//!
//! # Oracle data, offline only
//! The plugin reads world truth: the sub's true position, the creatures'
//! states and the sector's chambers. That is allowed only because it runs
//! on a **finished recording**, offline: only [`summary`] adds it, it never
//! feeds the rules or the checksum (it only reads the world), and nothing in
//! `perception` or `agent` reads it (a test greps for that).

pub mod record;
pub mod summary;

use std::collections::BTreeMap;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use pinger_agent_protocol::DiveOutcome;
use pinger_agent_protocol::telemetry::{
    ChamberTracker, CreatureStateChange, CreatureTrace, CueRecord, DiveTelemetry,
    DiveTelemetryOutcome, DryClickRecord, ImpactRecord, LostRoomsRule, PingRecord, RecorderRecord,
    ResourceTrace, SectorRef, TelemetryConfig, TrackSample, lost_rooms,
};
use pinger_core::units::FIXED_TICK_HZ;
use pinger_procgen::GenConfig;
use pinger_vessel::ResourceTuning;

use crate::ai::Creature;
use crate::flow::{DiveClock, DiveReport};
use crate::perception::HearingState;
use crate::recorders::RecorderState;
use crate::sim::SimTick;
use crate::state::AppState;
use crate::trench::sector::attempt_seed;
use crate::trench::{CurrentSector, SectorLayout, SectorSource};
use crate::tuning::Tuned;
use crate::vessel::{DiveEnded, DryClick, HullImpact, Vessel, wire_ping_kind};
use crate::wave::{PingRequest, WaveFocus};

/// The telemetry settings of a summary run.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct TelemetrySettings(pub TelemetryConfig);

/// Watches a replay and logs every dive. Added only by [`summary`] runs.
#[derive(Debug, Clone, Copy, Default)]
pub struct TelemetryPlugin {
    /// How to sample and judge.
    pub config: TelemetryConfig,
}

impl Plugin for TelemetryPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TelemetrySettings(self.config))
            .init_resource::<TelemetryLog>()
            .add_systems(FixedPostUpdate, collect_telemetry);
    }
}

/// The dives logged so far, and the one in progress.
#[derive(Resource, Debug, Default)]
pub struct TelemetryLog {
    /// Finished dives, in order.
    pub dives: Vec<DiveTelemetry>,
    open: Option<OpenDive>,
    /// `DiveClock::started_tick` of the last dive opened (a dive is
    /// opened once, even on the ticks it is being left).
    last_started: Option<u64>,
}

impl TelemetryLog {
    /// Close a dive still in progress (the recording ended during it) and
    /// return every dive.
    pub fn finish(mut self, rule: &LostRoomsRule) -> Vec<DiveTelemetry> {
        if let Some(open) = self.open.take() {
            let end = open.last_tick;
            self.dives
                .push(open.close(end, DiveTelemetryOutcome::Unfinished, None, rule));
        }
        self.dives
    }
}

/// A dive being logged.
#[derive(Debug)]
struct OpenDive {
    dive: DiveTelemetry,
    tracker: Option<ChamberTracker>,
    /// The last tick logged.
    last_tick: u64,
    /// The dive ended (lost) on this tick: nothing after it is the pilot's.
    ended: Option<u64>,
    creatures: BTreeMap<u32, CreatureTrace>,
    last_sample: Option<TrackSample>,
    /// The highest hydrophone cue id logged (P6-10).
    last_cue: Option<u64>,
}

/// What the pilot heard and what the sub had left (P6-10): the hydrophone,
/// the sub's consumables, the sector's thermoclines.
#[derive(SystemParam)]
struct DiveSenses<'w, 's> {
    sector: Option<Res<'w, CurrentSector>>,
    hearing: Option<Res<'w, HearingState>>,
    vessels: Query<'w, 's, &'static Vessel>,
    resources: Option<Res<'w, Tuned<ResourceTuning>>>,
}

impl OpenDive {
    fn close(
        mut self,
        end_tick: u64,
        outcome: DiveTelemetryOutcome,
        debrief: Option<pinger_agent_protocol::DebriefReport>,
        rule: &LostRoomsRule,
    ) -> DiveTelemetry {
        let end_tick = self.ended.unwrap_or(end_tick);
        if let Some(last) = self.last_sample
            && self.dive.samples.last().is_none_or(|s| s.tick != last.tick)
        {
            self.dive.samples.push(last);
        }
        let mut dive = self.dive;
        dive.end_tick = end_tick;
        dive.outcome = outcome;
        dive.debrief = debrief;
        dive.visits = self
            .tracker
            .map_or_else(Vec::new, |t| t.finish(end_tick + 1));
        dive.creatures = self.creatures.into_values().collect();
        dive.derive(rule);
        dive
    }
}

/// The sector a layout came from, as a reference tools can rebuild.
fn sector_ref(layout: &SectorLayout, procgen: Option<&GenConfig>) -> SectorRef {
    match layout.source {
        SectorSource::Test => SectorRef::Test,
        SectorSource::Generated {
            campaign,
            index,
            attempt,
        } => SectorRef::Generated {
            campaign: campaign.0,
            index,
            attempt,
            seed: attempt_seed(campaign, attempt).0,
            content_hash: layout.content_hash,
            procgen: procgen
                .and_then(|c| ron::ser::to_string_pretty(c, ron::ser::PrettyConfig::default()).ok())
                .unwrap_or_default(),
        },
        SectorSource::Fallback {
            campaign, index, ..
        } => SectorRef::Fallback {
            campaign: campaign.0,
            index,
        },
    }
}

/// `FixedPostUpdate`: log this tick of the dive (after the rules ran).
#[allow(clippy::too_many_arguments)]
fn collect_telemetry(
    tick: Res<SimTick>,
    state: Option<Res<State<AppState>>>,
    clock: Option<Res<DiveClock>>,
    layout: Option<Res<SectorLayout>>,
    procgen: Option<Res<Tuned<GenConfig>>>,
    focus: Query<&WaveFocus>,
    mut pings: MessageReader<PingRequest>,
    mut impacts: MessageReader<HullImpact>,
    mut dry: MessageReader<DryClick>,
    creatures: Query<&Creature>,
    cargo: Option<Res<RecorderState>>,
    ended: Option<Res<DiveEnded>>,
    report: Option<Res<DiveReport>>,
    settings: Res<TelemetrySettings>,
    senses: DiveSenses,
    mut log: ResMut<TelemetryLog>,
) {
    let config = settings.0;
    let in_dive = state.is_some_and(|s| *s.get() == AppState::Dive);
    let pings: Vec<PingRequest> = pings.read().cloned().collect();
    let impacts: Vec<HullImpact> = impacts.read().cloned().collect();
    let dry: Vec<DryClick> = dry.read().cloned().collect();
    let log = &mut *log;

    // Left the dive without a report (quit to the title).
    if !in_dive && let Some(open) = log.open.take() {
        let end = open.last_tick;
        log.dives
            .push(open.close(end, DiveTelemetryOutcome::Quit, None, &config.lost));
        return;
    }
    if !in_dive {
        return;
    }
    let (Some(clock), Some(layout)) = (clock, layout) else {
        return;
    };
    if log.open.is_none() && log.last_started != Some(clock.started_tick) {
        log.last_started = Some(clock.started_tick);
        log.open = Some(OpenDive {
            dive: DiveTelemetry {
                index: log.dives.len() as u32,
                start_tick: clock.started_tick,
                end_tick: tick.0,
                outcome: DiveTelemetryOutcome::Unfinished,
                death_cause: None,
                debrief: None,
                sector: sector_ref(&layout, procgen.as_deref().map(|p| &p.0)),
                chambers: layout.chambers.clone(),
                sample_every_ticks: config.sample_every_ticks(FIXED_TICK_HZ),
                samples: Vec::new(),
                pings: Vec::new(),
                dry_clicks: Vec::new(),
                impacts: Vec::new(),
                recorders: Vec::new(),
                extracted_tick: None,
                visits: Vec::new(),
                chamber_time: Vec::new(),
                passage_ticks: 0,
                creatures: Vec::new(),
                progress: Vec::new(),
                lost_rooms: lost_rooms(&[], &[], &config.lost),
                thermoclines_m: senses.sector.as_deref().map_or_else(Vec::new, |s| {
                    s.volume.thermoclines().iter().map(|t| t.depth_m).collect()
                }),
                cues: Vec::new(),
                resources: None,
            },
            tracker: Some(ChamberTracker::new(
                layout.chambers.clone(),
                config.exit_margin_m,
            )),
            last_tick: tick.0,
            ended: None,
            creatures: BTreeMap::new(),
            last_sample: None,
            last_cue: None,
        });
    }
    let Some(open) = log.open.as_mut() else {
        return;
    };

    if open.ended.is_none() {
        log_tick(open, tick.0, &focus, &pings, &impacts, &dry, &creatures);
        log_senses(open, &senses);
        if let Some(cargo) = cargo.as_deref() {
            open.dive.recorders = cargo
                .recorders
                .iter()
                .map(|r| RecorderRecord {
                    index: r.index,
                    pos: [r.pos.x, r.pos.y, r.pos.z],
                    recovered_tick: r.recovered_tick,
                })
                .collect();
            if cargo.extraction_requested && open.dive.extracted_tick.is_none() {
                open.dive.extracted_tick = Some(tick.0);
            }
        }
        if let Some(end) = ended.as_deref() {
            open.ended = Some(end.tick);
            open.dive.death_cause = Some(end.cause);
        }
    }

    // The dive is being left with a report (lost, extracted, abandoned).
    if let Some(report) = report.as_deref() {
        let outcome = match report.outcome {
            DiveOutcome::Lost => DiveTelemetryOutcome::Lost,
            DiveOutcome::Extracted => DiveTelemetryOutcome::Extracted,
            DiveOutcome::Abandoned => DiveTelemetryOutcome::Abandoned,
        };
        if let Some(open) = log.open.take() {
            let end = open.last_tick;
            log.dives
                .push(open.close(end, outcome, Some(report.0), &config.lost));
        }
    }
}

/// One tick of a dive that has not ended, P6-10's part: the world cues the
/// hydrophone started hearing (once each, at onset) and the consumables.
fn log_senses(open: &mut OpenDive, senses: &DiveSenses) {
    if let Some(hearing) = senses.hearing.as_deref() {
        let start = open.dive.start_tick;
        let mut new: Vec<_> = hearing
            .active()
            .chain(hearing.recent())
            .filter(|c| {
                !c.is_self && c.onset_tick > start && open.last_cue.is_none_or(|last| c.id > last)
            })
            .collect();
        new.sort_by_key(|c| c.id);
        new.dedup_by_key(|c| c.id);
        for c in new {
            open.last_cue = Some(c.id);
            open.dive.cues.push(CueRecord {
                tick: c.onset_tick,
                signature_id: c.signature_id.to_string(),
                level_db: c.level_db,
                snr_db: c.snr_db,
                bearing_deg: c.bearing_deg,
            });
        }
    }
    if let Some(v) = senses.vessels.iter().next() {
        let r = &v.resources;
        let battery = senses
            .resources
            .as_deref()
            .map_or(0.0, |t| r.battery_pct(&t.0)) as f32;
        let (o2, co2, hull) = (r.o2_pct as f32, r.co2_pct as f32, r.hull_pct as f32);
        match open.dive.resources.as_mut() {
            Some(trace) => trace.update(battery, o2, co2, hull),
            None => open.dive.resources = Some(ResourceTrace::new(battery, o2, co2, hull)),
        }
    }
}

/// One tick of a dive that has not ended: track, chamber, pings, impacts,
/// dry clicks, creatures.
fn log_tick(
    open: &mut OpenDive,
    tick: u64,
    focus: &Query<&WaveFocus>,
    pings: &[PingRequest],
    impacts: &[HullImpact],
    dry: &[DryClick],
    creatures: &Query<&Creature>,
) {
    open.last_tick = tick;
    let Some(f) = focus.iter().next().copied() else {
        return;
    };
    let p = [f.pos.x, f.pos.y, f.depth];
    let chamber = open.tracker.as_mut().and_then(|t| t.update(tick, p));
    let sample = TrackSample {
        tick,
        pos: [f.pos.x, f.pos.y],
        depth: f.depth,
        chamber,
    };
    let every = open.dive.sample_every_ticks.max(1);
    if open.dive.samples.is_empty()
        || tick
            .saturating_sub(open.dive.samples[0].tick)
            .is_multiple_of(every)
    {
        open.dive.samples.push(sample);
    }
    open.last_sample = Some(sample);
    for ping in pings {
        open.dive.pings.push(PingRecord {
            tick,
            kind: wire_ping_kind(ping.kind),
            pos: [ping.pos.x, ping.pos.y],
            depth: f.depth,
            chamber,
        });
    }
    for hit in impacts {
        open.dive.impacts.push(ImpactRecord {
            tick: hit.tick,
            pos: [hit.point.x, hit.point.y],
            depth: hit.point.z,
            speed_mps: hit.speed,
            damage_pct: hit.damage_pct,
        });
    }
    for click in dry {
        open.dive.dry_clicks.push(DryClickRecord {
            tick: click.tick,
            kind: wire_ping_kind(click.kind),
        });
    }
    let mut list: Vec<&Creature> = creatures.iter().collect();
    list.sort_by_key(|c| c.id.0);
    for c in list {
        let pos = c.body.pos;
        let state = c.state_label();
        let trace = open
            .creatures
            .entry(c.id.0)
            .or_insert_with(|| CreatureTrace {
                id: c.id.0,
                species: c.species.label().to_string(),
                states: Vec::new(),
                state_ticks: BTreeMap::new(),
                closest_m: None,
                closest_tick: None,
            });
        if trace.states.last().is_none_or(|s| s.state != state) {
            trace.states.push(CreatureStateChange {
                tick,
                state: state.to_string(),
                pos: [pos.x, pos.y],
                depth: pos.z,
            });
        }
        *trace.state_ticks.entry(state.to_string()).or_default() += 1;
        let d = ((pos.x - p[0]).powi(2) + (pos.y - p[1]).powi(2) + (pos.z - p[2]).powi(2)).sqrt();
        if trace.closest_m.is_none_or(|m| d < m) {
            trace.closest_m = Some(d);
            trace.closest_tick = Some(tick);
        }
    }
}

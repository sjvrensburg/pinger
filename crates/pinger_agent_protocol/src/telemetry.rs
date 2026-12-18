//! Playtest telemetry (P6-05, ADR 0008 R7): the per-dive JSON summary
//! derived from a `.pingrec`, and the "lost rooms" metric.
//!
//! # One log, derived
//! The `.pingrec` is the only thing a session writes (humans opt in, agents
//! by default). The summary is **derived** from it afterwards by re-running
//! the recording headlessly (`pinger --headless cpu --replay FILE --summary
//! OUT.json`): deterministic, so the recording stays the single source of
//! truth, and the same recording always gives the same bytes.
//!
//! # Oracle data, offline only
//! A summary holds world truth (the sub's true track, creature states,
//! which chamber the sub was in). It is computed after the run from the
//! recording, is never part of an observation, and nothing in a session
//! reads it. Nothing here leaves the machine: these are local files.
//!
//! # Contents
//! [`TelemetrySummary`]: the recording's identity, the replay check, the
//! [`TelemetryConfig`] it was made with, and one [`DiveTelemetry`] per dive
//! in the recording: pings by kind and position, the true track sampled
//! every `sample_every_s` (depth over time), chamber visits and time per
//! chamber, creature state changes, recorders, the death cause and the
//! debrief, the [`Progress`] events and the [`LostRooms`] verdict; since
//! P6-10 also the sector's thermoclines, the world sounds the hydrophone
//! heard ([`CueRecord`]) and the consumables' extremes ([`ResourceTrace`]),
//! for `pinger-playtest`'s GDD section 12 proxies.
//!
//! # Lost rooms (open question Q172)
//! A visited chamber is **lost** when the sub
//! * re-entered it at least [`LostRoomsRule::reentries`] (3) times in a row
//!   without progress since the entry before, or
//! * spent more than [`LostRoomsRule::dwell_factor`] (3) times the median
//!   time per visited chamber in it.
//!
//! **Progress** is a chamber entered for the first time in the dive, a
//! recorder recovered, or the extraction. A dive is "lost in too many rooms"
//! when more than [`LostRoomsRule::room_share`] (20 %) of its visited
//! chambers are lost. [`lost_rooms`] computes it from the visits and the
//! progress events alone, so it can be recomputed from a summary with other
//! thresholds.
//!
//! Chamber attribution (open question Q171) uses the true position against
//! each chamber's shape ([`ChamberRegion`]) with hysteresis: a visit starts
//! when the sub is inside the shape and ends only when it is more than
//! `exit_margin_m` outside it ([`ChamberTracker`]), so hovering at a mouth
//! does not count as many re-entries.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::command::PingKind;
use crate::observation::DiveEndCause;
use crate::replay::Note;
use crate::ui::DebriefReport;

/// Value of [`TelemetrySummary::format`].
pub const TELEMETRY_FORMAT: &str = "pinger-telemetry";

/// Version of the summary format. Bump on incompatible changes; new
/// optional fields do not need it.
pub const TELEMETRY_VERSION: u32 = 1;

/// How a summary is made (`assets/tuning/telemetry.ron`). Analysis
/// settings, not gameplay: never recorded in a `.pingrec` or hashed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryConfig {
    /// Track sample interval, game seconds (rounded to whole ticks, at
    /// least one).
    pub sample_every_s: f64,
    /// A chamber visit ends only once the sub is this far outside the
    /// chamber's shape, metres (hysteresis at the mouths).
    pub exit_margin_m: f32,
    /// The lost-rooms thresholds.
    pub lost: LostRoomsRule,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            sample_every_s: 0.5,
            exit_margin_m: 4.0,
            lost: LostRoomsRule::default(),
        }
    }
}

impl TelemetryConfig {
    /// [`Self::sample_every_s`] in whole ticks at `tick_hz` (at least 1).
    pub fn sample_every_ticks(&self, tick_hz: f64) -> u64 {
        let ticks = (self.sample_every_s * tick_hz).round();
        if ticks.is_finite() && ticks >= 1.0 {
            ticks as u64
        } else {
            1
        }
    }

    /// Reject values the summary cannot work with.
    pub fn validate(&self) -> Result<(), String> {
        if !(self.sample_every_s.is_finite() && self.sample_every_s > 0.0) {
            return Err("sample_every_s must be > 0".into());
        }
        if !(self.exit_margin_m.is_finite() && self.exit_margin_m >= 0.0) {
            return Err("exit_margin_m must be >= 0".into());
        }
        self.lost.validate()
    }
}

/// The lost-rooms thresholds. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LostRoomsRule {
    /// Re-entries in a row without progress that make a chamber lost.
    pub reentries: u32,
    /// Time in a chamber above this many times the median makes it lost.
    pub dwell_factor: f64,
    /// A dive is lost in too many rooms above this share of its visited
    /// chambers.
    pub room_share: f64,
}

impl Default for LostRoomsRule {
    fn default() -> Self {
        Self {
            reentries: 3,
            dwell_factor: 3.0,
            room_share: 0.2,
        }
    }
}

impl LostRoomsRule {
    /// Reject values the metric cannot work with.
    pub fn validate(&self) -> Result<(), String> {
        if self.reentries == 0 {
            return Err("lost.reentries must be >= 1".into());
        }
        if !(self.dwell_factor.is_finite() && self.dwell_factor > 0.0) {
            return Err("lost.dwell_factor must be > 0".into());
        }
        if !(self.room_share.is_finite() && (0.0..=1.0).contains(&self.room_share)) {
            return Err("lost.room_share must be in [0, 1]".into());
        }
        Ok(())
    }
}

/// A chamber's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamberShape {
    /// A vertical cylinder from `top_m` to `bottom_m` (the hand-built test
    /// sector).
    Cylinder,
    /// A vertical ellipsoid: `radius_m` across, `top_m` to `bottom_m` high
    /// (generated sectors).
    Ellipsoid,
}

/// A chamber of the dive's sector, for attribution and heatmaps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChamberRegion {
    /// Index in the sector's chamber list, from 0.
    pub id: u32,
    /// Short name (`A antechamber`, `chamber 3`).
    pub name: String,
    /// Centre `[x, y, depth]`, metres (x east, y north, depth down).
    pub centre: [f32; 3],
    /// Horizontal radius, metres.
    pub radius_m: f32,
    /// Depth of the ceiling, metres.
    pub top_m: f32,
    /// Depth of the floor, metres.
    pub bottom_m: f32,
    /// Its shape.
    pub shape: ChamberShape,
}

impl ChamberRegion {
    /// Whether `p` (`[x, y, depth]`) is inside the shape grown by
    /// `margin` metres.
    pub fn contains(&self, p: [f32; 3], margin: f32) -> bool {
        let (dx, dy) = (p[0] - self.centre[0], p[1] - self.centre[1]);
        let r = self.radius_m + margin;
        match self.shape {
            ChamberShape::Cylinder => {
                dx * dx + dy * dy <= r * r
                    && p[2] >= self.top_m - margin
                    && p[2] <= self.bottom_m + margin
            }
            ChamberShape::Ellipsoid => {
                let mid = 0.5 * (self.top_m + self.bottom_m);
                let h = 0.5 * (self.bottom_m - self.top_m) + margin;
                if r <= 0.0 || h <= 0.0 {
                    return false;
                }
                let dz = p[2] - mid;
                (dx * dx + dy * dy) / (r * r) + dz * dz / (h * h) <= 1.0
            }
        }
    }
}

/// One stay in a chamber: ticks `enter_tick .. exit_tick`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChamberVisit {
    /// [`ChamberRegion::id`].
    pub chamber: u32,
    /// The first tick inside.
    pub enter_tick: u64,
    /// The first tick after it (exclusive).
    pub exit_tick: u64,
}

impl ChamberVisit {
    /// Ticks spent in it.
    pub fn ticks(&self) -> u64 {
        self.exit_tick.saturating_sub(self.enter_tick)
    }
}

/// Which chamber the sub is in, tick by tick, with hysteresis. See the
/// [module docs](self).
#[derive(Debug, Clone)]
pub struct ChamberTracker {
    regions: Vec<ChamberRegion>,
    exit_margin_m: f32,
    current: Option<(usize, u64)>,
    visits: Vec<ChamberVisit>,
}

impl ChamberTracker {
    /// Track the sub through `regions`; a visit ends `exit_margin_m`
    /// outside the chamber's shape.
    pub fn new(regions: Vec<ChamberRegion>, exit_margin_m: f32) -> Self {
        Self {
            regions,
            exit_margin_m,
            current: None,
            visits: Vec::new(),
        }
    }

    /// The sub is at `p` (`[x, y, depth]`) on `tick` (ticks ascending).
    /// Returns the chamber it is in now.
    pub fn update(&mut self, tick: u64, p: [f32; 3]) -> Option<u32> {
        if let Some((i, enter)) = self.current {
            if self.regions[i].contains(p, self.exit_margin_m) {
                return Some(self.regions[i].id);
            }
            self.visits.push(ChamberVisit {
                chamber: self.regions[i].id,
                enter_tick: enter,
                exit_tick: tick,
            });
            self.current = None;
        }
        let i = self.regions.iter().position(|r| r.contains(p, 0.0))?;
        self.current = Some((i, tick));
        Some(self.regions[i].id)
    }

    /// The chamber the sub is in now.
    pub fn current(&self) -> Option<u32> {
        self.current.map(|(i, _)| self.regions[i].id)
    }

    /// End tracking: a visit still open ends at `exit_tick` (exclusive).
    /// Returns every visit in order.
    pub fn finish(mut self, exit_tick: u64) -> Vec<ChamberVisit> {
        if let Some((i, enter)) = self.current.take() {
            self.visits.push(ChamberVisit {
                chamber: self.regions[i].id,
                enter_tick: enter,
                exit_tick: exit_tick.max(enter),
            });
        }
        self.visits
    }
}

/// Total time in one chamber.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChamberTime {
    /// [`ChamberRegion::id`].
    pub chamber: u32,
    /// Visits.
    pub visits: u32,
    /// Ticks in it, over all visits.
    pub ticks: u64,
    /// The first tick in it.
    pub first_tick: u64,
}

/// Time per chamber from `visits`, in chamber order.
pub fn chamber_times(visits: &[ChamberVisit]) -> Vec<ChamberTime> {
    let mut by: BTreeMap<u32, ChamberTime> = BTreeMap::new();
    for v in visits {
        let t = by.entry(v.chamber).or_insert(ChamberTime {
            chamber: v.chamber,
            visits: 0,
            ticks: 0,
            first_tick: v.enter_tick,
        });
        t.visits += 1;
        t.ticks += v.ticks();
        t.first_tick = t.first_tick.min(v.enter_tick);
    }
    by.into_values().collect()
}

/// What counts as progress (open question Q172).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProgressKind {
    /// A chamber entered for the first time this dive.
    NewChamber {
        /// [`ChamberRegion::id`].
        chamber: u32,
    },
    /// The arm recovered a recorder.
    Recorder {
        /// The recorder's index.
        index: u32,
    },
    /// The sub docked for the extraction.
    Extracted,
}

/// A progress event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Fixed tick.
    pub tick: u64,
    /// What.
    pub kind: ProgressKind,
}

/// The progress events of a dive, in tick order (ties: new chambers,
/// recorders, the extraction).
pub fn progress_events(
    visits: &[ChamberVisit],
    recovered: &[(u32, u64)],
    extracted_tick: Option<u64>,
) -> Vec<Progress> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out: Vec<(u64, u8, Progress)> = Vec::new();
    for v in visits {
        if seen.insert(v.chamber) {
            out.push((
                v.enter_tick,
                0,
                Progress {
                    tick: v.enter_tick,
                    kind: ProgressKind::NewChamber { chamber: v.chamber },
                },
            ));
        }
    }
    for &(index, tick) in recovered {
        out.push((
            tick,
            1,
            Progress {
                tick,
                kind: ProgressKind::Recorder { index },
            },
        ));
    }
    if let Some(tick) = extracted_tick {
        out.push((
            tick,
            2,
            Progress {
                tick,
                kind: ProgressKind::Extracted,
            },
        ));
    }
    out.sort_by_key(|(t, k, p)| {
        (
            *t,
            *k,
            match p.kind {
                ProgressKind::NewChamber { chamber } => chamber,
                ProgressKind::Recorder { index } => index,
                ProgressKind::Extracted => 0,
            },
        )
    });
    out.into_iter().map(|(_, _, p)| p).collect()
}

/// Why a chamber is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LostReason {
    /// Re-entered too often without progress.
    Reentries,
    /// Too long in it compared with the median.
    Dwell,
}

/// The verdict on one visited chamber.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomVerdict {
    /// [`ChamberRegion::id`].
    pub chamber: u32,
    /// Visits.
    pub visits: u32,
    /// Ticks in it.
    pub ticks: u64,
    /// The most re-entries in a row without progress.
    pub stale_reentries: u32,
    /// Its time over the median time per visited chamber.
    pub dwell_ratio: f64,
    /// Why it is lost (empty: it is not).
    pub reasons: Vec<LostReason>,
}

impl RoomVerdict {
    /// The sub was lost in it.
    pub fn lost(&self) -> bool {
        !self.reasons.is_empty()
    }
}

/// The lost-rooms metric of one dive. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LostRooms {
    /// The thresholds used.
    pub rule: LostRoomsRule,
    /// Chambers visited at least once.
    pub chambers_visited: u32,
    /// The median ticks per visited chamber (0 with none).
    pub median_ticks: f64,
    /// Every visited chamber, in chamber order.
    pub rooms: Vec<RoomVerdict>,
    /// Lost chambers.
    pub lost: u32,
    /// `lost / chambers_visited` (0 with none).
    pub share: f64,
    /// `share > rule.room_share`.
    pub over_share: bool,
}

/// The lost-rooms metric from a dive's `visits` and `progress` (see the
/// [module docs](self)).
pub fn lost_rooms(
    visits: &[ChamberVisit],
    progress: &[Progress],
    rule: &LostRoomsRule,
) -> LostRooms {
    let times = chamber_times(visits);
    let mut totals: Vec<u64> = times.iter().map(|t| t.ticks).collect();
    totals.sort_unstable();
    let median = match totals.len() {
        0 => 0.0,
        n if n % 2 == 1 => totals[n / 2] as f64,
        n => 0.5 * (totals[n / 2 - 1] as f64 + totals[n / 2] as f64),
    };
    let rooms: Vec<RoomVerdict> = times
        .iter()
        .map(|t| {
            let mine: Vec<&ChamberVisit> =
                visits.iter().filter(|v| v.chamber == t.chamber).collect();
            let (mut run, mut stale) = (0u32, 0u32);
            for pair in mine.windows(2) {
                let (prev, this) = (pair[0].enter_tick, pair[1].enter_tick);
                let progressed = progress.iter().any(|p| p.tick > prev && p.tick <= this);
                run = if progressed { 0 } else { run + 1 };
                stale = stale.max(run);
            }
            let dwell_ratio = if median > 0.0 {
                t.ticks as f64 / median
            } else {
                0.0
            };
            let mut reasons = Vec::new();
            if stale >= rule.reentries {
                reasons.push(LostReason::Reentries);
            }
            if median > 0.0 && dwell_ratio > rule.dwell_factor {
                reasons.push(LostReason::Dwell);
            }
            RoomVerdict {
                chamber: t.chamber,
                visits: t.visits,
                ticks: t.ticks,
                stale_reentries: stale,
                dwell_ratio,
                reasons,
            }
        })
        .collect();
    let visited = rooms.len() as u32;
    let lost = rooms.iter().filter(|r| r.lost()).count() as u32;
    let share = if visited > 0 {
        f64::from(lost) / f64::from(visited)
    } else {
        0.0
    };
    LostRooms {
        rule: *rule,
        chambers_visited: visited,
        median_ticks: median,
        rooms,
        lost,
        share,
        over_share: share > rule.room_share,
    }
}

/// Where a dive was, so tools can rebuild the sector (`trenchgen
/// --heatmap`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SectorRef {
    /// The hand-built test sector.
    Test,
    /// A generated sector: `generate(seed, index, procgen)`.
    Generated {
        /// The campaign seed.
        campaign: u64,
        /// The sector index.
        index: u32,
        /// The accepted attempt (0: the campaign seed itself).
        attempt: u32,
        /// The seed the generator ran with (the attempt's).
        seed: u64,
        /// `GeneratedSector::content_hash`, to check a rebuild.
        content_hash: u64,
        /// `procgen.ron` in force (RON text).
        procgen: String,
    },
    /// Every generated attempt was rejected: the test sector.
    Fallback {
        /// The campaign seed.
        campaign: u64,
        /// The sector index.
        index: u32,
    },
}

/// How a dive ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiveTelemetryOutcome {
    /// The sub was lost (see `death_cause`).
    Lost,
    /// Docked and winched up.
    Extracted,
    /// Abandoned from the pause menu (debrief, no death).
    Abandoned,
    /// Quit to the title (no debrief).
    Quit,
    /// The recording ended during the dive.
    Unfinished,
}

/// One point of the true track.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackSample {
    /// Fixed tick.
    pub tick: u64,
    /// `[x, y]`, metres.
    pub pos: [f32; 2],
    /// Depth, metres (down).
    pub depth: f32,
    /// The chamber it was in, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamber: Option<u32>,
}

/// A ping that reached the water.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PingRecord {
    /// Fixed tick.
    pub tick: u64,
    /// Which ping.
    pub kind: PingKind,
    /// `[x, y]`, metres.
    pub pos: [f32; 2],
    /// Depth, metres.
    pub depth: f32,
    /// The chamber it was fired in, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamber: Option<u32>,
}

/// A ping refused for lack of charge (a dry click).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DryClickRecord {
    /// Fixed tick.
    pub tick: u64,
    /// The refused kind.
    pub kind: PingKind,
}

/// The hull hit rock.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImpactRecord {
    /// Fixed tick.
    pub tick: u64,
    /// The contact point `[x, y]`, metres.
    pub pos: [f32; 2],
    /// Its depth, metres.
    pub depth: f32,
    /// Speed into the wall, m/s.
    pub speed_mps: f32,
    /// Hull lost, percent.
    pub damage_pct: f32,
}

/// A flight recorder of the dive.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RecorderRecord {
    /// Its index.
    pub index: u32,
    /// Where it lay `[x, y, depth]`, metres.
    pub pos: [f32; 3],
    /// When the arm recovered it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_tick: Option<u64>,
}

/// A creature entered a state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreatureStateChange {
    /// Fixed tick.
    pub tick: u64,
    /// The state label (`idle`, `hunt`, `attached`, `feed`, ...).
    pub state: String,
    /// Where it was `[x, y]`, metres.
    pub pos: [f32; 2],
    /// Its depth, metres.
    pub depth: f32,
    /// While it investigates or hunts: what it is after, `sub` or `prey`
    /// (P6-12). A new entry starts when this changes too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quarry: Option<String>,
}

/// One creature through the dive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreatureTrace {
    /// Its id.
    pub id: u32,
    /// `latcher` or `listener`.
    pub species: String,
    /// Every state it entered, the first one at the dive's start.
    pub states: Vec<CreatureStateChange>,
    /// Ticks per state over the dive.
    pub state_ticks: BTreeMap<String, u64>,
    /// The closest it came to the sub, metres (3D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closest_m: Option<f32>,
    /// When.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closest_tick: Option<u64>,
}

/// What drove a Listener into a new brain state (difficulty diagnosis,
/// 2026-12-13): the attribution of one state change to its cause. Collected
/// by the summary only (oracle data, never part of an observation).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenerTrigger {
    /// Fixed tick of the change.
    pub tick: u64,
    /// The state it left (`patrol`, `investigate`, `hunt`, `attack`, ...).
    pub from_state: String,
    /// The state it entered.
    pub to_state: String,
    /// What caused the change: `heard` (a counted sound reached the
    /// investigate or hunt interest), `contact` (its footprint touched the
    /// hull), `released` (the strike's attack hold elapsed), `silence` (no
    /// counted sound for the state's limit) or `settled` (its linger after
    /// losing interest is over).
    pub cause: String,
    /// For `heard`: the emission's signature id (`ping.sweep`, `impact`,
    /// `thrusters`, ...). Absent for the other causes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emission_kind: Option<String>,
    /// For `heard`: received level at the Listener, dB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_db: Option<f32>,
    /// For `heard`: SNR over the Listener's noise in that band, dB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snr_db: Option<f32>,
    /// The Listener's interest (0..1) right after the change.
    pub interest: f32,
    /// True straight-line distance Listener → sub at the change, metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f32>,
}

/// Everything about one dive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiveTelemetry {
    /// Order in the recording, from 0.
    pub index: u32,
    /// The tick the descent began after (its first tick is the next).
    pub start_tick: u64,
    /// The last tick of the dive: when it ended (lost), docked, was
    /// abandoned or quit, or the recording's last.
    pub end_tick: u64,
    /// How it ended.
    pub outcome: DiveTelemetryOutcome,
    /// Why the sub was lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub death_cause: Option<DiveEndCause>,
    /// The debrief, if the dive reached it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debrief: Option<DebriefReport>,
    /// The sector.
    pub sector: SectorRef,
    /// Its chambers.
    pub chambers: Vec<ChamberRegion>,
    /// Ticks between track samples.
    pub sample_every_ticks: u64,
    /// The true track (depth over time), every `sample_every_ticks` from
    /// the first tick, and the last tick.
    pub samples: Vec<TrackSample>,
    /// Pings that reached the water.
    pub pings: Vec<PingRecord>,
    /// Pings refused for lack of charge.
    pub dry_clicks: Vec<DryClickRecord>,
    /// Hull impacts.
    pub impacts: Vec<ImpactRecord>,
    /// The sector's recorders.
    pub recorders: Vec<RecorderRecord>,
    /// The tick the dock asked for the extraction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extracted_tick: Option<u64>,
    /// Chamber visits, in order.
    pub visits: Vec<ChamberVisit>,
    /// Time per chamber.
    pub chamber_time: Vec<ChamberTime>,
    /// Ticks outside every chamber (passages).
    pub passage_ticks: u64,
    /// The creatures.
    pub creatures: Vec<CreatureTrace>,
    /// Progress events (for the lost-rooms metric).
    pub progress: Vec<Progress>,
    /// The lost-rooms verdict.
    pub lost_rooms: LostRooms,
    /// The sector's thermocline depths, metres (P6-10: the thermocline-drop
    /// proxy). Empty in summaries made before P6-10.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thermoclines_m: Vec<f32>,
    /// Every world sound the hydrophone heard (not the sub's own), once, at
    /// its onset (P6-10: the "first threat cue" proxy). What the pilot could
    /// hear, as the fair `HeardCue`s give it. Empty before P6-10.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cues: Vec<CueRecord>,
    /// Why the Listener changed state, per change (difficulty diagnosis,
    /// 2026-12-13): the trigger of every `patrol → investigate → hunt →
    /// attack → lose_interest` step. Empty in summaries made before that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listener_triggers: Vec<ListenerTrigger>,
    /// The consumables' extremes and end levels (P6-10: resource margins).
    /// `None` in summaries made before P6-10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceTrace>,
}

/// A world sound the hydrophone heard (P6-10), at its onset: the fair
/// `HeardCue` as the pilot got it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueRecord {
    /// The tick it was first heard.
    pub tick: u64,
    /// What it sounded like (`listener.presence`, `recorder.beacon`, ...).
    pub signature_id: String,
    /// Received level at onset, whole dB.
    pub level_db: i16,
    /// Margin over the noise at onset, whole dB.
    pub snr_db: i16,
    /// The bearing heard at onset, compass degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bearing_deg: Option<u16>,
}

/// The sub's consumables over a dive (P6-10): the worst level each reached
/// and its level at the end, true values (percent).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResourceTrace {
    /// Lowest battery charge.
    pub battery_min_pct: f32,
    /// Lowest O2 supply.
    pub o2_min_pct: f32,
    /// Highest cabin CO2.
    pub co2_max_pct: f32,
    /// Lowest hull integrity.
    pub hull_min_pct: f32,
    /// Battery charge at the end.
    pub battery_end_pct: f32,
    /// O2 supply at the end.
    pub o2_end_pct: f32,
    /// Cabin CO2 at the end.
    pub co2_end_pct: f32,
    /// Hull integrity at the end.
    pub hull_end_pct: f32,
}

impl ResourceTrace {
    /// The levels at the first tick.
    pub fn new(battery_pct: f32, o2_pct: f32, co2_pct: f32, hull_pct: f32) -> Self {
        Self {
            battery_min_pct: battery_pct,
            o2_min_pct: o2_pct,
            co2_max_pct: co2_pct,
            hull_min_pct: hull_pct,
            battery_end_pct: battery_pct,
            o2_end_pct: o2_pct,
            co2_end_pct: co2_pct,
            hull_end_pct: hull_pct,
        }
    }

    /// Take in one more tick's levels.
    pub fn update(&mut self, battery_pct: f32, o2_pct: f32, co2_pct: f32, hull_pct: f32) {
        self.battery_min_pct = self.battery_min_pct.min(battery_pct);
        self.o2_min_pct = self.o2_min_pct.min(o2_pct);
        self.co2_max_pct = self.co2_max_pct.max(co2_pct);
        self.hull_min_pct = self.hull_min_pct.min(hull_pct);
        self.battery_end_pct = battery_pct;
        self.o2_end_pct = o2_pct;
        self.co2_end_pct = co2_pct;
        self.hull_end_pct = hull_pct;
    }
}

impl DiveTelemetry {
    /// Pings of `kind`.
    pub fn pings_of(&self, kind: PingKind) -> usize {
        self.pings.iter().filter(|p| p.kind == kind).count()
    }

    /// Ticks the dive lasted.
    pub fn ticks(&self) -> u64 {
        self.end_tick.saturating_sub(self.start_tick)
    }

    /// Recompute the derived fields (`chamber_time`, `passage_ticks`,
    /// `progress`, `lost_rooms`) from the visits, recorders and extraction
    /// with `rule`.
    pub fn derive(&mut self, rule: &LostRoomsRule) {
        self.chamber_time = chamber_times(&self.visits);
        let inside: u64 = self.visits.iter().map(ChamberVisit::ticks).sum();
        self.passage_ticks = self.ticks().saturating_sub(inside);
        let recovered: Vec<(u32, u64)> = self
            .recorders
            .iter()
            .filter_map(|r| r.recovered_tick.map(|t| (r.index, t)))
            .collect();
        self.progress = progress_events(&self.visits, &recovered, self.extracted_tick);
        self.lost_rooms = lost_rooms(&self.visits, &self.progress, rule);
    }
}

/// The recording a summary was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingInfo {
    /// Run seed.
    pub seed: u64,
    /// Game version that recorded it.
    pub build: String,
    /// Its git commit, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_sha: Option<String>,
    /// The `.pingrec` backend label.
    pub backend: String,
    /// The observation channel (`fair`, `oracle`).
    pub channel: String,
    /// Recorded ticks.
    pub ticks: u64,
    /// Think-aloud notes in it.
    pub notes: u32,
    /// The notes themselves, in tick order (P6-09: an LLM's think-aloud,
    /// for the P6-11 analysis). Absent in summaries without notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_log: Vec<Note>,
}

/// How the re-run compared with the recording's checksums.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayCheck {
    /// The backend the summary re-ran it on.
    pub played_on: String,
    /// The checksums are comparable (same wave backend).
    pub comparable: bool,
    /// Checkpoints compared.
    pub compared: u32,
    /// Checkpoints that matched.
    pub matched: u32,
    /// The first checkpoint that did not match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_divergence: Option<u64>,
}

impl ReplayCheck {
    /// Every comparable checkpoint matched.
    pub fn ok(&self) -> bool {
        !self.comparable || self.first_divergence.is_none()
    }
}

/// A whole summary file. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySummary {
    /// Always [`TELEMETRY_FORMAT`].
    pub format: String,
    /// [`TELEMETRY_VERSION`] of the writer.
    pub version: u32,
    /// The recording.
    pub recording: RecordingInfo,
    /// The re-run's checksum check.
    pub replay: ReplayCheck,
    /// How it was made.
    pub config: TelemetryConfig,
    /// One entry per dive, in order.
    pub dives: Vec<DiveTelemetry>,
}

/// Reading or writing a summary failed.
#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    /// File system error.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// Not valid JSON for a summary.
    #[error("parse: {0}")]
    Json(#[from] serde_json::Error),
    /// Not a summary, or a version this build does not read.
    #[error(
        "not a {TELEMETRY_FORMAT} v{TELEMETRY_VERSION} file (format {format:?}, version {version})"
    )]
    Format {
        /// In the file.
        format: String,
        /// In the file.
        version: u32,
    },
}

impl TelemetrySummary {
    /// Pretty JSON with a final newline (byte-identical for equal
    /// summaries).
    pub fn to_json(&self) -> Result<String, TelemetryError> {
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        Ok(text)
    }

    /// Serialise to a writer.
    pub fn write_to(&self, mut w: impl Write) -> Result<(), TelemetryError> {
        w.write_all(self.to_json()?.as_bytes())?;
        Ok(())
    }

    /// Parse from a reader and check the format and version.
    pub fn read_from(r: impl Read) -> Result<Self, TelemetryError> {
        let s: Self = serde_json::from_reader(r)?;
        if s.format != TELEMETRY_FORMAT || s.version != TELEMETRY_VERSION {
            return Err(TelemetryError::Format {
                format: s.format,
                version: s.version,
            });
        }
        Ok(s)
    }

    /// Write to `path`.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), TelemetryError> {
        std::fs::write(path, self.to_json()?)?;
        Ok(())
    }

    /// Read from `path`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, TelemetryError> {
        let file = std::fs::File::open(path)?;
        Self::read_from(std::io::BufReader::new(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(chamber: u32, enter_tick: u64, exit_tick: u64) -> ChamberVisit {
        ChamberVisit {
            chamber,
            enter_tick,
            exit_tick,
        }
    }

    fn cylinder(id: u32, x: f32) -> ChamberRegion {
        ChamberRegion {
            id,
            name: format!("c{id}"),
            centre: [x, 0.0, 100.0],
            radius_m: 10.0,
            top_m: 90.0,
            bottom_m: 110.0,
            shape: ChamberShape::Cylinder,
        }
    }

    #[test]
    fn shapes_contain_their_inside() {
        let c = cylinder(0, 0.0);
        assert!(c.contains([9.0, 0.0, 91.0], 0.0));
        assert!(!c.contains([11.0, 0.0, 100.0], 0.0));
        assert!(c.contains([11.0, 0.0, 100.0], 2.0));
        assert!(!c.contains([0.0, 0.0, 85.0], 2.0));
        let e = ChamberRegion {
            shape: ChamberShape::Ellipsoid,
            ..c
        };
        assert!(e.contains([9.0, 0.0, 100.0], 0.0));
        // Near the ceiling an ellipsoid is narrow.
        assert!(!e.contains([9.0, 0.0, 91.0], 0.0));
        assert!(e.contains([0.0, 0.0, 91.0], 0.0));
    }

    /// Hovering at a mouth is one visit; leaving past the margin ends it.
    #[test]
    fn tracker_has_hysteresis() {
        let mut t = ChamberTracker::new(vec![cylinder(0, 0.0), cylinder(1, 50.0)], 3.0);
        assert_eq!(t.update(1, [0.0, 0.0, 100.0]), Some(0));
        // In and out of the rim, within the margin.
        for (k, x) in [10.5, 9.5, 12.0, 9.0].into_iter().enumerate() {
            assert_eq!(t.update(2 + k as u64, [x, 0.0, 100.0]), Some(0));
        }
        assert_eq!(t.update(10, [14.0, 0.0, 100.0]), None);
        assert_eq!(t.update(11, [45.0, 0.0, 100.0]), Some(1));
        assert_eq!(t.current(), Some(1));
        assert_eq!(t.update(20, [25.0, 0.0, 100.0]), None);
        assert_eq!(t.update(30, [5.0, 0.0, 100.0]), Some(0));
        let visits = t.finish(40);
        assert_eq!(
            visits,
            vec![visit(0, 1, 10), visit(1, 11, 20), visit(0, 30, 40)]
        );
        let times = chamber_times(&visits);
        assert_eq!(times[0].ticks, 19);
        assert_eq!(times[0].visits, 2);
        assert_eq!(times[1].ticks, 9);
    }

    /// Three re-entries of a chamber with nothing achieved in between make
    /// it lost; a recorder recovered in between resets the count.
    #[test]
    fn reentries_without_progress() {
        // A (0) is the hub: visited, out to the passage and back.
        let visits = vec![
            visit(0, 0, 100),
            visit(1, 120, 220),
            visit(0, 240, 340),
            visit(0, 360, 460),
            visit(0, 480, 580),
            visit(0, 600, 700),
            visit(2, 720, 820),
        ];
        let rule = LostRoomsRule::default();
        let progress = progress_events(&visits, &[], None);
        let r = lost_rooms(&visits, &progress, &rule);
        let a = &r.rooms[0];
        // The re-entry at 240 follows chamber 1's first entry (progress);
        // 360, 480, 600 do not: three in a row.
        assert_eq!(a.visits, 5);
        assert_eq!(a.stale_reentries, 3);
        assert!(a.reasons.contains(&LostReason::Reentries), "{a:?}");
        // A recorder recovered at 470 breaks the run: 360 (1), then 480
        // resets, 600 (1).
        let progress = progress_events(&visits, &[(0, 470)], None);
        let r = lost_rooms(&visits, &progress, &rule);
        assert_eq!(r.rooms[0].stale_reentries, 1);
        assert!(!r.rooms[0].reasons.contains(&LostReason::Reentries));
        // Two re-entries are not enough.
        let short = &visits[..4];
        let r = lost_rooms(short, &progress_events(short, &[], None), &rule);
        assert_eq!(r.rooms[0].stale_reentries, 1);
    }

    /// Time in a chamber above 3x the median makes it lost; the share
    /// over 20 % flags the dive.
    #[test]
    fn dwell_over_three_medians() {
        // Five chambers, 100 ticks each, but chamber 2 took 301.
        let mut visits = Vec::new();
        let mut t = 0;
        for (c, len) in [(0, 100), (1, 100), (2, 301), (3, 100), (4, 100)] {
            visits.push(visit(c, t, t + len));
            t += len + 10;
        }
        let rule = LostRoomsRule::default();
        let r = lost_rooms(&visits, &progress_events(&visits, &[], None), &rule);
        assert_eq!(r.chambers_visited, 5);
        assert_eq!(r.median_ticks, 100.0);
        assert_eq!(r.rooms[2].reasons, vec![LostReason::Dwell]);
        assert!((r.rooms[2].dwell_ratio - 3.01).abs() < 1e-9);
        assert_eq!(r.lost, 1);
        assert!((r.share - 0.2).abs() < 1e-12);
        assert!(!r.over_share, "exactly 20 % is not more than 20 %");
        // Exactly 3x is not more than 3x.
        visits[2].exit_tick = visits[2].enter_tick + 300;
        let r = lost_rooms(&visits, &progress_events(&visits, &[], None), &rule);
        assert_eq!(r.lost, 0);
        // Two lost of five: over the share.
        visits[2].exit_tick = visits[2].enter_tick + 400;
        visits[4].exit_tick = visits[4].enter_tick + 400;
        let r = lost_rooms(&visits, &progress_events(&visits, &[], None), &rule);
        assert_eq!(r.lost, 2);
        assert!(r.over_share);
        // Even count: the median is the mean of the middle two.
        let r = lost_rooms(&visits[..4], &[], &rule);
        assert_eq!(r.median_ticks, 100.0);
    }

    #[test]
    fn no_visits_no_verdict() {
        let r = lost_rooms(&[], &[], &LostRoomsRule::default());
        assert_eq!(r.chambers_visited, 0);
        assert_eq!(r.share, 0.0);
        assert!(!r.over_share);
    }

    #[test]
    fn progress_is_ordered() {
        let visits = vec![visit(1, 10, 20), visit(0, 30, 40), visit(1, 50, 60)];
        let p = progress_events(&visits, &[(2, 30), (0, 5)], Some(60));
        let kinds: Vec<ProgressKind> = p.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ProgressKind::Recorder { index: 0 },
                ProgressKind::NewChamber { chamber: 1 },
                ProgressKind::NewChamber { chamber: 0 },
                ProgressKind::Recorder { index: 2 },
                ProgressKind::Extracted,
            ]
        );
        let text = serde_json::to_string(&p[1]).expect("json");
        assert_eq!(
            text,
            r#"{"tick":10,"kind":{"type":"new_chamber","chamber":1}}"#
        );
    }

    #[test]
    fn config_defaults_and_validation() {
        let c: TelemetryConfig = serde_json::from_str("{}").expect("defaults");
        assert_eq!(c, TelemetryConfig::default());
        assert_eq!(c.sample_every_ticks(60.0), 30);
        assert_eq!(
            TelemetryConfig {
                sample_every_s: 0.001,
                ..c
            }
            .sample_every_ticks(60.0),
            1
        );
        assert!(c.validate().is_ok());
        let bad = TelemetryConfig {
            lost: LostRoomsRule {
                room_share: 2.0,
                ..c.lost
            },
            ..c
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn summary_round_trips_and_checks_format() {
        let mut dive = DiveTelemetry {
            index: 0,
            start_tick: 10,
            end_tick: 700,
            outcome: DiveTelemetryOutcome::Lost,
            death_cause: Some(DiveEndCause::HullBreached),
            debrief: None,
            sector: SectorRef::Test,
            chambers: vec![cylinder(0, 0.0)],
            sample_every_ticks: 30,
            samples: vec![TrackSample {
                tick: 11,
                pos: [0.0, 0.0],
                depth: 100.0,
                chamber: Some(0),
            }],
            pings: vec![PingRecord {
                tick: 20,
                kind: PingKind::Sweep,
                pos: [0.0, 0.0],
                depth: 100.0,
                chamber: Some(0),
            }],
            dry_clicks: vec![],
            impacts: vec![],
            recorders: vec![],
            extracted_tick: None,
            visits: vec![visit(0, 11, 701)],
            chamber_time: vec![],
            passage_ticks: 0,
            creatures: vec![],
            progress: vec![],
            lost_rooms: lost_rooms(&[], &[], &LostRoomsRule::default()),
            thermoclines_m: vec![3100.0],
            cues: vec![CueRecord {
                tick: 30,
                signature_id: "listener.presence".into(),
                level_db: 75,
                snr_db: 6,
                bearing_deg: Some(90),
            }],
            listener_triggers: vec![ListenerTrigger {
                tick: 40,
                from_state: "patrol".into(),
                to_state: "investigate".into(),
                cause: "heard".into(),
                emission_kind: Some("ping.sweep".into()),
                level_db: Some(88.0),
                snr_db: Some(26.0),
                interest: 0.35,
                distance_m: Some(120.0),
            }],
            resources: Some(ResourceTrace::new(100.0, 100.0, 0.5, 100.0)),
        };
        dive.derive(&LostRoomsRule::default());
        assert_eq!(dive.chamber_time[0].ticks, 690);
        assert_eq!(dive.passage_ticks, 0);
        assert_eq!(dive.lost_rooms.chambers_visited, 1);
        let s = TelemetrySummary {
            format: TELEMETRY_FORMAT.into(),
            version: TELEMETRY_VERSION,
            recording: RecordingInfo {
                seed: u64::MAX,
                build: "0.1.0".into(),
                git_sha: None,
                backend: "headless-cpu".into(),
                channel: "fair".into(),
                ticks: 700,
                notes: 0,
                note_log: vec![],
            },
            replay: ReplayCheck {
                played_on: "headless-cpu".into(),
                comparable: true,
                compared: 11,
                matched: 11,
                first_divergence: None,
            },
            config: TelemetryConfig::default(),
            dives: vec![dive],
        };
        let text = s.to_json().expect("json");
        assert!(text.contains(r#""kind": "test""#), "{text}");
        assert!(text.contains(r#""death_cause": "hull_breached""#), "{text}");
        assert!(text.contains(r#""listener_triggers""#), "{text}");
        assert!(text.contains(r#""cause": "heard""#), "{text}");
        assert_eq!(
            TelemetrySummary::read_from(text.as_bytes()).expect("read"),
            s
        );
        let mut other = s.clone();
        other.version += 1;
        let text = other.to_json().expect("json");
        assert!(matches!(
            TelemetrySummary::read_from(text.as_bytes()),
            Err(TelemetryError::Format { .. })
        ));
    }
}

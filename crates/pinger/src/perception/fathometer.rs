//! The fathometer as perception data (P2-11): [`FathometerState`].
//!
//! An echo sounder pointing straight up and straight down from the sub. The
//! strip on the right of the screen ([`crate::fathometer`]) only draws this
//! struct, and agents get it serialised in their observations (P2-14).
//!
//! # What it reads
//! Only what the sub's own instruments report: its depth and vertical speed
//! (the player's depth gauge), the [`column()`] of the sector at the sub's
//! cell (what a real fathometer measures: the nearest rock above and below),
//! the sector's thermoclines near the sub (the bathythermograph), the hull's
//! depth rating, and the sub's own pings. Never the sector away from the sub's
//! column, never other sounds.
//!
//! The column is not an omniscient depth map: the trace is a 60 s history of
//! what the sounder saw **where the sub was**, and returns farther than
//! [`FathometerTuning::sounder_range_m`] read as open water (`None`).
//!
//! # Per fixed tick, during a dive ([`Fathometer::step`])
//! 1. **Trace** ([`TraceSample`]): at [`FathometerTuning::sample_hz`] (10 Hz:
//!    the first tick of the dive, then every 6th tick), the ceiling and floor
//!    depth over and under the sub, `None` when open (or out of range).
//!    Samples older than [`FathometerTuning::history_s`] (60 s) are dropped,
//!    so the ring holds `history_s · sample_hz` samples (600).
//!    Each sounding also says whether that floor is **soft**
//!    ([`TraceSample::floor_soft`], Q356): silt swallows most of an echo and
//!    smears the rest, where rock gives a hard line. So do the blips and the
//!    look-ahead. It is the one way to tell a silt bed from above, since the
//!    scope's level slice never cuts a flat floor.
//! 2. **Echo blips** ([`EchoBlip`]): each own ping (a `SoundEmitted` of kind
//!    `Ping`) sends a return up and one down, from the column at the ping's
//!    position. A return travels `2·d` metres (`d` = distance to the ceiling or
//!    floor at the ping) at the sound speed of [`WaveTiming`] **read every
//!    tick** (`travelled += c · dt`), so with a constant speed it is heard
//!    `2·d / c` after the ping, and a live change of the speed (a playtest
//!    dial, ADR 0004) changes the delay of returns still in flight. A return
//!    is hidden ([`Fathometer`]'s pending list, not part of the state) until
//!    it is heard, then shown for [`FathometerTuning::blip_lifetime_s`].
//!    Other things in the beam (the Listener's body, P3-06a) queue their
//!    returns with [`Fathometer::add_echo`] before the step; they travel the
//!    same way.
//! 3. **Caret**: the sub's depth and `v_z` (positive down), the auto-ranged
//!    scale ([`DepthRange`]: ±[`half_range_m`](FathometerTuning::half_range_m)
//!    around the sub, its centre snapped to
//!    [`range_step_m`](FathometerTuning::range_step_m)), the crush line (the
//!    hull's [`ResourceTuning::depth_rating_m`]), the thermoclines within the
//!    scale.
//! 4. **Warnings**: from the newest trace sample, `ceiling_warning` when the
//!    sub rises faster than [`warning_min_speed_mps`](FathometerTuning::warning_min_speed_mps)
//!    toward a ceiling it would reach (hull top, half the hull height above
//!    the centre) within [`warning_lead_s`](FathometerTuning::warning_lead_s);
//!    `floor_warning` likewise when sinking.
//!
//! 5. **Clearances** (Q257): metres of water between the hull and the
//!    newest sounding's ceiling and floor (`None` when open), the numbers
//!    the strip prints beside the caret.
//! 6. **The look-ahead** ([`AheadProfile`], Q257): an own ping also paints
//!    the ceiling and floor **ahead**, along the ping's bearing (the sub's
//!    heading; the Sweep's own aim), at the ping's depth, every
//!    [`ahead_step_m`](FathometerTuning::ahead_step_m) out to a reach that
//!    depends on the ping: the Sweep, a forward cone, sees farthest. Each
//!    sample appears when its return is back (`2·range / c`, the sound
//!    speed read every tick), so the profile grows outwards. Where rock
//!    closes the way at the ping's depth the profile ends (`blocked_m`):
//!    nothing behind a wall is seen. It is the picture of **one ping**: the
//!    next ping replaces it, and it is dropped after
//!    [`ahead_lifetime_s`](FathometerTuning::ahead_lifetime_s). The sub
//!    does not stay where it pinged, so the profile carries how far the sub
//!    has come along it since (`advanced_m`, from the sub's own track).
//!    Without a ping there is no look-ahead: sight ahead is paid for in
//!    noise, like the scope's.
//!
//! Times are simulation seconds: the state after tick `n` is at
//! `now_s = n / FIXED_TICK_HZ`; a ping's sound starts at its `Emission::t`.
//!
//! # Determinism
//! The state carries history (the trace, the returns in flight), so it is
//! hashed into the checksum ([`Fathometer::hash_into`]): a replay must
//! reproduce what an agent observed.
//!
//! [`ResourceTuning::depth_rating_m`]: pinger_vessel::ResourceTuning::depth_rating_m

use std::collections::VecDeque;

use bevy::prelude::*;
use pinger_acoustics::timing::WaveTiming;
use pinger_core::units::FIXED_TICK_HZ;
use pinger_core::{Emission, EmissionKind, MaterialId, PingKind, StableHasher, TrenchPos};
use pinger_trench::{ColumnProfile, TrenchSectorVolume, column};
use pinger_vessel::{MotionTuning, ResourceTuning};
use serde::{Deserialize, Serialize};

use crate::determinism::StateHash;
use crate::emission::SoundEmitted;
use crate::sim::SimTick;
use crate::trench::CurrentSector;
use crate::tuning::Tuned;
use crate::vessel::Vessel;

/// Most trace samples the strip can draw (`history_s · sample_hz` must fit).
pub const MAX_TRACE_SAMPLES: usize = 1024;

/// Most samples of a look-ahead profile (`reach / ahead_step_m` must fit).
pub const MAX_AHEAD_SAMPLES: usize = 48;

/// Most thermocline bands reported at once (the nearest to the sub win).
pub const MAX_THERMOCLINES: usize = 4;

/// Fathometer settings (`assets/tuning/fathometer.ron`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FathometerTuning {
    /// Trace samples per second (10).
    pub sample_hz: f32,
    /// Seconds of trace kept (60).
    pub history_s: f32,
    /// The scale shows this many metres above and below its centre (50).
    pub half_range_m: f32,
    /// The scale's centre snaps to multiples of this, metres (0 = follows the
    /// sub exactly). Like an echo sounder's range steps: the caret moves
    /// within the scale instead of the trace sliding every tick.
    pub range_step_m: f32,
    /// Returns from rock farther than this, metres, are not reported (trace
    /// `None`, no blip).
    pub sounder_range_m: f32,
    /// Seconds an echo blip stays on the strip after it is heard.
    pub blip_lifetime_s: f32,
    /// Warn when the hull would reach the ceiling or floor within this many
    /// seconds at the current `v_z`.
    pub warning_lead_s: f32,
    /// ... and only when moving toward it faster than this, m/s.
    pub warning_min_speed_mps: f32,
    /// Length of the strip's `v_z` vector: where the caret will be in this
    /// many seconds (presentation only).
    pub vz_vector_s: f32,
    /// A thermocline off the strip is marked on the strip's edge while it is
    /// within this many metres of the sub (0: no markers).
    pub layer_marker_range_m: f32,
    /// The look-ahead (Q257): how far ahead a Tick paints the ceiling and
    /// floor, metres (0: that ping paints none).
    pub ahead_tick_m: f32,
    /// ... a Sweep (the forward cone: the farthest).
    pub ahead_sweep_m: f32,
    /// Metres between the look-ahead's samples.
    pub ahead_step_m: f32,
    /// Seconds a look-ahead stays on the strip after its ping.
    pub ahead_lifetime_s: f32,
    /// Metres between the depth labels on the strip's scale (10; 0 = only
    /// the top and bottom ones). Drawing only.
    pub label_step_m: f32,
    /// Share of the strip's width the trace takes, from its left edge
    /// (0.45). Drawing only.
    pub strip_trace_share: f32,
    /// Share of the strip's width at which the look-ahead begins (0.58); the
    /// caret column lies between the two. Drawing only.
    pub strip_ahead_share: f32,
}

impl Default for FathometerTuning {
    fn default() -> Self {
        Self {
            sample_hz: 10.0,
            history_s: 60.0,
            half_range_m: 50.0,
            range_step_m: 10.0,
            sounder_range_m: 100.0,
            blip_lifetime_s: 4.0,
            warning_lead_s: 4.0,
            warning_min_speed_mps: 0.1,
            vz_vector_s: 5.0,
            layer_marker_range_m: 200.0,
            ahead_tick_m: 30.0,
            ahead_sweep_m: 90.0,
            ahead_step_m: 2.0,
            ahead_lifetime_s: 12.0,
            label_step_m: 10.0,
            strip_trace_share: 0.45,
            strip_ahead_share: 0.58,
        }
    }
}

impl FathometerTuning {
    /// Reject settings the fathometer cannot run with.
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("sample_hz", self.sample_hz),
            ("history_s", self.history_s),
            ("half_range_m", self.half_range_m),
            ("sounder_range_m", self.sounder_range_m),
            ("blip_lifetime_s", self.blip_lifetime_s),
            ("warning_lead_s", self.warning_lead_s),
            ("ahead_step_m", self.ahead_step_m),
            ("ahead_lifetime_s", self.ahead_lifetime_s),
        ];
        for (name, v) in positive {
            if !(v.is_finite() && v > 0.0) {
                return Err(format!("{name} {v} must be > 0"));
            }
        }
        let non_negative = [
            ("range_step_m", self.range_step_m),
            ("warning_min_speed_mps", self.warning_min_speed_mps),
            ("vz_vector_s", self.vz_vector_s),
            ("layer_marker_range_m", self.layer_marker_range_m),
            ("ahead_tick_m", self.ahead_tick_m),
            ("ahead_sweep_m", self.ahead_sweep_m),
            ("label_step_m", self.label_step_m),
        ];
        let shares = (self.strip_trace_share, self.strip_ahead_share);
        if !(shares.0 > 0.0 && shares.0 <= shares.1 && shares.1 <= 1.0) {
            return Err(format!(
                "strip shares {shares:?} must satisfy 0 < trace <= ahead <= 1"
            ));
        }
        for (name, v) in non_negative {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("{name} {v} must be >= 0"));
            }
        }
        if f64::from(self.sample_hz) > FIXED_TICK_HZ {
            return Err(format!(
                "sample_hz {} above the fixed tick rate {FIXED_TICK_HZ}",
                self.sample_hz
            ));
        }
        if self.capacity() > MAX_TRACE_SAMPLES {
            return Err(format!(
                "history_s · sample_hz = {} samples, more than {MAX_TRACE_SAMPLES}",
                self.capacity()
            ));
        }
        if self.ahead_scale_m() / self.ahead_step_m > MAX_AHEAD_SAMPLES as f32 {
            return Err(format!(
                "the longest look-ahead / ahead_step_m = {} samples, more than {MAX_AHEAD_SAMPLES}",
                self.ahead_scale_m() / self.ahead_step_m
            ));
        }
        Ok(())
    }

    /// How far ahead a ping of `kind` paints the look-ahead, metres.
    pub fn ahead_reach_m(&self, kind: PingKind) -> f32 {
        match kind {
            PingKind::Tick => self.ahead_tick_m,
            PingKind::Sweep => self.ahead_sweep_m,
        }
    }

    /// The longest look-ahead of any ping, metres: the scale the strip
    /// draws every look-ahead on.
    pub fn ahead_scale_m(&self) -> f32 {
        self.ahead_tick_m.max(self.ahead_sweep_m)
    }

    /// Trace samples the history holds when full.
    pub fn capacity(&self) -> usize {
        (f64::from(self.history_s) * f64::from(self.sample_hz)).ceil() as usize
    }

    /// The history as whole fixed ticks.
    fn history_ticks(&self) -> u64 {
        (f64::from(self.history_s) * FIXED_TICK_HZ).round() as u64
    }

    /// Index of the sample period tick `tick` falls in.
    fn sample_index(&self, tick: u64) -> u64 {
        (tick as f64 * f64::from(self.sample_hz) / FIXED_TICK_HZ).floor() as u64
    }
}

/// One sounding: what the fathometer saw over and under the sub.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TraceSample {
    /// Simulation time of the sounding, seconds.
    pub t_s: f64,
    /// The sub's depth then, metres.
    pub depth_m: f32,
    /// Depth of the nearest rock above the sub, metres; `None` if open (or
    /// beyond the sounder's range).
    pub ceiling_m: Option<f32>,
    /// Depth of the nearest rock below the sub, metres; `None` if open (or
    /// beyond the sounder's range).
    pub floor_m: Option<f32>,
    /// That floor is soft: silt, which returns a weak, blurred echo (Q356).
    pub floor_soft: bool,
}

/// Which way an echo came back from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EchoSurface {
    /// From rock above the sub.
    Ceiling,
    /// From rock below the sub.
    Floor,
}

/// A heard vertical echo of an own ping.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EchoBlip {
    /// Up or down.
    pub surface: EchoSurface,
    /// Depth of the surface that returned it, metres: rock, or anything
    /// else in the sounder's beam ([`Fathometer::add_echo`]; the blip does
    /// not say which).
    pub depth_m: f32,
    /// A weak, blurred echo: a silt floor's (Q356).
    pub soft: bool,
    /// When the ping started, seconds.
    pub ping_t_s: f64,
    /// When the return reached the sub, seconds (`ping_t_s + 2·d / c` at a
    /// constant speed).
    pub heard_t_s: f64,
}

/// One sample of a look-ahead: the rock over and under a point ahead.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AheadSample {
    /// How far along the profile's bearing from where the ping was made, metres.
    pub range_m: f32,
    /// Depth of the ceiling there, metres; `None` if open (or beyond the
    /// sounder's range of the ping's depth).
    pub ceiling_m: Option<f32>,
    /// Depth of the floor there, likewise.
    pub floor_m: Option<f32>,
    /// That floor is soft: silt (Q356).
    pub floor_soft: bool,
}

/// The ceiling and floor ahead, as one ping saw them (see the
/// [module docs](self)).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AheadProfile {
    /// When the ping started, seconds.
    pub ping_t_s: f64,
    /// The compass bearing the profile runs along, degrees `[0, 360)`.
    pub bearing_deg: f32,
    /// How far this ping's profile reaches, metres.
    pub reach_m: f32,
    /// How far the sub has come along the bearing since the ping, metres
    /// (negative: it has backed away).
    pub advanced_m: f32,
    /// The samples whose returns are back, nearest first.
    pub samples: Vec<AheadSample>,
    /// Rock closes the way at the ping's depth this far along, metres
    /// (`None`: open to the reach, or that return is not back yet).
    pub blocked_m: Option<f32>,
}

/// The depth scale the strip shows, metres (`top_m < bottom_m`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct DepthRange {
    /// Depth at the top of the strip.
    pub top_m: f32,
    /// Depth at the bottom of the strip.
    pub bottom_m: f32,
}

impl DepthRange {
    /// Whether `depth_m` is on the scale (inclusive).
    pub fn contains(&self, depth_m: f32) -> bool {
        (self.top_m..=self.bottom_m).contains(&depth_m)
    }
}

/// What the fathometer shows (see the [module docs](self)). Serialised into
/// agent observations.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FathometerState {
    /// Simulation time of this state, seconds (end of the last tick).
    pub now_s: f64,
    /// Seconds between trace samples (`1 / sample_hz`).
    pub sample_period_s: f32,
    /// Seconds of history the trace spans when full.
    pub history_s: f32,
    /// Soundings, oldest first, all younger than `history_s`.
    pub trace: VecDeque<TraceSample>,
    /// The caret: the sub's depth, metres.
    pub depth_m: f32,
    /// Vertical speed, m/s, positive down (sinking).
    pub v_z_mps: f32,
    /// The auto-ranged depth scale.
    pub range: DepthRange,
    /// The crush-depth line: the hull's depth rating, metres.
    pub crush_depth_m: f32,
    /// Thermocline depths within `range`, metres, shallowest first (at most
    /// [`MAX_THERMOCLINES`]).
    pub thermoclines_m: Vec<f32>,
    /// The water layer the sub is in: the number of the sector's
    /// thermoclines above it (0 = above them all). The strip tints the
    /// layers alternately, and the caret takes its layer's tint.
    pub water_layer: u8,
    /// The nearest thermocline above the strip's top within
    /// [`FathometerTuning::layer_marker_range_m`] of the sub: its depth,
    /// metres (the marker on the strip's top edge).
    pub layer_above_m: Option<f32>,
    /// The nearest thermocline below the strip's bottom, likewise.
    pub layer_below_m: Option<f32>,
    /// Heard echoes younger than the blip lifetime, oldest first.
    pub blips: Vec<EchoBlip>,
    /// Rising into the ceiling within the warning lead time.
    pub ceiling_warning: bool,
    /// Sinking into the floor within the warning lead time.
    pub floor_warning: bool,
    /// Water between the hull's top and the ceiling of the newest sounding,
    /// metres (0 when touching); `None` when open above.
    pub clearance_up_m: Option<f32>,
    /// Water between the hull's bottom and the floor, likewise.
    pub clearance_down_m: Option<f32>,
    /// The look-ahead of the last own ping; `None` without one.
    pub ahead: Option<AheadProfile>,
}

impl FathometerState {
    /// The newest sounding.
    pub fn latest(&self) -> Option<&TraceSample> {
        self.trace.back()
    }
}

/// A return still travelling (hidden: not part of the observation).
#[derive(Debug, Clone, Copy, PartialEq)]
struct PendingEcho {
    surface: EchoSurface,
    depth_m: f32,
    soft: bool,
    ping_t_s: f64,
    /// Round trip, metres.
    path_m: f32,
    /// Metres travelled so far.
    travelled_m: f32,
}

/// The whole look-ahead of the last ping and how far its sound has gone
/// (hidden: the state shows only the samples whose returns are back).
#[derive(Debug, Clone, PartialEq)]
struct AheadSource {
    ping_t_s: f64,
    origin: TrenchPos,
    /// Unit vector of the bearing (`x` east, `y` north).
    dir: (f32, f32),
    bearing_deg: f32,
    reach_m: f32,
    samples: Vec<AheadSample>,
    blocked_m: Option<f32>,
    travelled_m: f32,
}

/// What [`Fathometer::step`] reads in one tick.
#[derive(Debug, Clone, Copy)]
pub struct FathometerInput<'a> {
    /// The 1-based fixed tick being completed.
    pub tick: u64,
    /// The sub's position after this tick's step.
    pub pos: TrenchPos,
    /// Its compass heading, radians (the bearing an omni ping looks along).
    pub heading: f32,
    /// Its vertical speed, m/s, positive down.
    pub v_z: f32,
    /// The sector being dived.
    pub volume: &'a TrenchSectorVolume,
    /// This tick's own pings (only `EmissionKind::Ping` are used).
    pub pings: &'a [Emission],
    /// The sound speed in force this tick.
    pub timing: &'a WaveTiming,
    /// The hull's depth rating, metres.
    pub crush_depth_m: f32,
    /// Half the hull's height, metres (centre to top or bottom).
    pub hull_half_height_m: f32,
}

/// The fathometer during a dive: the observed [`FathometerState`] and the
/// returns still in flight. Present only in [`AppState::Dive`](crate::AppState::Dive).
#[derive(Resource, Debug, Clone, Default)]
pub struct Fathometer {
    state: FathometerState,
    pending: Vec<PendingEcho>,
    last_sample: Option<u64>,
    ahead: Option<AheadSource>,
}

impl Fathometer {
    /// What the strip shows and agents observe.
    pub fn state(&self) -> &FathometerState {
        &self.state
    }

    /// Returns still travelling (not observable; for tests and debugging).
    pub fn pending_echoes(&self) -> usize {
        self.pending.len()
    }

    /// Queue a return from something other than the sector's rock that the
    /// sounder's beam caught (the Listener's body, P3-06a): it travels and
    /// is heard exactly like a rock return of the same ping, `path_m`
    /// metres (the round trip) after `ping_t_s`. Call it in `FixedUpdate`
    /// before [`PerceptionSystems::Fathometer`](super::PerceptionSystems::Fathometer)
    /// on the tick of the ping, so it starts travelling that tick. The
    /// caller decides what the beam sees; the fathometer never learns
    /// what returned it (the blip is just a depth).
    pub fn add_echo(&mut self, surface: EchoSurface, depth_m: f32, ping_t_s: f64, path_m: f32) {
        self.pending.push(PendingEcho {
            surface,
            depth_m,
            soft: false,
            ping_t_s,
            path_m,
            travelled_m: 0.0,
        });
    }

    /// Advance one fixed tick (see the [module docs](self)).
    pub fn step(&mut self, input: &FathometerInput, tuning: &FathometerTuning) {
        let dt = 1.0 / FIXED_TICK_HZ;
        let now_s = input.tick as f64 * dt;
        let z = input.pos.z;
        let range_m = tuning.sounder_range_m;
        let s = &mut self.state;
        s.now_s = now_s;
        s.sample_period_s = 1.0 / tuning.sample_hz;
        s.history_s = tuning.history_s;

        // 1. Trace.
        let index = tuning.sample_index(input.tick);
        if self.last_sample != Some(index) {
            self.last_sample = Some(index);
            let col = column(input.volume, input.pos.cell());
            let floor_m = col.floor_depth(z).filter(|f| f - z <= range_m);
            s.trace.push_back(TraceSample {
                t_s: now_s,
                depth_m: z,
                ceiling_m: col.ceiling_depth(z).filter(|c| z - c <= range_m),
                floor_m,
                floor_soft: floor_m.is_some() && soft_floor(&col, z),
            });
        }
        let history_ticks = tuning.history_ticks();
        while let Some(old) = s.trace.front() {
            let age_ticks = ((now_s - old.t_s) * FIXED_TICK_HZ).round() as u64;
            if age_ticks >= history_ticks {
                s.trace.pop_front();
            } else {
                break;
            }
        }

        // 2. Echoes: new pings send a return each way; all returns travel.
        for ping in input.pings {
            if !matches!(ping.kind, EmissionKind::Ping(_)) {
                continue;
            }
            if let EmissionKind::Ping(kind) = ping.kind {
                self.ahead = look_ahead(input, ping, kind, tuning);
            }
            let col = column(input.volume, ping.pos.cell());
            let pz = ping.pos.z;
            let returns = [
                (EchoSurface::Ceiling, col.distance_to_ceiling(pz)),
                (EchoSurface::Floor, col.distance_to_floor(pz)),
            ];
            for (surface, d) in returns {
                let Some(d) = d.filter(|d| *d <= range_m) else {
                    continue;
                };
                let depth_m = match surface {
                    EchoSurface::Ceiling => pz - d,
                    EchoSurface::Floor => pz + d,
                };
                self.pending.push(PendingEcho {
                    surface,
                    depth_m,
                    soft: surface == EchoSurface::Floor && soft_floor(&col, pz),
                    ping_t_s: ping.t,
                    path_m: 2.0 * d,
                    travelled_m: 0.0,
                });
            }
        }
        // Read every tick, never cached (ADR 0004).
        let c = input.timing.sound_speed_mps;
        let step_m = c * dt as f32;
        let mut heard = Vec::new();
        self.pending.retain_mut(|e| {
            e.travelled_m += step_m;
            if e.travelled_m >= e.path_m {
                let overshoot_s = f64::from((e.travelled_m - e.path_m) / c);
                heard.push(EchoBlip {
                    surface: e.surface,
                    depth_m: e.depth_m,
                    soft: e.soft,
                    ping_t_s: e.ping_t_s,
                    heard_t_s: now_s - overshoot_s,
                });
                false
            } else {
                true
            }
        });
        s.blips.extend(heard);
        let lifetime = f64::from(tuning.blip_lifetime_s);
        s.blips.retain(|b| now_s - b.heard_t_s <= lifetime);

        // The look-ahead: its sound travels, its returns come back.
        let lifetime = f64::from(tuning.ahead_lifetime_s);
        self.ahead = self
            .ahead
            .take()
            .filter(|src| now_s - src.ping_t_s <= lifetime)
            .map(|mut src| {
                src.travelled_m += step_m;
                src
            });
        s.ahead = self.ahead.as_ref().map(|src| {
            let back = |range_m: f32| 2.0 * range_m <= src.travelled_m;
            AheadProfile {
                ping_t_s: src.ping_t_s,
                bearing_deg: src.bearing_deg,
                reach_m: src.reach_m,
                advanced_m: (input.pos.x - src.origin.x) * src.dir.0
                    + (input.pos.y - src.origin.y) * src.dir.1,
                samples: src
                    .samples
                    .iter()
                    .copied()
                    .take_while(|a| back(a.range_m))
                    .collect(),
                blocked_m: src.blocked_m.filter(|b| back(*b)),
            }
        });

        // 3. Caret, scale, crush line, thermoclines.
        s.depth_m = z;
        s.v_z_mps = input.v_z;
        s.crush_depth_m = input.crush_depth_m;
        let centre = if tuning.range_step_m > 0.0 {
            (z / tuning.range_step_m).round() * tuning.range_step_m
        } else {
            z
        };
        s.range = DepthRange {
            top_m: centre - tuning.half_range_m,
            bottom_m: centre + tuning.half_range_m,
        };
        let layers = input.volume.thermoclines();
        s.water_layer = layers
            .iter()
            .filter(|t| t.depth_m < z)
            .count()
            .min(usize::from(u8::MAX)) as u8;
        let reach = tuning.layer_marker_range_m;
        s.layer_above_m = layers
            .iter()
            .map(|t| t.depth_m)
            .filter(|d| *d < s.range.top_m && z - d <= reach)
            .reduce(f32::max);
        s.layer_below_m = layers
            .iter()
            .map(|t| t.depth_m)
            .filter(|d| *d > s.range.bottom_m && d - z <= reach)
            .reduce(f32::min);
        let mut bands: Vec<f32> = layers
            .iter()
            .map(|t| t.depth_m)
            .filter(|d| s.range.contains(*d))
            .collect();
        if bands.len() > MAX_THERMOCLINES {
            // Keep the nearest; a stable sort, so ties keep depth order.
            bands.sort_by(|a, b| (a - z).abs().total_cmp(&(b - z).abs()));
            bands.truncate(MAX_THERMOCLINES);
            bands.sort_by(f32::total_cmp);
        }
        s.thermoclines_m = bands;

        // 4. Warnings, from what the trace shows.
        let half = input.hull_half_height_m;
        let lead = tuning.warning_lead_s;
        let min_speed = tuning.warning_min_speed_mps;
        let latest = s.trace.back().copied();
        let closing = |clearance: f32, speed: f32| speed > min_speed && clearance <= speed * lead;
        s.ceiling_warning = latest
            .and_then(|l| l.ceiling_m)
            .is_some_and(|c| closing(z - c - half, -input.v_z));
        s.floor_warning = latest
            .and_then(|l| l.floor_m)
            .is_some_and(|f| closing(f - z - half, input.v_z));
        s.clearance_up_m = latest
            .and_then(|l| l.ceiling_m)
            .map(|c| (z - c - half).max(0.0));
        s.clearance_down_m = latest
            .and_then(|l| l.floor_m)
            .map(|f| (f - z - half).max(0.0));
    }

    /// Feed the whole fathometer (state and returns in flight) into a
    /// checksum, floats by bit pattern.
    pub fn hash_into(&self, h: &mut StableHasher) {
        let opt = |h: &mut StableHasher, v: Option<f32>| {
            h.write_f32(v.unwrap_or(f32::NAN));
        };
        let s = &self.state;
        h.write_u64(s.now_s.to_bits())
            .write_f32s(&[
                s.sample_period_s,
                s.history_s,
                s.depth_m,
                s.v_z_mps,
                s.range.top_m,
                s.range.bottom_m,
                s.crush_depth_m,
            ])
            .write_bool(s.ceiling_warning)
            .write_bool(s.floor_warning)
            .write_u64(s.trace.len() as u64);
        for t in &s.trace {
            h.write_u64(t.t_s.to_bits()).write_f32(t.depth_m);
            opt(h, t.ceiling_m);
            opt(h, t.floor_m);
            h.write_bool(t.floor_soft);
        }
        h.write_u64(u64::from(s.water_layer))
            .write_f32s(&[
                s.layer_above_m.unwrap_or(f32::NAN),
                s.layer_below_m.unwrap_or(f32::NAN),
            ])
            .write_u64(s.thermoclines_m.len() as u64)
            .write_f32s(&s.thermoclines_m)
            .write_u64(s.blips.len() as u64);
        for b in &s.blips {
            h.write_bool(b.surface == EchoSurface::Ceiling)
                .write_f32(b.depth_m)
                .write_bool(b.soft)
                .write_u64(b.ping_t_s.to_bits())
                .write_u64(b.heard_t_s.to_bits());
        }
        h.write_u64(self.pending.len() as u64);
        for e in &self.pending {
            h.write_bool(e.surface == EchoSurface::Ceiling)
                .write_f32s(&[e.depth_m, e.path_m, e.travelled_m])
                .write_bool(e.soft)
                .write_u64(e.ping_t_s.to_bits());
        }
        h.write_u64(self.last_sample.unwrap_or(u64::MAX));
        // The clearances follow from the trace. The look-ahead: its source
        // (the state's part follows from it and the sub's position).
        if let Some(a) = &self.ahead {
            h.write_u64(a.ping_t_s.to_bits())
                .write_f32s(&[
                    a.origin.x,
                    a.origin.y,
                    a.origin.z,
                    a.dir.0,
                    a.dir.1,
                    a.reach_m,
                    a.travelled_m,
                    a.blocked_m.unwrap_or(f32::NAN),
                ])
                .write_u64(a.samples.len() as u64);
            for sample in &a.samples {
                h.write_f32(sample.range_m);
                opt(h, sample.ceiling_m);
                opt(h, sample.floor_m);
                h.write_bool(sample.floor_soft);
            }
        }
    }
}

/// Whether the floor under depth `z` of `col` is soft: silt.
fn soft_floor(col: &ColumnProfile, z: f32) -> bool {
    col.floor_material(z) == Some(MaterialId::Silt)
}

/// The look-ahead a ping of `kind` paints: the columns along its bearing at
/// its depth, up to the first one where rock closes the way. `None` when
/// that ping paints none.
fn look_ahead(
    input: &FathometerInput,
    ping: &Emission,
    kind: PingKind,
    tuning: &FathometerTuning,
) -> Option<AheadSource> {
    let reach_m = tuning.ahead_reach_m(kind);
    if reach_m < tuning.ahead_step_m {
        return None;
    }
    // A directional ping looks along its own axis, any other along the bow.
    let bearing = ping
        .directivity
        .map_or(input.heading, |cone| cone.heading)
        .rem_euclid(std::f32::consts::TAU);
    let dir = (bearing.sin(), bearing.cos());
    let pz = ping.pos.z;
    let mut samples = Vec::new();
    let mut blocked_m = None;
    let count = ((reach_m / tuning.ahead_step_m).floor() as usize).min(MAX_AHEAD_SAMPLES);
    for i in 1..=count {
        let range_m = i as f32 * tuning.ahead_step_m;
        let at = TrenchPos::new(
            ping.pos.x + dir.0 * range_m,
            ping.pos.y + dir.1 * range_m,
            pz,
        );
        let col = column(input.volume, at.cell());
        if col.is_solid_at(pz) {
            blocked_m = Some(range_m);
            break;
        }
        let floor_m = col
            .floor_depth(pz)
            .filter(|f| f - pz <= tuning.sounder_range_m);
        samples.push(AheadSample {
            range_m,
            ceiling_m: col
                .ceiling_depth(pz)
                .filter(|c| pz - c <= tuning.sounder_range_m),
            floor_m,
            floor_soft: floor_m.is_some() && soft_floor(&col, pz),
        });
    }
    Some(AheadSource {
        ping_t_s: ping.t,
        origin: ping.pos,
        dir,
        bearing_deg: bearing.to_degrees(),
        reach_m,
        samples,
        blocked_m,
        travelled_m: 0.0,
    })
}

/// `OnEnter(Dive)`: a fresh fathometer.
pub(super) fn start_fathometer(mut commands: Commands) {
    commands.insert_resource(Fathometer::default());
}

/// `OnExit(Dive)`: the fathometer goes with the dive.
pub(super) fn stop_fathometer(mut commands: Commands) {
    commands.remove_resource::<Fathometer>();
}

/// `FixedUpdate` ([`PerceptionSystems::Fathometer`](super::PerceptionSystems::Fathometer),
/// in a dive, after the vessel step): one [`Fathometer::step`] for the sub.
#[allow(clippy::too_many_arguments)]
pub(super) fn update_fathometer(
    tick: Res<SimTick>,
    sector: Res<CurrentSector>,
    timing: Res<Tuned<WaveTiming>>,
    tuning: Res<Tuned<FathometerTuning>>,
    resources: Res<Tuned<ResourceTuning>>,
    motion: Res<Tuned<MotionTuning>>,
    subs: Query<&Vessel>,
    mut sounds: MessageReader<SoundEmitted>,
    mut fathometer: ResMut<Fathometer>,
) {
    // Only this tick's sounds (a message can outlive one update).
    let tick_start = tick.0.saturating_sub(1) as f64 / FIXED_TICK_HZ;
    let pings: Vec<Emission> = sounds
        .read()
        .map(|s| s.0)
        .filter(|e| matches!(e.kind, EmissionKind::Ping(_)) && e.t >= tick_start)
        .collect();
    let Ok(sub) = subs.single() else {
        return;
    };
    fathometer.step(
        &FathometerInput {
            tick: tick.0,
            pos: sub.state.pos,
            heading: sub.state.heading,
            v_z: sub.state.vel.z,
            volume: &sector.volume,
            pings: &pings,
            timing: &timing,
            crush_depth_m: resources.depth_rating_m,
            hull_half_height_m: 0.5 * motion.hull_height_m,
        },
        &tuning,
    );
}

/// Checksum contribution (during a dive).
pub(super) fn hash_fathometer(fathometer: Option<Res<Fathometer>>, mut hash: ResMut<StateHash>) {
    if let Some(f) = fathometer {
        hash.add("fathometer", |h| f.hash_into(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_core::{Band, Cell, PingKind};

    /// A 16 x 16 sector, 40 slices from 3000 m: rock above 3040 m and below
    /// 3160 m (crossings half-way between slices), a thermocline at 3100 m.
    fn chamber() -> TrenchSectorVolume {
        let mut v = TrenchSectorVolume::solid(16, 16, 40, 3000.0);
        // Slices 8..=31 water: 3040..3155 m; crossings at 3037.5 and 3157.5.
        v.fill_box(IVec3::new(0, 0, 8), IVec3::new(16, 16, 32), Cell::WATER);
        v.add_thermocline(pinger_trench::Thermocline {
            depth_m: 3100.0,
            energy_loss: 0.95,
        });
        v
    }

    fn open() -> TrenchSectorVolume {
        TrenchSectorVolume::new(16, 16, 40, 3000.0, Cell::WATER)
    }

    fn ping_at(pos: TrenchPos, tick: u64) -> Emission {
        Emission {
            kind: EmissionKind::Ping(PingKind::Tick),
            pos,
            t: (tick - 1) as f64 / FIXED_TICK_HZ,
            source_level_db: 190.0,
            band: Band::Low,
            duration_s: 0.15,
            directivity: None,
        }
    }

    struct Run<'a> {
        f: Fathometer,
        volume: &'a TrenchSectorVolume,
        timing: WaveTiming,
        tuning: FathometerTuning,
        tick: u64,
        pos: TrenchPos,
        heading: f32,
        v_z: f32,
    }

    impl<'a> Run<'a> {
        fn new(volume: &'a TrenchSectorVolume, z: f32) -> Self {
            Self {
                f: Fathometer::default(),
                volume,
                timing: WaveTiming::default(),
                tuning: FathometerTuning::default(),
                tick: 0,
                pos: TrenchPos::new(8.5, 8.5, z),
                heading: 0.0,
                v_z: 0.0,
            }
        }

        fn tick(&mut self, pings: &[Emission]) {
            self.tick += 1;
            self.f.step(
                &FathometerInput {
                    tick: self.tick,
                    pos: self.pos,
                    heading: self.heading,
                    v_z: self.v_z,
                    volume: self.volume,
                    pings,
                    timing: &self.timing,
                    crush_depth_m: 3150.0,
                    hull_half_height_m: 1.5,
                },
                &self.tuning,
            );
        }

        fn ticks(&mut self, n: u64) {
            for _ in 0..n {
                self.tick(&[]);
            }
        }

        fn ping(&mut self) {
            let p = ping_at(self.pos, self.tick + 1);
            self.tick(&[p]);
        }
    }

    /// A tunnel running north, 16 wide and 64 long: rock above 3040 m and
    /// below 3160 m; from y = 30 the floor steps up to 3100 m; from y = 50
    /// it is all rock.
    fn tunnel() -> TrenchSectorVolume {
        let mut v = TrenchSectorVolume::solid(16, 64, 40, 3000.0);
        v.fill_box(IVec3::new(0, 0, 8), IVec3::new(16, 30, 32), Cell::WATER);
        v.fill_box(IVec3::new(0, 30, 8), IVec3::new(16, 50, 20), Cell::WATER);
        v
    }

    fn kind_ping(run: &mut Run, kind: PingKind, cone: Option<pinger_core::Cone>) {
        let p = Emission {
            kind: EmissionKind::Ping(kind),
            directivity: cone,
            ..ping_at(run.pos, run.tick + 1)
        };
        run.tick(&[p]);
    }

    #[test]
    fn clearances_are_the_water_round_the_hull() {
        let v = chamber();
        let mut run = Run::new(&v, 3070.0);
        run.ticks(1);
        let s = run.f.state();
        // Rock at 3037.5 and 3157.5, the hull 1.5 m either way of 3070.
        assert_eq!(s.clearance_up_m, Some(31.0));
        assert_eq!(s.clearance_down_m, Some(86.0));
        assert_eq!(s.ahead, None, "no ping, no look-ahead");
        let o = open();
        let mut run = Run::new(&o, 3070.0);
        run.ticks(1);
        assert_eq!(run.f.state().clearance_up_m, None);
        assert_eq!(run.f.state().clearance_down_m, None);
    }

    #[test]
    fn a_ping_paints_the_way_ahead_as_its_returns_come_back() {
        let v = tunnel();
        let mut run = Run::new(&v, 3070.0);
        run.pos = TrenchPos::new(8.5, 4.5, 3070.0);
        run.ticks(5);
        kind_ping(&mut run, PingKind::Sweep, None);
        let a = run.f.state().ahead.clone().expect("a look-ahead");
        assert_eq!((a.bearing_deg, a.reach_m), (0.0, 90.0));
        assert!(a.samples.is_empty(), "nothing is back on the ping's tick");
        assert_eq!(a.blocked_m, None);
        // Half a second: the sound has gone 45 m, so 22 m out and back.
        run.ticks(29);
        let a = run.f.state().ahead.clone().expect("a look-ahead");
        assert_eq!(a.samples.len(), 11);
        assert_eq!(a.samples.last().map(|s| s.range_m), Some(22.0));
        assert!(
            a.samples
                .iter()
                .all(|s| s.ceiling_m == Some(3037.5) && s.floor_m == Some(3157.5))
        );
        // Two seconds: everything up to the wall, and the wall.
        run.ticks(90);
        let a = run.f.state().ahead.clone().expect("a look-ahead");
        assert_eq!(a.blocked_m, Some(46.0), "rock closes the way at y = 50");
        assert_eq!(a.samples.len(), 22, "2 m to 44 m; nothing behind the wall");
        let step = a.samples.iter().find(|s| s.floor_m != Some(3157.5));
        assert_eq!(
            step.map(|s| (s.range_m, s.floor_m)),
            Some((26.0, Some(3097.5))),
            "the floor steps up from y = 30"
        );
        assert!(a.samples.iter().all(|s| s.ceiling_m == Some(3037.5)));
        // The sub moves on: the profile says how far.
        run.pos.y += 10.0;
        run.pos.x += 3.0;
        run.ticks(1);
        let a = run.f.state().ahead.clone().expect("a look-ahead");
        assert_eq!(a.advanced_m, 10.0);
        // It is one ping's picture: gone after its lifetime.
        run.ticks(12 * 60);
        assert_eq!(run.f.state().ahead, None);
    }

    #[test]
    fn each_ping_reaches_its_own_distance_along_its_own_bearing() {
        let v = tunnel();
        let mut run = Run::new(&v, 3070.0);
        run.pos = TrenchPos::new(8.5, 4.5, 3070.0);
        kind_ping(&mut run, PingKind::Tick, None);
        run.ticks(180);
        let a = run.f.state().ahead.clone().expect("a look-ahead");
        assert_eq!((a.reach_m, a.samples.len(), a.blocked_m), (30.0, 15, None));
        // A Sweep aimed east replaces it: the side wall is 8 m away.
        let east = pinger_core::Cone::new(std::f32::consts::FRAC_PI_2, 0.5);
        kind_ping(&mut run, PingKind::Sweep, Some(east));
        run.ticks(60);
        let a = run.f.state().ahead.clone().expect("a look-ahead");
        assert_eq!(a.bearing_deg, 90.0);
        assert_eq!(a.blocked_m, Some(8.0));
        assert_eq!(a.samples.len(), 3);
        // The sub's own heading is the bearing of an omni ping.
        run.heading = std::f32::consts::PI;
        kind_ping(&mut run, PingKind::Tick, None);
        run.ticks(60);
        let a = run.f.state().ahead.clone().expect("a look-ahead");
        assert_eq!((a.bearing_deg, a.reach_m), (180.0, 30.0));
        assert_eq!(a.blocked_m, Some(6.0), "the tunnel's south end");
        // A ping that paints none leaves none.
        run.tuning.ahead_tick_m = 0.0;
        kind_ping(&mut run, PingKind::Tick, None);
        assert_eq!(run.f.state().ahead, None);
    }

    #[test]
    fn the_look_ahead_is_hashed() {
        let v = tunnel();
        let sum = |ping: bool| {
            let mut run = Run::new(&v, 3070.0);
            run.pos = TrenchPos::new(8.5, 4.5, 3070.0);
            run.tuning.sounder_range_m = 1.0; // no vertical echoes to differ by
            if ping {
                kind_ping(&mut run, PingKind::Sweep, None);
            } else {
                run.ticks(1);
            }
            run.ticks(30);
            let mut h = StableHasher::new();
            run.f.hash_into(&mut h);
            h.finish()
        };
        assert_eq!(sum(true), sum(true));
        assert_ne!(sum(true), sum(false));
    }

    #[test]
    fn samples_at_10_hz_and_keeps_60_s() {
        let v = chamber();
        let mut run = Run::new(&v, 3100.0);
        run.ticks(1);
        assert_eq!(run.f.state().trace.len(), 1, "first tick samples");
        run.ticks(59);
        // Ticks 1, 6, 12, ..., 60: 11 samples in the first second.
        let trace = &run.f.state().trace;
        assert_eq!(trace.len(), 11);
        for w in trace.iter().skip(1).collect::<Vec<_>>().windows(2) {
            assert!((w[1].t_s - w[0].t_s - 0.1).abs() < 1e-9, "{w:?}");
        }
        run.ticks(120 * 60);
        let s = run.f.state();
        assert_eq!(s.trace.len(), 600, "60 s at 10 Hz");
        assert_eq!(s.trace.len(), run.tuning.capacity());
        let span = s.now_s - s.trace.front().expect("full").t_s;
        assert!(span < 60.0 && span > 59.8, "{span}");
        assert_eq!(s.sample_period_s, 0.1);
        assert_eq!(s.history_s, 60.0);
    }

    #[test]
    fn trace_reports_ceiling_and_floor_or_none() {
        let v = chamber();
        let mut run = Run::new(&v, 3100.0);
        run.ticks(1);
        let l = *run.f.state().latest().expect("sample");
        assert!(
            (l.ceiling_m.expect("ceiling") - 3037.5).abs() < 1e-3,
            "{l:?}"
        );
        assert!((l.floor_m.expect("floor") - 3157.5).abs() < 1e-3, "{l:?}");
        assert_eq!(l.depth_m, 3100.0);

        let v = open();
        let mut run = Run::new(&v, 3100.0);
        run.ticks(1);
        let l = *run.f.state().latest().expect("sample");
        assert_eq!((l.ceiling_m, l.floor_m), (None, None));
    }

    #[test]
    fn returns_beyond_the_sounder_range_read_open() {
        let v = chamber();
        let mut run = Run::new(&v, 3100.0);
        run.tuning.sounder_range_m = 60.0;
        run.ticks(1);
        let l = *run.f.state().latest().expect("sample");
        // Ceiling 62.5 m up: out of range; floor 57.5 m down: in range.
        assert_eq!(l.ceiling_m, None);
        assert!(l.floor_m.is_some());
    }

    /// Tick on which the blip of `surface` first shows, after a ping on
    /// tick 1, and its heard time.
    fn first_heard(run: &mut Run, surface: EchoSurface) -> (u64, f64) {
        run.ping();
        for _ in 0..2000 {
            if let Some(b) = run.f.state().blips.iter().find(|b| b.surface == surface) {
                return (run.tick, b.heard_t_s);
            }
            run.tick(&[]);
        }
        panic!("never heard {surface:?}");
    }

    #[test]
    fn blip_delay_is_two_d_over_c() {
        let v = chamber();
        for c in [60.0, 90.0, 120.0] {
            let mut run = Run::new(&v, 3100.0);
            run.timing.sound_speed_mps = c;
            let (tick, heard) = first_heard(&mut run, EchoSurface::Ceiling);
            let d = 3100.0 - 3037.5;
            let want = 2.0 * d / c as f64;
            assert!(
                (heard - want).abs() < 1e-3,
                "c {c}: heard {heard}, want {want}"
            );
            // It shows on the first tick that ends at or after it, not before.
            let shown = tick as f64 / FIXED_TICK_HZ;
            assert!(shown >= want - 1e-6 && shown < want + 1.0 / FIXED_TICK_HZ);
            let b = *run
                .f
                .state()
                .blips
                .iter()
                .find(|b| b.surface == EchoSurface::Ceiling)
                .expect("ceiling heard");
            assert_eq!(b.ping_t_s, 0.0);
            assert!((b.depth_m - 3037.5).abs() < 1e-3);
            // The floor return is nearer (57.5 m) and came first.
            let floor = run
                .f
                .state()
                .blips
                .iter()
                .find(|b| b.surface == EchoSurface::Floor)
                .expect("floor heard first");
            assert!((floor.heard_t_s - 2.0 * 57.5 / c as f64).abs() < 1e-3);
        }
    }

    #[test]
    fn a_speed_change_in_flight_changes_the_delay() {
        let v = chamber();
        let d = 62.5_f32;
        // Ping at 90 m/s, switch to 45 m/s half-way through the round trip.
        let mut run = Run::new(&v, 3100.0);
        run.ping();
        let half_ticks = (d / 90.0 * 60.0) as u64; // ~41 ticks: d metres out
        run.ticks(half_ticks - 1);
        assert!(
            run.f
                .state()
                .blips
                .iter()
                .all(|b| b.surface != EchoSurface::Ceiling)
        );
        run.timing.sound_speed_mps = 45.0;
        let mut ticks = half_ticks;
        while !run
            .f
            .state()
            .blips
            .iter()
            .any(|b| b.surface == EchoSurface::Ceiling)
        {
            run.tick(&[]);
            ticks += 1;
            assert!(ticks < 1000);
        }
        // Constant 90 m/s would take 2d/90 = 1.39 s; the slowed return takes ~2.08 s.
        let t = ticks as f64 / FIXED_TICK_HZ;
        assert!((t - (d / 90.0 + d / 45.0) as f64).abs() < 0.05, "{t}");
    }

    #[test]
    fn blips_are_hidden_in_flight_and_expire() {
        let v = chamber();
        let mut run = Run::new(&v, 3100.0);
        run.ping();
        assert!(run.f.state().blips.is_empty(), "nothing heard yet");
        assert_eq!(run.f.pending_echoes(), 2);
        run.ticks(200);
        assert_eq!(run.f.pending_echoes(), 0);
        assert_eq!(run.f.state().blips.len(), 2);
        run.ticks(5 * 60);
        assert!(run.f.state().blips.is_empty(), "expired after the lifetime");

        // No rock in range: no echo at all.
        let v = open();
        let mut run = Run::new(&v, 3100.0);
        run.ping();
        assert_eq!(run.f.pending_echoes(), 0);
    }

    #[test]
    fn crush_line_range_and_thermoclines() {
        let v = chamber();
        let mut run = Run::new(&v, 3083.0);
        run.ticks(1);
        let s = run.f.state();
        assert_eq!(s.crush_depth_m, 3150.0);
        assert_eq!(
            s.range,
            DepthRange {
                top_m: 3030.0,
                bottom_m: 3130.0
            }
        );
        assert_eq!(s.thermoclines_m, [3100.0]);
        // On the strip: no edge marker. Above it: the warm layer, 0.
        assert_eq!(
            (s.water_layer, s.layer_above_m, s.layer_below_m),
            (0, None, None)
        );
        // Far above the thermocline: out of the scale, not reported, but
        // marked on the strip's bottom edge.
        let mut run = Run::new(&v, 3041.0);
        run.ticks(1);
        let s = run.f.state();
        assert!(s.thermoclines_m.is_empty());
        assert_eq!(
            (s.water_layer, s.layer_above_m, s.layer_below_m),
            (0, None, Some(3100.0))
        );
        // ... unless it is farther than the marker's range.
        run.tuning.layer_marker_range_m = 50.0;
        run.ticks(1);
        assert_eq!(run.f.state().layer_below_m, None);
        // Below it: layer 1; far below, marked on the top edge.
        let mut run = Run::new(&v, 3104.0);
        run.ticks(1);
        assert_eq!(run.f.state().water_layer, 1);
        // A continuous scale.
        let mut run = Run::new(&v, 3083.0);
        run.tuning.range_step_m = 0.0;
        run.ticks(1);
        assert_eq!(run.f.state().range.top_m, 3033.0);
    }

    #[test]
    fn warnings_need_closing_speed_and_little_time() {
        let v = chamber();
        // 10 m under the ceiling (3037.5): clearance 8.5 m above the hull.
        let mut run = Run::new(&v, 3047.5);
        run.v_z = -1.0; // 8.5 s away
        run.ticks(1);
        assert!(!run.f.state().ceiling_warning);
        run.v_z = -2.5; // 3.4 s away
        run.ticks(1);
        assert!(run.f.state().ceiling_warning);
        assert!(!run.f.state().floor_warning);
        run.v_z = 2.5; // sinking away from it
        run.ticks(1);
        assert!(!run.f.state().ceiling_warning);
        run.v_z = 0.05; // resting near the floor: below the minimum speed
        run.pos.z = 3155.0;
        run.ticks(6);
        assert!(!run.f.state().floor_warning);
        run.v_z = 0.5;
        run.ticks(1);
        assert!(run.f.state().floor_warning);
    }

    #[test]
    fn state_serialises() {
        let v = chamber();
        let mut run = Run::new(&v, 3100.0);
        run.ping();
        run.ticks(180);
        let s = run.f.state().clone();
        assert!(!s.blips.is_empty() && !s.trace.is_empty());
        let text = ron::to_string(&s).expect("serialise");
        let back: FathometerState = ron::from_str(&text).expect("deserialise");
        assert_eq!(back, s);
        // Open columns are explicit nulls on the wire.
        let v = open();
        let mut run = Run::new(&v, 3100.0);
        run.ticks(1);
        let text = ron::to_string(run.f.state()).expect("serialise");
        assert!(text.contains("ceiling_m:None"), "{text}");
    }

    #[test]
    fn identical_runs_hash_identically() {
        let v = chamber();
        let hash = |z: f32| {
            let mut run = Run::new(&v, 3100.0);
            run.ping();
            run.ticks(30);
            run.pos.z = z;
            run.ticks(30);
            let mut h = StableHasher::new();
            run.f.hash_into(&mut h);
            h.finish()
        };
        assert_eq!(hash(3100.0), hash(3100.0));
        assert_ne!(hash(3100.0), hash(3101.0));
    }

    #[test]
    fn tuning_validates() {
        assert_eq!(FathometerTuning::default().validate(), Ok(()));
        let bad = [
            FathometerTuning {
                sample_hz: 0.0,
                ..Default::default()
            },
            FathometerTuning {
                sample_hz: 120.0,
                ..Default::default()
            },
            FathometerTuning {
                history_s: 200.0,
                ..Default::default()
            },
            FathometerTuning {
                range_step_m: -1.0,
                ..Default::default()
            },
        ];
        for t in bad {
            assert!(t.validate().is_err(), "{t:?}");
        }
    }
}

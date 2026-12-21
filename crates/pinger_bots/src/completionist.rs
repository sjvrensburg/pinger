//! `completionist`: the **oracle** playability bot (P4-11, the phase-4 agent
//! gate). It knows where everything is and asks one question of a sector:
//! can the dive be done at all? Recover every recorder, dock at the buoy,
//! extract.
//!
//! # What it reads
//! The oracle channel ([`OraclePolicy`]): the sub's true pose and resources,
//! the recorders, the buoy, the creatures and the sub's navigation graph
//! (`OracleObservation.sub_nav`: every link of the sector, the tunnels across
//! a thermocline too; the creatures' `nav` leaves those out in a generated
//! sector). From the fair observation only the screen, the cargo panel (in
//! reach, aboard), impacts, the dive's end and the debrief.
//!
//! # How it plans
//! [`RouteGraph`] is the nav graph as an adjacency list with Dijkstra
//! shortest paths. [`plan_order`] tries every order of the waiting recorders
//! (brute force up to [`BRUTE_FORCE_MAX`] of them, nearest-neighbour beyond)
//! and keeps the shortest by path length from the sub through them to the
//! buoy. It plans again after each recovery, from where the sub is.
//!
//! # How it flies
//! Leg by leg along the path's nodes, then to the goal: heading by yaw,
//! speed by throttle (a feed-forward on the hull's drag plus a correction),
//! depth by the trim lever on the predicted depth, interpolated along the
//! leg. The same controller as the P6-02 full-dive harness. Over a recorder
//! ([`CompletionistConfig::hover_m`] above it) it settles, works the arm and
//! checks the oracle; at the buoy it holds still until the game docks it.
//!
//! **Stealth and resources**, kept simple (the gate is completion): it never
//! pings (it does not need to); it cruises at
//! [`CompletionistConfig::cruise_mps`], below cavitation, and slows to
//! [`CompletionistConfig::quiet_mps`] while a creature is investigating or
//! hunting within [`CompletionistConfig::threat_radius_m`] or any Listener is
//! within [`CompletionistConfig::listener_radius_m`]; the heater runs only
//! while the cabin is cold (hysteresis), the scrubber always.
//!
//! When it makes no headway for [`CompletionistConfig::stuck_s`] it backs off
//! and plans the path again, at most [`CompletionistConfig::replans`] times
//! per target, then gives up.
//!
//! # What it reports
//! [`CompletionistStats`]: recorders recovered, the debrief (completed? the
//! cause of a loss), game time, battery and O2 at the end and at their
//! lowest, the closest creature encounter, impacts, the failure (if the bot
//! gave up) and a log. Every decision is also a replay note.

use std::collections::VecDeque;

use pinger_agent_protocol::{
    DebriefReport, DiveEndCause, ObsConfig, ObservationMsg, OracleCreature, OracleNav,
    OracleObservation, OracleVessel, PilotAction, PilotCommand, Request, TrimSetting, UiCommand,
};

use crate::policy::{OraclePolicy, PolicyStatus, enter_dive};
use crate::runner::{RunConfig, RunLimits};

/// A point, metres: east, north, depth (positive down).
pub type P3 = [f32; 3];

/// Fixed ticks per game second.
const HZ: f64 = 60.0;

/// [`plan_order`] tries every order up to this many recorders.
pub const BRUTE_FORCE_MAX: usize = 7;

/// The completionist's knobs. The acoustic numbers mirror the game's
/// `noise.ron` (the sub's sources, dB at 1 m) and `fauna.ron` (the
/// Listener's ears: threshold or ambient plus the 6 dB it needs, per band);
/// the bot cannot read the game's tunables, so they are its own estimates.
#[derive(Debug, Clone, PartialEq)]
pub struct CompletionistConfig {
    /// Ticks per control step.
    pub step_ticks: u64,
    /// Cruising speed, m/s.
    pub cruise_mps: f32,
    /// Throttle limits (astern, ahead).
    pub throttle_range: (f32, f32),
    /// Passing a nav node: within this horizontally, metres ...
    pub pass_h_m: f32,
    /// ... and this vertically.
    pub pass_dz_m: f32,
    /// Arriving at a goal: within this horizontally, metres ...
    pub stop_h_m: f32,
    /// ... and this vertically ...
    pub stop_dz_m: f32,
    /// ... slower than this, m/s.
    pub stop_speed_mps: f32,
    /// Hover this far above a recorder to work the arm, metres.
    pub hover_m: f32,
    /// Hold this far below the buoy to dock, metres.
    pub buoy_below_m: f32,
    /// Weight of depth differences when picking the nav node nearest a
    /// point (levels matter more than plan distance).
    pub depth_weight: f32,
    /// No headway (0.5 m nearer the leg's end) for this long while free to
    /// move: stuck, s.
    pub stuck_s: f64,
    /// Backing off when stuck, seconds.
    pub back_off_s: f64,
    /// Re-plans per target before giving up.
    pub replans: u32,
    /// Arm attempts per recorder before giving up.
    pub recover_attempts: u32,
    /// Most time to settle before working the arm, seconds.
    pub settle_max_s: f64,
    /// Settled: slower than this horizontally, m/s ...
    pub settle_h_mps: f32,
    /// ... and this vertically.
    pub settle_v_mps: f32,
    /// Hold the arm button's work this long, seconds (the arm takes 3 s).
    pub work_s: f64,
    /// Most time to hold at the buoy for the dock, seconds.
    pub dock_max_s: f64,
    /// What the Listener needs to hear a sound in the Low band, dB at its
    /// ears ...
    pub hear_low_db: f32,
    /// ... in the Mid band ...
    pub hear_mid_db: f32,
    /// ... in the High band.
    pub hear_high_db: f32,
    /// Absorption in the Low band, dB per metre ...
    pub absorption_low_db_per_m: f32,
    /// ... in the Mid band ...
    pub absorption_mid_db_per_m: f32,
    /// ... in the High band.
    pub absorption_high_db_per_m: f32,
    /// Extra loss per thermocline between the sub and a Listener, dB.
    pub thermocline_db: f32,
    /// Safety margin on every audibility estimate, dB.
    pub margin_db: f32,
    /// Thrusters switched on at zero throttle, dB (Low) ...
    pub thrusters_db: f32,
    /// ... plus this per unit of throttle.
    pub thrusters_db_per_throttle: f32,
    /// Ballast pumps moving water, dB (Low).
    pub pump_db: f32,
    /// Manipulator arm, dB (Mid).
    pub arm_db: f32,
    /// CO2 scrubber, dB (Low).
    pub scrubber_db: f32,
    /// Heater, dB (High).
    pub heater_db: f32,
    /// The hull's depth rating: below it the hull creaks, metres.
    pub depth_rating_m: f32,
    /// A creak, at its loudest in the band, dB (Low).
    pub creak_db: f32,
    /// Keep this far from the buoy unless docking, while a recorder is
    /// aboard (it docks a sub that lingers within 8 m), metres ...
    pub buoy_clear_m: f32,
    /// ... by never going slower than this there, m/s.
    pub buoy_min_mps: f32,
    /// Retrim (calibrate neutral at the depth) when drifting vertically
    /// faster than this while still, m/s.
    pub retrim_vz_mps: f32,
    /// In the dark, run the scrubber anyway above this cabin CO2, percent.
    pub co2_scrubber_pct: f64,
    /// Hide when a Listener counted a sound this recently, seconds.
    pub heard_window_s: f64,
    /// Hide at least this long, seconds.
    pub hide_min_s: f64,
    /// Come out of hiding once every Listener's interest is below this
    /// (and none investigates, hunts or attacks).
    pub all_clear_interest: f32,
    /// Shaking off a Latcher: give up after this long, seconds.
    pub shake_max_s: f64,
    /// Held up (waiting dark, or holding for the pumps, the creaks or the
    /// arm) this long: take [`Self::bold_step_db`] off the margin (the
    /// open-water estimate knows no rock between, so it is pessimistic) ...
    pub bold_after_s: f64,
    /// ... this much per such wait, dB ...
    pub bold_step_db: f32,
    /// ... at most this much in all, until a Listener hears something or a
    /// leg is done.
    pub bold_max_db: f32,
    /// Hiding: a Listener investigating or hunting a point this near the
    /// sub is coming to it; slip away (as quietly as allowed) ...
    pub evade_m: f32,
    /// ... to the nav node within this travel distance farthest from it,
    /// metres.
    pub evade_reach_m: f32,
    /// Log every creature this often (`None`: never), game seconds.
    pub trace_every_s: Option<f64>,
}

impl Default for CompletionistConfig {
    fn default() -> Self {
        Self {
            step_ticks: 6,
            cruise_mps: 2.0,
            throttle_range: (-0.6, 0.75),
            pass_h_m: 4.0,
            pass_dz_m: 3.0,
            stop_h_m: 2.0,
            stop_dz_m: 1.2,
            stop_speed_mps: 0.15,
            hover_m: 3.0,
            buoy_below_m: 2.0,
            depth_weight: 2.0,
            stuck_s: 40.0,
            back_off_s: 4.0,
            replans: 4,
            recover_attempts: 3,
            settle_max_s: 20.0,
            settle_h_mps: 0.05,
            settle_v_mps: 0.1,
            work_s: 3.1,
            dock_max_s: 30.0,
            hear_low_db: 66.0,
            hear_mid_db: 62.0,
            hear_high_db: 68.0,
            absorption_low_db_per_m: 0.025,
            absorption_mid_db_per_m: 0.04,
            absorption_high_db_per_m: 0.08,
            thermocline_db: 13.0,
            margin_db: 3.0,
            thrusters_db: 100.0,
            thrusters_db_per_throttle: 25.0,
            pump_db: 120.0,
            arm_db: 105.0,
            scrubber_db: 95.0,
            heater_db: 90.0,
            depth_rating_m: 3150.0,
            creak_db: 112.0,
            buoy_clear_m: 12.0,
            buoy_min_mps: 0.6,
            retrim_vz_mps: 0.15,
            co2_scrubber_pct: 3.0,
            heard_window_s: 1.0,
            hide_min_s: 8.0,
            all_clear_interest: 0.1,
            shake_max_s: 60.0,
            bold_after_s: 60.0,
            bold_step_db: 6.0,
            bold_max_db: 24.0,
            evade_m: 30.0,
            evade_reach_m: 80.0,
            trace_every_s: None,
        }
    }
}

// --- route planning ------------------------------------------------------------

/// The nav graph for routing: node positions and an adjacency list.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteGraph {
    nodes: Vec<P3>,
    /// Per node: (neighbour, length m), in edge order.
    adj: Vec<Vec<(usize, f32)>>,
}

impl RouteGraph {
    /// From the oracle's graph. Edges naming a node that does not exist are
    /// skipped; an edge's length is at least 0.1 m.
    pub fn from_oracle(nav: &OracleNav) -> Self {
        let nodes: Vec<P3> = nav.nodes.iter().map(|n| [n.x_m, n.y_m, n.z_m]).collect();
        let mut adj = vec![Vec::new(); nodes.len()];
        for e in &nav.edges {
            let (a, b) = (e.a as usize, e.b as usize);
            if a >= nodes.len() || b >= nodes.len() || a == b {
                continue;
            }
            let len = e.length_m.max(0.1);
            adj[a].push((b, len));
            adj[b].push((a, len));
        }
        Self { nodes, adj }
    }

    /// Nodes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// No nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Node `i`'s position.
    pub fn node(&self, i: usize) -> P3 {
        self.nodes[i]
    }

    /// The node nearest `p`, depth differences weighted by `depth_weight`
    /// (lowest index on a tie). `None` for an empty graph.
    pub fn nearest(&self, p: P3, depth_weight: f32) -> Option<usize> {
        let d = |n: &P3| {
            let dz = (n[2] - p[2]) * depth_weight;
            (n[0] - p[0]).powi(2) + (n[1] - p[1]).powi(2) + dz * dz
        };
        let mut best: Option<(f32, usize)> = None;
        for (i, n) in self.nodes.iter().enumerate() {
            let di = d(n);
            if best.is_none_or(|(bd, _)| di < bd) {
                best = Some((di, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// The shortest path `a` → `b` (node ids, both ends included) and its
    /// length (Dijkstra; ties go to the lower node id). `None` when `b`
    /// cannot be reached.
    pub fn path(&self, a: usize, b: usize) -> Option<(Vec<usize>, f32)> {
        let n = self.nodes.len();
        if a >= n || b >= n {
            return None;
        }
        let mut dist = vec![f32::INFINITY; n];
        let mut prev = vec![usize::MAX; n];
        let mut done = vec![false; n];
        dist[a] = 0.0;
        loop {
            let mut u = None;
            for i in 0..n {
                if !done[i] && dist[i].is_finite() && u.is_none_or(|j: usize| dist[i] < dist[j]) {
                    u = Some(i);
                }
            }
            let Some(u) = u else { break };
            done[u] = true;
            if u == b {
                break;
            }
            for &(v, len) in &self.adj[u] {
                let alt = dist[u] + len;
                if alt < dist[v] {
                    dist[v] = alt;
                    prev[v] = u;
                }
            }
        }
        if !dist[b].is_finite() {
            return None;
        }
        let mut out = vec![b];
        while let Some(&last) = out.last()
            && last != a
        {
            out.push(prev[last]);
        }
        out.reverse();
        Some((out, dist[b]))
    }

    /// Travel from point `from` to point `to`: straight to the node nearest
    /// `from`, along the graph, straight from the node nearest `to`, metres.
    pub fn travel_m(&self, from: P3, to: P3, depth_weight: f32) -> Option<f32> {
        let a = self.nearest(from, depth_weight)?;
        let b = self.nearest(to, depth_weight)?;
        let (_, len) = self.path(a, b)?;
        Some(dist(from, self.nodes[a]) + len + dist(self.nodes[b], to))
    }
}

/// The order to visit `targets` (by their index in the slice) from `start`,
/// ending at `end` (if any), shortest by [`RouteGraph::travel_m`]: every
/// order up to [`BRUTE_FORCE_MAX`] targets (the first of equally short
/// orders, in lexicographic order), nearest-neighbour beyond. `None` when a
/// target or the end cannot be reached.
pub fn plan_order(
    graph: &RouteGraph,
    start: P3,
    targets: &[P3],
    end: Option<P3>,
    depth_weight: f32,
) -> Option<Vec<usize>> {
    let n = targets.len();
    // Leg lengths: from the start (row n) and between targets.
    let mut legs = vec![vec![0.0f32; n]; n + 1];
    for (i, row) in legs.iter_mut().enumerate() {
        let from = if i == n { start } else { targets[i] };
        for (j, cell) in row.iter_mut().enumerate() {
            if i != j {
                *cell = graph.travel_m(from, targets[j], depth_weight)?;
            }
        }
    }
    let to_end: Vec<f32> = match end {
        Some(e) => targets
            .iter()
            .map(|&t| graph.travel_m(t, e, depth_weight))
            .collect::<Option<_>>()?,
        None => vec![0.0; n],
    };
    let cost = |order: &[usize]| {
        let mut at = n;
        let mut total = 0.0;
        for &i in order {
            total += legs[at][i];
            at = i;
        }
        total + order.last().map_or(0.0, |&l| to_end[l])
    };
    if n <= BRUTE_FORCE_MAX {
        let mut order: Vec<usize> = (0..n).collect();
        let mut best = (cost(&order), order.clone());
        while next_permutation(&mut order) {
            let c = cost(&order);
            if c < best.0 {
                best = (c, order.clone());
            }
        }
        Some(best.1)
    } else {
        let mut left: Vec<usize> = (0..n).collect();
        let mut at = n;
        let mut order = Vec::with_capacity(n);
        while !left.is_empty() {
            let (k, _) = left
                .iter()
                .enumerate()
                .min_by(|x, y| legs[at][*x.1].total_cmp(&legs[at][*y.1]))?;
            at = left.remove(k);
            order.push(at);
        }
        Some(order)
    }
}

/// The next permutation in lexicographic order; `false` after the last.
fn next_permutation(v: &mut [usize]) -> bool {
    let Some(i) = (1..v.len()).rev().find(|&i| v[i - 1] < v[i]) else {
        return false;
    };
    let pivot = i - 1;
    let Some(j) = (i..v.len()).rev().find(|&j| v[j] > v[pivot]) else {
        return false;
    };
    v.swap(pivot, j);
    v[i..].reverse();
    true
}

fn dist(a: P3, b: P3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn hdist(a: P3, b: P3) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn wrap_deg(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

// --- flying ------------------------------------------------------------------------

/// How a leg ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrive {
    /// Passing a nav node: loose.
    Pass,
    /// The goal: close and slowed down.
    Stop,
}

/// One straight leg.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leg {
    /// Where it starts.
    pub from: P3,
    /// Where it ends.
    pub to: P3,
    /// How it ends.
    pub arrive: Arrive,
}

/// A creature not busy with prey (P6-12): not after a `prey` quarry and
/// not feeding.
fn on_sub(c: &OracleCreature) -> bool {
    c.quarry != "prey" && c.state != "feed"
}

/// The sub's pose, from the oracle.
fn pos(v: &OracleVessel) -> P3 {
    [v.x_m, v.y_m, v.z_m]
}

/// One control step toward `leg.to` at most `cruise` m/s (and, while
/// heading for it, at least `min_mps`) and at most `throttle_cap` ahead: the command (with the trim lever) and whether the
/// leg is done. The P6-02 full-dive
/// harness's controller.
pub fn steer(
    v: &OracleVessel,
    leg: &Leg,
    cruise: f32,
    min_mps: f32,
    throttle_cap: f32,
    cfg: &CompletionistConfig,
) -> (PilotCommand, bool) {
    let here = pos(v);
    let (from, to) = (leg.from, leg.to);
    let h = hdist(here, to);
    let leg_h = hdist(from, to).max(0.1);
    let (arrive_h, arrive_z) = match leg.arrive {
        Arrive::Pass => (cfg.pass_h_m, cfg.pass_dz_m),
        Arrive::Stop => (cfg.stop_h_m, cfg.stop_dz_m),
    };
    let speed = v.vx_mps.hypot(v.vy_mps);
    let dz_now = to[2] - v.z_m;
    let arrived = h < arrive_h
        && dz_now.abs() < arrive_z
        && (leg.arrive == Arrive::Pass || speed < cfg.stop_speed_mps);
    // Depth target: along the leg by horizontal progress.
    let t = (1.0 - h / leg_h).clamp(0.0, 1.0);
    let z_goal = if h < 6.0 {
        to[2]
    } else {
        from[2] + (to[2] - from[2]) * t
    };
    // Trim on the predicted depth.
    let err = z_goal - (v.z_m + v.vz_mps * 1.5);
    let trim = if err > 0.8 {
        TrimSetting::Negative
    } else if err < -0.8 {
        TrimSetting::Positive
    } else {
        TrimSetting::Neutral
    };
    // Heading and speed.
    let bearing = (to[0] - v.x_m).atan2(to[1] - v.y_m).to_degrees();
    let off = wrap_deg(bearing - v.heading_rad.to_degrees());
    let (fx, fy) = v.heading_rad.sin_cos();
    let fwd = v.vx_mps * fx + v.vy_mps * fy;
    let close = h < 1.0;
    let yaw = if close {
        0.0
    } else {
        (off / 25.0).clamp(-1.0, 1.0)
    };
    let depth_off = (z_goal - v.z_m).abs();
    let mut v_want = (0.3 * h).min(cruise);
    if depth_off > 2.0 {
        v_want *= (1.0 - (depth_off - 2.0) / 4.0).clamp(0.1, 1.0);
    }
    if off.abs() > 50.0 || close {
        v_want = 0.0;
    } else {
        v_want = (v_want * off.to_radians().cos()).max(min_mps);
    }
    // Feed-forward on the hull's drag, plus a correction.
    let ff = (500.0 * v_want * v_want + 150.0 * v_want) / 4950.0;
    let (lo, hi) = cfg.throttle_range;
    let throttle = (ff + 0.6 * (v_want - fwd)).clamp(lo, hi.min(throttle_cap.max(0.0)));
    (
        PilotCommand {
            throttle,
            yaw,
            trim,
            ..PilotCommand::default()
        },
        arrived,
    )
}

// --- the policy ----------------------------------------------------------------------

/// The cockpit shows RECORDER IN REACH.
fn in_reach(msg: &ObservationMsg) -> bool {
    msg.hud
        .as_ref()
        .and_then(|h| h.cargo.as_ref())
        .is_some_and(|c| c.in_reach)
}

/// What the bot is heading for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Recorder by its oracle index.
    Recorder(u32),
    /// The extraction buoy.
    Buoy,
}

/// What the bot is doing.
#[derive(Debug, Clone, PartialEq)]
enum Phase {
    /// Getting from the title into the dive.
    Menu,
    /// Choosing the next target.
    Plan,
    /// Flying the legs to the target.
    Fly,
    /// Backing off after getting stuck, until this game time.
    BackOff { until_s: f64 },
    /// Dark while a Listener listens, since this game time.
    Hide { since_s: f64 },
    /// Stopping, then dark and still until a Latcher lets go, since this
    /// game time.
    Shake { since_s: f64 },
    /// Holding still over a recorder, since this game time.
    Settle { since_s: f64 },
    /// The arm has been worked; check the recorder.
    Worked,
    /// Holding at the buoy, since this game time.
    Dock { since_s: f64 },
    /// The dive is over (extraction, death sequence, debrief).
    After,
    /// Finished: the debrief is in, or the bot gave up.
    Finished,
}

/// What a completionist run found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompletionistStats {
    /// Recorders the dive asks for (the oracle's count).
    pub recorders_total: u32,
    /// Recorders recovered.
    pub recovered: u32,
    /// The debrief, once shown.
    pub debrief: Option<DebriefReport>,
    /// Why the dive ended early (death), if it did.
    pub dive_end: Option<DiveEndCause>,
    /// Why the bot gave up, if it did.
    pub failure: Option<String>,
    /// Game seconds from the first dive observation to the last one.
    pub dive_s: f64,
    /// Battery at the last dive observation, percent.
    pub battery_end_pct: f64,
    /// Lowest battery seen, percent.
    pub battery_min_pct: f64,
    /// O2 at the last dive observation, percent.
    pub o2_end_pct: f64,
    /// Lowest O2 seen, percent.
    pub o2_min_pct: f64,
    /// Hull at the last dive observation, percent.
    pub hull_end_pct: f64,
    /// Closest any creature's body came to the sub, metres, and its kind.
    pub closest_creature: Option<(f32, String)>,
    /// Hull impacts felt.
    pub impacts: u32,
    /// Times it got stuck and planned again.
    pub replans: u32,
    /// Times it hid from a Listener that had heard something.
    pub hides: u32,
    /// Game seconds spent dark: hiding, or waiting for a Listener to move
    /// off so the thrusters would not be heard.
    pub dark_s: f64,
    /// Times a Latcher took hold.
    pub latched: u32,
    /// The recorders as the oracle placed them, in placement order.
    pub recorder_sites: Vec<P3>,
    /// The buoy as the oracle placed it.
    pub buoy_site: Option<P3>,
    /// What happened, in order.
    pub log: Vec<String>,
}

impl CompletionistStats {
    /// Every recorder recovered and extracted (the debrief's `success`).
    pub fn completed(&self) -> bool {
        self.debrief.as_ref().is_some_and(|d| d.success)
    }

    /// Why it did not complete, in a few words; `None` if it did.
    pub fn failure_cause(&self) -> Option<String> {
        if self.completed() {
            return None;
        }
        if let Some(c) = self.dive_end {
            return Some(format!("{c:?}"));
        }
        if let Some(f) = &self.failure {
            return Some(f.clone());
        }
        Some(match &self.debrief {
            Some(d) => format!(
                "{:?} with {}/{}",
                d.outcome, d.recorders_recovered, d.recorders_total
            ),
            None => "did not finish".into(),
        })
    }
}

/// What the sub may do now without a Listener hearing it (estimates with
/// [`CompletionistConfig::margin_db`]; see [`Completionist::quiet`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quiet {
    /// Most throttle with the thrusters on; `None`: even idle thrusters
    /// would be heard.
    pub throttle_cap: Option<f32>,
    /// The pumps may run (start a depth change).
    pub pumps: bool,
    /// The arm may work.
    pub arm: bool,
    /// The scrubber may run.
    pub scrubber: bool,
    /// The heater may run.
    pub heater: bool,
    /// The hull may go below its rating (creaks would not be heard).
    pub deep: bool,
}

/// Thermoclines above depth `z`.
fn layer(thermoclines_m: &[f32], z: f32) -> usize {
    thermoclines_m.iter().filter(|&&t| t < z).count()
}

/// The completionist bot. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Completionist {
    cfg: CompletionistConfig,
    phase: Phase,
    graph: Option<RouteGraph>,
    target: Option<Target>,
    legs: VecDeque<Leg>,
    /// The trim lever as last set.
    trim: TrimSetting,
    /// Best distance to the current leg's end and when it was reached.
    best: (f32, f64),
    /// Re-plans for the current target.
    target_replans: u32,
    /// Arm attempts on the current recorder, or dock attempts.
    attempts: u32,
    dive_start_s: Option<f64>,
    /// Waiting dark (for a Listener to move off) since this game time.
    waiting_since: Option<f64>,
    /// Held up since this game time (see
    /// [`CompletionistConfig::bold_after_s`]).
    held_since: Option<f64>,
    /// Taken off the margin now, dB.
    bold_db: f32,
    /// Hiding: the point being slipped away from.
    evading: Option<P3>,
    progress: f64,
    last_trace_s: f64,
    stats: CompletionistStats,
}

impl Completionist {
    /// A completionist with `cfg`.
    pub fn new(cfg: CompletionistConfig) -> Self {
        Self {
            cfg,
            phase: Phase::Menu,
            graph: None,
            target: None,
            legs: VecDeque::new(),
            trim: TrimSetting::Neutral,
            best: (f32::INFINITY, 0.0),
            target_replans: 0,
            attempts: 0,
            dive_start_s: None,
            waiting_since: None,
            held_since: None,
            bold_db: 0.0,
            evading: None,
            progress: 0.0,
            last_trace_s: f64::NEG_INFINITY,
            stats: CompletionistStats::default(),
        }
    }

    /// What it found so far.
    pub fn stats(&self) -> &CompletionistStats {
        &self.stats
    }

    /// The run settings it is made for: oracle data with the nav graphs, no
    /// scope, sweep dots or fathometer trace (it does not look), seed
    /// `seed`, and limits that leave the verdict to the game (no hull-loss
    /// limit: the dive's end is the verdict; long stalls, since it waits
    /// for Listeners to move off).
    pub fn run_config(seed: u64) -> RunConfig {
        RunConfig {
            seed: Some(seed),
            obs: ObsConfig {
                scope: false,
                scope_png: false,
                screenshot: false,
                fathometer_trace: false,
                recent_events_s: 2.0,
                max_events: 16,
                passive_dots: false,
                oracle_nav: true,
            },
            salient: Vec::new(),
            limits: RunLimits {
                max_game_s: 3600.0,
                stall_s: 900.0,
                max_hull_loss_pct: 101.0,
                max_idle_batches: 50,
            },
            ..RunConfig::default()
        }
    }

    fn note(&mut self, t: f64, text: String) -> Request {
        self.stats.log.push(format!("t{t:.0} {text}"));
        Request::Note { text }
    }

    fn fail(&mut self, why: String) -> Vec<Request> {
        self.stats.failure = Some(why.clone());
        self.phase = Phase::Finished;
        vec![
            Request::Note {
                text: format!("gave up: {why}"),
            },
            Request::Observe,
        ]
    }

    fn step(&mut self, cmd: PilotCommand, ticks: u64) -> Vec<Request> {
        self.trim = cmd.trim;
        vec![
            Request::Act {
                pilot: Some(cmd),
                ui: Vec::new(),
            },
            Request::Step { ticks },
        ]
    }

    /// What the sub may do without being heard by any Listener: for each
    /// source, its level less the spreading loss (20 log10 r) and the
    /// thermocline's, against the Listener's ears in its band, less the
    /// margin.
    pub fn quiet(&self, o: &OracleObservation, here: P3) -> Quiet {
        let c = &self.cfg;
        let thermoclines = o
            .sector
            .as_ref()
            .map_or(&[][..], |s| s.thermoclines_m.as_slice());
        // The least loss to any Listener per band (Low, Mid, High), dB.
        let mut loss = [f32::INFINITY; 3];
        for k in o.creatures.iter().filter(|k| k.kind == "listener") {
            let d = dist(here, [k.x_m, k.y_m, k.z_m]).max(1.0);
            let crossings = layer(thermoclines, here[2]).abs_diff(layer(thermoclines, k.z_m));
            let base = 20.0 * d.log10() + crossings as f32 * c.thermocline_db;
            let bands = [
                c.absorption_low_db_per_m,
                c.absorption_mid_db_per_m,
                c.absorption_high_db_per_m,
            ];
            for (l, a) in loss.iter_mut().zip(bands) {
                *l = l.min(base + a * d);
            }
        }
        let margin = c.margin_db - self.bold_db;
        let unheard = |level: f32, band: usize| {
            let ears = [c.hear_low_db, c.hear_mid_db, c.hear_high_db][band];
            level - loss[band] < ears - margin
        };
        let max_low = c.hear_low_db - margin + loss[0];
        let throttle_cap = (max_low > c.thrusters_db).then(|| {
            ((max_low - c.thrusters_db) / c.thrusters_db_per_throttle).min(c.throttle_range.1)
        });
        Quiet {
            throttle_cap,
            pumps: unheard(c.pump_db, 0),
            arm: unheard(c.arm_db, 1),
            scrubber: unheard(c.scrubber_db, 0),
            heater: unheard(c.heater_db, 2),
            deep: unheard(c.creak_db, 0),
        }
    }

    /// Thrusters off, the trim lever to neutral (stopping a depth change is
    /// always allowed), scrubber and heater as quiet allows (the scrubber
    /// anyway when the air gets bad).
    fn dark(&self, q: &Quiet, v: &OracleVessel) -> PilotCommand {
        // Sinking or rising on a stale neutral (it drifts with depth):
        // calibrate it here, when the pumps would not be heard.
        let drifting = self.trim == TrimSetting::Neutral
            && v.vz_mps.abs() > self.cfg.retrim_vz_mps
            && v.pump_flow.abs() < 1e-6;
        PilotCommand {
            throttle: 0.0,
            yaw: 0.0,
            trim: TrimSetting::Neutral,
            scrubber: q.scrubber || v.resources.co2_pct > self.cfg.co2_scrubber_pct,
            heater: q.heater,
            thrusters: false,
            silent_running: false,
            actions: if drifting && q.pumps {
                vec![PilotAction::Retrim]
            } else {
                Vec::new()
            },
        }
    }

    /// Thrusters on, levers centred: holding still (or braking).
    fn hold(&self, q: &Quiet, v: &OracleVessel) -> PilotCommand {
        PilotCommand {
            thrusters: true,
            ..self.dark(q, v)
        }
    }

    /// Book-keeping on a dive observation.
    fn record(&mut self, msg: &ObservationMsg, o: &OracleObservation) {
        let Some(v) = &o.vessel else { return };
        let t = msg.time_s;
        let first = self.dive_start_s.is_none();
        let start = *self.dive_start_s.get_or_insert(t);
        self.stats.dive_s = t - start;
        let r = &v.resources;
        if first {
            self.stats.battery_min_pct = r.battery_pct;
            self.stats.o2_min_pct = r.o2_pct;
            self.stats.recorders_total = o.recorders.len() as u32;
            self.stats.recorder_sites = o.recorders.iter().map(|r| [r.x_m, r.y_m, r.z_m]).collect();
            self.stats.buoy_site = o.buoy.map(|b| [b.x_m, b.y_m, b.z_m]);
        }
        self.stats.battery_end_pct = r.battery_pct;
        self.stats.o2_end_pct = r.o2_pct;
        self.stats.hull_end_pct = r.hull_pct;
        self.stats.battery_min_pct = self.stats.battery_min_pct.min(r.battery_pct);
        self.stats.o2_min_pct = self.stats.o2_min_pct.min(r.o2_pct);
        self.stats.recovered = o.recorders.iter().filter(|r| r.recovered).count() as u32;
        let here = pos(v);
        for c in &o.creatures {
            let d = dist(here, [c.x_m, c.y_m, c.z_m]);
            if self
                .stats
                .closest_creature
                .as_ref()
                .is_none_or(|(b, _)| d < *b)
            {
                self.stats.closest_creature = Some((d, c.kind.clone()));
            }
        }
        if let Some(i) = &msg.impact {
            self.stats.impacts = self.stats.impacts.max(i.count);
        }
    }

    /// A Listener that has just counted a sound (whatever it was: the sub
    /// may have been heard), unless it is after prey or feeding (P6-12: its
    /// `last_heard` is then the prey's).
    fn alarm(&self, o: &OracleObservation, here: P3, t: f64) -> Option<String> {
        o.creatures.iter().find_map(|c| {
            let heard = c
                .last_heard
                .is_some_and(|e| t - e.t_s < self.cfg.heard_window_s);
            (c.kind == "listener" && heard && on_sub(c)).then(|| {
                let d = dist(here, [c.x_m, c.y_m, c.z_m]);
                format!(
                    "listener {} heard something ({}, interest {:.2}, {d:.0} m)",
                    c.id, c.state, c.interest
                )
            })
        })
    }

    /// No Listener is after the sub: none investigating, hunting or
    /// attacking it, every interest below
    /// [`CompletionistConfig::all_clear_interest`] (one after prey or
    /// feeding does not count, P6-12).
    fn all_clear(&self, o: &OracleObservation) -> bool {
        o.creatures
            .iter()
            .filter(|c| c.kind == "listener" && on_sub(c))
            .all(|c| {
                !matches!(c.state.as_str(), "investigate" | "hunt" | "attack")
                    && c.interest < self.cfg.all_clear_interest
            })
    }

    /// A line on every creature, for the log.
    fn trace(&mut self, t: f64, o: &OracleObservation, here: P3) {
        let Some(every) = self.cfg.trace_every_s else {
            return;
        };
        if t - self.last_trace_s < every {
            return;
        }
        self.last_trace_s = t;
        let q = self.quiet(o, here);
        let mut line = format!(
            "trace sub {:.0},{:.0},{:.0} {:?} cap {:?}:",
            here[0], here[1], here[2], self.phase, q.throttle_cap
        );
        for c in &o.creatures {
            let d = dist(here, [c.x_m, c.y_m, c.z_m]);
            let heard = c.last_heard.map_or(f64::INFINITY, |e| t - e.t_s);
            line.push_str(&format!(
                " [{} {} {} {d:.0} m int {:.2} heard {heard:.1} s ago]",
                c.kind, c.id, c.state, c.interest
            ));
        }
        self.stats.log.push(format!("t{t:.0} {line}"));
    }

    /// The goal point of a target.
    fn goal(&self, o: &OracleObservation, t: Target) -> Option<P3> {
        match t {
            Target::Recorder(i) => o
                .recorders
                .iter()
                .find(|r| r.index == i)
                .map(|r| [r.x_m, r.y_m, r.z_m - self.cfg.hover_m]),
            Target::Buoy => o
                .buoy
                .map(|b| [b.x_m, b.y_m, b.z_m + self.cfg.buoy_below_m]),
        }
    }

    /// The legs from `here` to `goal` over the graph.
    fn route(&self, here: P3, goal: P3) -> Option<VecDeque<Leg>> {
        let g = self.graph.as_ref()?;
        let w = self.cfg.depth_weight;
        // The goal by plain distance: weighted, a buoy low in its room can
        // snap to a shaft behind the room's floor (Q315), and the last leg
        // runs into rock.
        let (ids, _) = g.path(g.nearest(here, w)?, g.nearest(goal, 1.0)?)?;
        let mut points: Vec<(P3, Arrive)> =
            ids.iter().map(|&i| (g.node(i), Arrive::Pass)).collect();
        // Skip a first node behind the sub when the second is nearer.
        if points.len() >= 2 && dist(here, points[1].0) < dist(points[0].0, points[1].0) {
            points.remove(0);
        }
        points.push((goal, Arrive::Stop));
        let mut legs = VecDeque::new();
        let mut from = here;
        for (to, arrive) in points {
            legs.push_back(Leg { from, to, arrive });
            from = to;
        }
        Some(legs)
    }

    /// Plan the next target and its route.
    fn plan(&mut self, msg: &ObservationMsg, o: &OracleObservation, here: P3) -> Vec<Request> {
        let t = msg.time_s;
        if self.graph.is_none() {
            let Some(nav) = o.sub_nav.as_ref().or(o.nav.as_ref()) else {
                return self.fail("no nav graph in the oracle (ObsConfig.oracle_nav off?)".into());
            };
            let g = RouteGraph::from_oracle(nav);
            if g.is_empty() {
                return self.fail("an empty nav graph".into());
            }
            self.graph = Some(g);
        }
        let waiting: Vec<(u32, P3)> = o
            .recorders
            .iter()
            .filter(|r| !r.recovered)
            .map(|r| (r.index, [r.x_m, r.y_m, r.z_m - self.cfg.hover_m]))
            .collect();
        let buoy = self.goal(o, Target::Buoy);
        let target = if waiting.is_empty() {
            if buoy.is_none() {
                return self.fail("no buoy to extract at".into());
            }
            Target::Buoy
        } else {
            // A recorder by the buoy first: working the arm there with one
            // aboard would dock the sub.
            let by_buoy = waiting
                .iter()
                .find(|w| buoy.is_some_and(|b| dist(w.1, b) < self.cfg.buoy_clear_m));
            let points: Vec<P3> = waiting.iter().map(|w| w.1).collect();
            let Some(order) = plan_order(
                self.graph.as_ref().expect("graph set above"),
                here,
                &points,
                buoy,
                self.cfg.depth_weight,
            ) else {
                return self.fail("a recorder or the buoy is not on the nav graph".into());
            };
            Target::Recorder(by_buoy.map_or(waiting[order[0]].0, |w| w.0))
        };
        if self.target != Some(target) {
            self.target_replans = 0;
            self.attempts = 0;
        }
        self.target = Some(target);
        let goal = self.goal(o, target).expect("a planned target has a goal");
        let Some(legs) = self.route(here, goal) else {
            return self.fail(format!("no route to {target:?}"));
        };
        self.legs = legs;
        self.best = (f32::INFINITY, t);
        self.phase = Phase::Fly;
        let n = self.legs.len();
        let note = self.note(t, format!("heading for {target:?} at {goal:?}, {n} legs"));
        let mut out = vec![note];
        out.extend(self.fly(msg, o));
        out
    }

    /// Wait dark (a Listener would hear the thrusters), with the stuck
    /// clock stopped.
    fn wait_dark(&mut self, t: f64, q: &Quiet, v: &OracleVessel) -> Vec<Request> {
        self.held_since.get_or_insert(t);
        if self.waiting_since.is_none() {
            self.waiting_since = Some(t);
            let note = self.note(t, "a Listener is near: waiting dark".into());
            let mut out = vec![note];
            out.extend(self.step(self.dark(q, v), self.cfg.step_ticks));
            return out;
        }
        self.stats.dark_s += self.cfg.step_ticks as f64 / HZ;
        self.best.1 = t;
        self.step(self.dark(q, v), self.cfg.step_ticks)
    }

    /// One control step along the legs.
    fn fly(&mut self, msg: &ObservationMsg, o: &OracleObservation) -> Vec<Request> {
        let Some(v) = o.vessel else {
            return vec![Request::Step { ticks: 1 }];
        };
        let here = pos(&v);
        let t = msg.time_s;
        let q = self.quiet(o, here);
        // Never dawdle by the buoy with a recorder aboard, unless docking
        // (it would dock the sub): not even to wait for a Listener.
        let aboard = o.recorders.iter().any(|r| r.recovered);
        let by_buoy = self.target != Some(Target::Buoy)
            && aboard
            && o.buoy
                .is_some_and(|b| dist(here, [b.x_m, b.y_m, b.z_m]) < self.cfg.buoy_clear_m);
        let cap = match q.throttle_cap {
            Some(cap) => cap,
            None if by_buoy => self.cfg.throttle_range.1,
            None => return self.wait_dark(t, &q, &v),
        };
        if let Some(since) = self.waiting_since.take() {
            self.best.1 = t;
            let note = self.note(t, format!("moving on after {:.0} s dark", t - since));
            let mut out = vec![note];
            out.extend(self.fly(msg, o));
            return out;
        }
        loop {
            let Some(leg) = self.legs.front().copied() else {
                // Arrived at the goal.
                return self.arrived(msg, &q, &v);
            };
            let min_mps = if by_buoy {
                self.cfg.buoy_min_mps.min(self.cfg.cruise_mps)
            } else {
                0.0
            };
            let (mut cmd, done) = steer(&v, &leg, self.cfg.cruise_mps, min_mps, cap, &self.cfg);
            if done {
                self.legs.pop_front();
                self.progress += 1.0;
                self.best = (f32::INFINITY, t);
                self.held_since = None;
                continue;
            }
            let d = dist(here, leg.to);
            if d + 0.5 < self.best.0 {
                self.best = (d, t);
            } else if t - self.best.1 > self.cfg.stuck_s {
                // Short of the hover point (a low roof, a pillar) but in the
                // arm's reach: work it from here (Q315).
                if matches!(self.target, Some(Target::Recorder(_))) && in_reach(msg) {
                    self.legs.clear();
                    let note =
                        self.note(t, "held short, but in reach: working it from here".into());
                    let mut out = vec![note];
                    out.extend(self.arrived(msg, &q, &v));
                    return out;
                }
                return self.stuck(t, here, &q, &v);
            }
            // Start a depth change only when the pumps would not be heard
            // (stopping one, back to neutral, always), and go below the
            // hull's rating only when its creaks would not be: until then,
            // hold here.
            let blocked = cmd.trim != TrimSetting::Neutral && cmd.trim != self.trim && !q.pumps;
            let too_deep = leg.to[2] > self.cfg.depth_rating_m
                && here[2] <= self.cfg.depth_rating_m
                && !q.deep;
            if blocked || too_deep {
                self.held_since.get_or_insert(t);
                if !by_buoy {
                    self.best.1 = t;
                    self.stats.dark_s += self.cfg.step_ticks as f64 / HZ;
                    let hold = self.hold(&q, &v);
                    return self.step(hold, self.cfg.step_ticks);
                }
                cmd.trim = TrimSetting::Neutral;
            }
            let cmd = PilotCommand {
                thrusters: true,
                scrubber: q.scrubber || v.resources.co2_pct > self.cfg.co2_scrubber_pct,
                heater: q.heater,
                ..cmd
            };
            return self.step(cmd, self.cfg.step_ticks);
        }
    }

    fn stuck(&mut self, t: f64, here: P3, q: &Quiet, v: &OracleVessel) -> Vec<Request> {
        self.target_replans += 1;
        self.stats.replans += 1;
        if self.target_replans > self.cfg.replans {
            return self.fail(format!("stuck on the way to {:?} at {here:?}", self.target));
        }
        let note = self.note(t, format!("stuck at {here:?}: backing off, planning again"));
        self.phase = Phase::BackOff {
            until_s: t + self.cfg.back_off_s,
        };
        let mut out = vec![note];
        let cmd = self.back_off(q, v);
        out.extend(self.step(cmd, self.cfg.step_ticks));
        out
    }

    /// Astern, as hard as quiet allows (dark if not at all).
    fn back_off(&self, q: &Quiet, v: &OracleVessel) -> PilotCommand {
        match q.throttle_cap {
            Some(cap) => PilotCommand {
                throttle: -(0.4f32.min(cap)),
                ..self.hold(q, v)
            },
            None => self.dark(q, v),
        }
    }

    /// At the end of the last leg.
    fn arrived(&mut self, msg: &ObservationMsg, q: &Quiet, v: &OracleVessel) -> Vec<Request> {
        let t = msg.time_s;
        self.phase = match self.target {
            Some(Target::Recorder(_)) => Phase::Settle { since_s: t },
            Some(Target::Buoy) => Phase::Dock { since_s: t },
            None => Phase::Plan,
        };
        self.step(self.hold(q, v), self.cfg.step_ticks)
    }

    fn settle(
        &mut self,
        msg: &ObservationMsg,
        o: &OracleObservation,
        since_s: f64,
    ) -> Vec<Request> {
        let Some(v) = o.vessel else {
            return vec![Request::Step { ticks: 1 }];
        };
        let t = msg.time_s;
        let q = self.quiet(o, pos(&v));
        let still = v.vx_mps.hypot(v.vy_mps) < self.cfg.settle_h_mps
            && v.vz_mps.abs() < self.cfg.settle_v_mps;
        if !still && t - since_s < self.cfg.settle_max_s {
            return if q.throttle_cap.is_some() {
                self.step(self.hold(&q, &v), self.cfg.step_ticks)
            } else {
                self.step(self.dark(&q, &v), self.cfg.step_ticks)
            };
        }
        // The arm's whine carries: wait until no Listener would hear it.
        if !q.arm {
            self.held_since.get_or_insert(t);
            self.stats.dark_s += self.cfg.step_ticks as f64 / HZ;
            return self.step(self.dark(&q, &v), self.cfg.step_ticks);
        }
        let Some(Target::Recorder(i)) = self.target else {
            self.phase = Phase::Plan;
            return vec![Request::Observe];
        };
        self.attempts += 1;
        if !in_reach(msg) {
            return self.retry_recorder(t, i, "not in reach");
        }
        let note = self.note(t, format!("working the arm on recorder {i}"));
        self.phase = Phase::Worked;
        let work = (self.cfg.work_s * HZ).round() as u64;
        let mut out = vec![note];
        let hold = self.hold(&q, &v);
        out.extend(self.step(
            PilotCommand {
                actions: vec![PilotAction::Manipulator],
                ..hold.clone()
            },
            1,
        ));
        out.extend(self.step(hold, work));
        out
    }

    fn retry_recorder(&mut self, t: f64, i: u32, why: &str) -> Vec<Request> {
        if self.attempts >= self.cfg.recover_attempts {
            return self.fail(format!(
                "recorder {i}: {why} after {} attempts",
                self.attempts
            ));
        }
        let note = self.note(t, format!("recorder {i}: {why}; trying again"));
        self.phase = Phase::Plan;
        vec![note, Request::Observe]
    }

    fn worked(&mut self, msg: &ObservationMsg, o: &OracleObservation) -> Vec<Request> {
        let t = msg.time_s;
        let Some(Target::Recorder(i)) = self.target else {
            self.phase = Phase::Plan;
            return vec![Request::Observe];
        };
        let done = o.recorders.iter().any(|r| r.index == i && r.recovered);
        if !done {
            return self.retry_recorder(t, i, "the arm did not recover it");
        }
        self.progress += 10.0;
        self.held_since = None;
        let n = o.recorders.iter().filter(|r| r.recovered).count();
        let note = self.note(
            t,
            format!("recovered recorder {i} ({n}/{})", o.recorders.len()),
        );
        self.phase = Phase::Plan;
        vec![note, Request::Observe]
    }

    fn dock(&mut self, msg: &ObservationMsg, o: &OracleObservation, since_s: f64) -> Vec<Request> {
        let Some(v) = o.vessel else {
            return vec![Request::Step { ticks: 1 }];
        };
        let t = msg.time_s;
        let q = self.quiet(o, pos(&v));
        if t - since_s > self.cfg.dock_max_s {
            self.attempts += 1;
            if self.attempts >= self.cfg.recover_attempts {
                return self.fail("did not dock at the buoy".into());
            }
            let note = self.note(t, "not docked yet: closing in again".into());
            self.phase = Phase::Plan;
            return vec![note, Request::Observe];
        }
        let cmd = if q.throttle_cap.is_some() {
            self.hold(&q, &v)
        } else {
            self.dark(&q, &v)
        };
        self.step(cmd, self.cfg.step_ticks)
    }

    fn hide(&mut self, msg: &ObservationMsg, o: &OracleObservation, since_s: f64) -> Vec<Request> {
        let Some(v) = o.vessel else {
            return vec![Request::Step { ticks: 1 }];
        };
        let t = msg.time_s;
        let here = pos(&v);
        let q = self.quiet(o, here);
        if t - since_s >= self.cfg.hide_min_s && self.all_clear(o) {
            let note = self.note(t, format!("all clear after {:.0} s hiding", t - since_s));
            self.phase = Phase::Plan;
            self.evading = None;
            return vec![note, Request::Observe];
        }
        // A Listener coming to a point near the sub: slip away from it.
        let mut out = Vec::new();
        let threat = o
            .creatures
            .iter()
            .filter(|c| c.kind == "listener" && matches!(c.state.as_str(), "investigate" | "hunt"))
            .filter_map(|c| c.target.map(|p| [p.x_m, p.y_m, p.z_m]))
            .filter(|p| dist(*p, here) < self.cfg.evade_m)
            .min_by(|a, b| dist(*a, here).total_cmp(&dist(*b, here)));
        if let Some(th) = threat
            && self
                .evading
                .is_none_or(|e| dist(e, th) > self.cfg.evade_m / 3.0)
        {
            self.evading = Some(th);
            self.legs = self.escape(here, th).unwrap_or_default();
            let text = format!(
                "a Listener is coming to {th:.0?}, {:.0} m off: slipping away, {} legs",
                dist(th, here),
                self.legs.len()
            );
            out.push(self.note(t, text));
        }
        let leg = self.legs.front().copied();
        let (Some(leg), Some(cap), Some(_)) = (leg, q.throttle_cap, self.evading) else {
            self.stats.dark_s += self.cfg.step_ticks as f64 / HZ;
            out.extend(self.step(self.dark(&q, &v), self.cfg.step_ticks));
            return out;
        };
        let (mut cmd, done) = steer(&v, &leg, self.cfg.cruise_mps, 0.0, cap, &self.cfg);
        if done {
            self.legs.pop_front();
        }
        if cmd.trim != TrimSetting::Neutral && cmd.trim != self.trim && !q.pumps {
            cmd.trim = TrimSetting::Neutral;
        }
        out.extend(self.step(
            PilotCommand {
                thrusters: true,
                scrubber: q.scrubber || v.resources.co2_pct > self.cfg.co2_scrubber_pct,
                heater: q.heater,
                ..cmd
            },
            self.cfg.step_ticks,
        ));
        out
    }

    /// The legs to the nav node within [`CompletionistConfig::evade_reach_m`]
    /// of travel farthest from `threat` (and farther than the sub is).
    fn escape(&self, here: P3, threat: P3) -> Option<VecDeque<Leg>> {
        let g = self.graph.as_ref()?;
        let reach = self.cfg.evade_reach_m;
        let start = g.nearest(here, self.cfg.depth_weight)?;
        let now = dist(here, threat);
        let mut best: Option<(f32, usize)> = None;
        for i in 0..g.len() {
            let p = g.node(i);
            let away = dist(p, threat);
            if dist(p, here) > reach || away < now + self.cfg.evade_m / 3.0 {
                continue;
            }
            if best.is_some_and(|(b, _)| away <= b) {
                continue;
            }
            if g.path(start, i).is_some_and(|(_, len)| len <= reach) {
                best = Some((away, i));
            }
        }
        self.route(here, g.node(best?.1))
    }

    /// A Latcher holds on: stop (thrusters on, trim neutral, pumps done),
    /// then everything off and still until it lets go.
    fn shake(&mut self, msg: &ObservationMsg, o: &OracleObservation, since_s: f64) -> Vec<Request> {
        let Some(v) = o.vessel else {
            return vec![Request::Step { ticks: 1 }];
        };
        let t = msg.time_s;
        let held = o.creatures.iter().any(|c| c.attached);
        if !held {
            let note = self.note(t, format!("the Latcher let go after {:.0} s", t - since_s));
            self.phase = Phase::Plan;
            return vec![note, Request::Observe];
        }
        if t - since_s > self.cfg.shake_max_s {
            let note = self.note(t, "the Latcher holds on: flying on with it".into());
            self.phase = Phase::Plan;
            return vec![note, Request::Observe];
        }
        let speed = (v.vx_mps.powi(2) + v.vy_mps.powi(2) + v.vz_mps.powi(2)).sqrt();
        let off = PilotCommand {
            scrubber: false,
            heater: false,
            thrusters: false,
            ..PilotCommand::default()
        };
        let cmd = if speed > 0.06 || v.pump_flow.abs() > 1e-6 || self.trim != TrimSetting::Neutral {
            PilotCommand {
                thrusters: true,
                ..off
            }
        } else {
            off
        };
        self.step(cmd, self.cfg.step_ticks)
    }

    /// After the dive: through the extraction screen and the death
    /// sequence to the debrief.
    fn after(&mut self, msg: &ObservationMsg) -> Vec<Request> {
        if let Some(d) = &msg.debrief {
            self.stats.debrief = Some(*d);
            self.progress += 10.0;
            self.phase = Phase::Finished;
            let text = format!(
                "debrief: {:?}, {}/{} recorders, success {}",
                d.outcome, d.recorders_recovered, d.recorders_total, d.success
            );
            let note = self.note(msg.time_s, text);
            return vec![note, Request::Observe];
        }
        if msg.screen == "extraction" {
            return vec![
                Request::Act {
                    pilot: None,
                    ui: vec![UiCommand::Advance],
                },
                Request::Step { ticks: 2 },
            ];
        }
        vec![Request::Step { ticks: 30 }]
    }
}

impl OraclePolicy for Completionist {
    fn name(&self) -> &str {
        "completionist"
    }

    fn act(&mut self, msg: &ObservationMsg) -> Vec<Request> {
        if self.phase == Phase::Finished {
            return vec![Request::Step { ticks: 1 }];
        }
        if self.phase == Phase::Menu {
            if msg.screen != "dive" {
                return enter_dive();
            }
            self.phase = Phase::Plan;
        }
        if let Some(end) = &msg.dive_end
            && self.stats.dive_end.is_none()
        {
            self.stats.dive_end = Some(end.cause);
            self.phase = Phase::After;
            let note = self.note(msg.time_s, format!("the dive ended: {:?}", end.cause));
            return vec![note, Request::Step { ticks: 1 }];
        }
        if msg.screen != "dive" && self.phase != Phase::After {
            self.phase = Phase::After;
        }
        if self.phase == Phase::After {
            return self.after(msg);
        }
        let Some(o) = msg.oracle.as_ref() else {
            return self.fail("no oracle data: an oracle session is needed".into());
        };
        self.record(msg, o);
        let Some(v) = o.vessel else {
            return vec![Request::Step { ticks: 1 }];
        };
        let here = pos(&v);
        let t = msg.time_s;
        let bold = self.held_since.map_or(0.0, |s| {
            let steps = ((t - s) / self.cfg.bold_after_s).floor() as f32;
            (steps * self.cfg.bold_step_db).min(self.cfg.bold_max_db)
        });
        if bold > self.bold_db {
            let note = self.note(t, format!("held up: {bold:.0} dB off the margin"));
            self.bold_db = bold;
            self.trace(t, o, here);
            let mut out = vec![note];
            out.extend(self.act(msg));
            return out;
        }
        self.bold_db = bold;
        self.trace(t, o, here);
        // A Latcher on the hull: shake it off. A Listener that heard
        // something: hide. Not while the arm works (a cancelled recovery
        // costs more than its 3 s), nor while already doing so.
        let busy = matches!(
            self.phase,
            Phase::Hide { .. } | Phase::Shake { .. } | Phase::Worked
        );
        if !busy {
            let held = o.creatures.iter().find(|c| c.attached);
            let alarm = match held {
                Some(c) => {
                    self.stats.latched += 1;
                    self.phase = Phase::Shake { since_s: t };
                    Some(format!("{} {} holds on: shaking it off", c.kind, c.id))
                }
                None => self.alarm(o, here, t).map(|why| {
                    self.stats.hides += 1;
                    self.phase = Phase::Hide { since_s: t };
                    self.held_since = None;
                    self.bold_db = 0.0;
                    self.evading = None;
                    self.legs.clear();
                    format!("running dark: {why}")
                }),
            };
            if let Some(why) = alarm {
                self.waiting_since = None;
                let note = self.note(t, why);
                let mut out = vec![note];
                out.extend(self.act(msg));
                return out;
            }
        }
        match self.phase.clone() {
            Phase::Plan => self.plan(msg, o, here),
            Phase::Fly => self.fly(msg, o),
            Phase::BackOff { until_s } => {
                if t < until_s {
                    let q = self.quiet(o, here);
                    let cmd = self.back_off(&q, &v);
                    self.step(cmd, self.cfg.step_ticks)
                } else {
                    self.plan(msg, o, here)
                }
            }
            Phase::Hide { since_s } => self.hide(msg, o, since_s),
            Phase::Shake { since_s } => self.shake(msg, o, since_s),
            Phase::Settle { since_s } => self.settle(msg, o, since_s),
            Phase::Worked => self.worked(msg, o),
            Phase::Dock { since_s } => self.dock(msg, o, since_s),
            Phase::Menu | Phase::After | Phase::Finished => vec![Request::Step { ticks: 1 }],
        }
    }

    fn status(&self) -> PolicyStatus {
        match (&self.phase, &self.stats.failure) {
            (_, Some(why)) => PolicyStatus::Failed(why.clone()),
            (Phase::Finished, None) => PolicyStatus::Done,
            _ => PolicyStatus::Running,
        }
    }

    fn progress(&self) -> f64 {
        self.progress
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::{OracleNavEdge, OracleNavNode};

    /// A graph from points and edges (lengths: straight lines).
    fn nav(points: &[P3], edges: &[(u32, u32)]) -> OracleNav {
        OracleNav {
            nodes: points
                .iter()
                .enumerate()
                .map(|(i, p)| OracleNavNode {
                    id: i as u32,
                    name: format!("n{i}"),
                    x_m: p[0],
                    y_m: p[1],
                    z_m: p[2],
                    ..Default::default()
                })
                .collect(),
            edges: edges
                .iter()
                .map(|&(a, b)| OracleNavEdge {
                    a,
                    b,
                    kind: "tunnel".into(),
                    length_m: dist(points[a as usize], points[b as usize]),
                    thermocline_crossings: 0,
                })
                .collect(),
        }
    }

    /// A ring of six nodes 100 m apart on a line, with a short cut 0 - 5.
    ///
    /// ```text
    /// 0 - 1 - 2 - 3 - 4 - 5
    /// \___________________/   (the 0-5 link: a detour of 600 m)
    /// ```
    fn line() -> RouteGraph {
        let pts: Vec<P3> = (0..6).map(|i| [i as f32 * 100.0, 0.0, 3000.0]).collect();
        let mut g = nav(&pts, &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (0, 5)]);
        g.edges[5].length_m = 600.0;
        RouteGraph::from_oracle(&g)
    }

    #[test]
    fn a_listener_busy_with_prey_is_no_alarm() {
        let bot = Completionist::new(CompletionistConfig::default());
        let listener = |state: &str, quarry: &str| OracleCreature {
            kind: "listener".into(),
            state: state.into(),
            quarry: quarry.into(),
            interest: 0.9,
            last_heard: Some(pinger_agent_protocol::OracleEstimate {
                t_s: 10.0,
                ..Default::default()
            }),
            ..Default::default()
        };
        let obs = |c: OracleCreature| OracleObservation {
            creatures: vec![c],
            ..Default::default()
        };
        for (state, quarry, alarmed) in [
            ("hunt", "sub", true),
            ("investigate", "", true),
            ("hunt", "prey", false),
            ("feed", "sub", false),
        ] {
            let o = obs(listener(state, quarry));
            assert_eq!(
                bot.alarm(&o, [0.0; 3], 10.5).is_some(),
                alarmed,
                "{state} {quarry}"
            );
            assert_eq!(bot.all_clear(&o), !alarmed, "{state} {quarry}");
        }
    }

    #[test]
    fn shortest_paths_follow_the_graph() {
        let g = line();
        let (ids, len) = g.path(0, 3).expect("path");
        assert_eq!(ids, vec![0, 1, 2, 3]);
        assert!((len - 300.0).abs() < 1e-3);
        let (ids, len) = g.path(0, 5).expect("path");
        assert_eq!(ids, vec![0, 1, 2, 3, 4, 5], "500 m beats the 600 m link");
        assert!((len - 500.0).abs() < 1e-3);
        assert_eq!(g.path(2, 2).expect("trivial").0, vec![2]);
        assert!(g.path(0, 9).is_none());
    }

    #[test]
    fn unreachable_nodes_have_no_path() {
        let pts = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [50.0, 0.0, 0.0]];
        let mut n = nav(&pts, &[(0, 1)]);
        // An edge to a node that does not exist is skipped.
        n.edges.push(OracleNavEdge {
            a: 1,
            b: 7,
            ..Default::default()
        });
        let g = RouteGraph::from_oracle(&n);
        assert!(g.path(0, 2).is_none());
        assert!(g.path(0, 1).is_some());
        assert!(plan_order(&g, pts[0], &[pts[2]], None, 2.0).is_none());
    }

    #[test]
    fn the_nearest_node_weights_depth() {
        let pts = [[0.0, 0.0, 3000.0], [12.0, 0.0, 3010.0]];
        let g = RouteGraph::from_oracle(&nav(&pts, &[(0, 1)]));
        // 3D, node 1 is nearer (6.1 m against 11.7 m); with depth weighted
        // 3 times, node 0 (6 m less deep against 4 m) wins.
        let q = [11.0, 0.0, 3004.0];
        assert_eq!(g.nearest(q, 1.0), Some(1));
        assert_eq!(g.nearest(q, 3.0), Some(0));
        assert_eq!(
            RouteGraph::from_oracle(&OracleNav::default()).nearest(q, 1.0),
            None
        );
    }

    #[test]
    fn the_order_is_the_shortest_tour_to_the_buoy() {
        let g = line();
        let at = |i: usize| g.node(i);
        // Start at 0, recorders at nodes 4, 1, 2, buoy back at 0: out to 4
        // and back is 800 m for several orders; the first of them in
        // lexicographic order of the slice indices wins (nodes 4, 2, 1).
        let order = plan_order(&g, at(0), &[at(4), at(1), at(2)], Some(at(0)), 2.0).expect("order");
        assert_eq!(order, vec![0, 2, 1]);
        // Buoy at the far end (5): out once, nearest first (500 m).
        let order = plan_order(&g, at(0), &[at(4), at(1), at(2)], Some(at(5)), 2.0).expect("order");
        assert_eq!(order, vec![1, 2, 0]);
        // Start at the far end, buoy at 0: 4 first, then 2, then 1.
        let order = plan_order(&g, at(5), &[at(4), at(1), at(2)], Some(at(0)), 2.0).expect("order");
        assert_eq!(order, vec![0, 2, 1]);
    }

    #[test]
    fn the_order_beats_nearest_neighbour_when_it_must() {
        // Start at node 2, recorders at nodes 1 and 4, buoy at node 0. The
        // nearest recorder is west (1), but going east first is shorter.
        let g = line();
        let at = |i: usize| g.node(i);
        let order = plan_order(&g, at(2), &[at(1), at(4)], Some(at(0)), 2.0).expect("order");
        // East to 4 (200), back west to 1 (300), to 0 (100): 600 m; west
        // first: 1 (100), 4 (300), 0 (400): 800 m.
        assert_eq!(order, vec![1, 0]);
    }

    #[test]
    fn many_targets_fall_back_to_nearest_neighbour() {
        let pts: Vec<P3> = (0..10).map(|i| [i as f32 * 10.0, 0.0, 0.0]).collect();
        let edges: Vec<(u32, u32)> = (0..9).map(|i| (i, i + 1)).collect();
        let g = RouteGraph::from_oracle(&nav(&pts, &edges));
        let targets: Vec<P3> = (1..10).rev().map(|i| pts[i]).collect();
        let order = plan_order(&g, pts[0], &targets, None, 2.0).expect("order");
        // Targets are nodes 9, 8, ..., 1; nearest first is 1, 2, ..., 9.
        assert_eq!(order, (0..9).rev().collect::<Vec<_>>());
    }

    #[test]
    fn permutations_run_in_lexicographic_order() {
        let mut v = vec![0, 1, 2];
        let mut all = vec![v.clone()];
        while next_permutation(&mut v) {
            all.push(v.clone());
        }
        assert_eq!(
            all,
            vec![
                vec![0, 1, 2],
                vec![0, 2, 1],
                vec![1, 0, 2],
                vec![1, 2, 0],
                vec![2, 0, 1],
                vec![2, 1, 0]
            ]
        );
        assert!(!next_permutation(&mut []));
    }

    fn vessel(at: P3, heading_deg: f32) -> OracleVessel {
        OracleVessel {
            x_m: at[0],
            y_m: at[1],
            z_m: at[2],
            heading_rad: heading_deg.to_radians(),
            ..Default::default()
        }
    }

    #[test]
    fn steering_turns_toward_the_leg_and_trims_for_depth() {
        let cfg = CompletionistConfig::default();
        let leg = Leg {
            from: [0.0, 0.0, 3000.0],
            to: [100.0, 0.0, 3000.0],
            arrive: Arrive::Pass,
        };
        // Facing north, the goal due east: turn to starboard, no way on.
        let (cmd, done) = steer(&vessel([0.0, 0.0, 3000.0], 0.0), &leg, 2.0, 0.0, 1.0, &cfg);
        assert!(!done);
        assert!(cmd.yaw > 0.9, "{cmd:?}");
        assert!(cmd.throttle.abs() < 0.01, "{cmd:?}");
        // Facing it: ahead, within the throttle range.
        let (cmd, _) = steer(&vessel([0.0, 0.0, 3000.0], 90.0), &leg, 2.0, 0.0, 1.0, &cfg);
        assert!(cmd.yaw.abs() < 0.01 && cmd.throttle > 0.3, "{cmd:?}");
        assert!(cmd.throttle <= cfg.throttle_range.1);
        // Above the leg near its end: flood (negative trim) to go down.
        let deep = Leg {
            to: [100.0, 0.0, 3010.0],
            ..leg
        };
        let (cmd, _) = steer(
            &vessel([97.0, 0.0, 3000.0], 90.0),
            &deep,
            2.0,
            0.0,
            1.0,
            &cfg,
        );
        assert_eq!(cmd.trim, TrimSetting::Negative);
        // Quiet: a lower cruise gives less throttle.
        let (fast, _) = steer(&vessel([0.0, 0.0, 3000.0], 90.0), &leg, 2.0, 0.0, 1.0, &cfg);
        let (slow, _) = steer(&vessel([0.0, 0.0, 3000.0], 90.0), &leg, 0.8, 0.0, 1.0, &cfg);
        assert!(slow.throttle < fast.throttle, "{slow:?} {fast:?}");
    }

    #[test]
    fn a_leg_is_done_within_its_tolerance() {
        let cfg = CompletionistConfig::default();
        let to = [100.0, 0.0, 3000.0];
        let pass = Leg {
            from: [0.0, 0.0, 3000.0],
            to,
            arrive: Arrive::Pass,
        };
        let mut v = vessel([97.0, 0.0, 3001.0], 90.0);
        v.vx_mps = 1.5;
        assert!(steer(&v, &pass, 2.0, 0.0, 1.0, &cfg).1);
        // A stop needs the sub slowed down and closer.
        let stop = Leg {
            arrive: Arrive::Stop,
            ..pass
        };
        assert!(!steer(&v, &stop, 2.0, 0.0, 1.0, &cfg).1);
        let mut v = vessel([99.0, 0.0, 3000.5], 90.0);
        v.vx_mps = 0.05;
        assert!(steer(&v, &stop, 2.0, 0.0, 1.0, &cfg).1);
    }

    #[test]
    fn stats_name_the_failure() {
        let mut s = CompletionistStats::default();
        assert_eq!(s.failure_cause().as_deref(), Some("did not finish"));
        s.dive_end = Some(DiveEndCause::Listener);
        assert_eq!(s.failure_cause().as_deref(), Some("Listener"));
        s.debrief = Some(DebriefReport {
            outcome: pinger_agent_protocol::DiveOutcome::Extracted,
            cause: None,
            duration_s: 1,
            hull_pct: 100.0,
            recorders_recovered: 3,
            recorders_total: 3,
            success: true,
        });
        assert!(s.completed());
        assert_eq!(s.failure_cause(), None);
    }
}

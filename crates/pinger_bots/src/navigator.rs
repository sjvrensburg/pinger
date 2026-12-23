//! `navigator`: flies the contract on Moss's calls and the scope, the way a
//! player now must (open question Q260).
//!
//! Every other fair bot flies a [`Briefing`](crate::Briefing), a route
//! chart worked out from the generator. A player gets no chart: only Moss's
//! calls ([`GuidanceFrame`], Q255, Q259), the scope, the fathometer, the
//! compass and depth gauge, the cargo panel and what the hydrophone hears.
//! This bot gets the same, and nothing else: no briefing, no oracle data.
//! What it knows is what a player knows after the tutorial: what the
//! instruments mean, that a call names one of eight compass points and a
//! distance to the nearest 10 m, the Listener's three sounds, and that the
//! contract is the number the cargo panel shows.
//!
//! # Where the leg ends
//!
//! Moss calls the next leg from the sub's last **fix** (the dive's start,
//! each own ping, each recovery), not from where the sub is: a compass
//! point (±22.5°), a distance (±5 m) and the end's charted depth. Each call
//! read from a new fix is a [`Sighting`]: from where the plot
//! ([`DeadReckoner`](crate::nav::DeadReckoner)) put the sub at that fix's
//! tick, the end lies in a wedge. The bot keeps every sighting of the leg
//! and takes the middle of the water all of them allow ([`estimate`]); two
//! fixes from different places cut the wedge down fast. When it hears the
//! goal's locator beacon (`recorder.beacon`, `buoy.beacon`: a bearing to
//! 5°), that is one more, narrower sighting.
//!
//! # Flying it
//!
//! A [`WaypointPilot`] in helm mode flies the leg from where the sub is to
//! that estimate: the plot, the occupancy map from the scope and the
//! fathometer (it turns toward the clearest heading near the one it wants,
//! slows where rock is close), depth held off the ceiling and floor, the
//! arm on a recorder and the dock at the buoy. A new estimate or a new leg
//! gives it a new line.
//!
//! # When it pings ([`Cadence`])
//!
//! A ping is both a look (the scope, the fathometer's look-ahead) and a fix
//! (a new call), and every ping tells creatures where the sub is. So it
//! pings only for a reason: it has run a share of the called distance
//! since the last fix (each call is then from closer, and the wedge
//! narrower); the fix is old; it is at the estimated end and no new leg has
//! been called; it has made no headway for a while (a Sweep toward the end,
//! to see the way); or the way ahead is unknown in the map and it has not
//! looked for a while, or it has just scraped rock. A look at an end
//! further than [`Cadence::sweep_far_m`] is a Sweep aimed at it, nearer a
//! Tick. Never closer together than Moss can call (`min_gap_s`), never
//! while dark or leaving, never while the arm works or the dock counts,
//! and not for [`Cadence::after_hurt_s`] after a hit that hurt (a strike
//! feels the same, and a ping the Listener hears ends its warning). It reports pings per dive and why ([`NavigatorStats`]);
//! [`Cadence::sparing`] pings for fixes only.
//!
//! # The Listener
//!
//! The [`Stealthy`] bot's reactions, the same code: dark on its presence,
//! leaving without pings on its warning call, a wait after it feeds. Dark
//! or leaving it does not ping, so it flies on afterwards on a fix that has
//! grown old (the plot carries it), and pings when the cadence says so.
//!
//! Measured against `stealthy` in diagnosis section 21
//! (`docs/playtests/difficulty-diagnosis-2026-12-13.md`).
//!
//! Every change of mind is a replay note.

use std::collections::VecDeque;

use pinger_agent_protocol::{
    GuidanceFrame, GuidanceGoal, MacroAction, Observation, PilotAction, PilotCommand, PingKind,
    Request,
};

use crate::briefing::{Leg, LegKind, LegTask, Waypoint};
use crate::cautious::dive_over;
use crate::geom::{Xy, turn_deg};
use crate::policy::{Policy, PolicyStatus};
use crate::runner::RunConfig;
use crate::stealthy::{Mode, Reactions, Stealthy, StealthyConfig, StealthyStats};
use crate::waypoint_pilot::{Gauges, WaypointPilot};

/// When the navigator pings. See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct Cadence {
    /// Ping for a fresh fix after running this share of the distance Moss
    /// last called ...
    pub fix_share: f32,
    /// ... but not before this many metres.
    pub fix_min_m: f32,
    /// Ping when the fix is older than this while flying, seconds.
    pub fix_max_age_s: f32,
    /// At the estimated end with no new leg called: ping again after this
    /// many seconds.
    pub at_end_s: f32,
    /// No headway toward the end for this long: ping (a Sweep toward it,
    /// if [`Cadence::sweep_when_stuck`]), seconds.
    pub stuck_s: f32,
    /// Headway means getting this much closer, metres.
    pub stuck_m: f32,
    /// A Sweep aimed at the end when it is stuck (else a Tick).
    pub sweep_when_stuck: bool,
    /// Look when this share of the way ahead (the heading it wants, 25 m)
    /// is unknown in the map, or it has run [`Cadence::look_every_m`] since
    /// the last ping ...
    pub look_unknown_frac: f32,
    /// See [`Cadence::look_unknown_frac`], metres (after a Tick) ...
    pub look_every_m: f32,
    /// ... or this after a Sweep (it sees further), metres.
    pub look_every_sweep_m: f32,
    /// ... and the last ping is older than this, seconds (`f32::INFINITY`:
    /// never just to look).
    pub look_every_s: f32,
    /// A look at an end further than this is a Sweep aimed at it (the long
    /// look down a passage), nearer a Tick, metres (`f32::INFINITY`: Ticks
    /// only).
    pub sweep_far_m: f32,
    /// Look after a hull impact that did not hurt (the scope shows the
    /// rock it scraped) ...
    pub look_after_impact: bool,
    /// ... but no ping for this long after one that did, seconds: a strike
    /// feels like that, and until its warning call says which, a ping is a
    /// risk (one the Listener hears ends its warning, Q238, Q240).
    pub after_hurt_s: f32,
    /// Never two pings closer than this, seconds (Moss calls at most once
    /// in 4 s, so a ping sooner buys no new call).
    pub min_gap_s: f32,
    /// After a dark spell or leaving, no ping for this long, seconds.
    pub after_dark_s: f32,
}

impl Default for Cadence {
    fn default() -> Self {
        Self {
            fix_share: 0.5,
            fix_min_m: 15.0,
            fix_max_age_s: 60.0,
            at_end_s: 4.5,
            stuck_s: 20.0,
            stuck_m: 3.0,
            sweep_when_stuck: true,
            look_unknown_frac: 0.5,
            look_every_m: 20.0,
            look_every_sweep_m: 45.0,
            look_every_s: 6.0,
            sweep_far_m: 40.0,
            look_after_impact: true,
            after_hurt_s: 8.0,
            min_gap_s: 4.5,
            after_dark_s: 5.0,
        }
    }
}

impl Cadence {
    /// The sparing cadence: fixes only (no pings just to look), at
    /// three quarters of the called distance, and old fixes kept longer.
    pub fn sparing() -> Self {
        Self {
            fix_share: 0.75,
            fix_min_m: 20.0,
            fix_max_age_s: 120.0,
            look_every_s: f32::INFINITY,
            ..Self::default()
        }
    }
}

/// The navigator's knobs.
#[derive(Debug, Clone, PartialEq)]
pub struct NavigatorConfig {
    /// The helm's settings (`pilot`) and the reactions to the Listener.
    pub stealth: StealthyConfig,
    /// When to ping.
    pub cadence: Cadence,
    /// Moss names this many compass points (what the cockpit shows).
    pub compass_points: u16,
    /// Moss gives distances to the nearest this, metres.
    pub distance_round_m: f32,
    /// How far the plot may have drifted between a fix and now, metres,
    /// plus [`NavigatorConfig::slack_per_m`] of the distance run since.
    pub slack_m: f32,
    /// See [`NavigatorConfig::slack_m`].
    pub slack_per_m: f32,
    /// Steer by the goal's locator beacon when it is heard.
    pub beacons: bool,
    /// A beacon's bearing is good to this, degrees either side.
    pub beacon_half_deg: f32,
    /// Give the helm a new line when the estimate moves this far, metres
    /// (or [`NavigatorConfig::retarget_share`] of the way, if more).
    pub retarget_m: f32,
    /// See [`NavigatorConfig::retarget_m`].
    pub retarget_share: f32,
    /// No new leg called for this long while flying: lost, seconds.
    pub lost_after_s: f32,
    /// Call for the bottle of air with the O2 gauge under this, percent
    /// (Q326).
    pub call_air_below_pct: f32,
}

impl Default for NavigatorConfig {
    fn default() -> Self {
        Self {
            stealth: StealthyConfig::default(),
            cadence: Cadence::default(),
            compass_points: 8,
            distance_round_m: 10.0,
            slack_m: 2.0,
            slack_per_m: 0.03,
            beacons: true,
            beacon_half_deg: 10.0,
            retarget_m: 3.0,
            retarget_share: 0.15,
            lost_after_s: 360.0,
            call_air_below_pct: 30.0,
        }
    }
}

/// Why it pinged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingReason {
    /// It ran its share of the called distance.
    Run,
    /// The fix was old.
    Age,
    /// At the estimated end, no new leg.
    AtEnd,
    /// No headway.
    Stuck,
    /// The way ahead was unknown.
    Look,
}

/// Counters for the run record.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NavigatorStats {
    /// Ticks it sent.
    pub ticks: u32,
    /// Sweeps it sent.
    pub sweeps: u32,
    /// Pings by reason: run, age, at the end, stuck, look.
    pub by_reason: [u32; 5],
    /// Fixes the calls stood on (each new `fix_tick` seen, the dive's
    /// start and recoveries included).
    pub fixes: u32,
    /// Legs Moss called.
    pub legs: u32,
    /// Beacon bearings used.
    pub beacon_sightings: u32,
    /// Times the helm reached its estimate of a leg's end.
    pub arrivals: u32,
    /// Times it had no headway (and pinged or turned for it).
    pub stuck: u32,
    /// Recorders aboard, as the cargo panel last showed.
    pub recorders_aboard: u8,
    /// Recorders the contract asks for.
    pub recorders_total: u8,
    /// Times it called for the bottle of air (Q326).
    pub air_calls: u32,
    /// The dive ended in extraction.
    pub extracted: bool,
    /// It gave up lost.
    pub lost: bool,
}

/// One reading of Moss's call (or a beacon): from `from` (the plot), the
/// end lies within `half_deg` of `bearing_deg`, `min_m` to `max_m` away
/// over the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sighting {
    /// Where the plot put the sub.
    pub from: Xy,
    /// Bearing called or heard, degrees.
    pub bearing_deg: f32,
    /// Half the width of the bearing, degrees.
    pub half_deg: f32,
    /// Least distance, metres.
    pub min_m: f32,
    /// Most distance, metres.
    pub max_m: f32,
    /// The plot's drift allowed for, metres.
    pub slack_m: f32,
}

impl Sighting {
    /// Moss's call of `bearing_deg` and `distance_m`, from `from`.
    pub fn call(
        from: Xy,
        bearing_deg: f32,
        distance_m: f32,
        compass_points: u16,
        round_m: f32,
    ) -> Self {
        let min_m = if distance_m <= round_m {
            0.0
        } else {
            distance_m - round_m / 2.0
        };
        Self {
            from,
            bearing_deg,
            half_deg: 180.0 / f32::from(compass_points.max(1)),
            min_m,
            max_m: distance_m + round_m / 2.0,
            slack_m: 0.0,
        }
    }

    /// How far `p` is outside this sighting, metres (0 inside it).
    pub fn miss_m(&self, p: Xy) -> f32 {
        let v = p - self.from;
        let r = v.length();
        let range = (self.min_m - r).max(r - self.max_m).max(0.0);
        let off = if r < 0.5 {
            0.0
        } else {
            (turn_deg(self.bearing_deg, v.bearing_deg()).abs() - self.half_deg).max(0.0)
        };
        let across = if off >= 90.0 {
            r
        } else {
            r * off.to_radians().sin()
        };
        (range + across - self.slack_m).max(0.0)
    }

    /// The middle of this sighting.
    pub fn centre(&self) -> Xy {
        self.from + Xy::from_bearing(self.bearing_deg, 0.5 * (self.min_m + self.max_m))
    }
}

/// The middle of the water every sighting allows, and how far the allowed
/// points spread about it (RMS, metres). The newest sighting is the last.
/// Where they do not all agree, the points that miss them least.
pub fn estimate(sightings: &[Sighting]) -> Option<(Xy, f32)> {
    let newest = sightings.last()?;
    let centre = newest.centre();
    let reach = (0.6 * newest.max_m + 10.0).max(20.0);
    let step = (reach / 30.0).max(0.75);
    let n = (reach / step).ceil() as i32;
    let mut pts: Vec<(Xy, f32)> = Vec::with_capacity(((2 * n + 1) * (2 * n + 1)) as usize);
    let mut best = f32::INFINITY;
    for i in -n..=n {
        for j in -n..=n {
            let p = centre + Xy::new(i as f32 * step, j as f32 * step);
            let cost: f32 = sightings.iter().map(|s| s.miss_m(p).powi(2)).sum();
            best = best.min(cost);
            pts.push((p, cost));
        }
    }
    let tol = best + 1.0;
    let (mut sum, mut k) = (Xy::ZERO, 0.0f32);
    for &(p, c) in &pts {
        if c <= tol {
            sum += p;
            k += 1.0;
        }
    }
    let mid = sum.scale(1.0 / k.max(1.0));
    let mut var = 0.0;
    for &(p, c) in &pts {
        if c <= tol {
            var += p.distance(mid).powi(2);
        }
    }
    Some((mid, (var / k.max(1.0)).sqrt()))
}

/// Where the plot put the sub at a tick.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TrackPoint {
    tick: u64,
    pos: Xy,
    depth: f32,
    /// Metres run so far.
    run_m: f32,
}

/// The leg Moss has called.
#[derive(Debug, Clone, PartialEq)]
struct LegState {
    /// Moss's leg number.
    no: u32,
    goal: GuidanceGoal,
    depth_m: f32,
    /// Moss's readings of it, oldest first, with the metres run at each
    /// one's fix.
    calls: Vec<(Sighting, f32)>,
    /// The newest beacon bearing (goal legs only).
    beacon: Option<Sighting>,
    /// The fix the newest call stands on.
    fix_tick: u64,
    /// The distance last called, metres.
    called_m: f32,
    /// Metres run at that fix.
    fix_run_m: f32,
    /// When the fix was, seconds.
    fix_t: f64,
    /// The estimate and its spread.
    est: Xy,
    spread: f32,
    /// The point the helm was last sent to.
    sent: Option<Xy>,
    /// When the leg was first called.
    since_t: f64,
    /// It made no headway on this leg: straight for the end's depth.
    stuck: bool,
}

/// The navigator. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Navigator {
    helm: WaypointPilot,
    react: Reactions,
    cfg: NavigatorConfig,
    track: VecDeque<TrackPoint>,
    run_m: f32,
    leg: Option<LegState>,
    last_ping_t: f64,
    /// Metres run at the last ping.
    last_ping_run_m: f32,
    /// The last ping was a Sweep.
    last_ping_sweep: bool,
    /// An impact that did not hurt since the last decision.
    bumped: bool,
    /// The newest event tick read.
    event_tick: u64,
    /// Game seconds flown (not dark) since the leg was called.
    leg_fly_s: f64,
    last_t: Option<f64>,
    /// No ping before this game time (after a dark spell, a flight or a
    /// hurt).
    quiet_until_t: f64,
    was_quiet: bool,
    /// Closest to the estimate so far, and when.
    best: Option<(f32, f64)>,
    /// When the helm got to the estimate.
    arrived_t: Option<f64>,
    status: PolicyStatus,
    stats: NavigatorStats,
    notes: Vec<String>,
    boarding: u32,
    in_dive: bool,
}

impl Navigator {
    /// A navigator with default settings.
    pub fn new() -> Self {
        Self::with_config(NavigatorConfig::default())
    }

    /// A navigator with `cfg`.
    pub fn with_config(cfg: NavigatorConfig) -> Self {
        Self {
            helm: WaypointPilot::helm(cfg.stealth.pilot.clone()),
            react: Reactions::new(cfg.stealth.clone()),
            cfg,
            track: VecDeque::new(),
            run_m: 0.0,
            leg: None,
            last_ping_t: f64::NEG_INFINITY,
            last_ping_run_m: 0.0,
            last_ping_sweep: false,
            bumped: false,
            event_tick: 0,
            leg_fly_s: 0.0,
            last_t: None,
            quiet_until_t: f64::NEG_INFINITY,
            was_quiet: false,
            best: None,
            arrived_t: None,
            status: PolicyStatus::Running,
            stats: NavigatorStats::default(),
            notes: Vec::new(),
            boarding: 0,
            in_dive: false,
        }
    }

    /// The run settings: the `stealthy` bot's (time for the waits; the game
    /// judges the hull).
    pub fn run_config(seed: u64) -> RunConfig {
        Stealthy::run_config(seed)
    }

    /// The counters.
    pub fn stats(&self) -> NavigatorStats {
        self.stats
    }

    /// The reactions' counters (dark spells, flights).
    pub fn stealth_stats(&self) -> StealthyStats {
        self.react.stats()
    }

    /// The helm.
    pub fn helm(&self) -> &WaypointPilot {
        &self.helm
    }

    /// The settings.
    pub fn config(&self) -> &NavigatorConfig {
        &self.cfg
    }

    /// Where it thinks the leg ends (plot frame) and the spread, if a leg
    /// is called.
    pub fn estimate(&self) -> Option<(Xy, f32)> {
        self.leg.as_ref().map(|l| (l.est, l.spread))
    }

    /// Whether it did what the contract asks: extracted with every
    /// recorder aboard.
    pub fn goal_met(&self) -> bool {
        self.status == PolicyStatus::Done
            && self.stats.extracted
            && self.stats.recorders_aboard >= self.stats.recorders_total
    }

    fn note(&mut self, text: impl Into<String>) {
        self.notes.push(text.into());
    }

    fn fail(&mut self, why: String) {
        if self.status == PolicyStatus::Running {
            self.note(format!("gave up: {why}"));
            self.status = PolicyStatus::Failed(why);
        }
    }

    /// Where the plot put the sub at `tick` (the nearest point kept).
    fn track_at(&self, tick: u64) -> Option<TrackPoint> {
        match self.track.iter().position(|p| p.tick >= tick) {
            // Newer than all we keep: the newest; older: the oldest.
            None => self.track.back().copied(),
            Some(0) => self.track.front().copied(),
            Some(i) => {
                let (a, b) = (self.track[i - 1], self.track[i]);
                let span = (b.tick - a.tick).max(1) as f32;
                let f = (tick - a.tick) as f32 / span;
                Some(TrackPoint {
                    tick,
                    pos: a.pos + (b.pos - a.pos).scale(f),
                    depth: a.depth + (b.depth - a.depth) * f,
                    run_m: a.run_m + (b.run_m - a.run_m) * f,
                })
            }
        }
    }

    fn record(&mut self, tick: u64, g: &Gauges) {
        if let Some(last) = self.track.back() {
            self.run_m += last.pos.distance(g.pos);
        }
        self.track.push_back(TrackPoint {
            tick,
            pos: g.pos,
            depth: g.depth,
            run_m: self.run_m,
        });
        // Five minutes of plot is plenty: fixes are read within seconds.
        while self
            .track
            .front()
            .is_some_and(|p| tick.saturating_sub(p.tick) > 60 * 300)
        {
            self.track.pop_front();
        }
    }

    /// Read Moss's call: a new leg, a new fix of it, a new estimate.
    fn read_guidance(&mut self, obs: &Observation, g: &Gauges) {
        let Some(gf) = obs.guidance.as_ref().filter(|gf| gf.link) else {
            return;
        };
        let new_leg = self.leg.as_ref().is_none_or(|l| l.no != gf.leg);
        if new_leg {
            self.stats.legs += 1;
            self.note(format!("Moss, leg {}: {}", gf.leg, gf.call.trim()));
            self.leg = Some(LegState {
                no: gf.leg,
                goal: gf.goal,
                depth_m: gf.depth_m as f32,
                calls: Vec::new(),
                beacon: None,
                fix_tick: u64::MAX,
                called_m: gf.distance_m as f32,
                fix_run_m: self.run_m,
                fix_t: g.t,
                est: g.pos,
                spread: f32::INFINITY,
                sent: None,
                since_t: g.t,
                stuck: false,
            });
            self.best = None;
            self.arrived_t = None;
            self.leg_fly_s = 0.0;
        }
        let fix_new = self.leg.as_ref().is_some_and(|l| l.fix_tick != gf.fix_tick);
        if !fix_new {
            return;
        }
        self.stats.fixes += 1;
        let at = self.track_at(gf.fix_tick);
        let (from, run_at, fix_t) = at.map_or((g.pos, self.run_m, g.t), |p| {
            (p.pos, p.run_m, p.tick as f64 / 60.0)
        });
        let sighting = self.sighting_of(gf, from);
        let leg = self.leg.as_mut().expect("a leg was just set");
        leg.fix_tick = gf.fix_tick;
        leg.called_m = gf.distance_m as f32;
        leg.fix_run_m = run_at;
        leg.fix_t = fix_t;
        leg.calls.push((sighting, run_at));
        if leg.calls.len() > 8 {
            leg.calls.remove(0);
        }
        self.arrived_t = None;
        self.reestimate(g);
    }

    fn sighting_of(&self, gf: &GuidanceFrame, from: Xy) -> Sighting {
        Sighting::call(
            from,
            f32::from(gf.bearing_deg),
            gf.distance_m as f32,
            self.cfg.compass_points,
            self.cfg.distance_round_m,
        )
    }

    /// Hear the goal's beacon: one more sighting.
    fn read_beacon(&mut self, obs: &Observation, g: &Gauges) {
        if !self.cfg.beacons {
            return;
        }
        let Some(leg) = &self.leg else {
            return;
        };
        let (sig, reach) = match leg.goal {
            GuidanceGoal::Recorder => ("recorder.beacon", 50.0),
            GuidanceGoal::Buoy => ("buoy.beacon", 110.0),
            GuidanceGoal::Air => ("drone.motor", 60.0),
            GuidanceGoal::Waypoint => return,
        };
        let Some(heard) = &obs.heard else {
            return;
        };
        // The newest beacon sounding now.
        let Some(bearing) = heard
            .active
            .iter()
            .filter(|c| !c.is_self && c.signature_id == sig)
            .max_by_key(|c| c.onset_tick)
            .and_then(|c| c.bearing_deg)
        else {
            return;
        };
        let bearing = f32::from(bearing);
        // Another recorder's beacon points elsewhere: only one that agrees
        // with Moss (within the call's width and a bit).
        let calls: Vec<Sighting> = leg.calls.iter().map(|c| c.0).collect();
        let moss_only = estimate(&calls).map_or(leg.est, |(p, _)| p);
        let off = turn_deg(g.pos.bearing_to(moss_only), bearing).abs();
        if g.pos.distance(moss_only) > 12.0 && off > 40.0 {
            return;
        }
        let s = Sighting {
            from: g.pos,
            bearing_deg: bearing,
            half_deg: self.cfg.beacon_half_deg,
            min_m: 0.0,
            max_m: reach,
            slack_m: 1.0,
        };
        let changed = leg.beacon.is_none_or(|b| {
            (b.bearing_deg - s.bearing_deg).abs() > 0.5 || b.from.distance(s.from) > 2.0
        });
        if changed {
            if leg.beacon.is_none() {
                self.note(format!("heard the {sig} at {bearing:03.0}"));
            }
            self.stats.beacon_sightings += 1;
            if let Some(leg) = self.leg.as_mut() {
                leg.beacon = Some(s);
            }
            self.reestimate(g);
        }
    }

    /// Work the estimate out again and, if it moved (or the helm is at its
    /// end, or gave up looking there), give the helm a new line.
    fn reestimate(&mut self, g: &Gauges) {
        let idle = self.helm.status() != PolicyStatus::Running;
        let (slack, per_m, run) = (self.cfg.slack_m, self.cfg.slack_per_m, self.run_m);
        let Some(leg) = self.leg.as_mut() else {
            return;
        };
        // Each reading carries the plot's drift since its fix. The newest
        // call goes last: it frames the search.
        let mut all: Vec<Sighting> = Vec::with_capacity(leg.calls.len() + 1);
        for &(s, run_at) in &leg.calls {
            all.push(Sighting {
                slack_m: slack + per_m * (run - run_at).max(0.0),
                ..s
            });
        }
        if let Some(b) = leg.beacon {
            let newest = all.pop();
            all.push(b);
            all.extend(newest);
        }
        let Some((est, spread)) = estimate(&all) else {
            return;
        };
        leg.est = est;
        leg.spread = spread;
        let far = g.pos.distance(est);
        let moved = idle
            || leg.sent.is_none_or(|s| {
                s.distance(est) > self.cfg.retarget_m.max(self.cfg.retarget_share * far)
            });
        if moved {
            leg.sent = Some(est);
            let goal = leg.goal;
            let depth = leg.depth_m;
            let no = leg.no;
            let stuck = leg.stuck;
            let wp = self.waypoint(goal, depth, est, stuck, g);
            self.note(format!(
                "leg {no}: end at {:.0},{:.0} ({:.0} m off, spread {spread:.0} m), heading {:03.0}",
                est.x,
                est.y,
                far,
                g.pos.bearing_to(est)
            ));
            self.helm.set_leg(wp, g);
            // Headway is judged against the new end, on the same clock.
            self.best = self.best.map(|(_, t)| (far, t));
            self.arrived_t = None;
        }
    }

    /// The helm's leg from here to `to`.
    fn waypoint(
        &self,
        goal: GuidanceGoal,
        depth_m: f32,
        to: Xy,
        stuck: bool,
        g: &Gauges,
    ) -> Waypoint {
        let d = g.pos.distance(to);
        let task = match goal {
            GuidanceGoal::Waypoint => None,
            GuidanceGoal::Recorder => Some(LegTask::Recover),
            GuidanceGoal::Buoy => Some(LegTask::Extract),
            GuidanceGoal::Air => Some(LegTask::TakeAir),
        };
        // Along a tunnel: the depth changes on the way, a passage. In open
        // water, onto a site and where the passage got it nowhere: straight
        // there, at the end's depth.
        let kind = if task.is_none() && d > 12.0 && !stuck {
            LegKind::Passage
        } else {
            LegKind::Transit
        };
        Waypoint {
            leg: Leg {
                name: "moss".into(),
                kind,
                bearing_deg: g.pos.bearing_to(to),
                distance_m: d,
                depth_m,
                arrives_in: None,
                radius_m: None,
                task,
            },
            from: g.pos,
            from_depth_m: g.depth,
            to,
        }
    }

    /// Whether to ping now, and which.
    fn choose_ping(&mut self, obs: &Observation, g: &Gauges) -> Option<(PingKind, Option<f32>)> {
        let c = self.cfg.cadence.clone();
        if g.t - self.last_ping_t < f64::from(c.min_gap_s) || g.t < self.quiet_until_t {
            return None;
        }
        if self.helm.holding_still() || self.helm.leaving_dock() {
            return None;
        }
        let cargo = obs.hud.as_ref().and_then(|h| h.cargo).unwrap_or_default();
        if cargo.docking_pct.is_some() || cargo.arm == pinger_agent_protocol::ArmLamp::Working {
            return None;
        }
        let link = obs.guidance.as_ref().is_some_and(|gf| gf.link);
        let bumped = std::mem::take(&mut self.bumped);
        let mut reason = None;
        let mut dist = f32::INFINITY;
        if let Some(leg) = &self.leg {
            dist = g.pos.distance(leg.est);
            let run = self.run_m - leg.fix_run_m;
            let share = (c.fix_share * leg.called_m).max(c.fix_min_m);
            if !link {
                // A ping in a dropout buys no fix.
            } else if self.arrived_t.is_some() && g.t - leg.fix_t >= f64::from(c.at_end_s) {
                reason = Some(PingReason::AtEnd);
            } else if run >= share && dist > 3.0 {
                reason = Some(PingReason::Run);
            } else if g.t - leg.fix_t >= f64::from(c.fix_max_age_s) && g.speed.abs() > 0.3 {
                reason = Some(PingReason::Age);
            }
            if reason.is_none()
                && let Some((best, at)) = self.best
                && g.t - at >= f64::from(c.stuck_s)
                && !self.helm.working()
                && dist > 3.0
            {
                self.stats.stuck += 1;
                self.best = Some((best, g.t));
                self.note(format!(
                    "no headway for {:.0} s ({dist:.0} m off)",
                    c.stuck_s
                ));
                reason = Some(PingReason::Stuck);
            }
        }
        if reason == Some(PingReason::Stuck)
            && let Some(leg) = self.leg.as_mut()
            && !leg.stuck
        {
            // Try for the end's depth (a chimney) on the next line.
            leg.stuck = true;
            leg.sent = None;
            self.reestimate(g);
        }
        if reason.is_none()
            && c.look_every_s.is_finite()
            && g.t - self.last_ping_t >= f64::from(c.look_every_s)
        {
            let heading = self
                .leg
                .as_ref()
                .map_or(g.heading, |l| g.pos.bearing_to(l.est));
            let ahead = self
                .helm
                .map()
                .clearance(g.pos, heading, g.depth, g.t as f32, 25.0, 0.0);
            let moving = g.speed.abs() > 0.3;
            let run = self.run_m - self.last_ping_run_m;
            let every = if self.last_ping_sweep {
                c.look_every_sweep_m
            } else {
                c.look_every_m
            };
            if (moving && (ahead.unknown_frac >= c.look_unknown_frac || run >= every))
                || (bumped && c.look_after_impact)
            {
                reason = Some(PingReason::Look);
            }
        }
        let reason = reason?;
        let far = dist > c.sweep_far_m && reason != PingReason::AtEnd;
        let sweep = (reason == PingReason::Stuck && c.sweep_when_stuck) || far;
        let ping = if sweep && g.ready_sweep {
            let aim = self.leg.as_ref().map_or(0.0, |l| {
                turn_deg(g.heading, g.pos.bearing_to(l.est)).clamp(-45.0, 45.0)
            });
            (PingKind::Sweep, (aim.abs() >= 3.0).then_some(aim))
        } else if g.ready_tick {
            (PingKind::Tick, None)
        } else {
            return None;
        };
        self.last_ping_t = g.t;
        self.last_ping_run_m = self.run_m;
        self.last_ping_sweep = ping.0 == PingKind::Sweep;
        self.stats.by_reason[reason as usize] += 1;
        match ping.0 {
            PingKind::Tick => self.stats.ticks += 1,
            PingKind::Sweep => self.stats.sweeps += 1,
        }
        Some(ping)
    }

    /// Feel the hull: a scrape is worth a look, a hurt is not (it may be a
    /// strike) and holds the pings for a while.
    fn feel(&mut self, obs: &Observation, g: &Gauges) {
        let mut newest = self.event_tick;
        for e in &obs.events {
            if e.tick <= self.event_tick {
                continue;
            }
            newest = newest.max(e.tick);
            if let pinger_agent_protocol::GameEventKind::Impact { severity, .. } = &e.kind {
                if *severity == pinger_agent_protocol::ImpactSeverity::Damaging {
                    let until = g.t + f64::from(self.cfg.cadence.after_hurt_s);
                    self.quiet_until_t = self.quiet_until_t.max(until);
                    self.bumped = false;
                } else if g.t >= self.quiet_until_t {
                    self.bumped = true;
                }
            }
        }
        self.event_tick = newest;
    }

    /// Headway, arrival and getting lost.
    fn watch(&mut self, g: &Gauges, dt: f64) {
        let Some(leg) = self.leg.clone() else {
            return;
        };
        let dist = g.pos.distance(leg.est);
        let flying = matches!(self.react.mode(), Mode::Fly) && !self.helm.working();
        match self.best {
            // Dark, leaving or at work, the headway clock stops.
            Some((b, _)) if !flying => self.best = Some((b.min(dist), g.t)),
            Some((b, _)) if dist > b - self.cfg.cadence.stuck_m => {}
            _ => self.best = Some((dist, g.t)),
        }
        let done = self.helm.status() != PolicyStatus::Running;
        if done && self.arrived_t.is_none() {
            self.arrived_t = Some(g.t);
            self.stats.arrivals += 1;
            let why = match self.helm.status() {
                PolicyStatus::Failed(why) => format!(" ({why})"),
                _ => String::new(),
            };
            self.note(format!(
                "at the leg's end as I make it{why}: waiting on Moss"
            ));
        }
        if matches!(self.react.mode(), Mode::Fly) {
            self.leg_fly_s += dt;
        }
        if self.leg_fly_s > f64::from(self.cfg.lost_after_s) {
            let why = format!(
                "lost its way: leg {} ({:?}) called {:.0} s ago ({:.0} s of it flying), {} fixes, the end {:.0} m off as plotted, spread {:.0} m",
                leg.no,
                leg.goal,
                g.t - leg.since_t,
                self.leg_fly_s,
                leg.calls.len(),
                dist,
                leg.spread
            );
            self.stats.lost = true;
            self.fail(why);
        }
    }

    fn drain_notes(&mut self) -> Vec<Request> {
        let mut out = self.helm.drain_notes();
        out.extend(self.notes.drain(..).map(|text| Request::Note { text }));
        out.append(&mut self.react.drain_notes());
        out
    }

    /// Ask for the bottle of air when it runs short (Q326). Moss's legs then
    /// lead to the drone.
    fn call_air(&mut self, obs: &Observation, cmd: &mut PilotCommand) {
        let Some(hud) = &obs.hud else {
            return;
        };
        let callable = hud.cargo.is_some_and(|c| c.air_callable);
        if callable
            && hud.o2_pct < self.cfg.call_air_below_pct
            && self.status == PolicyStatus::Running
        {
            cmd.actions.push(PilotAction::CallAir);
            self.stats.air_calls += 1;
            self.note(format!("calling for air at {:.0} %", hud.o2_pct));
        }
    }

    fn update_cargo(&mut self, obs: &Observation) {
        if let Some(cargo) = obs.hud.as_ref().and_then(|h| h.cargo) {
            if cargo.recorders_aboard > self.stats.recorders_aboard {
                self.note(format!(
                    "recorder aboard ({}/{})",
                    cargo.recorders_aboard, cargo.recorders_total
                ));
            }
            self.stats.recorders_aboard = cargo.recorders_aboard;
            self.stats.recorders_total = cargo.recorders_total;
        }
    }
}

impl Default for Navigator {
    fn default() -> Self {
        Self::new()
    }
}

impl Policy for Navigator {
    fn name(&self) -> &str {
        "navigator"
    }

    fn act(&mut self, obs: &Observation) -> Vec<Request> {
        if self.in_dive && obs.screen == "extraction" {
            if self.status == PolicyStatus::Running {
                self.stats.extracted = true;
                self.status = PolicyStatus::Done;
                self.note("extracted");
            }
            return self.drain_notes();
        }
        let Some(g) = self.helm.sense(obs) else {
            if let Some(why) = dive_over(obs) {
                self.fail(why);
                return self.drain_notes();
            }
            self.boarding += 1;
            if self.boarding > 20 {
                self.fail(format!("could not start a dive (screen {:?})", obs.screen));
            }
            let mut out = self.drain_notes();
            out.extend(crate::policy::enter_dive());
            return out;
        };
        self.in_dive = true;
        if let Some(why) = dive_over(obs) {
            self.fail(why);
        }
        self.record(obs.tick, &g);
        self.feel(obs, &g);
        self.update_cargo(obs);
        let running = self.status == PolicyStatus::Running;
        self.react.hear(obs, g.t, running);
        let quiet = !matches!(self.react.mode(), Mode::Fly);
        if self.was_quiet && !quiet {
            self.quiet_until_t = self
                .quiet_until_t
                .max(g.t + f64::from(self.cfg.cadence.after_dark_s));
        }
        self.was_quiet = quiet;
        if running {
            self.read_guidance(obs, &g);
            self.read_beacon(obs, &g);
            let dt = self.last_t.map_or(0.0, |l| (g.t - l).max(0.0));
            self.watch(&g, dt);
        }
        self.last_t = Some(g.t);
        let step_s = self.cfg.stealth.pilot.step_s;
        let (mut cmd, hold_s) = match self.react.mode() {
            Mode::Dark { .. } => (Reactions::dark(), step_s),
            mode => {
                let mut plan = self.helm.plan(obs, &g);
                plan.ping = None;
                let fleeing = matches!(mode, Mode::Flee { .. });
                if fleeing && self.helm.status() != PolicyStatus::Running {
                    // Leaving, at the end of the leg as plotted: on, not still.
                    plan.heading = Some(g.heading);
                    plan.throttle = self.cfg.stealth.pilot.cruise_throttle;
                }
                if !fleeing && self.status == PolicyStatus::Running {
                    plan.ping = self.choose_ping(obs, &g);
                }
                let hold_s = plan.hold_s;
                (self.helm.command(plan, &g), hold_s)
            }
        };
        self.react.finish(&mut cmd, g.co2);
        self.call_air(obs, &mut cmd);
        let mut out = self.drain_notes();
        out.push(Request::Macro {
            action: MacroAction::Hold {
                pilot: cmd,
                seconds: hold_s,
            },
        });
        out
    }

    fn status(&self) -> PolicyStatus {
        self.status.clone()
    }

    fn progress(&self) -> f64 {
        let leg = self.leg.as_ref().map_or(0.0, |l| {
            let d = self
                .track
                .back()
                .map_or(f32::INFINITY, |p| p.pos.distance(l.est));
            f64::from((1.0 - d / l.called_m.max(10.0)).clamp(0.0, 1.0)) * 0.9
        });
        f64::from(self.stats.legs) + leg + 100.0 * f64::from(self.stats.recorders_aboard)
    }
}

#[cfg(test)]
mod tests {
    use pinger_agent_protocol::{
        CargoFrame, GuidanceFrame, HeardCue, HearingReadout, HudFrame, SonarGauge, SonarReady,
    };

    use super::*;
    use crate::stealthy::PRESENCE;

    /// What the game would call from `fix` for an end at `end` (8 points,
    /// 10 m), as `(bearing, distance)`.
    fn call_of(fix: Xy, end: Xy) -> (u16, u32) {
        let b = fix.bearing_to(end);
        let point = ((b / 45.0).round() as u16 % 8) * 45;
        let d = ((fix.distance(end) / 10.0).round().max(1.0) * 10.0) as u32;
        (point, d)
    }

    fn sighting(fix: Xy, end: Xy) -> Sighting {
        let (b, d) = call_of(fix, end);
        Sighting::call(fix, f32::from(b), d as f32, 8, 10.0)
    }

    #[test]
    fn a_call_is_a_wedge() {
        let s = Sighting::call(Xy::ZERO, 45.0, 100.0, 8, 10.0);
        assert_eq!((s.half_deg, s.min_m, s.max_m), (22.5, 95.0, 105.0));
        assert_eq!(s.miss_m(Xy::from_bearing(45.0, 100.0)), 0.0);
        assert_eq!(s.miss_m(Xy::from_bearing(60.0, 98.0)), 0.0);
        // 10 m outside the range, and well off the bearing.
        assert!((s.miss_m(Xy::from_bearing(45.0, 115.0)) - 10.0).abs() < 1e-3);
        assert!(s.miss_m(Xy::from_bearing(90.0, 100.0)) > 30.0);
        // The shortest call says "within 15 m".
        let near = Sighting::call(Xy::ZERO, 0.0, 10.0, 8, 10.0);
        assert_eq!((near.min_m, near.max_m), (0.0, 15.0));
        assert_eq!(near.miss_m(Xy::new(0.5, 2.0)), 0.0);
    }

    #[test]
    fn one_call_leaves_a_wide_guess_and_two_fixes_pin_the_end() {
        let end = Xy::new(70.0, 95.0); // bearing 36, 118 m
        let first = sighting(Xy::ZERO, end);
        let (one, spread_one) = estimate(&[first]).expect("an estimate");
        assert!((one.bearing_deg() - 45.0).abs() < 3.0, "{one:?}");
        assert!(spread_one > 10.0, "{spread_one}");
        // Halfway there, off to one side: a second call from there.
        let second = sighting(Xy::new(50.0, 40.0), end);
        let (two, spread_two) = estimate(&[first, second]).expect("an estimate");
        assert!(two.distance(end) < 12.0, "{two:?} for {end:?}");
        assert!(two.distance(end) < one.distance(end));
        assert!(
            spread_two < spread_one / 2.0,
            "{spread_two} vs {spread_one}"
        );
    }

    #[test]
    fn sightings_that_disagree_still_give_an_answer() {
        let a = Sighting::call(Xy::ZERO, 0.0, 50.0, 8, 10.0);
        let b = Sighting::call(Xy::ZERO, 180.0, 50.0, 8, 10.0);
        let (p, _) = estimate(&[a, b]).expect("an estimate");
        assert!(p.x.is_finite() && p.y.is_finite());
        assert!(estimate(&[]).is_none());
    }

    fn guidance(
        leg: u32,
        goal: GuidanceGoal,
        bearing: u16,
        dist: u32,
        fix_tick: u64,
    ) -> GuidanceFrame {
        GuidanceFrame {
            leg,
            goal,
            bearing_deg: bearing,
            distance_m: dist,
            depth_m: 100,
            down_m: None,
            fix_tick,
            link: true,
            buoy_mark: None,
            turn_back: false,
            call: format!("LEG {leg}"),
            call_tick: fix_tick,
        }
    }

    /// A dive observation at `t`: at 100 m, `speed` m/s on `heading`, the
    /// sonar charged, hearing `heard`.
    fn obs(
        t: f64,
        speed: f32,
        heading: u16,
        g: Option<GuidanceFrame>,
        heard: &[&str],
    ) -> Observation {
        Observation {
            tick: (t * 60.0).round() as u64,
            time_s: t,
            screen: "dive".into(),
            hud: Some(HudFrame {
                depth_m: 100.0,
                speed_mps: speed,
                heading_deg: heading,
                co2_pct: 0.5,
                sonar: Some(SonarGauge {
                    segments: 10,
                    lit: 10,
                    ready: SonarReady {
                        tick: true,
                        sweep: true,
                    },
                }),
                cargo: Some(CargoFrame {
                    recorders_total: 3,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            guidance: g,
            heard: Some(HearingReadout {
                active: heard
                    .iter()
                    .enumerate()
                    .map(|(i, s)| HeardCue {
                        id: i as u64,
                        signature_id: (*s).into(),
                        level_db: 70,
                        bearing_deg: Some(90),
                        onset_tick: (t * 60.0) as u64,
                        duration_ticks: 1,
                        ..Default::default()
                    })
                    .collect(),
                recent: vec![],
            }),
            ..Default::default()
        }
    }

    fn command(requests: &[Request]) -> PilotCommand {
        requests
            .iter()
            .find_map(|r| match r {
                Request::Macro {
                    action: MacroAction::Hold { pilot, .. },
                } => Some(pilot.clone()),
                _ => None,
            })
            .expect("a hold")
    }

    fn ping(c: &PilotCommand) -> Option<PingKind> {
        c.actions.iter().find_map(|a| match a {
            PilotAction::Ping { kind, .. } => Some(*kind),
            _ => None,
        })
    }

    fn notes(requests: &[Request]) -> Vec<String> {
        requests
            .iter()
            .filter_map(|r| match r {
                Request::Note { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn it_steers_for_the_called_point_and_says_so() {
        let mut nav = Navigator::new();
        let g = guidance(1, GuidanceGoal::Waypoint, 90, 30, 0);
        let out = nav.act(&obs(0.0, 0.0, 0, Some(g), &[]));
        let said = notes(&out).join("\n");
        assert!(said.contains("Moss, leg 1"), "{said}");
        let (est, _) = nav.estimate().expect("an estimate");
        assert!((est.bearing_deg() - 90.0).abs() < 3.0 && (est.length() - 30.0).abs() < 4.0);
        // Facing north, it turns to starboard for the east.
        assert!(command(&out).yaw > 0.2, "{:?}", command(&out));
        assert_eq!(nav.stats().legs, 1);
        assert_eq!(nav.stats().fixes, 1);
    }

    /// Q326: with the air short and the bottle to be had it calls, once, and
    /// goes where Moss then sends it.
    #[test]
    fn it_calls_for_air_when_it_runs_short() {
        let mut nav = Navigator::new();
        let mut act = |t: f64, o2: f32, callable: bool| {
            let g = guidance(1, GuidanceGoal::Waypoint, 0, 100, 0);
            let mut o = obs(t, 0.0, 0, Some(g), &[]);
            let hud = o.hud.as_mut().expect("hud");
            hud.o2_pct = o2;
            hud.cargo.as_mut().expect("cargo").air_callable = callable;
            command(&nav.act(&o))
                .actions
                .contains(&PilotAction::CallAir)
        };
        assert!(!act(0.0, 60.0, true), "plenty left");
        assert!(!act(0.5, 29.0, false), "no link, or no bottle");
        assert!(act(1.0, 29.0, true));
        assert!(!act(1.5, 29.0, false), "it is on its way");
        assert_eq!(nav.stats().air_calls, 1);
    }

    #[test]
    fn it_pings_for_a_fix_after_its_share_of_the_leg_and_reads_the_new_call() {
        let mut nav = Navigator::with_config(NavigatorConfig {
            cadence: Cadence {
                look_every_s: f32::INFINITY,
                ..Cadence::default()
            },
            ..NavigatorConfig::default()
        });
        // North, 100 m: a fix is due after 50 m.
        let mut g = guidance(1, GuidanceGoal::Waypoint, 0, 100, 0);
        let mut t = 0.0;
        let mut pinged_at = None;
        while t < 40.0 {
            let c = command(&nav.act(&obs(t, 2.0, 0, Some(g.clone()), &[])));
            if let Some(kind) = ping(&c) {
                pinged_at = Some((t, kind));
                break;
            }
            t += 0.5;
        }
        let (t, kind) = pinged_at.expect("a ping for a fix");
        assert_eq!(kind, PingKind::Sweep, "the end is far: the long look");
        assert!((24.0..27.0).contains(&t), "after about 50 m at 2 m/s: {t}");
        assert_eq!(nav.stats().by_reason[PingReason::Run as usize], 1);
        // The game fixes the sub at the ping and calls from there.
        g.fix_tick = (t * 60.0) as u64;
        g.distance_m = 50;
        nav.act(&obs(t + 0.5, 2.0, 0, Some(g), &[]));
        assert_eq!(nav.stats().fixes, 2);
        let (est, _) = nav.estimate().expect("an estimate");
        assert!((est.y - 100.0).abs() < 6.0, "{est:?}");
    }

    #[test]
    fn no_pings_while_dark_nor_closer_than_moss_can_call() {
        let mut nav = Navigator::new();
        let g = guidance(1, GuidanceGoal::Waypoint, 0, 200, 0);
        let mut pings = Vec::new();
        let mut t = 0.0;
        while t < 40.0 {
            let heard: &[&str] = if (10.0..20.0).contains(&t) {
                &[PRESENCE]
            } else {
                &[]
            };
            let c = command(&nav.act(&obs(t, 2.0, 0, Some(g.clone()), heard)));
            if ping(&c).is_some() {
                pings.push(t);
            }
            t += 0.5;
        }
        assert!(!pings.is_empty(), "it looks ahead in unknown water");
        for w in pings.windows(2) {
            assert!(w[1] - w[0] >= 4.5, "{pings:?}");
        }
        assert!(
            pings.iter().all(|&p| !(10.0..=35.0).contains(&p)),
            "dark from 10 s, all clear 30 s after: {pings:?}"
        );
        assert_eq!(nav.stealth_stats().darks, 1);
    }

    #[test]
    fn a_dropped_link_buys_no_fix_pings() {
        let mut nav = Navigator::with_config(NavigatorConfig {
            cadence: Cadence {
                look_every_s: f32::INFINITY,
                ..Cadence::default()
            },
            ..NavigatorConfig::default()
        });
        let mut g = guidance(1, GuidanceGoal::Waypoint, 0, 40, 0);
        nav.act(&obs(0.0, 2.0, 0, Some(g.clone()), &[]));
        g.link = false;
        for i in 1..60 {
            let c = command(&nav.act(&obs(f64::from(i) * 0.5, 2.0, 0, Some(g.clone()), &[])));
            assert!(ping(&c).is_none(), "at {} s", f64::from(i) * 0.5);
        }
    }

    #[test]
    fn a_fix_is_read_from_where_the_plot_was_at_its_tick() {
        let mut nav = Navigator::new();
        // The end at (15, 55): north, about 60 m from the start ...
        let g = guidance(1, GuidanceGoal::Waypoint, 0, 60, 0);
        for i in 0..=20 {
            nav.act(&obs(f64::from(i), 1.0, 90, Some(g.clone()), &[]));
        }
        // ... and from a fix taken at 10 s (10 m east), 20 m east now.
        let g = GuidanceFrame { fix_tick: 600, ..g };
        nav.act(&obs(21.0, 1.0, 90, Some(g), &[]));
        let at = nav.track_at(600).expect("the plot at the fix");
        assert!((at.pos.x - 10.0).abs() < 0.6, "{:?}", at.pos);
        let (est, _) = nav.estimate().expect("an estimate");
        assert!(est.distance(Xy::new(15.0, 55.0)) < 12.0, "{est:?}");
        assert_eq!(nav.stats().fixes, 2);
    }

    #[test]
    fn the_goals_beacon_narrows_the_guess_and_another_is_ignored() {
        let mut nav = Navigator::new();
        // The recorder: east, about 30 m. The beacon is heard at 090.
        let g = guidance(1, GuidanceGoal::Recorder, 90, 30, 0);
        nav.act(&obs(0.0, 0.0, 90, Some(g.clone()), &[]));
        let (_, wide) = nav.estimate().expect("an estimate");
        nav.act(&obs(0.5, 0.0, 90, Some(g.clone()), &["recorder.beacon"]));
        let (est, narrow) = nav.estimate().expect("an estimate");
        assert!(narrow < wide, "{narrow} < {wide}");
        assert!(est.y.abs() < 5.0, "{est:?}");
        assert_eq!(nav.stats().beacon_sightings, 1);
        // A recorder called north does not take a beacon heard at 090.
        let mut nav = Navigator::new();
        let g = guidance(1, GuidanceGoal::Recorder, 0, 30, 0);
        nav.act(&obs(0.0, 0.0, 0, Some(g.clone()), &[]));
        nav.act(&obs(0.5, 0.0, 0, Some(g), &["recorder.beacon"]));
        assert_eq!(nav.stats().beacon_sightings, 0);
    }

    #[test]
    fn a_scrape_is_worth_a_look_and_a_hurt_holds_the_pings() {
        use pinger_agent_protocol::{GameEvent, GameEventKind, HullSide, ImpactSeverity};
        let quiet = Cadence {
            look_unknown_frac: 2.0,
            look_every_m: f32::INFINITY,
            look_every_sweep_m: f32::INFINITY,
            ..Cadence::default()
        };
        let hit = |t: f64, severity| {
            let mut o = obs(
                t,
                0.5,
                0,
                Some(guidance(1, GuidanceGoal::Waypoint, 0, 200, 0)),
                &[],
            );
            o.events = vec![GameEvent {
                tick: o.tick,
                kind: GameEventKind::Impact {
                    speed_mps: 1.0,
                    severity,
                    side: HullSide::Bow,
                },
            }];
            o
        };
        for (severity, looks) in [
            (ImpactSeverity::Scrape, true),
            (ImpactSeverity::Damaging, false),
        ] {
            let mut nav = Navigator::with_config(NavigatorConfig {
                cadence: quiet.clone(),
                ..NavigatorConfig::default()
            });
            let g = guidance(1, GuidanceGoal::Waypoint, 0, 200, 0);
            for i in 0..20 {
                let c = command(&nav.act(&obs(f64::from(i) * 0.5, 0.5, 0, Some(g.clone()), &[])));
                assert!(ping(&c).is_none());
            }
            let c = command(&nav.act(&hit(10.0, severity)));
            assert_eq!(ping(&c).is_some(), looks, "{severity:?}");
            // After a hurt, nothing for a while, though the way is unknown.
            if !looks {
                for i in 1..15 {
                    let c = command(&nav.act(&obs(
                        10.0 + f64::from(i) * 0.5,
                        0.5,
                        0,
                        Some(g.clone()),
                        &[],
                    )));
                    assert!(ping(&c).is_none());
                }
            }
        }
    }

    #[test]
    fn it_ends_done_only_on_extraction_with_the_contract() {
        let mut nav = Navigator::new();
        nav.act(&obs(0.0, 0.0, 0, None, &[]));
        nav.act(&Observation {
            screen: "extraction".into(),
            ..Default::default()
        });
        assert_eq!(nav.status(), PolicyStatus::Done);
        assert!(nav.stats().extracted);
        assert!(!nav.goal_met(), "none of 3 aboard");
    }
}

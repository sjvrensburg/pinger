//! `waypoint_pilot`: flies a [`Briefing`] from the fair channel only (P2-16).
//!
//! # What it perceives
//! The cockpit gauges (compass, speed log, depth, trim, sonar ready lamps),
//! the fathometer (ceiling and floor straight above and below, vertical
//! speed, proximity warnings), the scope (green active-slice returns, amber
//! ghost contours), and felt impacts. Never the oracle, never coordinates.
//!
//! # How it navigates
//! * **Dead reckoning** ([`DeadReckoner`]): speed log along compass heading,
//!   from the start of the briefing. The briefing's legs become waypoints in
//!   that frame.
//! * **Occupancy map** ([`OccupancyMap`]): every observation's scope is read
//!   into a per-depth-band grid (rock / water / unknown). Before committing
//!   to a heading the pilot looks along it in the map and turns toward the
//!   clearest heading near the one it wants; it slows down where rock is
//!   close ahead.
//! * **Pings**: a Sweep, aimed where it wants to go, whenever what lies ahead
//!   is uncertain (unknown in the map, or the last look is old, far behind,
//!   or at another depth) and the Sweep ready lamp is lit. It never pings on
//!   an unlit lamp. A Tick to find a shaft's rim, and Ticks to stay centred in
//!   it (the rim look was a Pulse until Q258 dropped it).
//! * **Depth**: the target depth (the briefing's, interpolated along
//!   passages) is clamped to stay [`PilotConfig::depth_margin_m`] off the
//!   fathometer's ceiling and floor, then held with the trim lever on the
//!   depth predicted from the vertical speed; flood or blow for big changes,
//!   retrim when neutral drifts.
//! * **Shafts**: at the charted shaft position it stops, pings (a Tick), and fits a
//!   circle to the amber rim contour below (the hole's ghost outline); the
//!   offset of that circle from where the plot puts the shaft is a **fix**
//!   that corrects the plot. It confirms the hole with the fathometer (the
//!   floor drops away), centres over it, and sinks through, keeping centred
//!   with Tick returns from the shaft wall.
//!   A spot it cannot reach is not waited for: it looks from where it is, takes
//!   back the fix that sent it there, and searches on round the charted point
//!   until the fathometer shows the hole.
//! * **Impacts**: back off from the side that hit and mark the rock in the map.

use pinger_agent_protocol::{
    AirLamp, ArmLamp, GameEventKind, HudFrame, HullSide, ImpactSeverity, MacroAction, ObsConfig,
    Observation, PilotAction, PilotCommand, PingKind, Request, SalientEvent, TrimSetting,
};

use crate::briefing::{Briefing, LegKind, LegTask, Waypoint};
use crate::geom::{Track, Xy, turn_deg, wrap_deg};
use crate::look::ScopeLook;
use crate::map::{MapConfig, OccupancyMap, Plane, ScopeView, fit_circle_robust};
use crate::nav::DeadReckoner;
use crate::policy::{Policy, PolicyStatus, enter_dive};
use crate::runner::{RunConfig, RunLimits};

/// The pilot's knobs.
#[derive(Debug, Clone, PartialEq)]
pub struct PilotConfig {
    /// Game seconds per decision (one `hold` macro).
    pub step_s: f32,
    /// Throttle in open water (below the cavitation threshold, 0.8).
    pub cruise_throttle: f32,
    /// Throttle when the way ahead is not known.
    pub cautious_throttle: f32,
    /// Most throttle it ever asks for (`0.8` keeps below cavitation; `1.0`
    /// cavitates).
    pub max_throttle: f32,
    /// The ping it looks ahead with: a Sweep aimed where it wants to go
    /// (`waypoint_pilot`, `reckless`) or a Tick (`cautious`).
    pub look_ping: PingKind,
    /// A transit leg is done within this distance of its end, metres.
    pub arrive_m: f32,
    /// Stop this close to a shaft's mouth before looking for it, metres.
    pub shaft_arrive_m: f32,
    /// Ping again after this many seconds ...
    pub sweep_every_s: f32,
    /// ... or this many metres ...
    pub sweep_every_m: f32,
    /// ... but never more often than this, seconds.
    pub sweep_min_gap_s: f32,
    /// Keep at least this far off the fathometer's ceiling and floor, metres.
    pub depth_margin_m: f32,
    /// Trim dead band on the predicted depth error, metres.
    pub depth_deadband_m: f32,
    /// Depth prediction lead (`depth + v_z · lead`), seconds.
    pub vz_lead_s: f32,
    /// Flood or blow when this far from the target depth, metres ...
    pub flood_blow_err_m: f32,
    /// ... at most once per this many seconds.
    pub flood_blow_every_s: f32,
    /// Steer back onto a passage's centre line at this many degrees per
    /// metre off it ...
    pub line_gain_deg_per_m: f32,
    /// ... up to this many degrees.
    pub line_max_deg: f32,
    /// Hull half-beam plus margin used when looking for rock, metres.
    pub inflate_m: f32,
    /// Fix tolerance: a shaft rim fit is accepted within this many metres of
    /// the plotted shaft.
    pub fix_max_m: f32,
    /// How long the scope stays on the long range after a sweep in open
    /// water, game seconds (Q298, [`crate::look`]); 0: never, the close view
    /// throughout.
    pub look_out_s: f32,
    /// Open water for that look out: no rock known within this many metres.
    pub cavern_m: f32,
    /// Occupancy map settings.
    pub map: MapConfig,
}

impl Default for PilotConfig {
    fn default() -> Self {
        Self {
            step_s: 0.5,
            cruise_throttle: 0.75,
            cautious_throttle: 0.4,
            max_throttle: 0.8,
            look_ping: PingKind::Sweep,
            arrive_m: 6.0,
            shaft_arrive_m: 2.5,
            sweep_every_s: 6.0,
            sweep_every_m: 12.0,
            sweep_min_gap_s: 3.0,
            depth_margin_m: 4.0,
            depth_deadband_m: 1.0,
            vz_lead_s: 2.5,
            flood_blow_err_m: 12.0,
            flood_blow_every_s: 15.0,
            line_gain_deg_per_m: 5.0,
            line_max_deg: 35.0,
            inflate_m: 2.0,
            fix_max_m: 9.0,
            look_out_s: 5.0,
            cavern_m: 30.0,
            map: MapConfig::default(),
        }
    }
}

/// What the pilot is doing within a leg.
#[derive(Debug, Clone, PartialEq)]
enum Mode {
    /// Following a transit or passage leg.
    Cruise,
    /// At a shaft's charted position: look for its rim.
    Locate {
        /// When the look-around Tick went out.
        pinged_s: Option<f64>,
        /// Amber rim points seen since.
        points: Vec<Xy>,
        /// Where to look from: an index into [`SEARCH`].
        search: usize,
    },
    /// Over the shaft: centre on it.
    Centre {
        /// Attempts so far (from Locate).
        search: usize,
    },
    /// Sinking or rising through the shaft.
    Shaft {
        /// Flood/blow already used.
        kicked: bool,
        /// Looks taken before it went in.
        search: usize,
    },
    /// At the end of a leg with a [`LegTask`]: the arm or the dock.
    Work {
        /// Where to try from: an index into [`SEARCH`].
        search: usize,
        /// When it got to that spot and found nothing, seconds.
        waited_since_s: Option<f64>,
    },
}

/// A transit or passage leg is steep when its depth change is more than
/// its run and more than this, metres ...
const STEEP_MIN_M: f32 = 6.0;
/// ... and then it ends within this of its charted depth, metres.
const STEEP_DEPTH_TOL_M: f32 = 3.0;

/// How long to wait at a spot for the cargo panel before trying the next,
/// seconds.
const WORK_WAIT_S: f64 = 2.0;

/// No nearer what a shaft's step wants for this long, seconds: it is stuck.
const STUCK_S: f32 = 12.0;
/// "Nearer" is this much, metres.
const STUCK_GAIN_M: f32 = 1.0;
/// Held up this near a shaft's end, metres, it is through.
const SHAFT_END_M: f32 = 5.0;

/// Offsets (bearing, metres) from the plotted shaft to look from when the
/// first look finds nothing.
const SEARCH: [(f32, f32); 9] = [
    (0.0, 0.0),
    (0.0, 7.0),
    (90.0, 7.0),
    (180.0, 7.0),
    (270.0, 7.0),
    (45.0, 12.0),
    (135.0, 12.0),
    (225.0, 12.0),
    (315.0, 12.0),
];

/// The step of a shaft it is at, and whether that gets anywhere.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct ShaftWatch {
    /// The leg, the step ([`WaypointPilot::shaft`]'s modes) and the look.
    step: (usize, u8, usize),
    /// The nearest it has been to what the step wants, metres.
    best_m: f32,
    /// Seconds of flying since it was that near.
    since_s: f32,
    last_t: Option<f64>,
}

impl ShaftWatch {
    /// Whether the sub, `left_m` from what `step` wants, has come no nearer
    /// for [`STUCK_S`]. A new step starts the clock again, and time in which
    /// the pilot did not decide (dark, waiting) does not count.
    fn stuck(&mut self, step: (usize, u8, usize), left_m: f32, t: f64) -> bool {
        if self.step != step || self.last_t.is_none() {
            *self = Self {
                step,
                best_m: left_m,
                since_s: 0.0,
                last_t: Some(t),
            };
            return false;
        }
        let dt = self.last_t.map_or(0.0, |l| (t - l) as f32);
        self.last_t = Some(t);
        if left_m < self.best_m - STUCK_GAIN_M {
            self.best_m = left_m;
            self.since_s = 0.0;
        } else if dt <= 1.0 {
            self.since_s += dt;
        }
        self.since_s >= STUCK_S
    }
}

/// A short manoeuvre after a hull impact.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Recovery {
    until_s: f64,
    throttle: Option<f32>,
    yaw: f32,
    depth_bias_m: f32,
}

/// Counters for reports.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PilotStats {
    /// Landmark fixes applied to the plot.
    pub fixes: u32,
    /// Sum of the fix corrections, metres (how far the plot had drifted).
    pub fix_correction_m: f32,
    /// Impacts handled.
    pub impacts: u32,
    /// Times it was stuck in a shaft and searched on.
    pub unsticks: u32,
    /// Floods and blows.
    pub flood_blows: u32,
    /// Retrims.
    pub retrims: u32,
    /// Recorders aboard, as the cargo panel last showed.
    pub recorders_aboard: u8,
    /// Recorders the contract asks for, as the cargo panel shows.
    pub recorders_total: u8,
    /// Times it sped up to leave the dock (the dock was counting down
    /// before the route's end).
    pub dock_escapes: u32,
    /// The dive ended in extraction.
    pub extracted: bool,
}

/// What one decision asks for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Plan {
    pub(crate) heading: Option<f32>,
    pub(crate) throttle: f32,
    pub(crate) depth: f32,
    pub(crate) ping: Option<(PingKind, Option<f32>)>,
    pub(crate) hold_s: f32,
}

/// The gauges read this decision.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gauges {
    pub(crate) t: f64,
    pub(crate) pos: Xy,
    pub(crate) depth: f32,
    /// The hull's depth rating on the gauge, metres (below it the hull
    /// creaks).
    pub(crate) rating: f32,
    /// Cabin CO2 on the gauge, percent.
    pub(crate) co2: f32,
    pub(crate) heading: f32,
    pub(crate) speed: f32,
    pub(crate) vz: f32,
    pub(crate) ceiling: Option<f32>,
    pub(crate) floor: Option<f32>,
    pub(crate) floor_warning: bool,
    pub(crate) ceiling_warning: bool,
    pub(crate) ready_tick: bool,
    pub(crate) ready_sweep: bool,
    /// The scope's range on the gauge, metres (`None`: not shown).
    pub(crate) scope_range_m: Option<u16>,
}

/// The waypoint pilot. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct WaypointPilot {
    cfg: PilotConfig,
    briefing: Briefing,
    route: Vec<Waypoint>,
    leg: usize,
    mode: Mode,
    leg_initial: f32,
    status: PolicyStatus,
    progress: f64,
    dr: DeadReckoner,
    map: OccupancyMap,
    last_heading: Option<(f64, f32)>,
    yaw_rate: f32,
    trim: TrimSetting,
    last_flood_blow_s: f64,
    look: ScopeLook,
    last_retrim_s: f64,
    last_sweep: Option<(f64, Xy, i32)>,
    last_tick_s: f64,
    last_event_tick: u64,
    recovery: Option<Recovery>,
    shaft_watch: ShaftWatch,
    /// The last fix on a shaft's rim, taken back if it led into rock.
    rim_fix: Xy,
    /// It did, on this leg.
    rim_failed: bool,
    /// Recorders aboard when the leg being flown began.
    aboard_at_leg: u8,
    /// This decision's command is the arm's: levers at rest, `Manipulator`
    /// if set to `Some(true)`, nothing else (anything more cancels the arm).
    still: Option<bool>,
    /// The dock is counting down and the route is not at its end: keep
    /// moving, or the dive ends here with what is aboard.
    leave_dock: bool,
    boarding: u32,
    notes: Vec<String>,
    stats: PilotStats,
    started: bool,
    /// A helm for another bot ([`helm`](Self::helm)): no briefing, one leg
    /// at a time from [`set_leg`](Self::set_leg), no looks of its own.
    helm: bool,
}

impl WaypointPilot {
    /// A pilot for `briefing` with default settings.
    pub fn new(briefing: Briefing) -> Self {
        Self::with_config(briefing, PilotConfig::default())
    }

    /// A pilot for `briefing` with `cfg`.
    pub fn with_config(briefing: Briefing, cfg: PilotConfig) -> Self {
        let route = briefing.waypoints();
        Self {
            map: OccupancyMap::new(cfg.map),
            cfg,
            briefing,
            route,
            leg: 0,
            mode: Mode::Cruise,
            leg_initial: 1.0,
            status: PolicyStatus::Running,
            progress: 0.0,
            dr: DeadReckoner::new(),
            last_heading: None,
            yaw_rate: 0.0,
            trim: TrimSetting::Neutral,
            last_flood_blow_s: f64::NEG_INFINITY,
            look: ScopeLook::default(),
            last_retrim_s: f64::NEG_INFINITY,
            last_sweep: None,
            last_tick_s: f64::NEG_INFINITY,
            last_event_tick: 0,
            recovery: None,
            shaft_watch: ShaftWatch::default(),
            rim_fix: Xy::default(),
            rim_failed: false,
            aboard_at_leg: 0,
            still: None,
            leave_dock: false,
            boarding: 0,
            notes: Vec::new(),
            stats: PilotStats::default(),
            started: false,
            helm: false,
        }
    }

    /// A helm for a bot that works out its own legs (the
    /// [`Navigator`](crate::Navigator)): no briefing, no route until
    /// [`set_leg`](Self::set_leg) gives it one, and no pings of its own (the
    /// bot decides those). It flies a leg as the pilot flies a briefing's
    /// (the plot, the map, depth, the arm and the dock) and, at the leg's
    /// end, reports [`PolicyStatus::Done`] and holds still until it is given
    /// the next.
    pub(crate) fn helm(cfg: PilotConfig) -> Self {
        let mut p = Self::with_config(
            Briefing {
                name: "helm".into(),
                start: String::new(),
                start_depth_m: 0.0,
                thermoclines_m: Vec::new(),
                legs: Vec::new(),
            },
            cfg,
        );
        p.started = true;
        p.helm = true;
        p
    }

    /// Fly `wp` next, from where the sub is (a helm's new leg, or a better
    /// guess at the same one). The pilot runs again if it was done or had
    /// given up. A leg with the same task as one being worked keeps the
    /// work going (the search starts again round the new point).
    pub(crate) fn set_leg(&mut self, wp: Waypoint, g: &Gauges) {
        let same_work = matches!(self.mode, Mode::Work { .. })
            && self.status == PolicyStatus::Running
            && self.route.get(self.leg).map(|w| w.leg.task) == Some(wp.leg.task);
        if !same_work {
            self.mode = Mode::Cruise;
            self.aboard_at_leg = self.stats.recorders_aboard;
        } else if let Mode::Work { waited_since_s, .. } = &mut self.mode {
            *waited_since_s = None;
        }
        self.leg_initial = g.pos.distance(wp.to).max(1.0);
        self.route = vec![wp];
        self.leg = 0;
        self.status = PolicyStatus::Running;
    }

    /// The command this decision is the arm's or the dock's: the levers at
    /// rest and no action but the arm (any other cancels the arm).
    pub(crate) fn holding_still(&self) -> bool {
        self.still.is_some()
    }

    /// Working at a leg's end (the arm or the dock), not flying to it.
    pub(crate) fn working(&self) -> bool {
        matches!(self.mode, Mode::Work { .. })
    }

    /// The dock is counting down with the route not at its end.
    pub(crate) fn leaving_dock(&self) -> bool {
        self.leave_dock
    }

    /// The run settings this pilot is made for: scope and fathometer trace
    /// on, macros interrupted only by impacts and screen changes (warnings
    /// are read from the gauges instead), seed `seed`.
    pub fn run_config(seed: u64) -> RunConfig {
        RunConfig {
            seed: Some(seed),
            obs: ObsConfig {
                scope: true,
                scope_png: false,
                screenshot: false,
                fathometer_trace: true,
                recent_events_s: 5.0,
                max_events: 32,
                // It flies by pings and the fathometer, not the sweep (P2-18).
                passive_dots: false,
                // A fair-channel bot: no oracle data at all.
                oracle_nav: false,
            },
            salient: vec![SalientEvent::Impact, SalientEvent::ScreenChanged],
            limits: RunLimits {
                max_game_s: 1500.0,
                stall_s: 120.0,
                max_hull_loss_pct: 25.0,
                max_idle_batches: 50,
            },
            ..RunConfig::default()
        }
    }

    /// The occupancy map so far.
    pub fn map(&self) -> &OccupancyMap {
        &self.map
    }

    /// Where the plot puts the sub (bot frame).
    pub fn position(&self) -> Xy {
        self.dr.position()
    }

    /// Index of the leg being flown (`legs.len()` when done).
    pub fn leg(&self) -> usize {
        self.leg
    }

    /// Counters.
    pub fn stats(&self) -> PilotStats {
        self.stats
    }

    /// Whether it did what the briefing asks: the route flown to its end,
    /// and for a contract ([`Briefing::is_contract`]) extracted with every
    /// recorder aboard (docking with fewer ends the dive too).
    pub fn goal_met(&self) -> bool {
        self.status == PolicyStatus::Done
            && (!self.briefing.is_contract()
                || (self.stats.extracted
                    && self.stats.recorders_aboard >= self.stats.recorders_total))
    }

    /// The briefing being flown.
    pub fn briefing(&self) -> &Briefing {
        &self.briefing
    }

    /// The pilot's configuration.
    pub fn config(&self) -> &PilotConfig {
        &self.cfg
    }

    /// The briefing's legs as waypoints in the bot's frame.
    pub fn route(&self) -> &[Waypoint] {
        &self.route
    }

    /// Leave a note for the replay (sent with the next requests).
    pub(crate) fn note(&mut self, text: impl Into<String>) {
        self.notes.push(text.into());
    }

    /// The notes not yet sent, as `note` requests.
    pub(crate) fn drain_notes(&mut self) -> Vec<Request> {
        self.notes
            .drain(..)
            .map(|text| Request::Note { text })
            .collect()
    }

    fn start_leg(&mut self, i: usize, g: &Gauges) {
        self.leg = i;
        let Some(wp) = self.route.get(i) else {
            self.status = PolicyStatus::Done;
            self.progress = self.route.len() as f64;
            if !self.helm {
                self.note("route complete");
            }
            return;
        };
        let leg = wp.leg.clone();
        self.rim_fix = Xy::default();
        self.rim_failed = false;
        self.aboard_at_leg = self.stats.recorders_aboard;
        self.mode = match leg.kind {
            LegKind::Shaft => Mode::Locate {
                pinged_s: None,
                points: Vec::new(),
                search: 0,
            },
            _ => Mode::Cruise,
        };
        self.leg_initial = match leg.kind {
            LegKind::Shaft => (leg.depth_m - g.depth).abs().max(1.0),
            _ => g.pos.distance(wp.to).max(1.0),
        };
        self.progress = self.progress.max(i as f64);
        let pos = g.pos;
        self.note(format!(
            "leg {}/{} {}: {:?} {:03.0} deg {:.0} m to {:.0} m (plot at {:.0},{:.0}, {:.1} m)",
            i + 1,
            self.route.len(),
            leg.name,
            leg.kind,
            leg.bearing_deg,
            leg.distance_m,
            leg.depth_m,
            pos.x,
            pos.y,
            g.depth
        ));
    }

    pub(crate) fn next_leg(&mut self, g: &Gauges) {
        if let Some(c) = self
            .route
            .get(self.leg)
            .and_then(|w| w.leg.arrives_in.clone())
        {
            self.note(format!("arrived in {c}"));
        }
        self.start_leg(self.leg + 1, g);
    }

    /// Leg progress in `[0, 1]` from a remaining amount.
    fn leg_fraction(&mut self, remaining: f32) {
        let f = (1.0 - remaining / self.leg_initial).clamp(0.0, 1.0);
        self.progress = self.progress.max(self.leg as f64 + f64::from(f) * 0.99);
    }

    fn read_gauges(&mut self, obs: &Observation, hud: &HudFrame) -> Gauges {
        let t = obs.time_s;
        let heading = f32::from(hud.heading_deg);
        self.dr.update(t, hud.speed_mps, heading);
        if let Some((t0, h0)) = self.last_heading {
            let dt = (t - t0) as f32;
            if dt > 1e-3 {
                self.yaw_rate = turn_deg(h0, heading) / dt;
            }
        }
        self.last_heading = Some((t, heading));
        let fath = obs.fathometer.as_ref();
        let last = fath.and_then(|f| f.trace.last());
        let ready = hud.sonar.map(|s| s.ready).unwrap_or_default();
        Gauges {
            t,
            pos: self.dr.position(),
            depth: hud.depth_m,
            rating: hud.depth_rating_m,
            co2: hud.co2_pct,
            heading,
            speed: hud.speed_mps,
            vz: fath.map_or(0.0, |f| f.v_z_mps),
            ceiling: last.and_then(|s| s.ceiling_m),
            floor: last.and_then(|s| s.floor_m),
            floor_warning: fath.is_some_and(|f| f.floor_warning),
            ceiling_warning: fath.is_some_and(|f| f.ceiling_warning),
            ready_tick: ready.tick,
            ready_sweep: ready.sweep,
            scope_range_m: hud.scope_range_m,
        }
    }

    /// `want` kept [`PilotConfig::depth_margin_m`] off the fathometer's rock.
    fn clamp_depth(&self, want: f32, g: &Gauges) -> f32 {
        let m = self.cfg.depth_margin_m;
        match (g.ceiling, g.floor) {
            (Some(c), Some(f)) => {
                let m = m.min(((f - c) / 2.0 - 0.5).max(0.0));
                let (lo, hi) = (c + m, f - m);
                if lo > hi {
                    (c + f) / 2.0
                } else {
                    want.clamp(lo, hi)
                }
            }
            (Some(c), None) => want.max(c + m),
            (None, Some(f)) => want.min(f - m),
            (None, None) => want,
        }
    }

    fn handle_events(&mut self, obs: &Observation, g: &Gauges) {
        let mut newest = self.last_event_tick;
        let mut hits = Vec::new();
        for e in &obs.events {
            if e.tick <= self.last_event_tick {
                continue;
            }
            newest = newest.max(e.tick);
            if let GameEventKind::Impact {
                speed_mps,
                severity,
                side,
            } = &e.kind
            {
                hits.push((*speed_mps, *severity, *side));
            }
        }
        self.last_event_tick = newest;
        for (speed, severity, side) in hits {
            self.stats.impacts += 1;
            let ahead = |deg: f32| g.pos + Xy::from_bearing(g.heading + deg, 4.0);
            let rec = match side {
                HullSide::Bow => {
                    self.map.mark_wall(ahead(0.0), g.depth, g.t as f32);
                    Recovery {
                        until_s: g.t + 1.5,
                        throttle: Some(-0.35),
                        yaw: 0.0,
                        depth_bias_m: 0.0,
                    }
                }
                HullSide::Stern => {
                    self.map.mark_wall(ahead(180.0), g.depth, g.t as f32);
                    Recovery {
                        until_s: g.t + 1.0,
                        throttle: Some(0.3),
                        yaw: 0.0,
                        depth_bias_m: 0.0,
                    }
                }
                HullSide::Port => {
                    self.map.mark_wall(ahead(-90.0), g.depth, g.t as f32);
                    Recovery {
                        until_s: g.t + 1.0,
                        throttle: None,
                        yaw: 0.4,
                        depth_bias_m: 0.0,
                    }
                }
                HullSide::Starboard => {
                    self.map.mark_wall(ahead(90.0), g.depth, g.t as f32);
                    Recovery {
                        until_s: g.t + 1.0,
                        throttle: None,
                        yaw: -0.4,
                        depth_bias_m: 0.0,
                    }
                }
                HullSide::Keel => Recovery {
                    until_s: g.t + 5.0,
                    throttle: None,
                    yaw: 0.0,
                    depth_bias_m: -3.0,
                },
                HullSide::Top => Recovery {
                    until_s: g.t + 5.0,
                    throttle: None,
                    yaw: 0.0,
                    depth_bias_m: 3.0,
                },
            };
            if severity == ImpactSeverity::Damaging {
                self.note(format!(
                    "hit rock hard ({side:?}, {speed:.1} m/s): backing off"
                ));
            }
            self.recovery = Some(rec);
        }
    }

    /// The clearest heading within `max_dev` of `want`, looking `look_m`.
    /// The distance to the nearest rock the map knows round the sub, metres,
    /// looking `cavern_m` far (that much when none is known).
    fn room_m(&self, g: &Gauges) -> f32 {
        (0..8)
            .map(|k| {
                self.map
                    .clearance(
                        g.pos,
                        k as f32 * 45.0,
                        g.depth,
                        g.t as f32,
                        self.cfg.cavern_m,
                        0.0,
                    )
                    .free_m
            })
            .fold(self.cfg.cavern_m, f32::min)
    }

    fn avoid(&self, want: f32, g: &Gauges, look_m: f32, max_dev: f32) -> f32 {
        let t = g.t as f32;
        let free = |h: f32| {
            self.map
                .clearance(g.pos, h, g.depth, t, look_m, self.cfg.inflate_m)
                .free_m
        };
        if free(want) >= look_m - 0.01 {
            return want;
        }
        let mut best = want;
        let mut best_score = f32::NEG_INFINITY;
        let mut dev = 0.0;
        while dev <= max_dev + 0.01 {
            for h in [wrap_deg(want + dev), wrap_deg(want - dev)] {
                let score = free(h) / look_m - 0.5 * dev / max_dev.max(1.0);
                if score > best_score + 1e-4 {
                    best_score = score;
                    best = h;
                }
            }
            dev += 5.0;
        }
        best
    }

    /// Steer to `target` and stop on it (shafts). Returns heading and throttle.
    pub(crate) fn station_keep(&self, target: Xy, tol_m: f32, g: &Gauges) -> (Option<f32>, f32) {
        let d = g.pos.distance(target);
        let brake = (-0.8 * g.speed).clamp(-0.4, 0.4);
        if d < tol_m {
            return (None, brake);
        }
        let b = g.pos.bearing_to(target);
        let err = turn_deg(g.heading, b);
        if err.abs() > 110.0 && d < 10.0 {
            // Behind and close: back onto it.
            let h = wrap_deg(b + 180.0);
            let power = (-0.07 * d - 0.5 * g.speed).clamp(-0.4, 0.4);
            return (
                Some(h),
                if turn_deg(g.heading, h).abs() > 25.0 {
                    brake
                } else {
                    power
                },
            );
        }
        if err.abs() > 25.0 {
            return (Some(b), brake);
        }
        (Some(b), (0.07 * d - 0.5 * g.speed).clamp(-0.4, 0.4))
    }

    /// Whether the scene ahead is uncertain enough to sweep, and the ping.
    fn maybe_sweep(&mut self, heading_cmd: f32, g: &Gauges) -> Option<(PingKind, Option<f32>)> {
        let band = self.map.band(g.depth);
        let since = self
            .last_sweep
            .map(|(t, p, b)| (g.t - t, g.pos.distance(p), b));
        let ahead = self
            .map
            .clearance(g.pos, heading_cmd, g.depth, g.t as f32, 25.0, 0.0);
        let uncertain = match since {
            None => true,
            Some((dt, dist, b)) => {
                dt > f64::from(self.cfg.sweep_every_s)
                    || dist > self.cfg.sweep_every_m
                    || b != band
                    || ahead.unknown_frac > 0.5
            }
        };
        let gap_ok = since.is_none_or(|(dt, ..)| dt >= f64::from(self.cfg.sweep_min_gap_s));
        let ready = match self.cfg.look_ping {
            PingKind::Tick => g.ready_tick,
            PingKind::Sweep => g.ready_sweep,
        };
        if uncertain && gap_ok && ready && !self.helm {
            self.last_sweep = Some((g.t, g.pos, band));
            if self.cfg.look_ping != PingKind::Sweep {
                return Some((self.cfg.look_ping, None));
            }
            let aim = turn_deg(g.heading, heading_cmd).clamp(-45.0, 45.0);
            return Some((PingKind::Sweep, (aim.abs() >= 3.0).then_some(aim)));
        }
        None
    }

    fn cruise(&mut self, wp: &Waypoint, stop_at_end: bool, g: &Gauges) -> Plan {
        let track = Track {
            from: wp.from,
            to: wp.to,
        };
        let len = track.length();
        let along = track.along(g.pos);
        let dist = g.pos.distance(wp.to);
        self.leg_fraction(dist);
        let passage = wp.leg.kind == LegKind::Passage;

        let arrived = if stop_at_end {
            dist < self.cfg.shaft_arrive_m && g.speed.abs() < 0.3
        } else if passage {
            along >= len - 2.0 || dist < self.cfg.arrive_m
        } else {
            dist < self.cfg.arrive_m || along >= len
        };
        // A leg that drops or climbs further than it runs (the foot of a
        // chimney into a chamber) is not done until its depth is reached:
        // hold over its end and sink or rise there.
        let steep = (wp.leg.depth_m - wp.from_depth_m).abs() > len.max(STEEP_MIN_M);
        let end_depth = self.clamp_depth(wp.leg.depth_m, g);
        let at_depth = (g.depth - end_depth).abs() < STEEP_DEPTH_TOL_M;
        if steep && !at_depth && (arrived || dist < self.cfg.arrive_m) {
            let (heading, throttle) = self.station_keep(wp.to, 2.0, g);
            return Plan {
                heading,
                throttle,
                depth: end_depth,
                ping: self.maybe_sweep(g.heading, g),
                hold_s: 0.25,
            };
        }
        if arrived {
            if wp.leg.task.is_some() {
                self.mode = Mode::Work {
                    search: 0,
                    waited_since_s: None,
                };
            } else {
                self.next_leg(g);
            }
        }

        // A helm's leg is a guess at where the way goes, not a charted
        // line: no line keeping, and room to turn round rock.
        let keep_line = passage && !self.helm;
        let goal = if keep_line && len - along > 10.0 {
            let cross = track.cross(g.pos);
            let corr = (cross * self.cfg.line_gain_deg_per_m)
                .clamp(-self.cfg.line_max_deg, self.cfg.line_max_deg);
            wrap_deg(track.bearing_deg() - corr)
        } else if dist > 1.0 {
            g.pos.bearing_to(wp.to)
        } else {
            g.heading
        };
        let frac = if len > 1.0 {
            (along / len).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let ahead = self.map.clearance(
            g.pos,
            g.heading,
            g.depth,
            g.t as f32,
            20.0,
            self.cfg.inflate_m - 0.5,
        );
        // A helm's guessed line is no chart: with rock close ahead on a leg
        // that climbs or drops, the way on is likely up or down (a
        // chimney), so it goes for the leg's depth first.
        let blocked = self.helm && ahead.free_m < 6.0;
        let want_depth = if passage && !blocked {
            wp.from_depth_m + (wp.leg.depth_m - wp.from_depth_m) * frac
        } else {
            wp.leg.depth_m
        };
        let depth = self.clamp_depth(want_depth, g);

        let look = dist.clamp(8.0, 30.0);
        let max_dev = if keep_line { 20.0 } else { 60.0 };
        let heading = self.avoid(goal, g, look, max_dev);

        let mut throttle = self.cfg.cruise_throttle;
        let herr = turn_deg(g.heading, heading).abs();
        if herr > 60.0 {
            throttle = 0.0;
        } else if herr > 25.0 {
            throttle = throttle.min(0.3);
        }
        if ahead.free_m < 5.0 {
            throttle = throttle.min(0.1);
        } else if ahead.free_m < 10.0 {
            throttle = throttle.min(0.3);
        } else if ahead.free_m < 16.0 {
            throttle = throttle.min(0.5);
        }
        let dz = (g.depth - depth).abs();
        if dz > 6.0 {
            throttle = throttle.min(0.15);
        } else if dz > 3.0 {
            throttle = throttle.min(0.4);
        }
        let ping = self.maybe_sweep(heading, g);
        if ping.is_none() && ahead.unknown_frac > 0.6 {
            throttle = throttle.min(self.cfg.cautious_throttle);
        }
        if stop_at_end && dist < 25.0 {
            // Come to a stop on the end point.
            let (h, power) = self.station_keep(wp.to, self.cfg.shaft_arrive_m * 0.6, g);
            let v_want = (0.15 * dist).clamp(0.3, 2.0);
            let power = if dist < 6.0 {
                power
            } else {
                (0.2 * v_want + 0.4 * (v_want - g.speed)).clamp(-0.4, throttle)
            };
            // A helm comes in round rock the map shows (its end is a guess,
            // and may lie behind a corner): straight at it only at the
            // last few metres. (The briefed pilot's way in is charted.)
            let heading = if self.helm && dist >= 6.0 {
                Some(heading)
            } else {
                h.or(Some(heading))
            };
            return Plan {
                heading,
                throttle: power,
                depth,
                ping,
                hold_s: 0.25,
            };
        }
        Plan {
            heading: Some(heading),
            throttle,
            depth,
            ping,
            hold_s: if herr > 20.0 { 0.25 } else { self.cfg.step_s },
        }
    }

    fn shaft(&mut self, wp: &Waypoint, obs: &Observation, g: &Gauges) -> Plan {
        let centre = wp.to;
        let radius = wp.leg.radius_m.unwrap_or(10.0);
        let down = wp.leg.depth_m > wp.from_depth_m;
        let hold_depth = self.clamp_depth(wp.from_depth_m, g);
        let leg = self.leg;
        let mode = std::mem::replace(&mut self.mode, Mode::Cruise);
        let (mode, plan) = match mode {
            Mode::Locate {
                pinged_s,
                mut points,
                search,
            } => {
                let (b, r) = SEARCH[search.min(SEARCH.len() - 1)];
                let spot = centre + Xy::from_bearing(b, r);
                let (heading, throttle) = self.station_keep(spot, 2.0, g);
                let mut plan = Plan {
                    heading,
                    throttle,
                    depth: hold_depth,
                    ping: None,
                    hold_s: 0.25,
                };
                match pinged_s {
                    // Searching, the hole itself ends the search.
                    None if search > 0
                        && g.pos.distance(centre) < radius + 6.0
                        && self.opens_ahead(down, g) =>
                    {
                        self.note("the fathometer shows the hole");
                        self.fix(centre - g.pos, "fathometer hole");
                        (Mode::Centre { search }, plan)
                    }
                    None => {
                        let off = g.pos.distance(spot);
                        let settled = off < 3.0 && g.speed.abs() < 0.25;
                        // Rock in between: look from here.
                        let blocked = self.shaft_watch.stuck((leg, 0, search), off, g.t);
                        if (settled || blocked) && g.ready_tick {
                            plan.ping = Some((PingKind::Tick, None));
                            (
                                Mode::Locate {
                                    pinged_s: Some(g.t),
                                    points,
                                    search,
                                },
                                plan,
                            )
                        } else {
                            (
                                Mode::Locate {
                                    pinged_s,
                                    points,
                                    search,
                                },
                                plan,
                            )
                        }
                    }
                    Some(t0) => {
                        if let Some(scope) = &obs.scope {
                            let view = ScopeView::new(scope);
                            points.extend(view.points(
                                Plane::Amber,
                                40,
                                g.pos,
                                centre,
                                radius + 6.0,
                            ));
                        }
                        if g.t - t0 < 1.6 {
                            (
                                Mode::Locate {
                                    pinged_s,
                                    points,
                                    search,
                                },
                                plan,
                            )
                        } else {
                            self.finish_locate(points, search, centre, radius, down, g, plan)
                        }
                    }
                }
            }
            Mode::Centre { search } => {
                let (heading, throttle) = self.station_keep(centre, 1.5, g);
                let plan = Plan {
                    heading,
                    throttle,
                    depth: hold_depth,
                    ping: None,
                    hold_s: 0.25,
                };
                let off = g.pos.distance(centre);
                if self.shaft_watch.stuck((leg, 1, search), off, g.t) {
                    self.stats.unsticks += 1;
                    self.note(format!(
                        "cannot get over the shaft, {off:.0} m off: searching"
                    ));
                    self.search_on(search, plan)
                } else if off < 1.5 && g.speed.abs() < 0.2 {
                    if self.opens_ahead(down, g) {
                        self.note("over the shaft: going through");
                        (
                            Mode::Shaft {
                                kicked: false,
                                search,
                            },
                            plan,
                        )
                    } else {
                        self.note("no open water through here: searching");
                        self.search_on(search, plan)
                    }
                } else {
                    (Mode::Centre { search }, plan)
                }
            }
            Mode::Shaft { mut kicked, search } => {
                let (heading, throttle) = self.station_keep(centre, 2.0, g);
                let target = self.clamp_depth(wp.leg.depth_m, g);
                self.leg_fraction((wp.leg.depth_m - g.depth).abs());
                let mut plan = Plan {
                    heading,
                    throttle,
                    depth: target,
                    ping: None,
                    hold_s: 0.25,
                };
                if !kicked && (target - g.depth).abs() > self.cfg.flood_blow_err_m {
                    kicked = true;
                    // The depth controller floods or blows on the big error.
                    self.last_flood_blow_s = f64::NEG_INFINITY;
                }
                // Keep centred on the shaft wall's Tick returns.
                if let Some(scope) = &obs.scope {
                    let view = ScopeView::new(scope);
                    let pts = view.points(
                        Plane::Green,
                        self.cfg.map.wall_min,
                        g.pos,
                        centre,
                        radius + 5.0,
                    );
                    if let Some((c, r)) = fit_circle_robust(&pts)
                        && (0.6 * radius..=1.5 * radius).contains(&r)
                        && c.distance(centre) < 6.0
                        && c.distance(centre) > 0.75
                    {
                        self.fix(centre - c, "shaft wall");
                    }
                }
                if g.t - self.last_tick_s > 3.0 && g.ready_tick {
                    self.last_tick_s = g.t;
                    plan.ping = Some((PingKind::Tick, None));
                }
                let left = (g.depth - wp.leg.depth_m).abs();
                let blocked = self.shaft_watch.stuck((leg, 2, search), left, g.t);
                if left < 2.0 && g.vz.abs() < 0.4 || blocked && left < SHAFT_END_M {
                    self.next_leg(g);
                    (Mode::Shaft { kicked, search }, plan)
                } else if blocked {
                    self.stats.unsticks += 1;
                    self.note(format!(
                        "a ledge {left:.0} m from the shaft's end: searching"
                    ));
                    self.search_on(search, plan)
                } else {
                    (Mode::Shaft { kicked, search }, plan)
                }
            }
            Mode::Cruise | Mode::Work { .. } => (
                Mode::Locate {
                    pinged_s: None,
                    points: Vec::new(),
                    search: 0,
                },
                Plan {
                    heading: None,
                    throttle: 0.0,
                    depth: hold_depth,
                    ping: None,
                    hold_s: 0.25,
                },
            ),
        };
        // `next_leg` may have moved on; only keep the shaft mode if not.
        if self.leg == leg {
            self.mode = mode;
        }
        plan
    }

    /// The work at the end of a leg: the arm on a recorder, or the dock.
    /// The cargo panel says when a recorder is in reach and when the hull
    /// is at the buoy; the plot may be off, so with neither lit it tries
    /// the spots of [`SEARCH`] around the charted point.
    fn work(&mut self, wp: &Waypoint, task: LegTask, obs: &Observation, g: &Gauges) -> Plan {
        let Mode::Work {
            mut search,
            mut waited_since_s,
        } = self.mode.clone()
        else {
            return self.cruise(wp, true, g);
        };
        let cargo = obs.hud.as_ref().and_then(|h| h.cargo).unwrap_or_default();
        let depth = self.clamp_depth(wp.leg.depth_m, g);
        let brake = (-0.8 * g.speed).clamp(-0.4, 0.4);
        let rest = Plan {
            heading: None,
            throttle: brake,
            depth,
            ping: None,
            hold_s: 0.25,
        };
        let slow = g.speed.abs() < 0.25;
        let here = match task {
            LegTask::Recover => cargo.in_reach || cargo.arm == ArmLamp::Working,
            LegTask::Extract => cargo.at_buoy,
            LegTask::TakeAir => cargo.air_in_reach || cargo.arm == ArmLamp::Working,
        };
        if task == LegTask::Recover && cargo.recorders_aboard > self.aboard_at_leg {
            self.note(format!(
                "recorder aboard ({}/{})",
                cargo.recorders_aboard, cargo.recorders_total
            ));
            self.next_leg(g);
            return rest;
        }
        if task == LegTask::TakeAir && cargo.air == AirLamp::Spent {
            self.note("the air is aboard");
            self.next_leg(g);
            return rest;
        }
        if here {
            // On it: stop, then keep the levers at rest (a moved lever
            // cancels the arm; a moving hull does not dock).
            if !slow {
                return rest;
            }
            // At the buoy with less than the contract (or nothing, Q302:
            // Moss turns the legs there when the air runs short, Q300) the
            // dock waits for the arm to hook the line (Q242).
            let hook = task == LegTask::Extract && !cargo.dock_ready;
            let start = hook || (task != LegTask::Extract && cargo.arm != ArmLamp::Working);
            if hook {
                self.note("at the buoy with less than the contract: hooking the line");
            } else if start {
                self.note("in reach: working the arm");
            }
            self.still = Some(start);
            return Plan {
                hold_s: if start { 0.5 } else { 0.25 },
                ..rest
            };
        }
        // Not here: go to the next spot around the charted point and wait.
        let (b, r) = SEARCH[search.min(SEARCH.len() - 1)];
        let spot = wp.to + Xy::from_bearing(b, r);
        let (heading, throttle) = self.station_keep(spot, 2.0, g);
        // (Not while still sinking or rising to the charted depth.)
        if g.pos.distance(spot) < 3.0 && slow && (g.depth - depth).abs() < 2.0 {
            let since = *waited_since_s.get_or_insert(g.t);
            if g.t - since > WORK_WAIT_S {
                search += 1;
                waited_since_s = None;
                if search >= SEARCH.len() {
                    self.status = PolicyStatus::Failed(format!(
                        "leg {}: {} not found at the charted point",
                        self.leg + 1,
                        match task {
                            LegTask::Recover => "the recorder",
                            LegTask::Extract => "the buoy",
                            LegTask::TakeAir => "the drone",
                        }
                    ));
                } else {
                    self.note("nothing on the cargo panel here: looking around");
                }
            }
        }
        self.mode = Mode::Work {
            search,
            waited_since_s,
        };
        Plan {
            heading,
            throttle,
            depth,
            ping: None,
            hold_s: 0.25,
        }
    }

    /// Back to looking for the shaft, from the next spot of [`SEARCH`]: where
    /// its rim seemed to be there is no way through, so the fix that said so is
    /// taken back, and on this leg only the fathometer is believed.
    fn search_on(&mut self, search: usize, plan: Plan) -> (Mode, Plan) {
        let back = std::mem::take(&mut self.rim_fix);
        if back.length() > 0.0 {
            self.fix(Xy::default() - back, "no shaft there");
        }
        self.rim_failed = true;
        let next = search + 1;
        if next >= SEARCH.len() {
            self.fail(format!(
                "no way through the shaft of leg {} after {} looks",
                self.leg + 1,
                SEARCH.len()
            ));
        }
        (
            Mode::Locate {
                pinged_s: None,
                points: Vec::new(),
                search: next,
            },
            plan,
        )
    }

    /// Whether the fathometer shows open water through the shaft (the floor
    /// far below for a way down, the ceiling far above for a way up).
    fn opens_ahead(&self, down: bool, g: &Gauges) -> bool {
        if down {
            g.floor.is_none_or(|f| f - g.depth > 15.0)
        } else {
            g.ceiling.is_none_or(|c| g.depth - c > 15.0)
        }
    }

    fn finish_locate(
        &mut self,
        points: Vec<Xy>,
        search: usize,
        centre: Xy,
        radius: f32,
        down: bool,
        g: &Gauges,
        plan: Plan,
    ) -> (Mode, Plan) {
        let fit = fit_circle_robust(&points).filter(|(c, r)| {
            !self.rim_failed
                && (0.6 * radius..=1.5 * radius).contains(r)
                && c.distance(centre) <= self.cfg.fix_max_m
        });
        if let Some((c, r)) = fit {
            self.note(format!(
                "shaft rim seen ({} points, radius {r:.1} m)",
                points.len()
            ));
            self.rim_fix = centre - c;
            self.fix(centre - c, "shaft rim");
            return (Mode::Centre { search }, plan);
        }
        if self.opens_ahead(down, g) {
            self.note("no clear rim, but the fathometer shows the hole");
            let here = g.pos;
            self.fix(centre - here, "fathometer hole");
            return (Mode::Centre { search }, plan);
        }
        let next = search + 1;
        if next >= SEARCH.len() {
            self.status = PolicyStatus::Failed(format!(
                "could not find the shaft of leg {} after {} looks",
                self.leg + 1,
                SEARCH.len()
            ));
        } else {
            self.note(format!(
                "no shaft rim in {} amber points: looking again",
                points.len()
            ));
        }
        (
            Mode::Locate {
                pinged_s: None,
                points: Vec::new(),
                search: next,
            },
            plan,
        )
    }

    /// Correct the plot by `correction` (from a landmark).
    fn fix(&mut self, correction: Xy, what: &str) {
        self.dr.correct(correction);
        self.stats.fixes += 1;
        self.stats.fix_correction_m += correction.length();
        if correction.length() > 1.0 {
            self.note(format!(
                "fix on {what}: plot moved {:.1} m toward {:03.0}",
                correction.length(),
                correction.bearing_deg()
            ));
        }
    }

    /// Trim and one-shot ballast actions to reach `target`.
    fn depth_control(
        &mut self,
        target: f32,
        g: &Gauges,
        actions: &mut Vec<PilotAction>,
    ) -> TrimSetting {
        let pred = g.depth + g.vz * self.cfg.vz_lead_s;
        let e = target - pred;
        let db = self.cfg.depth_deadband_m;
        let mut trim = if e > db {
            TrimSetting::Negative
        } else if e < -db {
            TrimSetting::Positive
        } else {
            TrimSetting::Neutral
        };
        if g.floor_warning && target <= g.depth + 0.5 {
            trim = TrimSetting::Positive;
        }
        if g.ceiling_warning && target >= g.depth - 0.5 {
            trim = TrimSetting::Negative;
        }
        let big = target - g.depth;
        if g.t - self.last_flood_blow_s > f64::from(self.cfg.flood_blow_every_s) {
            if big > self.cfg.flood_blow_err_m && g.vz < 0.6 && !g.floor_warning {
                actions.push(PilotAction::Flood);
                self.last_flood_blow_s = g.t;
                self.stats.flood_blows += 1;
            } else if big < -self.cfg.flood_blow_err_m && g.vz > -0.6 && !g.ceiling_warning {
                actions.push(PilotAction::Blow);
                self.last_flood_blow_s = g.t;
                self.stats.flood_blows += 1;
            }
        }
        if trim == TrimSetting::Neutral
            && self.trim == TrimSetting::Neutral
            && g.vz.abs() > 0.2
            && big.abs() < 1.5
            && g.t - self.last_retrim_s > 5.0
        {
            actions.push(PilotAction::Retrim);
            self.last_retrim_s = g.t;
            self.stats.retrims += 1;
        }
        self.trim = trim;
        trim
    }

    pub(crate) fn command(&mut self, plan: Plan, g: &Gauges) -> PilotCommand {
        if let Some(start) = self.still.take() {
            // The arm's command: levers at rest and no action but the arm
            // (the trim lever is not input, so the depth still holds).
            let e = plan.depth - (g.depth + g.vz * self.cfg.vz_lead_s);
            let db = self.cfg.depth_deadband_m;
            self.trim = if e > db {
                TrimSetting::Negative
            } else if e < -db {
                TrimSetting::Positive
            } else {
                TrimSetting::Neutral
            };
            return PilotCommand {
                throttle: 0.0,
                yaw: 0.0,
                trim: self.trim,
                actions: if start {
                    vec![PilotAction::Manipulator]
                } else {
                    Vec::new()
                },
                ..Default::default()
            };
        }
        let mut actions = Vec::new();
        let mut plan = plan;
        let mut yaw_bias = 0.0;
        if let Some(r) = self.recovery {
            if g.t < r.until_s {
                if let Some(power) = r.throttle {
                    plan.throttle = power;
                }
                yaw_bias = r.yaw;
                plan.depth += r.depth_bias_m;
            } else {
                self.recovery = None;
            }
        }
        if let Some((kind, aim_deg)) = plan.ping {
            actions.push(PilotAction::Ping { kind, aim_deg });
        }
        // The scope's range, as a pilot uses it (Q298, `look`): the close
        // view to manoeuvre, a look out after a sweep in open water.
        let swept = matches!(plan.ping, Some((PingKind::Sweep, _)));
        let room_m = if swept { self.room_m(g) } else { 0.0 };
        if self
            .look
            .flip(g.t, swept, room_m, g.scope_range_m, &self.cfg)
        {
            actions.push(PilotAction::ScopeRange);
        }
        if self.leave_dock {
            // Docking needs a nearly still hull: do not give it one.
            plan.throttle = plan.throttle.max(0.5);
        }
        let trim = self.depth_control(plan.depth, g, &mut actions);
        let yaw = match plan.heading {
            Some(h) => {
                let err = turn_deg(g.heading, h);
                (err / 30.0 - self.yaw_rate / 60.0).clamp(-1.0, 1.0)
            }
            None => (-self.yaw_rate / 30.0).clamp(-1.0, 1.0),
        };
        PilotCommand {
            throttle: plan.throttle.clamp(-1.0, self.cfg.max_throttle),
            yaw: (yaw + yaw_bias).clamp(-1.0, 1.0),
            trim,
            actions,
            ..Default::default()
        }
    }
}

impl WaypointPilot {
    /// Not in a dive yet: the requests that start one (gives up after 20).
    /// Out of a dive that has ended (the death sequence is over, P6-01):
    /// the run failed, nothing to send.
    pub(crate) fn board(&mut self, obs: &Observation) -> Vec<Request> {
        if self.started && obs.screen == "extraction" {
            // The contract's end: docked at the buoy.
            if self.status == PolicyStatus::Running {
                self.stats.extracted = true;
                self.status = PolicyStatus::Done;
                self.progress = self.route.len() as f64;
                self.note("extracted");
            }
            return self.drain_notes();
        }
        if let Some(why) = crate::cautious::dive_over(obs) {
            self.fail(why);
            return Vec::new();
        }
        self.boarding += 1;
        if self.boarding > 20 {
            self.status =
                PolicyStatus::Failed(format!("could not start a dive (screen {:?})", obs.screen));
        }
        enter_dive()
    }

    /// Read the gauges, the scope and the fathometer into the plot and the
    /// map, and handle new impacts. `None` when not in a dive.
    pub(crate) fn sense(&mut self, obs: &Observation) -> Option<Gauges> {
        let hud = obs.hud.as_ref().filter(|_| obs.screen == "dive")?;
        let g = self.read_gauges(obs, hud);
        if let Some(scope) = &obs.scope {
            self.map.integrate_scope(scope, g.pos, g.depth, g.t as f32);
        }
        if let Some(f) = &obs.fathometer {
            self.map.integrate_fathometer(f, g.pos, g.t as f32);
        }
        if !self.started {
            self.started = true;
            self.note(format!("briefing: {}", self.briefing.describe()));
            self.start_leg(0, &g);
        }
        self.handle_events(obs, &g);
        if let Some(cargo) = hud.cargo {
            self.stats.recorders_aboard = cargo.recorders_aboard;
            self.stats.recorders_total = cargo.recorders_total;
            let at_end = if self.helm {
                // A helm's route is one leg: at its end is not the dive's.
                self.route
                    .get(self.leg)
                    .is_some_and(|w| w.leg.task == Some(LegTask::Extract))
            } else {
                self.route
                    .get(self.leg)
                    .is_none_or(|w| w.leg.task == Some(LegTask::Extract))
            };
            let leave = cargo.docking_pct.is_some() && !at_end;
            if leave && !self.leave_dock {
                self.stats.dock_escapes += 1;
                self.note("the dock is counting down: moving on");
            }
            self.leave_dock = leave;
        }
        Some(g)
    }

    /// What to do on the leg being flown (or stop, when the route is done
    /// or the pilot gave up).
    pub(crate) fn plan(&mut self, obs: &Observation, g: &Gauges) -> Plan {
        self.still = None;
        match self.route.get(self.leg).cloned() {
            Some(wp) if self.status == PolicyStatus::Running => {
                // Stop dead on the mouth of a shaft and at the end of the
                // route (a helm's leg ends where the next is called: on).
                let stop_at_end = wp.leg.task.is_some()
                    || (!self.helm
                        && self
                            .route
                            .get(self.leg + 1)
                            .is_none_or(|w| w.leg.kind == LegKind::Shaft));
                match (wp.leg.kind, wp.leg.task, &self.mode) {
                    (_, Some(task), Mode::Work { .. }) => self.work(&wp, task, obs, g),
                    (LegKind::Shaft, ..) => self.shaft(&wp, obs, g),
                    _ => self.cruise(&wp, stop_at_end, g),
                }
            }
            _ => Plan {
                heading: None,
                throttle: (-0.8 * g.speed).clamp(-0.4, 0.4),
                depth: g.depth,
                ping: None,
                hold_s: 1.0,
            },
        }
    }

    /// End the run as failed (a wrapper's verdict, e.g. the dive ended).
    pub(crate) fn fail(&mut self, why: String) {
        if self.status == PolicyStatus::Running {
            self.status = PolicyStatus::Failed(why);
        }
    }
}

impl Policy for WaypointPilot {
    fn name(&self) -> &str {
        "waypoint_pilot"
    }

    fn act(&mut self, obs: &Observation) -> Vec<Request> {
        let Some(g) = self.sense(obs) else {
            return self.board(obs);
        };
        let plan = self.plan(obs, &g);
        let hold_s = plan.hold_s;
        let pilot = self.command(plan, &g);
        let mut out = self.drain_notes();
        out.push(Request::Macro {
            action: MacroAction::Hold {
                pilot,
                seconds: hold_s,
            },
        });
        out
    }

    fn status(&self) -> PolicyStatus {
        self.status.clone()
    }

    fn progress(&self) -> f64 {
        self.progress
    }
}

#[cfg(test)]
mod tests {
    use pinger_agent_protocol::{CargoFrame, FathometerFrame, FathometerSample};

    use super::*;
    use crate::briefing::Leg;

    fn leg(distance_m: f32, task: Option<LegTask>) -> Leg {
        Leg {
            name: "leg".into(),
            kind: LegKind::Transit,
            bearing_deg: 0.0,
            distance_m,
            depth_m: 100.0,
            arrives_in: None,
            radius_m: None,
            task,
        }
    }

    fn pilot(legs: Vec<Leg>) -> WaypointPilot {
        WaypointPilot::new(Briefing {
            name: "test".into(),
            start: "here".into(),
            start_depth_m: 100.0,
            thermoclines_m: vec![],
            legs,
        })
    }

    /// A dive observation at `t`: still, at 100 m, with this cargo panel.
    fn obs(t: f64, cargo: CargoFrame) -> Observation {
        Observation {
            tick: (t * 60.0) as u64,
            time_s: t,
            screen: "dive".into(),
            hud: Some(HudFrame {
                depth_m: 100.0,
                cargo: Some(cargo),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn command(requests: &[Request]) -> &PilotCommand {
        requests
            .iter()
            .find_map(|r| match r {
                Request::Macro {
                    action: MacroAction::Hold { pilot, .. },
                } => Some(pilot),
                _ => None,
            })
            .expect("a hold")
    }

    fn at_rest(cmd: &PilotCommand) -> bool {
        cmd.throttle == 0.0 && cmd.yaw == 0.0
    }

    #[test]
    fn a_recorder_in_reach_gets_the_arm_and_nothing_else() {
        let mut p = pilot(vec![leg(0.0, Some(LegTask::Recover)), leg(50.0, None)]);
        let panel = |in_reach, arm, aboard| CargoFrame {
            recorders_aboard: aboard,
            recorders_total: 3,
            in_reach,
            arm,
            ..Default::default()
        };
        // Arriving, then on the spot with the lamp lit: the arm, levers at rest.
        p.act(&obs(0.0, panel(true, ArmLamp::Idle, 0)));
        let out = p.act(&obs(0.5, panel(true, ArmLamp::Idle, 0)));
        let cmd = command(&out);
        assert_eq!(cmd.actions, [PilotAction::Manipulator]);
        assert!(at_rest(cmd));
        // While it works: nothing that would cancel it.
        let out = p.act(&obs(1.0, panel(true, ArmLamp::Working, 0)));
        let cmd = command(&out);
        assert!(cmd.actions.is_empty() && at_rest(cmd), "{cmd:?}");
        assert_eq!(p.leg(), 0);
        // Aboard: on to the next leg.
        p.act(&obs(4.0, panel(false, ArmLamp::Recovered, 1)));
        assert_eq!(p.leg(), 1);
        assert_eq!(p.stats().recorders_aboard, 1);
    }

    #[test]
    fn it_looks_around_when_nothing_is_in_reach() {
        let mut p = pilot(vec![leg(0.0, Some(LegTask::Recover))]);
        // On the charted spot with a dark panel: it waits there first.
        let mut t = 0.0;
        let mut out = p.act(&obs(t, CargoFrame::default()));
        while t < WORK_WAIT_S {
            assert!(at_rest(command(&out)), "waiting at {t} s");
            t += 0.25;
            out = p.act(&obs(t, CargoFrame::default()));
        }
        // Then it sets off for the next spot and says so.
        t += 0.5;
        let out = p.act(&obs(t, CargoFrame::default()));
        assert!(
            out.iter()
                .any(|r| matches!(r, Request::Note { text } if text.contains("looking around")))
        );
        let out = p.act(&obs(t + 0.25, CargoFrame::default()));
        assert!(!at_rest(command(&out)));
        assert_eq!(p.leg(), 0);
        assert_eq!(p.status(), PolicyStatus::Running);
    }

    #[test]
    fn the_contract_ends_in_extraction_with_every_recorder() {
        let dock = |aboard| CargoFrame {
            recorders_aboard: aboard,
            recorders_total: 3,
            at_buoy: true,
            dock_ready: true,
            docking_pct: Some(40),
            ..Default::default()
        };
        // Part of the contract (Q242) or nothing at all (Q302) and the dock
        // not ready: the arm hooks the buoy's line.
        for aboard in [1, 0] {
            let mut p = pilot(vec![leg(0.0, Some(LegTask::Extract))]);
            let waiting = CargoFrame {
                dock_ready: false,
                docking_pct: None,
                ..dock(aboard)
            };
            p.act(&obs(0.0, waiting));
            let out = p.act(&obs(0.5, waiting));
            let cmd = command(&out);
            assert_eq!(cmd.actions, vec![PilotAction::Manipulator], "{cmd:?}");
            assert!(at_rest(cmd), "{cmd:?}");
        }
        for (aboard, met) in [(3, true), (1, false)] {
            let mut p = pilot(vec![leg(0.0, Some(LegTask::Extract))]);
            p.act(&obs(0.0, dock(aboard)));
            let out = p.act(&obs(0.5, dock(aboard)));
            let cmd = command(&out);
            assert!(cmd.actions.is_empty() && at_rest(cmd), "{cmd:?}");
            assert_eq!(p.status(), PolicyStatus::Running);
            p.act(&Observation {
                screen: "extraction".into(),
                ..Default::default()
            });
            assert_eq!(p.status(), PolicyStatus::Done);
            assert!(p.stats().extracted);
            assert_eq!(p.goal_met(), met, "{aboard} of 3 aboard");
        }
    }

    /// Q326: the drone with the bottle of air is worked like a recorder.
    #[test]
    fn the_drones_bottle_gets_the_arm() {
        let mut p = pilot(vec![leg(0.0, Some(LegTask::TakeAir)), leg(50.0, None)]);
        let panel = |air, air_in_reach, arm| CargoFrame {
            recorders_total: 3,
            air,
            air_in_reach,
            arm,
            ..Default::default()
        };
        let there = panel(AirLamp::Waiting, true, ArmLamp::Idle);
        p.act(&obs(0.0, there));
        let out = p.act(&obs(0.5, there));
        assert_eq!(command(&out).actions, [PilotAction::Manipulator]);
        assert!(at_rest(command(&out)));
        let out = p.act(&obs(1.0, panel(AirLamp::Waiting, true, ArmLamp::Working)));
        assert!(command(&out).actions.is_empty() && at_rest(command(&out)));
        assert_eq!(p.leg(), 0);
        p.act(&obs(4.0, panel(AirLamp::Spent, false, ArmLamp::AirAboard)));
        assert_eq!(p.leg(), 1);
    }

    #[test]
    fn it_does_not_idle_at_the_dock_before_the_route_ends() {
        let mut p = pilot(vec![leg(0.0, Some(LegTask::Recover)), leg(0.0, None)]);
        let counting = CargoFrame {
            recorders_aboard: 1,
            recorders_total: 3,
            at_buoy: true,
            docking_pct: Some(10),
            ..Default::default()
        };
        let out = p.act(&obs(0.0, counting));
        assert!(command(&out).throttle >= 0.5);
        assert_eq!(p.stats().dock_escapes, 1);
    }

    /// The plot puts a shaft where the sub cannot get to: it does not wait
    /// there for ever, but looks from where it is, and looks again.
    #[test]
    fn a_shaft_it_cannot_get_to_is_searched_for() {
        let mut shaft = leg(10.0, None);
        shaft.kind = LegKind::Shaft;
        shaft.radius_m = Some(8.0);
        shaft.depth_m += 20.0;
        let mut p = pilot(vec![shaft]);
        let mut looks = 0;
        for i in 0..800 {
            let t = f64::from(i) * 0.25;
            let mut o = obs(t, CargoFrame::default());
            if let Some(h) = &mut o.hud {
                h.sonar.get_or_insert_default().ready.tick = true;
            }
            o.fathometer = Some(FathometerFrame {
                trace: vec![FathometerSample {
                    t_s: t,
                    depth_m: 100.0,
                    ceiling_m: Some(80.0),
                    floor_m: Some(104.0),
                    floor_soft: false,
                }],
                ..Default::default()
            });
            let c = command(&p.act(&o)).clone();
            looks += c
                .actions
                .iter()
                .filter(|a| matches!(a, PilotAction::Ping { .. }))
                .count();
        }
        assert!(looks >= 3, "{looks} looks");
        assert!(
            matches!(p.status(), PolicyStatus::Running | PolicyStatus::Failed(_)),
            "{:?}",
            p.status()
        );
    }

    /// No nearer for [`STUCK_S`] of flying is stuck; coming nearer, a new step
    /// and time spent dark are not.
    #[test]
    fn the_shafts_watch_counts_only_flying_that_gets_nowhere() {
        let mut w = ShaftWatch::default();
        let run = |w: &mut ShaftWatch, from: f64, step, left: &dyn Fn(i32) -> f32| {
            (0..60).any(|i| w.stuck(step, left(i), from + f64::from(i) * 0.25))
        };
        assert!(run(&mut w, 0.0, (1, 0, 0), &|_| 6.0));
        assert!(!run(&mut w, 100.0, (1, 0, 1), &|i| 30.0 - 0.3 * i as f32));
        let mut w = ShaftWatch::default();
        assert!(!(0..20).any(|i| w.stuck((1, 0, 0), 6.0, f64::from(i) * 30.0)));
    }
}

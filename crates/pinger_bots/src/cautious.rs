//! `cautious`: flies a [`Briefing`] quietly and answers a heard threat with
//! silence and the thermocline drop (P3-12, the phase-3 gate bot).
//!
//! # What it perceives
//! Everything [`WaypointPilot`] does (gauges, fathometer, scope, impacts),
//! plus the hydrophone: the fair `HeardCue`s (P3-10). Never the oracle.
//!
//! # How it flies
//! The route legs (transit, passage) are flown by an inner
//! [`WaypointPilot`] with quiet settings ([`CautiousConfig::default`]): in
//! a passage it looks ahead with a **Tick** (the occasional **Sweep**, at
//! most one per [`CautiousConfig::sweep_every_s`]), never a Pulse; across a
//! chamber (a transit leg: open water on the chart) it does not ping at
//! all. It runs **silent** (the crawl cap, so it never cavitates). It never
//! moves the trim lever (the pumps are loud): trim stays neutral, flood and
//! blow are only for the drop, a retrim only when the floor comes close.
//!
//! **Shafts across a thermocline are crossed by the drop**, always: over the
//! hole (found with the fathometer at the charted position, dead reckoning
//! from the start) it floods once, switches everything off and sinks, blows
//! once well below the thermocline to stop, and waits dark. It flies on
//! without a retrim (a resting Listener is silent, and may lie in the shaft
//! above): it lets the sub sink slowly, retrimming only when the
//! fathometer warns of the floor. A powered
//! descent (pumps, thrusters, pings) is what a hunter follows down.
//!
//! # How it listens
//! A [`ThreatEars`] keeps the non-self cues ([`HeardCue::is_self`] false)
//! except the [`KNOWN_HARMLESS`] beacons of the contract (P6-02, the
//! recorders' and the buoy's): any other is an **unknown or threat**
//! signature. On one it **runs dark** (thrusters,
//! scrubber and heater off, throttle 0, trim neutral) and listens. The threat
//! is **closing in** ([`ThreatEars::closing`]) when the loudest threat cue
//! * rose by at least [`CautiousConfig::rise_db`] within
//!   [`CautiousConfig::rise_window_s`], or
//! * is at or above [`CautiousConfig::near_db`], or
//! * kept a steady bearing (spread within
//!   [`CautiousConfig::steady_bearing_deg`]) for
//!   [`CautiousConfig::steady_for_s`] without fading (constant bearing,
//!   decreasing range: a collision course).
//!
//! Closing in and a shaft through the thermocline within
//! [`CautiousConfig::drop_reach_m`]: it makes for the shaft (silent running)
//! and drops. Closing in with no shaft in reach: it holds dark and still.
//! When nothing threatening has been heard for
//! [`CautiousConfig::all_clear_s`] it resumes. After a drop it stays dark
//! at least [`CautiousConfig::hide_min_s`] after the flood and
//! [`CautiousConfig::hide_quiet_s`] after the last threat cue ("waits out
//! the hunt"), then flies on.
//!
//! **Never resting below the depth rating.** Past the rating on the gauge
//! the hull creaks every few seconds, loud enough to carry about 100 m,
//! and nothing switches that off. Drifting or waiting dark, the bot
//! retrims (one burst of the pumps) once it has sunk to within
//! [`CautiousConfig::rating_margin_m`] of the rating; only a leg whose
//! charted depth lies below the rating takes it deeper.
//!
//! **Air before silence.** Dark means the scrubber is off, and the dive
//! ends at 5 % cabin CO2. Above [`CautiousConfig::co2_scrub_above_pct`] it
//! runs the scrubber whatever it is doing (a hum that carries about 20 m),
//! until the air is back under [`CautiousConfig::co2_scrub_until_pct`].
//!
//! **Waiting has an end.** Hidden for [`CautiousConfig::hide_max_s`] or
//! dark for [`CautiousConfig::alert_max_s`], with nothing judged closing in
//! for the usual quiet time, it flies on: sounds that neither stop nor come
//! closer are not a hunt.
//!
//! **Background sounds.** A signature heard for
//! [`CautiousConfig::habituate_s`] without growing louder (less than
//! [`CautiousConfig::habituate_margin_db`] above where it started, and below
//! [`CautiousConfig::near_db`]) is not coming for the sub: the bot stops
//! counting it (a grazing Chatterer swarm clicks for minutes, and waiting
//! for it to stop is waiting forever). It counts again the moment it is
//! that much louder, or near. Nothing is known by name: any signature can
//! become background, and any background can become a threat again.
//!
//! Every decision is a replay note ("ran dark at tick N: heard ...").

use std::collections::BTreeMap;

use pinger_agent_protocol::{
    HeardCue, MacroAction, Observation, PilotAction, PilotCommand, PingKind, Request, SalientEvent,
    TrimSetting,
};

use crate::briefing::{Briefing, LegKind, Waypoint};
use crate::geom::{Xy, turn_deg};
use crate::policy::{Policy, PolicyStatus};
use crate::runner::{RunConfig, RunLimits};
use crate::waypoint_pilot::{Gauges, PilotConfig, WaypointPilot};

/// The cautious bot's knobs.
#[derive(Debug, Clone, PartialEq)]
pub struct CautiousConfig {
    /// The inner pilot's settings (quiet by default).
    pub pilot: PilotConfig,
    /// At most one Sweep per this many seconds (the other looks are Ticks).
    pub sweep_every_s: f32,
    /// Closing in: the threat cue rose this much, dB ...
    pub rise_db: f32,
    /// ... within this many seconds.
    pub rise_window_s: f32,
    /// Closing in: a threat cue this loud, dB.
    pub near_db: f32,
    /// Closing in: the bearing kept within this spread, degrees ...
    pub steady_bearing_deg: f32,
    /// ... for this long without fading, seconds.
    pub steady_for_s: f32,
    /// An alert ends after this long without a threat cue, seconds.
    pub all_clear_s: f32,
    /// A threat closing in sends it to a thermocline shaft this close,
    /// metres (plotted distance to the charted mouth).
    pub drop_reach_m: f32,
    /// After the flood, stay dark at least this long, seconds ...
    pub hide_min_s: f32,
    /// ... and this long after the last threat cue, seconds.
    pub hide_quiet_s: f32,
    /// Hidden this long after the flood, it flies on once nothing has been
    /// closing in for [`Self::hide_quiet_s`], seconds.
    pub hide_max_s: f32,
    /// Dark this long on an alert, it resumes once nothing has been closing
    /// in for [`Self::all_clear_s`], seconds.
    pub alert_max_s: f32,
    /// Run the scrubber, even dark, above this cabin CO2, percent ...
    pub co2_scrub_above_pct: f32,
    /// ... until it is back under this, percent.
    pub co2_scrub_until_pct: f32,
    /// Drifting or dark, hold the sink this far above the depth rating,
    /// metres (below the rating the hull creaks).
    pub rating_margin_m: f32,
    /// A signature heard this long without growing louder is background,
    /// seconds ...
    pub habituate_s: f32,
    /// ... where "heard this long" allows silences up to this, seconds ...
    pub habituate_gap_s: f32,
    /// ... and "louder" is this much above the level it started at, dB.
    pub habituate_margin_db: f32,
    /// Dropping: blow to stop this far below the thermocline, metres ...
    pub blow_below_m: f32,
    /// ... or when the fathometer's floor is this close, metres.
    pub blow_floor_m: f32,
    /// Over the shaft: the plotted mouth within this, metres ...
    pub over_m: f32,
    /// ... and slower than this, m/s, and the fathometer showing at least
    /// this much water below, metres.
    pub hole_m: f32,
}

impl Default for CautiousConfig {
    fn default() -> Self {
        Self {
            pilot: PilotConfig {
                look_ping: PingKind::Tick,
                // Look rarely: every ping is heard far away.
                sweep_every_s: 20.0,
                sweep_every_m: 25.0,
                sweep_min_gap_s: 15.0,
                ..PilotConfig::default()
            },
            sweep_every_s: 60.0,
            rise_db: 3.0,
            rise_window_s: 6.0,
            near_db: 82.0,
            steady_bearing_deg: 20.0,
            steady_for_s: 4.0,
            all_clear_s: 20.0,
            drop_reach_m: 40.0,
            hide_min_s: 75.0,
            hide_quiet_s: 25.0,
            hide_max_s: 110.0,
            alert_max_s: 60.0,
            rating_margin_m: 6.0,
            co2_scrub_above_pct: 3.0,
            co2_scrub_until_pct: 1.5,
            habituate_s: 45.0,
            habituate_gap_s: 10.0,
            habituate_margin_db: 6.0,
            blow_below_m: 32.0,
            blow_floor_m: 10.0,
            over_m: 2.5,
            hole_m: 15.0,
        }
    }
}

/// One hearing of a threat cue.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    t: f64,
    level_db: f32,
    bearing_deg: Option<f32>,
}

/// What the cautious bot remembers of the threat cues it heard (fair
/// `HeardCue`s only). See the [module docs](self#how-it-listens).
#[derive(Debug, Clone, Default)]
pub struct ThreatEars {
    /// The loudest threat cue of each observation, newest last (the last
    /// ~30 s).
    samples: Vec<Sample>,
    /// Game time of the last threat cue heard, seconds.
    last_heard_s: Option<f64>,
    /// The signature of the last one.
    last_signature: String,
    /// Per signature: its hearings (time, level) of the last
    /// [`CautiousConfig::habituate_s`], without a long silence between.
    runs: BTreeMap<String, Vec<(f64, f32)>>,
    /// Background signatures, and the level at which each counts again.
    background: BTreeMap<String, f32>,
    /// What changed (for the replay notes), drained by [`Self::take_news`].
    news: Vec<String>,
}

/// Signatures the pilot knows are harmless: the recorders' locator beacons
/// and the extraction buoy's (P6-02, open question Q126). Machines, not
/// creatures, so a cautious pilot does not run dark on them.
pub const KNOWN_HARMLESS: [&str; 2] = ["recorder.beacon", "buoy.beacon"];

impl ThreatEars {
    /// Whether `cue` is an unknown or threat signature: anything not the
    /// sub's own and not [`KNOWN_HARMLESS`].
    pub fn is_threat(cue: &HeardCue) -> bool {
        !cue.is_self && !KNOWN_HARMLESS.contains(&cue.signature_id.as_str())
    }

    /// Take in an observation's hearing, with the default settings.
    pub fn hear(&mut self, obs: &Observation) {
        self.hear_with(obs, &CautiousConfig::default());
    }

    /// One hearing of `sig` at `at`: keeps its run, and moves it into or
    /// out of the background.
    fn track(&mut self, sig: &str, at: f64, level: f32, cfg: &CautiousConfig) {
        let run = self.runs.entry(sig.to_owned()).or_default();
        if run
            .last()
            .is_some_and(|(l, _)| at - l > f64::from(cfg.habituate_gap_s))
        {
            run.clear();
        }
        if run.last().is_none_or(|(l, _)| at > *l) {
            run.push((at, level));
        }
        if let Some(limit) = self.background.get(sig).copied() {
            if level >= limit || level >= cfg.near_db {
                self.background.remove(sig);
                run.clear();
                run.push((at, level));
                self.news
                    .push(format!("{sig} grew louder ({level:.0} dB): a threat again"));
            }
            return;
        }
        // Slide the window, keeping one hearing at or before its start.
        let start = at - f64::from(cfg.habituate_s);
        let keep_from = run.iter().rposition(|(s, _)| *s <= start).unwrap_or(0);
        run.drain(..keep_from);
        let (first_t, first_db) = run[0];
        let loudest = run.iter().map(|(_, l)| *l).fold(f32::MIN, f32::max);
        if first_t <= start && loudest < first_db + cfg.habituate_margin_db && loudest < cfg.near_db
        {
            self.background
                .insert(sig.to_owned(), first_db + cfg.habituate_margin_db);
            self.news.push(format!(
                "{sig} heard for {:.0} s without closing ({first_db:.0} -> {level:.0} dB): background, not counted until louder",
                at - first_t
            ));
        }
    }

    /// Whether `cue` counts: a threat signature that is not background.
    fn counts(&self, cue: &HeardCue) -> bool {
        Self::is_threat(cue) && !self.background.contains_key(&cue.signature_id)
    }

    /// Signatures now treated as background.
    pub fn background(&self) -> impl Iterator<Item = &str> {
        self.background.keys().map(String::as_str)
    }

    /// What changed since the last call (for notes).
    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }

    /// Take in an observation's hearing.
    pub fn hear_with(&mut self, obs: &Observation, cfg: &CautiousConfig) {
        let t = obs.time_s;
        let Some(heard) = &obs.heard else {
            return;
        };
        // Every threat signature's loudest hearing, sounding now or ended
        // since the last look, in a stable order.
        let mut by_sig: BTreeMap<&str, (f64, f32)> = BTreeMap::new();
        for c in heard.recent.iter().filter(|c| Self::is_threat(c)) {
            let end = ((c.onset_tick + u64::from(c.duration_ticks)) as f64 / 60.0).min(t);
            let e = by_sig
                .entry(c.signature_id.as_str())
                .or_insert((end, f32::MIN));
            e.0 = e.0.max(end);
            e.1 = e.1.max(f32::from(c.level_db));
        }
        for c in heard.active.iter().filter(|c| Self::is_threat(c)) {
            let e = by_sig
                .entry(c.signature_id.as_str())
                .or_insert((t, f32::MIN));
            e.0 = t;
            e.1 = e.1.max(f32::from(c.level_db));
        }
        for (sig, (at, level)) in by_sig {
            self.track(sig, at, level, cfg);
        }
        let loudest = heard
            .active
            .iter()
            .filter(|c| self.counts(c))
            .max_by_key(|c| (c.level_db, std::cmp::Reverse(c.id)));
        if let Some(c) = loudest {
            self.samples.push(Sample {
                t,
                level_db: f32::from(c.level_db),
                bearing_deg: c.bearing_deg.map(f32::from),
            });
            self.last_heard_s = Some(t);
            self.last_signature.clone_from(&c.signature_id);
        } else if let Some(end) = heard
            .recent
            .iter()
            .filter(|c| self.counts(c))
            .map(|c| (c.onset_tick + u64::from(c.duration_ticks)) as f64 / 60.0)
            .reduce(f64::max)
        {
            // A short impulse that came and went between two observations.
            if self.last_heard_s.is_none_or(|l| end > l + 1e-9) {
                self.last_heard_s = Some(end);
                if let Some(c) = heard.recent.iter().rev().find(|c| self.counts(c)) {
                    self.last_signature.clone_from(&c.signature_id);
                }
            }
        }
        self.samples.retain(|s| t - s.t <= 30.0);
    }

    /// Seconds since a threat cue was last heard (infinite: never).
    pub fn quiet_for_s(&self, t: f64) -> f64 {
        self.last_heard_s.map_or(f64::INFINITY, |l| t - l)
    }

    /// The newest sample, if heard at `t` (this observation).
    fn now(&self, t: f64) -> Option<Sample> {
        self.samples
            .last()
            .copied()
            .filter(|s| (t - s.t).abs() < 1e-6)
    }

    /// The newest threat cue's signature.
    pub fn signature(&self) -> &str {
        &self.last_signature
    }

    /// Whether the threat is closing in at `t`, and why. See the
    /// [module docs](self#how-it-listens).
    pub fn closing(&self, t: f64, cfg: &CautiousConfig) -> Option<String> {
        let now = self.now(t)?;
        if now.level_db >= cfg.near_db {
            return Some(format!("{:.0} dB, close", now.level_db));
        }
        let window: Vec<&Sample> = self
            .samples
            .iter()
            .filter(|s| t - s.t <= f64::from(cfg.rise_window_s))
            .collect();
        if let Some(low) = window.iter().map(|s| s.level_db).reduce(f32::min)
            && now.level_db - low >= cfg.rise_db
        {
            return Some(format!(
                "rising {:.0} -> {:.0} dB in {:.0} s",
                low, now.level_db, cfg.rise_window_s
            ));
        }
        // Constant bearing, not fading: a run of samples covering
        // steady_for_s with bearings close together.
        let span: Vec<&Sample> = self
            .samples
            .iter()
            .filter(|s| t - s.t <= f64::from(cfg.steady_for_s) + 0.6)
            .collect();
        let first = span.first()?;
        if t - first.t + 1e-6 < f64::from(cfg.steady_for_s) {
            return None;
        }
        let bearings: Vec<f32> = span.iter().filter_map(|s| s.bearing_deg).collect();
        if bearings.len() < span.len() || bearings.is_empty() {
            return None;
        }
        let b0 = bearings[0];
        let spread = bearings
            .iter()
            .map(|b| turn_deg(b0, *b))
            .fold((0.0f32, 0.0f32), |(lo, hi), d| (lo.min(d), hi.max(d)));
        let steady = spread.1 - spread.0 <= cfg.steady_bearing_deg;
        let fading = now.level_db < first.level_db - 1.0;
        (steady && !fading).then(|| {
            format!(
                "steady bearing {:03.0} for {:.0} s at {:.0} dB",
                now.bearing_deg.unwrap_or(b0),
                t - first.t,
                now.level_db
            )
        })
    }
}

/// What the cautious bot is doing.
#[derive(Debug, Clone, PartialEq)]
enum Phase {
    /// Flying the route quietly (the inner pilot).
    Transit,
    /// Heard a threat: dark and still, listening.
    Alert {
        /// When it went dark.
        since_s: f64,
        /// Already noted that no shaft is within reach.
        holding: bool,
    },
    /// Making for a thermocline shaft's mouth, to drop through it.
    Approach {
        /// The shaft leg's index.
        leg: usize,
        /// Where to look from: an index into [`SEARCH`].
        search: usize,
        /// Since when it is at the search spot.
        settled_s: Option<f64>,
        /// Why (for notes).
        why: String,
    },
    /// Flooded, dark, sinking through the thermocline.
    Drop {
        /// The shaft leg's index.
        leg: usize,
        /// The flood's game time.
        flood_s: f64,
        /// The depth it dropped from.
        from_m: f32,
    },
    /// Below the thermocline, dark: waiting out the hunt.
    Hide {
        /// The shaft leg's index.
        leg: usize,
        /// The flood's game time.
        flood_s: f64,
    },
}

/// Spots (bearing, metres) around the charted mouth to look for the hole
/// from with the fathometer.
const SEARCH: [(f32, f32); 9] = [
    (0.0, 0.0),
    (0.0, 4.0),
    (90.0, 4.0),
    (180.0, 4.0),
    (270.0, 4.0),
    (45.0, 7.0),
    (135.0, 7.0),
    (225.0, 7.0),
    (315.0, 7.0),
];

/// Counters for reports.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CautiousStats {
    /// Times it ran dark on a threat cue.
    pub alerts: u32,
    /// Thermocline drops made.
    pub drops: u32,
    /// Drops made because a threat was closing in.
    pub drops_under_threat: u32,
    /// Times a threat was judged closing in.
    pub closings: u32,
    /// Game time of the first threat cue, seconds.
    pub first_threat_s: Option<f64>,
}

/// The cautious bot. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Cautious {
    cfg: CautiousConfig,
    pilot: WaypointPilot,
    ears: ThreatEars,
    phase: Phase,
    stats: CautiousStats,
    last_sweep_s: f64,
    last_retrim_s: f64,
    /// When a threat was last judged closing in.
    last_closing_s: f64,
    /// Scrubbing the air although dark (CO2 came first).
    scrubbing: bool,
    thermocline_m: Option<f32>,
    last_t: f64,
}

impl Cautious {
    /// A cautious bot for `briefing` with default settings.
    pub fn new(briefing: Briefing) -> Self {
        Self::with_config(briefing, CautiousConfig::default())
    }

    /// A cautious bot for `briefing` with `cfg`.
    pub fn with_config(briefing: Briefing, cfg: CautiousConfig) -> Self {
        let thermocline_m = briefing.thermoclines_m.first().copied();
        Self {
            pilot: WaypointPilot::with_config(briefing, cfg.pilot.clone()),
            cfg,
            ears: ThreatEars::default(),
            phase: Phase::Transit,
            stats: CautiousStats::default(),
            last_sweep_s: f64::NEG_INFINITY,
            last_retrim_s: f64::NEG_INFINITY,
            last_closing_s: f64::NEG_INFINITY,
            scrubbing: false,
            thermocline_m,
            last_t: 0.0,
        }
    }

    /// The run settings it is made for: [`WaypointPilot::run_config`] with
    /// new heard cues stopping macros, the hull judged by the game (a
    /// breach ends the dive; the runner does not stop on damage), and room
    /// to wait out a hunt.
    pub fn run_config(seed: u64) -> RunConfig {
        let mut cfg = WaypointPilot::run_config(seed);
        cfg.salient.push(SalientEvent::HeardCue);
        cfg.limits = threat_limits();
        cfg
    }

    /// Counters.
    pub fn stats(&self) -> CautiousStats {
        self.stats
    }

    /// The inner pilot (plot, map, legs).
    pub fn pilot(&self) -> &WaypointPilot {
        &self.pilot
    }

    fn note(&mut self, t: f64, text: String) {
        let tick = (t * 60.0).round() as u64;
        self.pilot.note(format!("cautious @ tick {tick}: {text}"));
    }

    /// The shaft leg through the thermocline at or after the current leg,
    /// if the plot puts its mouth within `reach` metres.
    fn shaft_in_reach(&self, g: &Gauges, reach: f32) -> Option<usize> {
        let thermo = self.thermocline_m?;
        let route = self.pilot.route();
        let i = self.pilot.leg();
        // The current leg, or the next one if this one ends at a shaft.
        [i, i + 1]
            .into_iter()
            .filter_map(|k| route.get(k).map(|w| (k, w)))
            .find(|(_, w)| {
                w.leg.kind == LegKind::Shaft
                    && (w.from_depth_m - thermo).signum() != (w.leg.depth_m - thermo).signum()
            })
            .filter(|(_, w)| g.pos.distance(w.to) <= reach)
            .map(|(k, _)| k)
    }

    /// Everything off: the command for running dark.
    fn dark(&self, g: &Gauges) -> PilotCommand {
        let _ = g;
        PilotCommand {
            throttle: 0.0,
            yaw: 0.0,
            trim: TrimSetting::Neutral,
            scrubber: false,
            heater: false,
            thrusters: false,
            silent_running: true,
            actions: Vec::new(),
        }
    }

    /// The inner pilot's command made quiet: silent running, trim neutral,
    /// no ballast actions, Ticks (and the occasional Sweep) only.
    fn quiet(&mut self, mut cmd: PilotCommand, g: &Gauges) -> PilotCommand {
        cmd.silent_running = true;
        cmd.trim = TrimSetting::Neutral;
        // Open water on the chart (a transit across a chamber): trust it, no
        // pings at all; every ping is heard far away.
        let open_water = self
            .pilot
            .route()
            .get(self.pilot.leg())
            .is_some_and(|w| w.leg.kind == LegKind::Transit);
        let mut actions = Vec::new();
        for a in cmd.actions.drain(..) {
            match a {
                PilotAction::Ping { .. } if open_water => {}
                PilotAction::Ping {
                    kind: PingKind::Tick,
                    ..
                } => {
                    if g.t - self.last_sweep_s >= f64::from(self.cfg.sweep_every_s) && g.ready_sweep
                    {
                        self.last_sweep_s = g.t;
                        actions.push(PilotAction::Ping {
                            kind: PingKind::Sweep,
                            aim_deg: None,
                        });
                    } else {
                        actions.push(a);
                    }
                }
                PilotAction::Ping {
                    kind: PingKind::Sweep,
                    ..
                } => {
                    self.last_sweep_s = g.t;
                    actions.push(a);
                }
                PilotAction::Ping {
                    kind: PingKind::Pulse,
                    ..
                }
                | PilotAction::Flood
                | PilotAction::Blow
                | PilotAction::Retrim => {}
                other => actions.push(other),
            }
        }
        // A slow sink (the depth's drift after a drop) is quieter than
        // pumping: retrim only when the floor comes close.
        if g.floor_warning && g.t - self.last_retrim_s >= 20.0 {
            self.last_retrim_s = g.t;
            actions.push(PilotAction::Retrim);
            self.note(
                g.t,
                format!("floor close at {:.1} m: a brief retrim", g.depth),
            );
        }
        cmd.actions = actions;
        let leg_is_shallow = self
            .pilot
            .route()
            .get(self.pilot.leg())
            .is_none_or(|w| w.leg.depth_m <= g.rating - self.cfg.rating_margin_m);
        if leg_is_shallow {
            self.hold_above_rating(g, &mut cmd);
        }
        cmd
    }

    /// Sinking towards the depth rating with nothing to do down there: one
    /// retrim, so the sub settles above it and the hull does not creak.
    fn hold_above_rating(&mut self, g: &Gauges, cmd: &mut PilotCommand) {
        if g.depth >= g.rating - self.cfg.rating_margin_m
            && g.vz > 0.02
            && g.t - self.last_retrim_s >= 10.0
        {
            self.last_retrim_s = g.t;
            cmd.actions.push(PilotAction::Retrim);
            self.note(
                g.t,
                format!(
                    "sinking at {:.1} m, the hull creaks below {:.0} m: a brief retrim to settle above it",
                    g.depth, g.rating
                ),
            );
        }
    }

    /// The dark command, held above the depth rating.
    fn dark_held(&mut self, g: &Gauges) -> PilotCommand {
        let mut cmd = self.dark(g);
        self.hold_above_rating(g, &mut cmd);
        cmd
    }

    /// Fly to `target` and stop on it, quietly.
    fn creep_to(&mut self, target: Xy, tol_m: f32, g: &Gauges) -> PilotCommand {
        let (heading, throttle) = self.pilot.station_keep(target, tol_m, g);
        let yaw = match heading {
            Some(h) => (turn_deg(g.heading, h) / 30.0).clamp(-1.0, 1.0),
            None => 0.0,
        };
        PilotCommand {
            throttle,
            yaw,
            trim: TrimSetting::Neutral,
            silent_running: true,
            ..PilotCommand::default()
        }
    }

    fn step(&mut self, obs: &Observation, g: &Gauges) -> (PilotCommand, f32) {
        let t = g.t;
        let closing = self.ears.closing(t, &self.cfg);
        if closing.is_some() {
            self.last_closing_s = t;
        }
        let threat_now = self.ears.quiet_for_s(t) < 0.75;
        if threat_now && self.stats.first_threat_s.is_none() {
            self.stats.first_threat_s = Some(t);
        }
        let phase = self.phase.clone();
        match phase {
            Phase::Transit => {
                if threat_now {
                    self.stats.alerts += 1;
                    let sig = self.ears.signature().to_owned();
                    let level = self.ears.now(t).map_or(0.0, |s| s.level_db);
                    self.note(
                        t,
                        format!(
                            "ran dark: heard {sig} ({level:.0} dB), an unknown or threat signature"
                        ),
                    );
                    self.phase = Phase::Alert {
                        since_s: t,
                        holding: false,
                    };
                    return (self.dark(g), 0.25);
                }
                if self.pilot.route().get(self.pilot.leg()).map(|w| w.leg.kind)
                    == Some(LegKind::Shaft)
                {
                    let leg = self.pilot.leg();
                    self.note(t, "at the shaft: going down by the drop".into());
                    self.phase = Phase::Approach {
                        leg,
                        search: 0,
                        settled_s: None,
                        why: "the way down".into(),
                    };
                    return (self.creep_to(g.pos, 1.0, g), 0.25);
                }
                let plan = self.pilot.plan(obs, g);
                let hold = plan.hold_s;
                let cmd = self.pilot.command(plan, g);
                (self.quiet(cmd, g), hold)
            }
            Phase::Alert { since_s, holding } => {
                if let Some(why) = closing {
                    self.stats.closings += 1;
                    if let Some(leg) = self.shaft_in_reach(g, self.cfg.drop_reach_m) {
                        self.note(
                            t,
                            format!(
                                "threat closing in ({why}): making for the shaft to drop through the thermocline"
                            ),
                        );
                        self.phase = Phase::Approach {
                            leg,
                            search: 0,
                            settled_s: None,
                            why: format!("threat closing in ({why})"),
                        };
                        let to = self.pilot.route()[leg].to;
                        return (self.creep_to(to, self.cfg.over_m * 0.6, g), 0.25);
                    }
                    if !holding {
                        self.note(
                            t,
                            format!(
                                "threat closing in ({why}), no thermocline in reach: holding dark"
                            ),
                        );
                        self.phase = Phase::Alert {
                            since_s,
                            holding: true,
                        };
                    }
                    return (self.dark_held(g), 0.25);
                }
                let all_clear = f64::from(self.cfg.all_clear_s);
                if self.ears.quiet_for_s(t) < all_clear
                    && t - since_s >= f64::from(self.cfg.alert_max_s)
                    && t - self.last_closing_s >= all_clear
                {
                    self.note(
                        t,
                        format!(
                            "dark {:.0} s and {} neither stops nor closes in: resuming",
                            t - since_s,
                            self.ears.signature()
                        ),
                    );
                    self.phase = Phase::Transit;
                    return (self.dark_held(g), 0.25);
                }
                if self.ears.quiet_for_s(t) >= f64::from(self.cfg.all_clear_s) {
                    self.note(
                        t,
                        format!(
                            "nothing heard for {:.0} s (dark {:.0} s): resuming",
                            self.cfg.all_clear_s,
                            t - since_s
                        ),
                    );
                    self.phase = Phase::Transit;
                }
                (self.dark_held(g), 0.25)
            }
            Phase::Approach {
                leg,
                search,
                settled_s,
                why,
            } => self.approach(obs, g, leg, search, settled_s, why, closing),
            Phase::Drop {
                leg,
                flood_s,
                from_m,
            } => {
                let mut cmd = self.dark(g);
                let thermo = self.thermocline_m.unwrap_or(g.depth);
                let deep = g.depth >= thermo + self.cfg.blow_below_m;
                let floor_near = g
                    .floor
                    .is_some_and(|f| f - g.depth <= self.cfg.blow_floor_m && g.depth > thermo);
                if (deep || floor_near) && g.vz > 0.2 {
                    cmd.actions.push(PilotAction::Blow);
                    self.note(
                        t,
                        format!(
                            "{:.0} m below the thermocline ({:.0} -> {:.1} m in {:.0} s): blow to stop, waiting dark",
                            g.depth - thermo,
                            from_m,
                            g.depth,
                            t - flood_s
                        ),
                    );
                    self.phase = Phase::Hide { leg, flood_s };
                } else if t - flood_s > 120.0 {
                    self.note(t, "drop stalled: waiting dark where it is".into());
                    self.phase = Phase::Hide { leg, flood_s };
                }
                (cmd, 0.25)
            }
            Phase::Hide { leg, flood_s } => {
                let waited = t - flood_s;
                let quiet = self.ears.quiet_for_s(t);
                let waited_out = waited >= f64::from(self.cfg.hide_min_s)
                    && quiet >= f64::from(self.cfg.hide_quiet_s);
                // Still hearing things, but none of them is coming.
                let not_hunted = waited >= f64::from(self.cfg.hide_max_s)
                    && t - self.last_closing_s >= f64::from(self.cfg.hide_quiet_s);
                if waited_out || not_hunted {
                    self.note(
                        t,
                        format!(
                            "waited out the hunt ({waited:.0} s since the flood, {}{}): flying on from {:.1} m, no retrim yet (pumps carry: a Listener may lie in the shaft above)",
                            if waited_out {
                                "nothing heard for "
                            } else {
                                "nothing closing in, last heard "
                            },
                            if quiet.is_finite() {
                                format!("{quiet:.0} s")
                            } else {
                                "the whole drop".into()
                            },
                            g.depth
                        ),
                    );
                    // The shaft leg is done.
                    while self.pilot.leg() <= leg && self.pilot.status() == PolicyStatus::Running {
                        self.pilot.next_leg(g);
                    }
                    self.phase = Phase::Transit;
                    return (
                        PilotCommand {
                            silent_running: true,
                            ..PilotCommand::default()
                        },
                        0.5,
                    );
                }
                (self.dark_held(g), 0.5)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn approach(
        &mut self,
        obs: &Observation,
        g: &Gauges,
        leg: usize,
        search: usize,
        settled_s: Option<f64>,
        why: String,
        closing: Option<String>,
    ) -> (PilotCommand, f32) {
        let _ = obs;
        let t = g.t;
        let Some(wp) = self.pilot.route().get(leg).cloned() else {
            self.phase = Phase::Transit;
            return (self.dark(g), 0.25);
        };
        let hole = |g: &Gauges| g.floor.is_none_or(|f| f - g.depth >= self.cfg.hole_m);
        let centre = wp.to;
        let (b, r) = SEARCH[search.min(SEARCH.len() - 1)];
        let spot = centre + Xy::from_bearing(b, r);
        let d = g.pos.distance(spot);
        let urgent = closing.is_some();
        // Over the hole: drop (at once if the threat is closing in, else
        // once settled).
        let over = d <= self.cfg.over_m.max(if urgent { 4.0 } else { 0.0 });
        if over && hole(g) && (urgent || g.speed.abs() < 0.2) {
            return self.start_drop(g, &wp, leg, closing.unwrap_or(why));
        }
        let settled = d <= self.cfg.over_m && g.speed.abs() < 0.2;
        if settled && !hole(g) {
            let since = settled_s.unwrap_or(t);
            if t - since > 2.0 {
                let next = search + 1;
                if next >= SEARCH.len() {
                    self.pilot.fail(format!(
                        "lost: no hole under any of {} spots around the shaft of leg {}",
                        SEARCH.len(),
                        leg + 1
                    ));
                } else {
                    self.note(
                        t,
                        format!(
                            "no hole on the fathometer here (floor {:.0} m): looking {:.0} m toward {:03.0}",
                            g.floor.unwrap_or(f32::NAN),
                            SEARCH[next].1,
                            SEARCH[next].0
                        ),
                    );
                }
                self.phase = Phase::Approach {
                    leg,
                    search: next,
                    settled_s: None,
                    why,
                };
            } else {
                self.phase = Phase::Approach {
                    leg,
                    search,
                    settled_s: Some(since),
                    why,
                };
            }
        } else {
            self.phase = Phase::Approach {
                leg,
                search,
                settled_s: None,
                why,
            };
        }
        let mut cmd = self.creep_to(spot, self.cfg.over_m * 0.6, g);
        if urgent {
            // Hunted: speed matters more than stealth now (no crawl cap),
            // but no scrubber hum.
            cmd.silent_running = false;
            cmd.scrubber = false;
            cmd.heater = false;
        }
        (cmd, 0.25)
    }

    fn start_drop(
        &mut self,
        g: &Gauges,
        wp: &Waypoint,
        leg: usize,
        why: String,
    ) -> (PilotCommand, f32) {
        self.stats.drops += 1;
        if why.starts_with("threat") || self.ears.quiet_for_s(g.t) < 5.0 {
            self.stats.drops_under_threat += 1;
        }
        self.note(
            g.t,
            format!(
                "thermocline drop through {} at {:.1} m ({why}): flood, everything off, sink below {:.0} m",
                wp.leg.name,
                g.depth,
                self.thermocline_m.unwrap_or(wp.leg.depth_m)
            ),
        );
        self.phase = Phase::Drop {
            leg,
            flood_s: g.t,
            from_m: g.depth,
        };
        let mut cmd = self.dark(g);
        cmd.actions.push(PilotAction::Flood);
        (cmd, 0.25)
    }
}

/// The run limits of the threat bots: the game judges the hull (two
/// Listener hits breach it and end the dive), a dive of at most 10 game
/// minutes, and room to wait out a hunt.
pub fn threat_limits() -> RunLimits {
    RunLimits {
        max_game_s: 600.0,
        stall_s: 150.0,
        max_hull_loss_pct: 100.0,
        max_idle_batches: 50,
    }
}

/// A run's end as the threat bots judge it: the dive ended (hull breached).
pub(crate) fn dive_over(obs: &Observation) -> Option<String> {
    obs.dive_end.map(|e| {
        format!(
            "dive over at tick {}: {}",
            e.tick,
            serde_json::to_value(e.cause)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| format!("{:?}", e.cause))
        )
    })
}

impl Policy for Cautious {
    fn name(&self) -> &str {
        "cautious"
    }

    fn act(&mut self, obs: &Observation) -> Vec<Request> {
        let Some(g) = self.pilot.sense(obs) else {
            return self.pilot.board(obs);
        };
        self.last_t = g.t;
        self.ears.hear_with(obs, &self.cfg);
        for news in self.ears.take_news() {
            self.note(obs.time_s, news);
        }
        if let Some(why) = dive_over(obs) {
            self.pilot.fail(why);
        }
        let (mut pilot, hold_s) = if self.pilot.status() == PolicyStatus::Running {
            self.step(obs, &g)
        } else {
            (self.dark(&g), 1.0)
        };
        if !self.scrubbing && g.co2 > self.cfg.co2_scrub_above_pct {
            self.scrubbing = true;
            self.note(
                g.t,
                format!(
                    "cabin CO2 {:.1} %: scrubber on whatever else, air before silence",
                    g.co2
                ),
            );
        } else if self.scrubbing && g.co2 < self.cfg.co2_scrub_until_pct {
            self.scrubbing = false;
        }
        pilot.scrubber |= self.scrubbing;
        let mut out = self.pilot.drain_notes();
        out.push(Request::Macro {
            action: MacroAction::Hold {
                pilot,
                seconds: hold_s,
            },
        });
        out
    }

    fn status(&self) -> PolicyStatus {
        self.pilot.status()
    }

    fn progress(&self) -> f64 {
        self.pilot.progress()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinger_agent_protocol::{CueElevation, HearingReadout, SoundBand};

    fn cue(id: u64, level: i16, bearing: u16, is_self: bool) -> HeardCue {
        HeardCue {
            id,
            signature_id: if is_self {
                "thrusters"
            } else {
                "listener.presence"
            }
            .into(),
            band: SoundBand::Low,
            level_db: level,
            snr_db: 10,
            bearing_deg: (!is_self).then_some(bearing),
            elevation: CueElevation::Level,
            muffle_db: 0,
            across_layer: false,
            onset_tick: 1,
            duration_ticks: 1,
            is_self,
        }
    }

    fn obs(t: f64, cues: Vec<HeardCue>) -> Observation {
        Observation {
            tick: (t * 60.0) as u64,
            time_s: t,
            heard: Some(HearingReadout {
                active: cues,
                recent: vec![],
            }),
            ..Default::default()
        }
    }

    #[test]
    fn own_sounds_are_no_threat() {
        let mut ears = ThreatEars::default();
        ears.hear(&obs(1.0, vec![cue(1, 90, 0, true)]));
        assert!(ears.quiet_for_s(1.0).is_infinite());
        ears.hear(&obs(1.5, vec![cue(1, 90, 0, true), cue(2, 70, 40, false)]));
        assert_eq!(ears.quiet_for_s(1.5), 0.0);
        assert_eq!(ears.signature(), "listener.presence");
    }

    #[test]
    fn contract_beacons_are_no_threat() {
        let mut ears = ThreatEars::default();
        for (id, sig) in [(3, "recorder.beacon"), (4, "buoy.beacon")] {
            let mut c = cue(id, 80, 90, false);
            c.signature_id = sig.into();
            assert!(!ThreatEars::is_threat(&c), "{sig}");
            ears.hear(&obs(1.0, vec![c]));
        }
        assert!(ears.quiet_for_s(1.0).is_infinite());
    }

    #[test]
    fn a_steady_sound_becomes_background_until_it_grows_louder() {
        let cfg = CautiousConfig::default();
        let mut ears = ThreatEars::default();
        let click = |level: i16| {
            let mut c = cue(7, level, 150, false);
            c.signature_id = "chatterer.click".into();
            c
        };
        // A swarm clicking away at a wobbling 63-65 dB: a threat at first.
        let mut t = 0.0;
        while t < f64::from(cfg.habituate_s) - 0.5 {
            ears.hear_with(&obs(t, vec![click(63 + (t as i16 % 3))]), &cfg);
            assert_eq!(ears.quiet_for_s(t), 0.0, "t {t}");
            t += 0.5;
        }
        // ... then background: the silence timer runs although it clicks on.
        for _ in 0..60 {
            ears.hear_with(&obs(t, vec![click(64)]), &cfg);
            t += 0.5;
        }
        assert_eq!(ears.background().collect::<Vec<_>>(), ["chatterer.click"]);
        assert!(ears.quiet_for_s(t) >= 25.0, "{}", ears.quiet_for_s(t));
        assert!(ears.closing(t, &cfg).is_none());
        assert_eq!(ears.take_news().len(), 1);
        // Another signature still counts while the clicks are background.
        ears.hear_with(&obs(t, vec![click(64), cue(2, 60, 20, false)]), &cfg);
        assert_eq!(ears.quiet_for_s(t), 0.0);
        assert_eq!(ears.signature(), "listener.presence");
        // Louder by the margin: a threat again.
        t += 30.0;
        ears.hear_with(&obs(t, vec![click(63 + 6)]), &cfg);
        assert_eq!(ears.quiet_for_s(t), 0.0);
        assert_eq!(ears.signature(), "chatterer.click");
        assert_eq!(ears.background().count(), 0);
    }

    #[test]
    fn a_sound_growing_louder_never_becomes_background() {
        let cfg = CautiousConfig::default();
        let mut ears = ThreatEars::default();
        // +1 dB every 5 s: always more than the margin above the window's start
        // by the time the window is full.
        for i in 0..400 {
            let t = 0.5 * f64::from(i);
            ears.hear_with(&obs(t, vec![cue(2, 50 + (i / 10) as i16, 90, false)]), &cfg);
            assert_eq!(ears.quiet_for_s(t), 0.0, "t {t}");
        }
        assert_eq!(ears.background().count(), 0);
    }

    #[test]
    fn rising_level_is_closing_in() {
        let cfg = CautiousConfig::default();
        let mut ears = ThreatEars::default();
        // Wandering bearing, level flat: not closing.
        for (i, b) in [10u16, 60, 120, 200, 280, 330].iter().enumerate() {
            let t = 1.0 + i as f64;
            ears.hear(&obs(t, vec![cue(2, 70, *b, false)]));
            assert!(ears.closing(t, &cfg).is_none(), "t {t}");
        }
        // Rising 3 dB within the window: closing.
        ears.hear(&obs(7.0, vec![cue(2, 73, 90, false)]));
        let why = ears.closing(7.0, &cfg).expect("rising");
        assert!(why.starts_with("rising"), "{why}");
        // Loud enough on its own.
        let mut near = ThreatEars::default();
        near.hear(&obs(1.0, vec![cue(2, 85, 90, false)]));
        assert!(near.closing(1.0, &cfg).is_some());
        // Not heard this observation: nothing to judge.
        near.hear(&obs(1.5, vec![]));
        assert!(near.closing(1.5, &cfg).is_none());
    }

    #[test]
    fn a_steady_bearing_that_does_not_fade_is_closing_in() {
        let cfg = CautiousConfig::default();
        let mut ears = ThreatEars::default();
        for i in 0..=8 {
            let t = 1.0 + 0.5 * f64::from(i);
            let b = if i % 2 == 0 { 355 } else { 5 };
            ears.hear(&obs(t, vec![cue(2, 70, b, false)]));
        }
        let why = ears.closing(5.0, &cfg).expect("steady bearing");
        assert!(why.starts_with("steady bearing"), "{why}");
        // Fading on the same bearing: moving away.
        let mut away = ThreatEars::default();
        for i in 0..=8 {
            let t = 1.0 + 0.5 * f64::from(i);
            away.hear(&obs(t, vec![cue(2, 75 - i as i16, 90, false)]));
        }
        assert!(away.closing(5.0, &cfg).is_none());
    }

    #[test]
    fn a_short_impulse_between_observations_counts() {
        let mut ears = ThreatEars::default();
        let mut o = obs(3.0, vec![]);
        if let Some(h) = &mut o.heard {
            h.recent.push(HeardCue {
                onset_tick: 150,
                duration_ticks: 6,
                ..cue(3, 70, 10, false)
            });
        }
        ears.hear(&o);
        let q = ears.quiet_for_s(3.0);
        assert!((q - 0.4).abs() < 1e-6, "{q}");
    }
}

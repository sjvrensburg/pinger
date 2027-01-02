//! `stealthy`: flies a [`Briefing`] at speed, and goes dark only while it
//! hears the Listener (open question Q243).
//!
//! This is the play the game means to reward (user, 2026-12-16: "stealthy,
//! but not slow"; crawling the whole dive is turtling). [`Quiet`](crate::Quiet)
//! crawls and never reacts; [`Cautious`](crate::Cautious) hides from every
//! sound it does not know. This pilot knows two sounds by ear, as a player
//! does after the tutorial, and ignores the rest (prey clicks, beacons):
//!
//! * **`listener.presence`** (the wash of its body): **go dark**. Thrusters,
//!   scrubber off, levers at rest, no pings, until the presence
//!   has not been heard for [`StealthyConfig::all_clear_s`]. That is long
//!   on purpose: a Listener that has stopped to look around is silent, and
//!   a hull that has been silent for a few seconds is rock to it (Q244). It
//!   gives up after about 20 s and is heard again as it moves off; flying
//!   on sooner is flying on beside it. Dark for
//!   [`StealthyConfig::dark_max_s`] with the sound still there, it flies on
//!   for [`StealthyConfig::deaf_s`] (a Listener circling a chamber is not
//!   waited out).
//! * **`listener.warning`** (its call after a strike, Q238 and Q240: for a
//!   while the sub's sounds do not draw it, a ping ends that at once):
//!   **leave**. It flies on along the route with no pings for
//!   [`StealthyConfig::flee_s`], then goes dark before the warning runs out
//!   and waits for the all-clear.
//!
//! * **`listener.kill`** (it caught prey): it feeds, still, silent and deaf.
//!   The pilot flies on for [`StealthyConfig::feed_deaf_s`], then goes dark
//!   for [`StealthyConfig::feed_wait_s`]: when it is done feeding it listens
//!   again from wherever it sat, and nothing told the pilot where that is.
//!   One such wait, then none for [`StealthyConfig::feed_rest_s`]: a
//!   Listener feeding its way through a shoal would otherwise hold the
//!   pilot still for the whole dive.
//!
//! * **`latcher.scrape`** (a Latcher on the hull, Q299): **dark and still**
//!   until the scraping stops, as Moss says. A Latcher lets go of a hull it
//!   has not heard for about 8 s, so this costs some ten seconds; flying on
//!   with it draws the Listener. Dark for [`StealthyConfig::shake_max_s`]
//!   with the scrape still there, it flies on and does not try again for
//!   [`StealthyConfig::shake_deaf_s`]. (Before this the pilot had no answer:
//!   on the dive of 2026-12-20 a Latcher rode the hull for 190 s.)
//!
//! * **`siltback.rush`** (a Siltback coming up from the silt, Q356): nothing, on
//!   purpose. It is slower than the sub at cruise, so flying on is the answer;
//!   stopping dark beside it is not. If it takes hold it scrapes like a
//!   Latcher, and the rule above shakes it off.
//!
//! Between threats an inner [`WaypointPilot`] flies the route at its cruise
//! throttle (below cavitation), looking ahead with
//! [`StealthyConfig::pilot`]'s ping. **Air before silence**: above
//! [`StealthyConfig::scrub_above_pct`] cabin CO2 the scrubber runs even
//! dark.
//!
//! Every change of mind is a replay note.
//!
//! The reactions are one piece of code (`Reactions`) over whichever pilot
//! flies: here a [`WaypointPilot`] on a briefing, in the
//! [`Navigator`](crate::Navigator) a helm on Moss's calls (Q260).
//!
//! Measured (diagnosis sections 18 and 19): the contract in 39 of 50
//! generated sectors, against 2 of 10 with both reactions off
//! ([`StealthyConfig::dark_on_presence`], [`StealthyConfig::leave_on_warning`]);
//! leaving on the warning carried nearly all of it. Since Q244 (silent is
//! rock, a keener hydrophone, the waits above, the threat dial) 42 of 50,
//! never struck in 31 and none lost to the Listener.
//! In later sectors the Listener is harder (Q246, diagnosis section 20).

use pinger_agent_protocol::{
    MacroAction, Observation, PilotAction, PilotCommand, PingKind, Request, TrimSetting,
};

use crate::briefing::Briefing;
use crate::cautious::dive_over;
use crate::policy::{Policy, PolicyStatus};
use crate::runner::{RunConfig, RunLimits};
use crate::waypoint_pilot::{PilotConfig, WaypointPilot};

/// The Listener's presence, as the hydrophone names it.
pub const PRESENCE: &str = "listener.presence";
/// The Listener's warning call.
pub const WARNING: &str = "listener.warning";
/// The Listener catching prey.
pub const KILL: &str = "listener.kill";
/// A Latcher scraping on the hull (it scrapes only while it holds on).
pub const SCRAPE: &str = "latcher.scrape";

/// The stealthy bot's knobs.
#[derive(Debug, Clone, PartialEq)]
pub struct StealthyConfig {
    /// The inner pilot's settings.
    pub pilot: PilotConfig,
    /// Go dark on the Listener's presence (off: an experiment's control).
    pub dark_on_presence: bool,
    /// Leave on its warning call (off: an experiment's control).
    pub leave_on_warning: bool,
    /// Dark ends when the Listener has not been heard for this long, seconds.
    pub all_clear_s: f32,
    /// After it catches prey it is deaf about this long, seconds: fly on ...
    pub feed_deaf_s: f32,
    /// ... and then be dark this long while it starts listening again, seconds.
    pub feed_wait_s: f32,
    /// After such a wait, kills are not acted on for this long, seconds.
    pub feed_rest_s: f32,
    /// Dark this long with the Listener still heard, it flies on, seconds ...
    pub dark_max_s: f32,
    /// ... and does not go dark for its presence again for this long, seconds.
    pub deaf_s: f32,
    /// After the warning call starts, fly on (no pings) this long, seconds,
    /// then go dark. Keep it under the game's warning time, which is
    /// shorter in later sectors (`fauna.ron` `listener_later_sectors`, Q246:
    /// 18 s at the least).
    pub flee_s: f32,
    /// Go dark and still while a Latcher scrapes on the hull (Q299; off: an
    /// experiment's control).
    pub still_on_scrape: bool,
    /// The Latcher has let go when the scrape has not been heard for this
    /// long, seconds.
    pub scrape_clear_s: f32,
    /// Dark this long with the scrape still heard, it flies on, seconds ...
    pub shake_max_s: f32,
    /// ... and does not go dark for a scrape again for this long, seconds.
    pub shake_deaf_s: f32,
    /// Run the scrubber, even dark, above this cabin CO2, percent ...
    pub scrub_above_pct: f32,
    /// ... until it is back under this, percent.
    pub scrub_until_pct: f32,
}

impl Default for StealthyConfig {
    fn default() -> Self {
        Self {
            pilot: PilotConfig {
                look_ping: PingKind::Tick,
                ..PilotConfig::default()
            },
            dark_on_presence: true,
            leave_on_warning: true,
            all_clear_s: 30.0,
            feed_deaf_s: 24.0,
            feed_wait_s: 20.0,
            feed_rest_s: 90.0,
            dark_max_s: 90.0,
            deaf_s: 30.0,
            flee_s: 15.0,
            still_on_scrape: true,
            scrape_clear_s: 2.0,
            shake_max_s: 30.0,
            shake_deaf_s: 45.0,
            scrub_above_pct: 3.5,
            scrub_until_pct: 2.0,
        }
    }
}

/// What it is doing about the Listener.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    /// Flying the route.
    Fly,
    /// Dark since this game time.
    Dark { since_s: f64 },
    /// Leaving after a warning call first heard at this game time.
    Flee { since_s: f64 },
}

/// Counters for the run record.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StealthyStats {
    /// Times it went dark.
    pub darks: u32,
    /// Game seconds spent dark.
    pub dark_s: f64,
    /// Warning calls it left on.
    pub flees: u32,
    /// Times it gave up waiting dark.
    pub gave_up: u32,
    /// Times it went dark to shake off a Latcher (Q299).
    pub shakes: u32,
}

/// The game time `sig` was last heard in `obs` (now, if it is sounding).
pub(crate) fn last_heard(obs: &Observation, sig: &str) -> Option<f64> {
    let heard = obs.heard.as_ref()?;
    let is = |c: &&pinger_agent_protocol::HeardCue| !c.is_self && c.signature_id == sig;
    if heard.active.iter().any(|c| is(&c)) {
        return Some(obs.time_s);
    }
    heard
        .recent
        .iter()
        .filter(is)
        .map(|c| ((c.onset_tick + u64::from(c.duration_ticks)) as f64 / 60.0).min(obs.time_s))
        .reduce(f64::max)
}

/// The reactions to the Listener's three sounds (the [module docs](self)),
/// over whichever pilot flies: the `stealthy` bot's [`WaypointPilot`] or the
/// [`Navigator`](crate::Navigator)'s helm. It hears, keeps the mode and its
/// counters, and leaves replay notes; the bot asks it what to do.
#[derive(Debug, Clone)]
pub(crate) struct Reactions {
    cfg: StealthyConfig,
    mode: Mode,
    /// Game time the presence was last heard.
    presence_s: Option<f64>,
    /// Game time it was last heard catching prey.
    kill_s: Option<f64>,
    /// Kills heard before this game time are not acted on.
    kill_rest_until_s: f64,
    /// Game time the warning call was last heard.
    warning_s: Option<f64>,
    /// The presence is ignored until this game time.
    deaf_until_s: f64,
    /// Game time a Latcher's scrape was last heard.
    scrape_s: Option<f64>,
    /// Dark to shake off a Latcher (the dark mode's reason).
    shaking: bool,
    /// The scrape is ignored until this game time.
    scrape_deaf_until_s: f64,
    scrubbing: bool,
    last_t: Option<f64>,
    stats: StealthyStats,
    notes: Vec<Request>,
}

impl Reactions {
    pub(crate) fn new(cfg: StealthyConfig) -> Self {
        Self {
            cfg,
            mode: Mode::Fly,
            presence_s: None,
            kill_s: None,
            kill_rest_until_s: 0.0,
            warning_s: None,
            deaf_until_s: 0.0,
            scrape_s: None,
            shaking: false,
            scrape_deaf_until_s: 0.0,
            scrubbing: false,
            last_t: None,
            stats: StealthyStats::default(),
            notes: Vec::new(),
        }
    }

    /// The settings.
    pub(crate) fn config(&self) -> &StealthyConfig {
        &self.cfg
    }

    /// What it is doing now.
    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    /// The counters.
    pub(crate) fn stats(&self) -> StealthyStats {
        self.stats
    }

    fn note(&mut self, obs: &Observation, text: &str) {
        self.notes.push(Request::Note {
            text: format!("{text} at tick {}", obs.tick),
        });
    }

    /// The notes not yet sent.
    pub(crate) fn drain_notes(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.notes)
    }

    /// Seconds since `at` (infinite: never).
    fn since(t: f64, at: Option<f64>) -> f64 {
        at.map_or(f64::INFINITY, |a| t - a)
    }

    /// One decision at game time `t`: count the time dark and, while the
    /// pilot is still `running`, hear and change mode.
    pub(crate) fn hear(&mut self, obs: &Observation, t: f64, running: bool) {
        let dt = self.last_t.map_or(0.0, |l| (t - l).max(0.0));
        self.last_t = Some(t);
        if matches!(self.mode, Mode::Dark { .. }) {
            self.stats.dark_s += dt;
        }
        if running {
            self.decide(obs);
        }
    }

    /// Hear, and change mode.
    fn decide(&mut self, obs: &Observation) {
        let t = obs.time_s;
        let step = f64::from(self.cfg.pilot.step_s);
        if let Some(at) = last_heard(obs, PRESENCE) {
            self.presence_s = Some(self.presence_s.map_or(at, |p| p.max(at)));
        }
        if let Some(at) = last_heard(obs, KILL).filter(|at| *at >= self.kill_rest_until_s) {
            self.kill_s = Some(self.kill_s.map_or(at, |k| k.max(at)));
        }
        // It has fed and is about to listen again.
        let fed = Self::since(t, self.kill_s);
        let waking = fed >= f64::from(self.cfg.feed_deaf_s)
            && fed < f64::from(self.cfg.feed_deaf_s + self.cfg.feed_wait_s);
        let before = self.warning_s;
        if let Some(at) = last_heard(obs, WARNING) {
            self.warning_s = Some(before.map_or(at, |p| p.max(at)));
        }
        let warning_now = self.cfg.leave_on_warning && Self::since(t, self.warning_s) <= step;
        // A call that was not sounding at the last look: it struck.
        let warning_onset = warning_now && Self::since(t, before) > 2.0 * step + 1e-6;
        let presence_now = self.cfg.dark_on_presence
            && Self::since(t, self.presence_s) <= step
            && t >= self.deaf_until_s;
        if let Some(at) = last_heard(obs, SCRAPE) {
            self.scrape_s = Some(self.scrape_s.map_or(at, |p| p.max(at)));
        }
        let scrape_now = self.cfg.still_on_scrape
            && Self::since(t, self.scrape_s) <= step
            && t >= self.scrape_deaf_until_s;
        let clear = f64::from(self.cfg.all_clear_s);
        match self.mode {
            Mode::Fly => {
                if warning_onset {
                    self.mode = Mode::Flee { since_s: t };
                    self.stats.flees += 1;
                    self.note(obs, "warning call: leaving, no pings");
                } else if scrape_now {
                    self.mode = Mode::Dark { since_s: t };
                    self.shaking = true;
                    self.stats.shakes += 1;
                    self.note(obs, "a Latcher on the hull: dark and still");
                } else if presence_now {
                    self.mode = Mode::Dark { since_s: t };
                    self.stats.darks += 1;
                    self.note(obs, "heard the Listener: dark");
                } else if waking {
                    self.mode = Mode::Dark { since_s: t };
                    self.kill_rest_until_s =
                        t + f64::from(self.cfg.feed_wait_s + self.cfg.feed_rest_s);
                    self.stats.darks += 1;
                    self.note(obs, "it has fed and will listen again: dark");
                }
            }
            Mode::Flee { since_s } => {
                if t - since_s >= f64::from(self.cfg.flee_s) {
                    self.mode = Mode::Dark { since_s: t };
                    self.stats.darks += 1;
                    self.note(obs, "the warning is running out: dark");
                }
            }
            Mode::Dark { since_s } => {
                let quiet = Self::since(t, self.presence_s).min(Self::since(t, self.warning_s));
                if warning_onset {
                    self.mode = Mode::Flee { since_s: t };
                    self.shaking = false;
                    self.stats.flees += 1;
                    self.note(obs, "warning call while dark: leaving, no pings");
                } else if self.shaking {
                    let held = Self::since(t, self.scrape_s) <= f64::from(self.cfg.scrape_clear_s);
                    if !held {
                        self.shaking = false;
                        self.note(obs, "the Latcher let go");
                        // With the Listener about it stays dark for that.
                        if quiet >= clear {
                            self.mode = Mode::Fly;
                        }
                    } else if t - since_s >= f64::from(self.cfg.shake_max_s) {
                        self.shaking = false;
                        self.scrape_deaf_until_s = t + f64::from(self.cfg.shake_deaf_s);
                        self.stats.gave_up += 1;
                        self.mode = Mode::Fly;
                        self.note(obs, "the Latcher holds on: flying on with it");
                    }
                } else if waking {
                    // Stay down until it has had time to move off.
                } else if quiet >= clear {
                    self.mode = Mode::Fly;
                    self.note(obs, "all clear: flying on");
                } else if t - since_s >= f64::from(self.cfg.dark_max_s) {
                    self.mode = Mode::Fly;
                    self.deaf_until_s = t + f64::from(self.cfg.deaf_s);
                    self.stats.gave_up += 1;
                    self.note(obs, "it is not leaving: flying on");
                }
            }
        }
    }

    /// Everything off and still: the dark command.
    pub(crate) fn dark() -> PilotCommand {
        PilotCommand {
            throttle: 0.0,
            yaw: 0.0,
            trim: TrimSetting::Neutral,
            scrubber: false,
            thrusters: false,
            silent_running: true,
            actions: Vec::new(),
        }
    }

    /// The pilot's command as the mode allows it: no pings while leaving,
    /// and air before silence (the scrubber above
    /// [`StealthyConfig::scrub_above_pct`] cabin CO2).
    pub(crate) fn finish(&mut self, cmd: &mut PilotCommand, co2_pct: f32) {
        if matches!(self.mode, Mode::Flee { .. }) {
            cmd.actions
                .retain(|a| !matches!(a, PilotAction::Ping { .. }));
        }
        if self.scrubbing {
            self.scrubbing = co2_pct > self.cfg.scrub_until_pct;
        } else {
            self.scrubbing = co2_pct >= self.cfg.scrub_above_pct;
        }
        cmd.scrubber |= self.scrubbing;
    }
}

/// The stealthy bot. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Stealthy {
    pilot: WaypointPilot,
    react: Reactions,
}

impl Stealthy {
    /// A stealthy bot for `briefing` with default settings.
    pub fn new(briefing: Briefing) -> Self {
        Self::with_config(briefing, StealthyConfig::default())
    }

    /// A stealthy bot for `briefing` with `cfg`.
    pub fn with_config(briefing: Briefing, cfg: StealthyConfig) -> Self {
        Self {
            pilot: WaypointPilot::with_config(briefing, cfg.pilot.clone()),
            react: Reactions::new(cfg),
        }
    }

    /// The run settings: the pilot's, with time for the waits (the game
    /// judges the hull).
    pub fn run_config(seed: u64) -> RunConfig {
        let mut cfg = WaypointPilot::run_config(seed);
        cfg.limits = RunLimits {
            max_game_s: 2400.0,
            stall_s: 300.0,
            max_hull_loss_pct: 101.0,
            max_idle_batches: 50,
        };
        cfg
    }

    /// The inner pilot.
    pub fn pilot(&self) -> &WaypointPilot {
        &self.pilot
    }

    /// The counters.
    pub fn stats(&self) -> StealthyStats {
        self.react.stats()
    }
}

impl Policy for Stealthy {
    fn name(&self) -> &str {
        "stealthy"
    }

    fn act(&mut self, obs: &Observation) -> Vec<Request> {
        let Some(g) = self.pilot.sense(obs) else {
            return self.pilot.board(obs);
        };
        if let Some(why) = dive_over(obs) {
            self.pilot.fail(why);
        }
        self.react
            .hear(obs, g.t, self.pilot.status() == PolicyStatus::Running);
        let (mut pilot, hold_s) = match self.react.mode() {
            Mode::Dark { .. } => (Reactions::dark(), self.react.config().pilot.step_s),
            Mode::Fly | Mode::Flee { .. } => {
                let plan = self.pilot.plan(obs, &g);
                let hold_s = plan.hold_s;
                (self.pilot.command(plan, &g), hold_s)
            }
        };
        self.react.finish(&mut pilot, g.co2);
        let mut out = self.pilot.drain_notes();
        out.append(&mut self.react.drain_notes());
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
    use pinger_agent_protocol::{HeardCue, HearingReadout, HudFrame};

    use super::*;
    use crate::briefing::{Leg, LegKind};

    fn bot() -> Stealthy {
        Stealthy::new(Briefing {
            name: "test".into(),
            start: "here".into(),
            start_depth_m: 100.0,
            thermoclines_m: vec![],
            legs: vec![Leg {
                name: "leg".into(),
                kind: LegKind::Transit,
                bearing_deg: 0.0,
                distance_m: 2000.0,
                depth_m: 100.0,
                arrives_in: None,
                radius_m: None,
                task: None,
            }],
        })
    }

    fn obs(t: f64, heard: &[&str]) -> Observation {
        Observation {
            tick: (t * 60.0) as u64,
            time_s: t,
            screen: "dive".into(),
            hud: Some(HudFrame {
                depth_m: 100.0,
                co2_pct: 0.5,
                ..Default::default()
            }),
            heard: Some(HearingReadout {
                active: heard
                    .iter()
                    .enumerate()
                    .map(|(i, s)| HeardCue {
                        id: i as u64,
                        signature_id: (*s).into(),
                        level_db: 70,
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

    fn pings(c: &PilotCommand) -> bool {
        c.actions
            .iter()
            .any(|a| matches!(a, PilotAction::Ping { .. }))
    }

    /// Fly from `from` to `to` in half-second steps hearing `heard`; the
    /// commands.
    fn fly(b: &mut Stealthy, from: f64, to: f64, heard: &[&str]) -> Vec<PilotCommand> {
        let mut out = Vec::new();
        let mut t = from;
        while t < to {
            out.push(command(&b.act(&obs(t, heard))));
            t += 0.5;
        }
        out
    }

    #[test]
    fn it_flies_at_speed_and_ignores_prey() {
        let mut b = bot();
        let cmds = fly(&mut b, 0.0, 10.0, &["chatterer.click", "recorder.beacon"]);
        let last = cmds.last().expect("commands");
        assert!(last.thrusters && !last.silent_running);
        assert!(last.throttle > 0.3, "above the crawl: {}", last.throttle);
        assert_eq!(b.stats().darks, 0);
    }

    #[test]
    fn the_presence_sends_it_dark_until_the_all_clear() {
        let mut b = bot();
        fly(&mut b, 0.0, 5.0, &[]);
        let dark = fly(&mut b, 5.0, 10.0, &[PRESENCE]);
        for c in &dark {
            assert!(!c.thrusters && !c.scrubber && c.throttle == 0.0);
            assert!(!pings(c));
        }
        // Still dark just after it fades, flying again after the all-clear.
        let after = fly(&mut b, 10.0, 45.0, &[]);
        assert!(!after[40].thrusters, "still dark 20 s after it faded");
        assert!(after.last().expect("commands").thrusters);
        assert_eq!(b.stats().darks, 1);
        assert!(b.stats().dark_s > 30.0);
    }

    #[test]
    fn after_a_kill_it_flies_on_then_waits_dark_while_the_listener_wakes() {
        let mut b = bot();
        fly(&mut b, 0.0, 2.0, &[]);
        fly(&mut b, 2.0, 3.0, &[KILL]);
        // Deaf while it feeds: on along the route.
        let on = fly(&mut b, 3.0, 25.0, &[]);
        assert!(on.iter().all(|c| c.thrusters));
        // Then dark while it starts listening again ...
        let wait = fly(&mut b, 27.0, 45.0, &[]);
        assert!(wait.iter().all(|c| !c.thrusters));
        // ... and on.
        let after = fly(&mut b, 47.0, 60.0, &[]);
        assert!(after.last().expect("commands").thrusters);
        // A second kill soon after does not stop it again.
        fly(&mut b, 60.0, 61.0, &[KILL]);
        let on = fly(&mut b, 61.0, 110.0, &[]);
        assert!(on.iter().all(|c| c.thrusters));
        assert_eq!(b.stats().darks, 1);
    }

    #[test]
    fn a_listener_that_stays_is_not_waited_out() {
        let mut b = bot();
        let cmds = fly(&mut b, 0.0, 100.0, &[PRESENCE]);
        assert!(!cmds[10].thrusters);
        assert!(cmds.last().expect("commands").thrusters);
        assert_eq!(b.stats().gave_up, 1);
    }

    #[test]
    fn the_warning_call_means_leave_without_pings_then_dark() {
        let mut b = bot();
        fly(&mut b, 0.0, 5.0, &[]);
        let flee = fly(&mut b, 5.0, 19.0, &[WARNING, PRESENCE]);
        for c in &flee {
            assert!(c.thrusters && c.throttle > 0.0);
            assert!(!pings(c));
        }
        let dark = fly(&mut b, 19.0, 30.0, &[WARNING]);
        assert!(!dark.last().expect("commands").thrusters);
        let after = fly(&mut b, 30.0, 65.0, &[]);
        assert!(after.last().expect("commands").thrusters);
        assert_eq!((b.stats().flees, b.stats().darks), (1, 1));
    }

    /// Q299: Moss says "thrusters, scrubber off; drift until the
    /// scraping stops", and the pilot does.
    #[test]
    fn a_latcher_on_the_hull_means_dark_and_still_until_the_scraping_stops() {
        let mut b = bot();
        fly(&mut b, 0.0, 5.0, &[]);
        let dark = fly(&mut b, 5.0, 14.0, &[SCRAPE]);
        for c in &dark {
            assert!(!c.thrusters && !c.scrubber && c.throttle == 0.0);
            assert!(c.silent_running && !pings(c));
        }
        // It lets go: a moment to be sure, then on. No long all-clear as
        // for the Listener.
        let after = fly(&mut b, 14.0, 20.0, &[]);
        assert!(after.last().expect("commands").thrusters);
        assert!(after.iter().filter(|c| !c.thrusters).count() <= 5);
        let s = b.stats();
        assert_eq!((s.shakes, s.darks, s.gave_up), (1, 0, 0));
    }

    #[test]
    fn a_latcher_that_holds_on_is_not_waited_out_and_the_listener_still_counts() {
        let mut b = bot();
        // It will not let go: fly on, and leave it alone for a while.
        let cmds = fly(&mut b, 0.0, 60.0, &[SCRAPE]);
        assert!(!cmds[20].thrusters, "dark at 10 s");
        assert!(cmds.last().expect("commands").thrusters, "flying at 60 s");
        assert_eq!((b.stats().shakes, b.stats().gave_up), (1, 1));
        // After the rest it tries again.
        let again = fly(&mut b, 60.0, 90.0, &[SCRAPE]);
        assert!(!again.last().expect("commands").thrusters);
        assert_eq!(b.stats().shakes, 2);

        // The Listener comes while it shakes one off: it stays dark for
        // the Listener after the Latcher lets go.
        let mut b = bot();
        fly(&mut b, 0.0, 5.0, &[SCRAPE]);
        fly(&mut b, 5.0, 12.0, &[SCRAPE, PRESENCE]);
        let after = fly(&mut b, 12.0, 30.0, &[]);
        assert!(after.iter().all(|c| !c.thrusters), "still dark for it");
        let later = fly(&mut b, 30.0, 50.0, &[]);
        assert!(later.last().expect("commands").thrusters);
        // The warning call still means leave.
        let mut b = bot();
        fly(&mut b, 0.0, 5.0, &[SCRAPE]);
        let flee = fly(&mut b, 5.0, 10.0, &[SCRAPE, WARNING]);
        assert!(flee.last().expect("commands").thrusters);
        assert_eq!(b.stats().flees, 1);
    }

    #[test]
    fn air_comes_before_silence() {
        let mut b = bot();
        let mut o = obs(0.0, &[PRESENCE]);
        o.hud.as_mut().expect("hud").co2_pct = 4.0;
        let c = command(&b.act(&o));
        assert!(!c.thrusters && c.scrubber);
    }
}

//! Drives a [`Policy`] over any [`Transport`] and judges the run.
//!
//! The runner says hello, resets the game, then loops: the policy's
//! requests go out, the newest observation comes back to the policy. It
//! stops when the policy is done or failed, or when the run goes wrong:
//!
//! * **crash**: the transport failed, the game answered an error, or the
//!   policy panicked;
//! * **stall**: the policy's [`progress`](Policy::progress) did not grow for
//!   [`RunLimits::stall_s`] game seconds;
//! * **hull damage**: the hull gauge lost more than
//!   [`RunLimits::max_hull_loss_pct`];
//! * **timeout**: more than [`RunLimits::max_game_s`] game seconds.
//!
//! Whatever the outcome, it then asks the game to write the run's `.pingrec`
//! to [`RunConfig::replay_path`] (a path on the game's machine) and puts the
//! path in the [`RunReport`], so a failure always comes with its replay.
//!
//! The runner measures wall-clock time only to report the speed-up (game
//! seconds per wall second); nothing the policy sees depends on it.

use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use pinger_agent_protocol::{
    Channel, MacroAction, MacroStop, ObsConfig, Observation, ObservationMsg, PROTOCOL_VERSION,
    PilotAction, PingKind, Request, Response, SalientEvent,
};

use crate::policy::{OraclePolicy, Policy, PolicyStatus, advances_time};
use crate::transport::Transport;
use crate::view::{ViewConfig, ViewDirector};

/// When a run counts as failed.
#[derive(Debug, Clone, PartialEq)]
pub struct RunLimits {
    /// Give up after this many game seconds.
    pub max_game_s: f64,
    /// A stall: no growth of [`Policy::progress`] for this many game seconds.
    pub stall_s: f64,
    /// Fail once the hull gauge has lost more than this, percent.
    pub max_hull_loss_pct: f32,
    /// Fail after this many policy batches that did not advance time in a row.
    pub max_idle_batches: u32,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            max_game_s: 1800.0,
            stall_s: 90.0,
            max_hull_loss_pct: 25.0,
            max_idle_batches: 50,
        }
    }
}

/// How to start and judge a run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunConfig {
    /// Run seed (`None`: the server's default).
    pub seed: Option<u64>,
    /// Tunables overrides (file name → RON).
    pub tunables: BTreeMap<String, String>,
    /// What observations include.
    pub obs: ObsConfig,
    /// Events that stop macros early.
    pub salient: Vec<SalientEvent>,
    /// Failure limits.
    pub limits: RunLimits,
    /// Where the game writes the `.pingrec` when the run ends (its own
    /// filesystem, relative to its working directory). `None`: no replay.
    pub replay_path: Option<String>,
    /// What the bot looks at (Q298: the sonar, large, so the replay shows
    /// it). `None`: the policy's commands go out as they are.
    pub view: Option<ViewConfig>,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            seed: Some(0),
            tunables: BTreeMap::new(),
            obs: ObsConfig::default(),
            salient: SalientEvent::default_set(),
            limits: RunLimits::default(),
            replay_path: None,
            view: Some(ViewConfig::default()),
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq)]
pub enum RunOutcome {
    /// The policy finished.
    Completed,
    /// The policy gave up.
    PolicyFailed(String),
    /// Transport failure, game error or policy panic.
    Crash(String),
    /// No progress for too long.
    Stall {
        /// Game time of the last progress, seconds.
        last_progress_s: f64,
        /// The progress value then.
        progress: f64,
    },
    /// Too much hull damage.
    HullDamage {
        /// Hull gauge at the end, percent.
        hull_pct: f32,
    },
    /// The run took longer than [`RunLimits::max_game_s`].
    Timeout,
    /// The observation hook stopped the run.
    Aborted(String),
    /// The game asked to exit.
    GameExited,
}

/// Pings the policy asked for, by kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PingCounts {
    /// Ticks.
    pub tick: u32,
    /// Sweeps.
    pub sweep: u32,
}

impl PingCounts {
    fn add(&mut self, kind: PingKind) {
        match kind {
            PingKind::Tick => self.tick += 1,
            PingKind::Sweep => self.sweep += 1,
        }
    }

    /// All kinds.
    pub fn total(&self) -> u32 {
        self.tick + self.sweep
    }
}

/// What happened in a run.
#[derive(Debug, Clone)]
pub struct RunReport {
    /// The policy's name.
    pub policy: String,
    /// The observation channel it played on (also in the replay header).
    pub channel: Channel,
    /// How it ended.
    pub outcome: RunOutcome,
    /// Where the game wrote the replay, if it did.
    pub replay_path: Option<String>,
    /// Why the replay could not be written, if it could not.
    pub replay_error: Option<String>,
    /// Game seconds played.
    pub game_s: f64,
    /// Wall-clock seconds the run took (hello to the last observation).
    pub wall_s: f64,
    /// Requests sent.
    pub requests: u64,
    /// Pings requested (sent to the game; some may have been refused).
    pub pings_requested: PingCounts,
    /// Pings the game refused for lack of capacitor charge.
    pub pings_refused: u32,
    /// Hull impacts felt.
    pub impacts: u32,
    /// Hull gauge at the end, percent.
    pub hull_pct: f32,
    /// The policy's final progress value.
    pub progress: f64,
    /// The last observation.
    pub last_observation: Option<Box<Observation>>,
}

impl RunReport {
    /// A report of a run that has not started, for `policy`: completed (until
    /// told otherwise), nothing played.
    pub fn empty(policy: &str) -> Self {
        Self {
            policy: policy.to_owned(),
            channel: Channel::Fair,
            outcome: RunOutcome::Completed,
            replay_path: None,
            replay_error: None,
            game_s: 0.0,
            wall_s: 0.0,
            requests: 0,
            pings_requested: PingCounts::default(),
            pings_refused: 0,
            impacts: 0,
            hull_pct: 100.0,
            progress: 0.0,
            last_observation: None,
        }
    }

    /// Whether the policy completed its task.
    pub fn is_success(&self) -> bool {
        self.outcome == RunOutcome::Completed
    }

    /// Game seconds per wall-clock second.
    pub fn speedup(&self) -> f64 {
        if self.wall_s > 0.0 {
            self.game_s / self.wall_s
        } else {
            f64::INFINITY
        }
    }
}

impl fmt::Display for RunReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} [{}]: {:?} after {:.1} game s in {:.1} wall s ({:.1}x real time), {} requests, \
             pings {}T/{}S ({} refused), {} impacts, hull {:.0} %, progress {:.2}",
            self.policy,
            match self.channel {
                Channel::Fair => "fair",
                Channel::Oracle => "oracle",
            },
            self.outcome,
            self.game_s,
            self.wall_s,
            self.speedup(),
            self.requests,
            self.pings_requested.tick,
            self.pings_requested.sweep,
            self.pings_refused,
            self.impacts,
            self.hull_pct,
            self.progress,
        )?;
        match (&self.replay_path, &self.replay_error) {
            (Some(p), _) => write!(f, "; replay: {p}"),
            (None, Some(e)) => write!(f, "; replay NOT written: {e}"),
            (None, None) => Ok(()),
        }
    }
}

/// Run `policy` over `transport` with `config`. See the [module docs](self).
pub fn run(
    transport: &mut dyn Transport,
    policy: &mut dyn Policy,
    config: &RunConfig,
) -> RunReport {
    run_with_hook(transport, policy, config, &mut |_| None)
}

/// [`run`], calling `hook` with every observation; a `Some(reason)` from it
/// ends the run as [`RunOutcome::Aborted`] (test harnesses use this for
/// their own checks).
pub fn run_with_hook(
    transport: &mut dyn Transport,
    policy: &mut dyn Policy,
    config: &RunConfig,
    hook: &mut dyn FnMut(&Observation) -> Option<String>,
) -> RunReport {
    run_driver(transport, &mut FairDriver(policy), config, hook)
}

/// [`run`] for an [`OraclePolicy`]: the game is reset on the oracle channel
/// and the policy gets every observation with its oracle data (P4-11).
pub fn run_oracle(
    transport: &mut dyn Transport,
    policy: &mut dyn OraclePolicy,
    config: &RunConfig,
) -> RunReport {
    run_oracle_with_hook(transport, policy, config, &mut |_| None)
}

/// [`run_oracle`] with an observation hook, as [`run_with_hook`].
pub fn run_oracle_with_hook(
    transport: &mut dyn Transport,
    policy: &mut dyn OraclePolicy,
    config: &RunConfig,
    hook: &mut dyn FnMut(&Observation) -> Option<String>,
) -> RunReport {
    run_driver(transport, &mut OracleDriver(policy), config, hook)
}

/// A fair or an oracle policy, as the run loop sees it.
trait Driver {
    fn name(&self) -> &str;
    fn channel(&self) -> Channel;
    fn act(&mut self, msg: &ObservationMsg) -> Vec<Request>;
    fn status(&self) -> PolicyStatus;
    fn progress(&self) -> f64;
}

/// A fair policy: handed the fair part of each message only.
struct FairDriver<'a>(&'a mut dyn Policy);

impl Driver for FairDriver<'_> {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn channel(&self) -> Channel {
        self.0.channel()
    }
    fn act(&mut self, msg: &ObservationMsg) -> Vec<Request> {
        self.0.act(&msg.fair)
    }
    fn status(&self) -> PolicyStatus {
        self.0.status()
    }
    fn progress(&self) -> f64 {
        self.0.progress()
    }
}

/// An oracle policy: handed the whole message.
struct OracleDriver<'a>(&'a mut dyn OraclePolicy);

impl Driver for OracleDriver<'_> {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn channel(&self) -> Channel {
        Channel::Oracle
    }
    fn act(&mut self, msg: &ObservationMsg) -> Vec<Request> {
        self.0.act(msg)
    }
    fn status(&self) -> PolicyStatus {
        self.0.status()
    }
    fn progress(&self) -> f64 {
        self.0.progress()
    }
}

fn run_driver(
    transport: &mut dyn Transport,
    policy: &mut dyn Driver,
    config: &RunConfig,
    hook: &mut dyn FnMut(&Observation) -> Option<String>,
) -> RunReport {
    let mut state = RunState {
        report: RunReport {
            channel: policy.channel(),
            ..RunReport::empty(policy.name())
        },
        start_hull: None,
    };
    let started = Instant::now();
    let outcome = state.play(transport, policy, config, hook);
    state.report.wall_s = started.elapsed().as_secs_f64();
    state.report.outcome = outcome;
    state.report.progress = policy.progress();

    // Leave the verdict in the replay, then write it.
    let _ = state.send(
        transport,
        &Request::Note {
            text: format!("run ended: {:?}", state.report.outcome),
        },
    );
    if let Some(path) = &config.replay_path {
        match state.send(transport, &Request::SaveReplay { path: path.clone() }) {
            Ok(Response::Ok { .. }) => state.report.replay_path = Some(path.clone()),
            Ok(other) => state.report.replay_error = Some(format!("{other:?}")),
            Err(e) => state.report.replay_error = Some(e),
        }
    }
    state.report
}

struct RunState {
    report: RunReport,
    start_hull: Option<f32>,
}

impl RunState {
    fn send(&mut self, transport: &mut dyn Transport, req: &Request) -> Result<Response, String> {
        self.report.requests += 1;
        count_pings(req, &mut self.report.pings_requested);
        transport.send(req).map_err(|e| e.to_string())
    }

    /// Send a request that must be answered by an observation.
    fn observe_via(
        &mut self,
        transport: &mut dyn Transport,
        req: &Request,
    ) -> Result<ObservationMsg, RunOutcome> {
        match self.send(transport, req) {
            Ok(Response::Observation(obs)) => Ok(*obs),
            Ok(other) => Err(RunOutcome::Crash(format!("{req:?} was answered {other:?}"))),
            Err(e) => Err(RunOutcome::Crash(format!("transport: {e}"))),
        }
    }

    fn play(
        &mut self,
        transport: &mut dyn Transport,
        policy: &mut dyn Driver,
        config: &RunConfig,
        hook: &mut dyn FnMut(&Observation) -> Option<String>,
    ) -> RunOutcome {
        let hello = Request::Hello {
            protocol_version: PROTOCOL_VERSION,
            client: policy.name().to_owned(),
        };
        match self.send(transport, &hello) {
            Ok(Response::Hello { .. }) => {}
            Ok(other) => return RunOutcome::Crash(format!("hello was answered {other:?}")),
            Err(e) => return RunOutcome::Crash(format!("transport: {e}")),
        }
        let reset = Request::Reset {
            seed: config.seed,
            tunables: config.tunables.clone(),
            backend: None,
            channel: policy.channel(),
            obs: config.obs,
            salient: config.salient.clone(),
        };
        let mut obs = match self.observe_via(transport, &reset) {
            Ok(o) => o,
            Err(e) => return e,
        };

        let limits = &config.limits;
        let mut best_progress = f64::NEG_INFINITY;
        let mut best_progress_s = obs.time_s;
        let mut idle_batches = 0;
        let mut director = config.view.map(ViewDirector::new);
        loop {
            if policy.channel() == Channel::Fair && obs.oracle.is_some() {
                return RunOutcome::Crash("a fair session returned oracle data".into());
            }
            if let Some(verdict) = self.judge(&obs, limits) {
                return verdict;
            }
            if let Some(reason) = hook(&obs) {
                return RunOutcome::Aborted(reason);
            }
            match policy.status() {
                PolicyStatus::Running => {}
                PolicyStatus::Done => return RunOutcome::Completed,
                PolicyStatus::Failed(why) => return RunOutcome::PolicyFailed(why),
            }
            let progress = policy.progress();
            if progress > best_progress + 1e-6 {
                best_progress = progress;
                best_progress_s = obs.time_s;
            } else if obs.time_s - best_progress_s > limits.stall_s {
                return RunOutcome::Stall {
                    last_progress_s: best_progress_s,
                    progress: best_progress,
                };
            }

            let batch = match catch_unwind(AssertUnwindSafe(|| policy.act(&obs))) {
                Ok(mut b) => {
                    if let Some(d) = &mut director {
                        d.direct(&obs.fair, &mut b);
                    }
                    b
                }
                Err(panic) => {
                    return RunOutcome::Crash(format!("policy panicked: {}", panic_text(&*panic)));
                }
            };
            let mut advanced = false;
            for req in &batch {
                match self.send(transport, req) {
                    Ok(Response::Observation(o)) => {
                        advanced |= advances_time(req);
                        if let Some(r) = &o.macro_result
                            && r.stop == MacroStop::Exited
                        {
                            self.record(&o);
                            return RunOutcome::GameExited;
                        }
                        obs = *o;
                    }
                    Ok(Response::Ok { .. }) => {}
                    Ok(other) => {
                        return RunOutcome::Crash(format!("{req:?} was answered {other:?}"));
                    }
                    Err(e) => return RunOutcome::Crash(format!("transport: {e}")),
                }
            }
            if !advanced {
                idle_batches += 1;
                if idle_batches > limits.max_idle_batches {
                    return RunOutcome::Crash(format!(
                        "the policy sent {idle_batches} batches in a row that did not advance time"
                    ));
                }
                if !batch.iter().any(|r| matches!(r, Request::Observe)) {
                    obs = match self.observe_via(transport, &Request::Observe) {
                        Ok(o) => o,
                        Err(e) => return e,
                    };
                }
            } else {
                idle_batches = 0;
            }
            self.record(&obs);
        }
    }

    /// Book-keeping from an observation.
    fn record(&mut self, obs: &Observation) {
        self.report.game_s = obs.time_s;
        if let Some(hud) = &obs.hud {
            self.report.hull_pct = hud.hull_pct;
            self.start_hull.get_or_insert(hud.hull_pct);
        }
        if let Some(i) = &obs.impact {
            self.report.impacts = i.count;
        }
        if let Some(s) = &obs.sonar {
            self.report.pings_refused = s.refused_count;
        }
        self.report.last_observation = Some(Box::new(obs.clone()));
    }

    /// A failing verdict on `obs`, if any.
    fn judge(&mut self, obs: &Observation, limits: &RunLimits) -> Option<RunOutcome> {
        self.record(obs);
        if let (Some(start), Some(hud)) = (self.start_hull, &obs.hud)
            && start - hud.hull_pct > limits.max_hull_loss_pct
        {
            return Some(RunOutcome::HullDamage {
                hull_pct: hud.hull_pct,
            });
        }
        if obs.time_s > limits.max_game_s {
            return Some(RunOutcome::Timeout);
        }
        None
    }
}

fn count_pings(req: &Request, counts: &mut PingCounts) {
    let actions: &[PilotAction] = match req {
        Request::Act { pilot: Some(p), .. } => &p.actions,
        Request::Macro {
            action: MacroAction::Hold { pilot, .. },
        } => &pilot.actions,
        Request::Macro {
            action: MacroAction::PingAndListen { ping, .. },
        } => {
            counts.add(*ping);
            return;
        }
        _ => return,
    };
    for a in actions {
        if let PilotAction::Ping { kind, .. } = a {
            counts.add(*kind);
        }
    }
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = panic.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = panic.downcast_ref::<String>() {
        s.clone()
    } else {
        "(non-string panic)".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{FnTransport, TransportError};
    use pinger_agent_protocol::HudFrame;

    /// A fake game: time advances by `step` ticks; the hull loses `wear`
    /// percent per game second.
    fn fake_game(wear: f32) -> impl FnMut(&Request) -> Result<Response, TransportError> {
        let mut tick = 0u64;
        move |req| {
            let obs = |tick: u64| {
                let time_s = tick as f64 / 60.0;
                Response::Observation(Box::new(
                    Observation {
                        tick,
                        time_s,
                        screen: "dive".into(),
                        hud: Some(HudFrame {
                            hull_pct: 100.0 - wear * time_s as f32,
                            ..Default::default()
                        }),
                        ..Default::default()
                    }
                    .into(),
                ))
            };
            Ok(match req {
                Request::Hello { .. } => Response::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    build: "fake".into(),
                    capabilities: vec![],
                },
                Request::Reset { .. } => {
                    tick = 0;
                    obs(0)
                }
                Request::Step { ticks } => {
                    tick += ticks;
                    obs(tick)
                }
                Request::Observe => obs(tick),
                Request::Macro { .. } => Response::Error {
                    code: pinger_agent_protocol::ErrorCode::Internal,
                    message: "boom".into(),
                },
                _ => Response::Ok { tick },
            })
        }
    }

    /// Steps a second at a time; done after `secs`; progress grows until
    /// `stall_after`.
    struct Stepper {
        secs: f64,
        stall_after: f64,
        t: f64,
        panic_at: Option<f64>,
        bad_at: Option<f64>,
    }

    impl Policy for Stepper {
        fn name(&self) -> &str {
            "stepper"
        }
        fn act(&mut self, obs: &Observation) -> Vec<Request> {
            self.t = obs.time_s;
            if self.panic_at.is_some_and(|p| self.t >= p) {
                panic!("policy bug");
            }
            if self.bad_at.is_some_and(|p| self.t >= p) {
                return vec![Request::Macro {
                    action: MacroAction::PingAndListen {
                        ping: PingKind::Sweep,
                        aim_deg: None,
                        seconds: 1.0,
                    },
                }];
            }
            vec![
                Request::Note { text: "hi".into() },
                Request::Step { ticks: 60 },
            ]
        }
        fn status(&self) -> PolicyStatus {
            if self.t >= self.secs {
                PolicyStatus::Done
            } else {
                PolicyStatus::Running
            }
        }
        fn progress(&self) -> f64 {
            self.t.min(self.stall_after)
        }
    }

    fn stepper(secs: f64) -> Stepper {
        Stepper {
            secs,
            stall_after: f64::INFINITY,
            t: 0.0,
            panic_at: None,
            bad_at: None,
        }
    }

    fn config() -> RunConfig {
        RunConfig {
            limits: RunLimits {
                max_game_s: 100.0,
                stall_s: 10.0,
                max_hull_loss_pct: 20.0,
                max_idle_batches: 3,
            },
            replay_path: Some("out/x.pingrec".into()),
            ..Default::default()
        }
    }

    #[test]
    fn completes_and_saves_the_replay() {
        let mut t = FnTransport(fake_game(0.0));
        let r = run(&mut t, &mut stepper(30.0), &config());
        assert_eq!(r.outcome, RunOutcome::Completed, "{r}");
        assert_eq!(r.replay_path.as_deref(), Some("out/x.pingrec"));
        // It acted on the 30 s observation once more before reporting done.
        assert!((r.game_s - 31.0).abs() < 1e-9, "{r}");
        assert!(r.to_string().contains("replay: out/x.pingrec"));
        assert_eq!(r.channel, Channel::Fair);
        assert!(r.to_string().starts_with("stepper [fair]: "), "{r}");
    }

    #[test]
    fn oracle_data_in_a_fair_run_is_a_crash() {
        // A game that leaks the truth into a fair session from the third
        // second on: the runner stops before the policy sees it.
        let mut game = fake_game(0.0);
        let mut t = FnTransport(move |req: &Request| {
            let mut resp = game(req)?;
            if let Response::Observation(obs) = &mut resp
                && obs.time_s >= 3.0
            {
                obs.oracle = Some(Default::default());
            }
            Ok(resp)
        });
        let mut p = stepper(30.0);
        let r = run(&mut t, &mut p, &config());
        assert!(
            matches!(&r.outcome, RunOutcome::Crash(m) if m.contains("oracle data")),
            "{r}"
        );
        assert!(p.t < 3.0, "the policy acted on it at {} s", p.t);
    }

    #[test]
    fn stalls_time_out_and_damage_are_failures() {
        let mut t = FnTransport(fake_game(0.0));
        let mut p = stepper(1000.0);
        p.stall_after = 20.0;
        let r = run(&mut t, &mut p, &config());
        assert!(
            matches!(r.outcome, RunOutcome::Stall { progress, .. } if progress == 20.0),
            "{r}"
        );
        assert!(r.replay_path.is_some());

        let mut t = FnTransport(fake_game(0.0));
        let r = run(&mut t, &mut stepper(1000.0), &config());
        assert_eq!(r.outcome, RunOutcome::Timeout);

        let mut t = FnTransport(fake_game(1.0));
        let r = run(&mut t, &mut stepper(1000.0), &config());
        assert!(matches!(r.outcome, RunOutcome::HullDamage { .. }), "{r}");
    }

    #[test]
    fn panics_and_game_errors_are_crashes_with_a_replay() {
        let mut t = FnTransport(fake_game(0.0));
        let mut p = stepper(1000.0);
        p.panic_at = Some(5.0);
        let r = run(&mut t, &mut p, &config());
        assert!(
            matches!(&r.outcome, RunOutcome::Crash(m) if m.contains("policy bug")),
            "{r}"
        );
        assert_eq!(r.replay_path.as_deref(), Some("out/x.pingrec"));

        let mut t = FnTransport(fake_game(0.0));
        let mut p = stepper(1000.0);
        p.bad_at = Some(3.0);
        let r = run(&mut t, &mut p, &config());
        assert!(
            matches!(&r.outcome, RunOutcome::Crash(m) if m.contains("boom")),
            "{r}"
        );
        assert_eq!(r.pings_requested.sweep, 1);
    }

    #[test]
    fn a_dead_transport_is_a_crash_without_a_replay() {
        let mut t = FnTransport(|_: &Request| Err(TransportError::Other("gone".into())));
        let r = run(&mut t, &mut stepper(10.0), &config());
        assert!(
            matches!(&r.outcome, RunOutcome::Crash(m) if m.contains("gone")),
            "{r}"
        );
        assert!(r.replay_path.is_none());
        assert!(r.replay_error.is_some());
    }

    #[test]
    fn an_oracle_policy_is_reset_on_the_oracle_channel_and_sees_it() {
        use crate::policy::OraclePolicy;
        // A game that answers with oracle data on an oracle reset only.
        let mut game = fake_game(0.0);
        let mut oracle = false;
        let mut t = FnTransport(move |req: &Request| {
            if let Request::Reset { channel, .. } = req {
                oracle = *channel == Channel::Oracle;
            }
            let mut resp = game(req)?;
            if let Response::Observation(obs) = &mut resp
                && oracle
            {
                obs.oracle = Some(Default::default());
            }
            Ok(resp)
        });
        struct Seer {
            seen: u32,
        }
        impl OraclePolicy for Seer {
            fn name(&self) -> &str {
                "seer"
            }
            fn act(&mut self, msg: &ObservationMsg) -> Vec<Request> {
                self.seen += u32::from(msg.oracle.is_some());
                vec![Request::Step { ticks: 60 }]
            }
            fn status(&self) -> PolicyStatus {
                if self.seen >= 5 {
                    PolicyStatus::Done
                } else {
                    PolicyStatus::Running
                }
            }
            fn progress(&self) -> f64 {
                f64::from(self.seen)
            }
        }
        let mut p = Seer { seen: 0 };
        let r = run_oracle(&mut t, &mut p, &config());
        assert_eq!(r.outcome, RunOutcome::Completed, "{r}");
        assert_eq!(r.channel, Channel::Oracle);
        assert_eq!(p.seen, 5);
        assert!(r.to_string().starts_with("seer [oracle]: "), "{r}");
    }

    #[test]
    fn idle_batches_are_bounded() {
        struct Idle;
        impl Policy for Idle {
            fn name(&self) -> &str {
                "idle"
            }
            fn act(&mut self, _: &Observation) -> Vec<Request> {
                vec![]
            }
        }
        let mut t = FnTransport(fake_game(0.0));
        let r = run(&mut t, &mut Idle, &config());
        assert!(
            matches!(&r.outcome, RunOutcome::Crash(m) if m.contains("did not advance")),
            "{r}"
        );
    }
}

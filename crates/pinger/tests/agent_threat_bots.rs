//! P3-12, the phase-3 agent gate (ADR 0008): a `cautious` bot playing from
//! the fair channel, including `HeardCue`s, survives a scripted Listener
//! encounter in `test_sector` by using the thermocline drop in ≥ 60 % of
//! 50 seeded runs. A `reckless` bot comes through unhurt in ≤ 20 % and
//! alive in ≤ 50 % (Q337; until then: alive in ≤ 20 %, which had become a
//! race between the last bite and the finish line).
//!
//! * **The encounter** (`support/threat_encounter.rs`, open question Q62):
//!   the sub starts in chamber B near the B–C chimney's mouth, a Listener
//!   rests in B, and the route goes down the chimney across the thermocline
//!   and across C to the C–D tunnel. Per seed: the sub's start (place,
//!   depth, heading) and the Listener's resting place. Set up only through
//!   the seed and tunables overrides (`dive`, `creatures`), so a run's
//!   `.pingrec` replays it.
//! * **Survive**: the dive did not end (two Listener hits breach the hull)
//!   and the bot reached the C–D tunnel mouth within 10 game minutes.
//!   **By the drop**: the bot made a thermocline drop (flood, everything
//!   off, sink below the thermocline; its notes say when and why).
//! * Every run plays over the agent protocol (`pinger --agent stdio
//!   --headless cpu`), one game process per run, several at once.
//!
//! Gated (`#[ignore]`, `agent_` prefix): `PINGER_AGENT_TESTS=1 scripts/check.sh`
//! runs it. By hand:
//! `cargo test --release -p pinger --test agent_threat_bots -- --ignored --nocapture`.
//! `THREAT_SEEDS=N` changes the seed count (the gate needs 50),
//! `THREAT_JOBS=N` the number of games at once, and `THREAT_TRACE=cautious-07`
//! prints what the Listener did in the runs whose replay name contains it.
//!
//! After each run the harness (never the bot) plays its replay into an
//! oracle session and tells what the Listener really did (`engag_s`: seconds
//! investigating or hunting; `flood>`: it came for the bot's flood; `lost`:
//! it gave up before reaching the sub; `closest`; `deep`: it went below the
//! thermocline).

#[path = "support/threat_encounter.rs"]
mod threat_encounter;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use pinger_agent_protocol::client::ProcessClient;
use pinger_agent_protocol::{Channel, ObsConfig, PilotAction, PingRec, Request};
use pinger_bots::{Cautious, Policy, Reckless, RunOutcome, RunReport, run};
use threat_encounter::{Encounter, encounter};

/// The gate's seed count.
const GATE_SEEDS: u64 = 50;

fn pinger(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pinger"));
    cmd.args(args);
    if args.contains(&"--agent") {
        cmd.arg("--no-record");
    }
    cmd.env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stderr(Stdio::null());
    cmd
}

fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-threat-bots");
    std::fs::create_dir_all(&dir).expect("out dir");
    dir
}

/// Which bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bot {
    Cautious,
    Reckless,
}

impl Bot {
    fn name(self) -> &'static str {
        match self {
            Self::Cautious => "cautious",
            Self::Reckless => "reckless",
        }
    }
}

/// One run's result.
#[derive(Debug, Clone)]
struct Run {
    bot: Bot,
    enc: Encounter,
    report: RunReport,
    /// Thermocline drops the bot made (the cautious bot's count; the
    /// reckless bot never drops).
    drops: u32,
    /// The cautious bot judged a threat closing in.
    closings: u32,
    /// Game time of the first threat cue, seconds.
    first_threat_s: Option<f64>,
    replay: PathBuf,
    /// What really happened, from the replay played into an oracle session.
    story: Option<Story>,
}

/// What the oracle says about a run (after it, never during it).
#[derive(Debug, Clone, Copy, Default)]
struct Story {
    /// Game seconds the Listener spent investigating, hunting or striking.
    engaged_s: f32,
    /// It investigated or hunted within 30 s after the bot's first flood.
    engaged_after_flood: bool,
    /// After the flood, it gave up (lose_interest) the first time without
    /// having hit the sub and more than 15 m from it.
    lost_after_flood: bool,
    /// Closest approach of its body centre to the sub, metres.
    closest_m: f32,
    /// It went below the thermocline.
    went_deep: bool,
    /// The sub's deepest point, metres.
    sub_deepest_m: f32,
}

impl Run {
    /// The dive ended (the hull breached).
    fn breached(&self) -> bool {
        self.report
            .last_observation
            .as_ref()
            .is_some_and(|o| o.dive_end.is_some())
    }

    /// Survived: reached the goal, the dive not over.
    fn survived(&self) -> bool {
        self.report.outcome == RunOutcome::Completed && !self.breached()
    }

    /// Survived by the thermocline drop.
    fn survived_by_drop(&self) -> bool {
        self.survived() && self.drops > 0
    }

    fn hits(&self) -> u32 {
        ((100.0 - self.report.hull_pct) / 50.0).round() as u32
    }
}

/// Play `bot` through seed `seed`'s encounter over stdio, saving the replay
/// (and, with `oracle`, play the replay into an oracle session to tell the
/// story).
fn play(bot: Bot, seed: u64, oracle: bool) -> Run {
    let enc = encounter(seed);
    let replay = out_dir().join(format!("{}-{seed:02}.pingrec", bot.name()));
    let mut game = ProcessClient::spawn(pinger(&[
        "--agent",
        "stdio",
        "--headless",
        "cpu",
        "--wave-threads",
        "1",
    ]))
    .expect("spawn the game");
    let briefing = enc.briefing();
    let (report, drops, closings, first_threat_s) = match bot {
        Bot::Cautious => {
            let mut b = Cautious::new(briefing);
            let mut cfg = Cautious::run_config(seed);
            cfg.tunables = enc.tunables();
            cfg.replay_path = Some(replay.display().to_string());
            let r = run(&mut game, &mut b, &cfg);
            let st = b.stats();
            (r, st.drops, st.closings, st.first_threat_s)
        }
        Bot::Reckless => {
            let mut b = Reckless::new(briefing);
            let mut cfg = Reckless::run_config(seed);
            cfg.tunables = enc.tunables();
            cfg.replay_path = Some(replay.display().to_string());
            let r = run(&mut game, &mut b, &cfg);
            assert_eq!(b.name(), "reckless");
            (r, 0, 0, None)
        }
    };
    let _ = game.close();
    let story = (oracle && report.replay_path.is_some()).then(|| oracle_story(&enc, &replay));
    Run {
        bot,
        enc,
        report,
        drops,
        closings,
        first_threat_s,
        replay,
        story,
    }
}

/// Play `replay` into a new oracle session and tell what the Listener did.
fn oracle_story(enc: &Encounter, replay: &Path) -> Story {
    const THERMOCLINE_M: f32 = 3100.0;
    let rec = PingRec::load(replay).expect("load the replay");
    let mut game = ProcessClient::spawn(pinger(&[
        "--agent",
        "stdio",
        "--headless",
        "cpu",
        "--wave-threads",
        "1",
    ]))
    .expect("spawn the oracle game");
    game.hello("threat-harness").expect("hello");
    game.request_observation(&Request::Reset {
        seed: Some(rec.header.seed),
        tunables: enc.tunables(),
        backend: None,
        channel: Channel::Oracle,
        obs: ObsConfig {
            scope: false,
            fathometer_trace: false,
            ..Default::default()
        },
        salient: vec![],
    })
    .expect("oracle reset");
    let mut story = Story {
        closest_m: f32::INFINITY,
        ..Story::default()
    };
    let mut tick = 0u64;
    let mut flood_tick: Option<u64> = None;
    let trace =
        std::env::var("THREAT_TRACE").is_ok_and(|v| replay.display().to_string().contains(&v));
    let mut gave_up = false;
    let mut start_hull: Option<f32> = None;
    let mut last_state: Option<String> = None;
    for run in &rec.commands.runs {
        let per_tick = !run.commands.pilot.actions.is_empty() || !run.commands.ui.is_empty();
        if flood_tick.is_none() && run.commands.pilot.actions.contains(&PilotAction::Flood) {
            flood_tick = Some(tick + 1);
        }
        let mut left = run.ticks;
        while left > 0 {
            if per_tick || left == run.ticks {
                game.request_ok(&Request::Act {
                    pilot: Some(run.commands.pilot.clone()),
                    ui: run.commands.ui.clone(),
                })
                .expect("act");
            }
            let n = if per_tick { 1 } else { left.min(15) };
            let obs = game
                .request_observation(&Request::Step { ticks: n })
                .expect("step");
            left -= n;
            tick += n;
            let Some(o) = obs.oracle.as_ref() else {
                continue;
            };
            let (Some(v), Some(l)) = (o.vessel, o.creatures.iter().find(|c| c.kind == "listener"))
            else {
                continue;
            };
            let v_hull = obs.hud.as_ref().map_or(100.0, |h| h.hull_pct);
            let start_hull = *start_hull.get_or_insert(v_hull);
            let d = ((v.x_m - l.x_m).powi(2) + (v.y_m - l.y_m).powi(2) + (v.z_m - l.z_m).powi(2))
                .sqrt();
            story.closest_m = story.closest_m.min(d);
            story.went_deep |= l.z_m > THERMOCLINE_M;
            story.sub_deepest_m = story.sub_deepest_m.max(v.z_m);
            if trace && (last_state.as_deref() != Some(l.state.as_str()) || tick % 600 < n) {
                last_state = Some(l.state.clone());
                println!(
                    "  [{}] t {:6.1} listener {:<13} at ({:5.1},{:5.1},{:6.1}) target {:?} interest {:.2} | sub ({:5.1},{:5.1},{:6.1})",
                    replay.display(),
                    tick as f32 / 60.0,
                    l.state,
                    l.x_m,
                    l.y_m,
                    l.z_m,
                    l.target
                        .map(|p| (p.x_m.round(), p.y_m.round(), p.z_m.round())),
                    l.interest,
                    v.x_m,
                    v.y_m,
                    v.z_m
                );
            }
            let engaged = matches!(l.state.as_str(), "investigate" | "hunt" | "attack");
            if engaged {
                story.engaged_s += n as f32 / 60.0;
            }
            if let Some(f) = flood_tick
                && tick >= f
            {
                story.engaged_after_flood |= engaged && tick <= f + 30 * 60;
                if story.engaged_after_flood && !gave_up && l.state == "lose_interest" {
                    gave_up = true;
                    story.lost_after_flood = d >= 15.0 && v_hull >= start_hull;
                }
            }
        }
    }
    game.close().expect("close the oracle game");
    story
}

/// Play every (bot, seed) in `jobs`, `parallel` games at once.
fn play_all(jobs: Vec<(Bot, u64)>, parallel: usize, oracle: bool) -> Vec<Run> {
    let queue = Mutex::new(jobs.into_iter());
    let done = Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for _ in 0..parallel.max(1) {
            sc.spawn(|| {
                loop {
                    let next = queue.lock().expect("queue").next();
                    let Some((bot, seed)) = next else { break };
                    let r = play(bot, seed, oracle);
                    done.lock().expect("results").push(r);
                }
            });
        }
    });
    let mut runs = done.into_inner().expect("results");
    runs.sort_by_key(|r| (r.bot.name(), r.enc.seed));
    runs
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn print_table(runs: &[Run]) {
    println!(
        "{:<9} {:>4}  {:<10} {:>4} {:>5} {:>6} {:>7} {:>8} | {:>7} {:>6} {:>5} {:>7} {:>5}  outcome",
        "bot",
        "seed",
        "result",
        "hits",
        "drops",
        "close",
        "game_s",
        "threat_s",
        "engag_s",
        "flood>",
        "lost",
        "closest",
        "deep"
    );
    for r in runs {
        let result = if r.survived_by_drop() {
            "SURVIVED+D"
        } else if r.survived() {
            "survived"
        } else if r.breached() {
            "BREACHED"
        } else {
            "failed"
        };
        let st = r.story.unwrap_or_default();
        let yn = |b: bool| if b { "yes" } else { "-" };
        println!(
            "{:<9} {:>4}  {:<10} {:>4} {:>5} {:>6} {:>7.1} {:>8} | {:>7.1} {:>6} {:>5} {:>7.1} {:>5}  {:?}",
            r.bot.name(),
            r.enc.seed,
            result,
            r.hits(),
            r.drops,
            r.closings,
            r.report.game_s,
            r.first_threat_s
                .map_or("-".to_owned(), |t| format!("{t:.1}")),
            st.engaged_s,
            yn(st.engaged_after_flood),
            yn(st.lost_after_flood),
            st.closest_m,
            yn(st.went_deep),
            r.report.outcome,
        );
    }
}

/// `(survived by the drop, survived, n)` for `bot`.
fn rates(runs: &[Run], bot: Bot) -> (usize, usize, usize) {
    let mine: Vec<&Run> = runs.iter().filter(|r| r.bot == bot).collect();
    (
        mine.iter().filter(|r| r.survived_by_drop()).count(),
        mine.iter().filter(|r| r.survived()).count(),
        mine.len(),
    )
}

/// `pinger --headless cpu --replay` reproduces the run's checksums.
fn replays(replay: &Path) -> bool {
    pinger(&[
        "--headless",
        "cpu",
        "--replay",
        &replay.display().to_string(),
    ])
    .stdout(Stdio::null())
    .status()
    .expect("run --replay")
    .success()
}

/// No crash, stall or policy failure other than a breached dive: the bots
/// themselves must work.
fn assert_clean(r: &Run) {
    let ok = match &r.report.outcome {
        RunOutcome::Completed => true,
        RunOutcome::PolicyFailed(why) => why.starts_with("dive over"),
        _ => false,
    };
    assert!(
        ok,
        "{} seed {}: {}\n{:?}",
        r.bot.name(),
        r.enc.seed,
        r.report,
        r.enc
    );
    assert!(r.report.replay_path.is_some(), "replay saved: {}", r.report);
}

#[test]
#[ignore = "100 encounter dives (agent gate): PINGER_AGENT_TESTS=1 scripts/check.sh"]
fn agent_threat_bots_gate() {
    let n = env_u64("THREAT_SEEDS", GATE_SEEDS);
    let cores = std::thread::available_parallelism().map_or(4, |c| c.get());
    let parallel = env_u64("THREAT_JOBS", (cores / 2).clamp(1, 16) as u64) as usize;
    let jobs: Vec<(Bot, u64)> = (1..=n)
        .flat_map(|s| [(Bot::Cautious, s), (Bot::Reckless, s)])
        .collect();
    let started = Instant::now();
    let runs = play_all(jobs, parallel, true);
    let wall = started.elapsed().as_secs_f64();
    print_table(&runs);
    let game: f64 = runs.iter().map(|r| r.report.game_s).sum();
    let (c_drop, c_surv, c_n) = rates(&runs, Bot::Cautious);
    let (r_drop, r_surv, r_n) = rates(&runs, Bot::Reckless);
    println!(
        "cautious: survived by the drop {c_drop}/{c_n} ({:.0} %), survived {c_surv}/{c_n}",
        100.0 * c_drop as f64 / c_n as f64
    );
    println!(
        "reckless: survived by the drop {r_drop}/{r_n} ({:.0} %), survived {r_surv}/{r_n} ({:.0} %)",
        100.0 * r_drop as f64 / r_n as f64,
        100.0 * r_surv as f64 / r_n as f64
    );
    let cautious: Vec<&Run> = runs.iter().filter(|r| r.bot == Bot::Cautious).collect();
    let count = |f: &dyn Fn(&Run) -> bool| cautious.iter().filter(|r| f(r)).count();
    println!(
        "cautious, from the oracle: the Listener came for the flood in {}/{c_n}, gave up without \
         reaching the sub in {}/{c_n}, went below the thermocline in {}/{c_n}; the bot heard it \
         in {}/{c_n}, was hit at least once in {}/{c_n}",
        count(&|r| r.story.is_some_and(|s| s.engaged_after_flood)),
        count(&|r| r.story.is_some_and(|s| s.lost_after_flood)),
        count(&|r| r.story.is_some_and(|s| s.went_deep)),
        count(&|r| r.first_threat_s.is_some()),
        count(&|r| r.hits() > 0),
    );
    let r_unhurt = runs
        .iter()
        .filter(|r| r.bot == Bot::Reckless && r.survived() && r.hits() == 0)
        .count();
    println!("reckless: came through unhurt {r_unhurt}/{r_n}");
    println!(
        "{} runs, {game:.0} game s in {wall:.1} wall s ({parallel} games at once)",
        runs.len()
    );
    for r in &runs {
        assert_clean(r);
    }
    // The encounters differ seed to seed.
    let mut starts: Vec<(i32, i32, i32, i32)> = (1..=n)
        .map(|s| {
            let e = encounter(s);
            (
                e.sub.x.round() as i32,
                e.sub.y.round() as i32,
                e.listener.x.round() as i32,
                e.listener.y.round() as i32,
            )
        })
        .collect();
    starts.sort_unstable();
    starts.dedup();
    assert_eq!(starts.len() as u64, n, "every seed is its own encounter");
    // Replays reproduce a run of each bot.
    for bot in [Bot::Cautious, Bot::Reckless] {
        let r = runs.iter().find(|r| r.bot == bot).expect("a run");
        assert!(replays(&r.replay), "replay {} diverged", r.replay.display());
    }
    if n >= GATE_SEEDS {
        assert!(
            c_drop * 5 >= c_n * 3,
            "cautious survives by the drop in {c_drop}/{c_n} (< 60 %)"
        );
        assert!(
            r_unhurt * 5 <= r_n,
            "reckless comes through unhurt in {r_unhurt}/{r_n} (> 20 %)"
        );
        assert!(
            r_surv * 2 <= r_n,
            "reckless survives in {r_surv}/{r_n} (> 50 %)"
        );
    }
}

/// One seed of each bot, every time: both bots finish cleanly over stdio,
/// the cautious bot drops and lives, the reckless bot dies, and the
/// cautious run's replay reproduces it (the encounter is in the replay).
#[test]
fn threat_bots_smoke() {
    const SEED: u64 = 3;
    let runs = play_all(vec![(Bot::Cautious, SEED), (Bot::Reckless, SEED)], 2, false);
    print_table(&runs);
    for r in &runs {
        assert_clean(r);
    }
    let c = runs
        .iter()
        .find(|r| r.bot == Bot::Cautious)
        .expect("cautious");
    let k = runs
        .iter()
        .find(|r| r.bot == Bot::Reckless)
        .expect("reckless");
    assert!(c.survived_by_drop(), "cautious: {}", c.report);
    assert!(!k.survived(), "reckless: {}", k.report);
    // The replay carries the encounter (tunables) and the bot's decisions.
    let rec = PingRec::load(&c.replay).expect("load");
    assert_eq!(rec.header.channel, "fair");
    for name in ["dive", "creatures"] {
        assert!(
            rec.header.tunables.contains_key(name),
            "{name} in the replay header"
        );
    }
    assert!(replays(&c.replay), "replay {} diverged", c.replay.display());
}

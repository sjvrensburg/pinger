use super::*;
use crate::mcp::session::tests::{FakeLink, obs_at};
use pinger_agent_protocol::replay::PINGREC_FORMAT;
use pinger_agent_protocol::{
    CommandLog, Note, ObservationMsg, PingRecHeader, TickCommands, UiItem, UiScreen,
};
use std::sync::Arc;

fn temp_out(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pinger-mcp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

type Sent = Arc<std::sync::Mutex<Vec<String>>>;

/// A server whose games answer `script` (one list per session started, in
/// order); everything sent is recorded per session.
fn server(name: &str, scripts: Vec<Vec<Response>>) -> (McpServer, Arc<Mutex<Vec<Sent>>>) {
    let scripts = Arc::new(Mutex::new(scripts.into_iter().collect::<Vec<_>>()));
    let sent: Arc<Mutex<Vec<Sent>>> = Arc::new(Mutex::new(Vec::new()));
    let sent2 = sent.clone();
    let spawner: Spawner = Box::new(move |_cfg, _dir, _backend| {
        let mut scripts = scripts.lock().expect("scripts");
        if scripts.is_empty() {
            return Err("cannot start the game".into());
        }
        let answers = scripts.remove(0).into_iter().map(Ok).collect();
        let link = FakeLink::new(answers);
        sent2.lock().expect("sent").push(link.sent.clone());
        Ok(Box::new(link) as Box<dyn GameLink>)
    });
    let cfg = McpConfig {
        out: temp_out(name),
        max_sessions: 2,
        default_seed: 7,
        ..McpConfig::default()
    };
    (McpServer::new(cfg, spawner), sent)
}

fn hello() -> Response {
    Response::Hello {
        protocol_version: PROTOCOL_VERSION,
        build: "test".into(),
        capabilities: vec!["fair".into(), "oracle".into(), "cpu".into()],
    }
}

fn title_at(tick: u64) -> Response {
    let mut msg = ObservationMsg::fair(pinger_agent_protocol::Observation {
        tick,
        screen: "title".into(),
        ..Default::default()
    });
    msg.fair.ui = Some(UiScreen {
        id: "title".into(),
        title: "PINGER".into(),
        items: vec![UiItem::new("new_dive", "NEW DIVE")],
        ..Default::default()
    });
    Response::Observation(Box::new(msg))
}

fn sent_lines(sent: &Arc<Mutex<Vec<Sent>>>, session: usize) -> Vec<String> {
    let all = sent.lock().expect("sent");
    all[session].lock().expect("lines").clone()
}

fn folder(text: &str) -> PathBuf {
    let line = text
        .lines()
        .find(|l| l.contains("Its folder: "))
        .expect("folder line");
    PathBuf::from(line.split("Its folder: ").nth(1).expect("path"))
}

#[test]
fn a_session_from_start_to_end() {
    let (srv, sent) = server(
        "flow",
        vec![vec![
            hello(),
            obs_at(0, "boot"),
            title_at(1),
            title_at(1),
            Response::Ok { tick: 1 },
            obs_at(4, "dive"),
            obs_at(64, "dive"),
            Response::Ok { tick: 64 },
            Response::Ok { tick: 64 },
            obs_at(124, "dive"),
            obs_at(184, "dive"),
        ]],
    );
    let start = srv.start_session(StartSessionArgs::default());
    assert!(!start.is_error, "{}", start.text);
    assert!(
        start
            .text
            .contains("Session s1 started: seed 7, backend cpu, sector test")
    );
    assert!(start.text.contains("screen title"), "booted to the title");
    assert!(
        start.text.contains("new_dive \"NEW DIVE\""),
        "{}",
        start.text
    );
    assert!(start.image.is_none());
    let dir = folder(&start.text);
    assert!(dir.is_dir());

    let lines = sent_lines(&sent, 0);
    assert!(lines[0].starts_with(r#"{"type":"hello","protocol_version":1"#));
    let reset = &lines[1];
    assert!(reset.contains(r#""type":"reset""#), "{reset}");
    assert!(reset.contains(r#""seed":7"#), "{reset}");
    assert!(reset.contains(r#""channel":"fair""#), "{reset}");
    assert!(reset.contains(r#""scope_png":true"#), "{reset}");
    assert!(reset.contains(r#""screenshot":false"#), "{reset}");
    assert!(reset.contains(r#""oracle_nav":false"#), "{reset}");
    assert_eq!(lines[2], r#"{"type":"step","ticks":1}"#);

    let obs = srv.observe(ObserveArgs::default());
    assert!(obs.text.contains("[s1] tick 1"), "{}", obs.text);

    let act =
        srv.act(serde_json::from_str(r#"{"ui":[{"type":"select","id":"dive"}]}"#).expect("act"));
    assert!(!act.is_error, "{}", act.text);
    assert!(act.text.contains("Menu commands apply on the next tick"));

    let bad = srv.step(StepArgs {
        ticks: 0,
        ..Default::default()
    });
    assert!(bad.is_error && bad.text.contains("ticks"));
    assert_eq!(
        sent_lines(&sent, 0).len(),
        5,
        "a refused call sends nothing"
    );

    let step = srv.step(StepArgs {
        ticks: 3,
        ..Default::default()
    });
    assert!(step.text.contains("tick 4"), "{}", step.text);

    let hold = srv.hold(
        serde_json::from_str(r#"{"cmd":{"throttle":0.5,"scrubber":false},"seconds":1}"#)
            .expect("hold"),
    );
    assert!(!hold.is_error, "{}", hold.text);
    let act = srv.act(serde_json::from_str(r#"{"pilot":{"yaw":-0.5}}"#).expect("act"));
    assert!(
        act.text
            .contains("throttle 0.50, yaw -0.50, trim neutral, scrubber off"),
        "{}",
        act.text
    );
    let lines = sent_lines(&sent, 0);
    let act_line = lines.last().expect("act");
    assert!(act_line.contains(r#""throttle":0.5"#), "{act_line}");
    assert!(act_line.contains(r#""scrubber":false"#), "{act_line}");

    let note = srv.note(NoteArgs {
        session: Some("s1".into()),
        text: " the scope is dark ".into(),
    });
    assert!(note.text.contains("noted at tick 64"), "{}", note.text);
    assert!(
        sent_lines(&sent, 0)
            .last()
            .expect("note")
            .ends_with(r#"{"type":"note","text":"the scope is dark"}"#)
    );

    let ping = srv.ping_and_listen(
        serde_json::from_str(r#"{"kind":"sweep","seconds":1,"image":true}"#).expect("ping"),
    );
    assert!(
        ping.text.contains("(no image in this observation)"),
        "{}",
        ping.text
    );
    let wait = srv.wait_until(
        serde_json::from_str(r#"{"events":[{"event":"ping_faded"}],"max_seconds":5}"#)
            .expect("wait"),
    );
    assert!(wait.text.contains("tick 184"), "{}", wait.text);

    // The game wrote its recording into the session's folder.
    let mut commands = CommandLog::starting_at(1);
    for _ in 0..180 {
        commands.push(&TickCommands::default());
    }
    PingRec {
        header: PingRecHeader {
            format: PINGREC_FORMAT.into(),
            protocol_version: PROTOCOL_VERSION,
            build: "test".into(),
            git_sha: None,
            seed: 7,
            backend: "headless-cpu".into(),
            channel: "fair".into(),
            checksum_every: 60,
            tunables: Default::default(),
        },
        commands,
        checkpoints: vec![],
        notes: vec![Note {
            tick: 64,
            text: "the scope is dark".into(),
        }],
    }
    .save(dir.join("rec.pingrec"))
    .expect("save");
    let end = srv.end_session(EndSessionArgs::default());
    assert!(!end.is_error, "{}", end.text);
    assert!(
        end.text.contains("rec.pingrec (180 ticks, 3.0 s, 1 notes)"),
        "{}",
        end.text
    );
    assert!(end.text.contains("--replay"), "{}", end.text);
    assert!(dir.join("rec.pingrec").exists());
    assert!(
        srv.observe(ObserveArgs::default())
            .text
            .contains("start_session")
    );
}

#[test]
fn sessions_are_isolated() {
    let (srv, _) = server(
        "isolated",
        vec![
            vec![hello(), title_at(0)],
            vec![hello(), title_at(0), title_at(0)],
        ],
    );
    assert!(!srv.start_session(StartSessionArgs::default()).is_error);
    let two = srv.start_session(StartSessionArgs {
        seed: Some(3),
        ..Default::default()
    });
    assert!(
        two.text.contains("Session s2 started: seed 3"),
        "{}",
        two.text
    );
    let full = srv.start_session(StartSessionArgs::default());
    assert!(
        full.is_error && full.text.contains("at most 2"),
        "{}",
        full.text
    );
    let ambiguous = srv.observe(ObserveArgs::default());
    assert!(ambiguous.is_error && ambiguous.text.contains("s1, s2"));

    // s1's game dies: s1 reports it, s2 goes on.
    let dead = srv.step(StepArgs {
        session: Some("s1".into()),
        ticks: 60,
        ..Default::default()
    });
    assert!(dead.is_error, "{}", dead.text);
    assert!(
        dead.text.contains("the game process failed"),
        "{}",
        dead.text
    );
    let alive = srv.observe(ObserveArgs {
        session: Some("s2".into()),
        ..Default::default()
    });
    assert!(!alive.is_error, "{}", alive.text);
    let again = srv.observe(ObserveArgs {
        session: Some("s1".into()),
        ..Default::default()
    });
    assert_eq!(again.text, dead.text);
    let end = srv.end_session(EndSessionArgs {
        session: Some("s1".into()),
        save_replay: Some(true),
    });
    assert!(end.text.contains("it had failed"), "{}", end.text);
    assert!(end.text.contains("No replay was written"), "{}", end.text);
    assert_eq!(srv.shutdown().len(), 1, "s2 ended at shutdown");
}

#[test]
fn failed_starts_free_their_slot() {
    let (srv, _) = server("failed", vec![]);
    for _ in 0..3 {
        let out = srv.start_session(StartSessionArgs::default());
        assert!(
            out.is_error && out.text.contains("cannot start"),
            "{}",
            out.text
        );
    }
    let gpu_refused = {
        let (srv, _) = server("nogpu", vec![vec![hello()]]);
        srv.start_session(StartSessionArgs {
            backend: Some(Backend::Gpu),
            ..Default::default()
        })
    };
    assert!(gpu_refused.is_error && gpu_refused.text.contains("gpu"));
}

#[test]
fn bad_arguments_are_refused_before_any_session() {
    let (srv, _) = server("args", vec![]);
    assert!(srv.act(ActArgs::default()).text.contains("needs"));
    assert!(
        srv.note(NoteArgs {
            session: None,
            text: " ".into()
        })
        .text
        .contains("empty")
    );
    let out = srv.hold(HoldArgs {
        seconds: 1.0,
        cmd: crate::mcp::params::Levers {
            throttle: Some(2.0),
            ..Default::default()
        },
        ..Default::default()
    });
    assert!(out.is_error && out.text.contains("throttle"));
    assert!(srv.end_session(EndSessionArgs::default()).is_error);
}

#[test]
fn the_real_spawner_says_when_the_game_is_missing() {
    let cfg = McpConfig {
        game: PathBuf::from("/no/such/pinger"),
        ..McpConfig::default()
    };
    let err = spawn_process(&cfg, Path::new("."), Backend::Cpu)
        .err()
        .expect("missing game");
    assert!(err.contains("cargo build --release -p pinger"), "{err}");
}

#[test]
fn resets_are_fair_and_pick_the_sector() {
    let cfg = McpConfig {
        sector: SectorKind::Generated,
        overrides: BTreeMap::from([("wave".to_string(), "(sound_speed_mps: 60.0)".to_string())]),
        ..McpConfig::default()
    };
    let Request::Reset {
        seed,
        tunables,
        channel,
        obs,
        backend,
        ..
    } = reset_request(&cfg, 11, Backend::Gpu, true)
    else {
        panic!("a reset");
    };
    assert_eq!(seed, Some(11));
    assert_eq!(channel, Channel::Fair);
    assert_eq!(backend, Some(Backend::Gpu));
    assert!(obs.screenshot && !obs.scope_png && !obs.oracle_nav);
    assert!(tunables["dive"].contains("Generated(campaign: Some(11)"));
    assert_eq!(tunables["wave"], "(sound_speed_mps: 60.0)");
    assert!(
        !obs_config(Backend::Gpu, false).screenshot,
        "no readback unless asked"
    );
}

/// A sub that only turns, as the real one does (30 deg/s at full yaw, a
/// quarter second to spin up), and hits rock when the compass passes `rock`.
struct TurningSub {
    tick: u64,
    heading: f32,
    rate: f32,
    yaw: f32,
    rock: Option<f32>,
    events: Vec<pinger_agent_protocol::GameEvent>,
}

impl GameLink for TurningSub {
    fn request(
        &mut self,
        req: &Request,
    ) -> Result<Response, pinger_agent_protocol::client::ClientError> {
        use pinger_agent_protocol::{GameEvent, HudFrame, HullSide, ImpactSeverity};
        match req {
            Request::Hello { .. } => return Ok(hello()),
            Request::Act { pilot, .. } => {
                if let Some(p) = pilot {
                    self.yaw = p.yaw;
                }
                return Ok(Response::Ok { tick: self.tick });
            }
            Request::Step { ticks } => {
                for _ in 0..*ticks {
                    self.tick += 1;
                    self.rate += (30.0 * self.yaw - self.rate) / 60.0 / 0.25;
                    self.heading = (self.heading + self.rate / 60.0).rem_euclid(360.0);
                    if self.rock.is_some_and(|r| (self.heading - r).abs() < 1.0) {
                        self.rock = None;
                        self.events.push(GameEvent {
                            tick: self.tick,
                            kind: GameEventKind::Impact {
                                speed_mps: 0.4,
                                severity: ImpactSeverity::Scrape,
                                side: HullSide::Bow,
                            },
                        });
                    }
                }
            }
            _ => {}
        }
        Ok(Response::Observation(Box::new(ObservationMsg::fair(
            Observation {
                tick: self.tick,
                screen: "dive".into(),
                events: self.events.clone(),
                hud: Some(HudFrame {
                    heading_deg: self.heading.round() as u16 % 360,
                    ..Default::default()
                }),
                ..Default::default()
            },
        ))))
    }

    fn close(&mut self) -> String {
        "exit status: 0".into()
    }

    fn exit_status(&mut self) -> Option<String> {
        None
    }
}

fn turning_server(name: &str, heading: f32, rock: Option<f32>) -> McpServer {
    let spawner: Spawner = Box::new(move |_, _, _| {
        Ok(Box::new(TurningSub {
            tick: 0,
            heading,
            rate: 0.0,
            yaw: 0.0,
            rock,
            events: vec![],
        }))
    });
    let cfg = McpConfig {
        out: temp_out(name),
        ..McpConfig::default()
    };
    let srv = McpServer::new(cfg, spawner);
    assert!(!srv.start_session(StartSessionArgs::default()).is_error);
    srv
}

#[test]
fn turn_to_steers_by_the_compass_and_lets_go() {
    let turn_to = |srv: &McpServer, json: &str| {
        let out = srv.turn_to(serde_json::from_str(json).expect("args"));
        assert!(!out.is_error, "{}", out.text);
        out.text
    };
    let compass = |text: &str| -> f32 {
        let at = text.find("compass now ").expect("compass") + "compass now ".len();
        text[at..at + 3].parse().expect("a heading")
    };
    // The short way through north, and back, and right round.
    let srv = turning_server("turn", 350.0, None);
    for (json, to) in [
        (r#"{"heading_deg":45}"#, 45.0),
        (r#"{"heading_deg":-20,"max_yaw":0.4}"#, 340.0),
        (r#"{"heading_deg":160}"#, 160.0),
    ] {
        let text = turn_to(&srv, json);
        assert!(text.contains(": done, "), "{text}");
        assert!(turn_deg(compass(&text), to).abs() <= 1.0, "{text}");
        assert!(text.contains("yaw lever at 0"), "{text}");
        // It rests there: nothing is left turning.
        let after = srv.step(StepArgs {
            ticks: 120,
            ..Default::default()
        });
        let drift = turn_deg(compass(&text), srv_heading(&after.text));
        assert!(drift.abs() <= 1.0, "{}", after.text);
    }
    // Out of time is said, and the lever is let go all the same.
    let text = turn_to(&srv, r#"{"heading_deg":340,"max_seconds":1}"#);
    assert!(text.contains("out of time, 1.0 s"), "{text}");
    let act = srv.act(serde_json::from_str(r#"{"pilot":{"throttle":0.1}}"#).expect("act"));
    assert!(act.text.contains("yaw 0.00"), "{}", act.text);
    // A hit ends the turn.
    let srv = turning_server("turn-hit", 0.0, Some(40.0));
    let text = turn_to(&srv, r#"{"heading_deg":90}"#);
    assert!(text.contains("stopped early: impact"), "{text}");
    assert!((40.0..60.0).contains(&compass(&text)), "{text}");
}

fn srv_heading(text: &str) -> f32 {
    let at = text.find("HEADING ").expect("heading") + "HEADING ".len();
    text[at..at + 3].parse().expect("a heading")
}

#[test]
fn a_text_only_server_sends_no_image() {
    let png = |tick| {
        let mut msg = ObservationMsg::fair(Observation {
            tick,
            screen: "dive".into(),
            ..Default::default()
        });
        msg.fair.screenshot = Some(pinger_agent_protocol::ScreenshotFrame {
            tick,
            width: 1,
            height: 1,
            png: b"\x89PNG\r\n\x1a\n".to_vec(),
        });
        Response::Observation(Box::new(msg))
    };
    let ask = || -> ObserveArgs { serde_json::from_str(r#"{"image":true}"#).expect("args") };
    let start = || -> StartSessionArgs { serde_json::from_str(r#"{"image":true}"#).expect("args") };
    let (srv, _) = server("images", vec![vec![hello(), png(1), png(1)]]);
    assert!(srv.start_session(start()).image.is_some());
    assert!(srv.observe(ask()).image.is_some());
    let (mut srv, _) = server("text-only", vec![vec![hello(), png(1), png(1)]]);
    srv.cfg.text_only = true;
    assert!(srv.start_session(start()).image.is_none());
    let out = srv.observe(ask());
    assert!(!out.is_error && out.image.is_none(), "{}", out.text);
    assert!(out.text.contains("text only"), "{}", out.text);
}

#[test]
fn turn_to_needs_a_compass() {
    let (srv, _) = server("no-compass", vec![vec![hello(), title_at(1), title_at(1)]]);
    assert!(!srv.start_session(StartSessionArgs::default()).is_error);
    let out = srv.turn_to(serde_json::from_str(r#"{"heading_deg":90}"#).expect("args"));
    assert!(out.is_error && out.text.contains("compass"), "{}", out.text);
}

#[test]
fn stamps_look_like_utc_times() {
    let s = utc_stamp();
    assert_eq!(s.len(), 16, "{s}");
    assert!(
        s.starts_with("20") && s.ends_with('Z') && s.as_bytes()[8] == b'T',
        "{s}"
    );
}

/// `--pin-seed`: a session gets the server's seed whatever the client asks
/// for, and is told so (vs-02: a pilot asked for 42 and flew another cave).
#[test]
fn a_pinned_seed_wins() {
    let (mut srv, _) = server(
        "pinned",
        vec![vec![hello(), title_at(0)], vec![hello(), title_at(0)]],
    );
    srv.cfg.pin_seed = true;
    let asked = srv.start_session(StartSessionArgs {
        seed: Some(42),
        ..Default::default()
    });
    assert!(
        asked.text.contains("Session s1 started: seed 7")
            && asked.text.contains("Seed 42 was asked for"),
        "{}",
        asked.text
    );
    let plain = srv.start_session(StartSessionArgs::default());
    assert!(
        plain.text.contains("seed 7") && !plain.text.contains("was asked for"),
        "{}",
        plain.text
    );
}

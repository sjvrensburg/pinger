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

#[test]
fn stamps_look_like_utc_times() {
    let s = utc_stamp();
    assert_eq!(s.len(), 16, "{s}");
    assert!(
        s.starts_with("20") && s.ends_with('Z') && s.as_bytes()[8] == b'T',
        "{s}"
    );
}

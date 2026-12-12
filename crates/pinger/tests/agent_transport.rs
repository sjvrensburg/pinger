//! P2-15: the JSON-lines transport, through the built binary
//! (`pinger --agent stdio|tcp:PORT`) and the pure protocol client.

use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use pinger_agent_protocol::client::{ClientError, ProcessClient, TcpClient};
use pinger_agent_protocol::codec::decode_envelope;
use pinger_agent_protocol::{
    Envelope, ErrorCode, MacroAction, MacroStop, PilotCommand, PingKind, PingRec, Request,
    Response, SalientEvent, TrimSetting, UiCommand,
};

/// The game binary, never touching a display.
fn pinger(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pinger"));
    cmd.args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    cmd
}

fn reset(seed: Option<u64>) -> Request {
    Request::Reset {
        seed,
        tunables: Default::default(),
        backend: None,
        channel: Default::default(),
        obs: Default::default(),
        salient: SalientEvent::default_set(),
    }
}

fn tmp(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-transport");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir.join(name)
}

/// The acceptance one-liner: `echo '...' | pinger --agent stdio --headless cpu`.
#[test]
fn stdio_one_liner_says_hello_and_exits_at_end_of_input() {
    let mut child = pinger(&["--agent", "stdio", "--headless", "cpu"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pinger");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin
        .write_all(b"{\"id\":1,\"type\":\"hello\",\"protocol_version\":1}\n")
        .expect("write");
    drop(stdin);
    let out = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 1, "{stdout}");
    let resp: Envelope<Response> = decode_envelope(lines[0]).expect("a response");
    assert_eq!(resp.id, Some(1));
    assert!(
        matches!(&resp.msg, Response::Hello { protocol_version: 1, capabilities, .. }
            if capabilities.iter().any(|c| c == "fair")),
        "{resp:?}"
    );
    // Logs go to stderr, never stdout.
    assert!(stderr.contains("serving stdio"), "{stderr}");
}

/// Bad lines, unknown types and requests out of order are answered with an
/// error (keeping the id when there is one) and the game keeps serving;
/// stdout carries nothing but responses, one per non-blank line.
#[test]
fn stdio_errors_are_answered_and_stdout_is_only_protocol() {
    let script = [
        (
            r#"{"id":1,"type":"observe"}"#,
            Some(1),
            Some(ErrorCode::NotReady),
        ),
        (
            r#"{"id":2,"type":"hello","protocol_version":2}"#,
            Some(2),
            Some(ErrorCode::VersionMismatch),
        ),
        (
            r#"{"id":3,"type":"hello","protocol_version":1,"client":"t","extra":true}"#,
            Some(3),
            None,
        ),
        (
            r#"{"id":4,"Hello":{}}"#,
            Some(4),
            Some(ErrorCode::BadRequest),
        ),
        ("this is not json", None, Some(ErrorCode::BadRequest)),
        (
            r#"{"id":5,"type":"teleport","x":1}"#,
            Some(5),
            Some(ErrorCode::BadRequest),
        ),
        (
            r#"{"id":"six","type":"observe"}"#,
            None,
            Some(ErrorCode::BadRequest),
        ),
        ("", None, None),
        (
            r#"{"id":7,"type":"step","ticks":10}"#,
            Some(7),
            Some(ErrorCode::NotReady),
        ),
        (
            r#"{"id":8,"type":"reset","backend":"gpu"}"#,
            Some(8),
            Some(ErrorCode::Unsupported),
        ),
        (
            r#"{"id":9,"type":"reset","tunables":{"wave":"(nonsense"}}"#,
            Some(9),
            Some(ErrorCode::BadRequest),
        ),
        (r#"{"id":10,"type":"reset","seed":3}"#, Some(10), None),
        (
            r#"{"id":11,"type":"macro","action":{"kind":"hold","pilot":{},"seconds":-1.0}}"#,
            Some(11),
            Some(ErrorCode::BadRequest),
        ),
        (r#"{"id":12,"type":"step","ticks":4}"#, Some(12), None),
        (r#"{"type":"observe"}"#, None, None),
    ];
    let mut input = String::new();
    for (line, ..) in &script {
        input.push_str(line);
        input.push('\n');
    }
    // A line that is not UTF-8.
    let mut bytes = input.into_bytes();
    bytes.extend_from_slice(b"\xff\xfe\n");

    let mut child = pinger(&[
        "--agent",
        "stdio",
        "--headless",
        "cpu",
        "--wave-threads",
        "1",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("spawn pinger");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(&bytes).expect("write");
    drop(stdin);
    let out = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let resps: Vec<Envelope<Response>> = stdout
        .lines()
        .map(|l| decode_envelope(l).unwrap_or_else(|e| panic!("not a response: {e}\n{l}")))
        .collect();
    let expected: Vec<_> = script
        .iter()
        .filter(|(line, ..)| !line.is_empty())
        .map(|(_, id, code)| (*id, *code))
        .chain([(None, Some(ErrorCode::BadRequest))])
        .collect();
    let got: Vec<_> = resps
        .iter()
        .map(|r| {
            let code = match r.msg {
                Response::Error { code, .. } => Some(code),
                _ => None,
            };
            (r.id, code)
        })
        .collect();
    assert_eq!(got, expected, "{stdout}");
    // The good requests got what they asked for.
    let Response::Observation(obs) = &resps[12].msg else {
        panic!("step answers an observation: {:?}", resps[12]);
    };
    assert_eq!((obs.tick, resps[12].id), (4, Some(12)));
    let Response::Observation(obs) = &resps[13].msg else {
        panic!("observe answers an observation: {:?}", resps[13]);
    };
    assert_eq!(obs.tick, 4, "observe does not advance time");
}

/// The smoke test: a whole session through stdio with the process client:
/// hello, reset, dive, act, step, a macro, observe, a note, save_replay,
/// close; the replay then re-runs with `--replay` and matches.
#[test]
fn stdio_session_smoke_test_and_its_replay_matches() {
    let mut cmd = pinger(&[
        "--agent",
        "stdio",
        "--headless",
        "cpu",
        "--seed",
        "11",
        "--wave-threads",
        "1",
    ]);
    cmd.stderr(Stdio::null());
    let mut game = ProcessClient::spawn(cmd).expect("spawn pinger");

    // Out of order before the handshake.
    assert!(matches!(
        game.request(&Request::Observe),
        Ok(Response::Error {
            code: ErrorCode::NotReady,
            ..
        })
    ));
    let caps = game.hello("smoke-test").expect("hello");
    assert!(caps.contains(&"cpu".to_string()), "{caps:?}");

    // A reset without a seed takes --seed.
    let obs = game.request_observation(&reset(None)).expect("reset");
    assert_eq!(obs.tick, 0);

    game.request_ok(&Request::Act {
        pilot: None,
        ui: vec![UiCommand::Select { id: "dive".into() }],
    })
    .expect("act");
    let mut obs = game
        .request_observation(&Request::Step { ticks: 3 })
        .expect("step");
    for _ in 0..10 {
        if obs.screen == "dive" {
            break;
        }
        obs = game
            .request_observation(&Request::Step { ticks: 3 })
            .expect("step");
    }
    assert_eq!(obs.screen, "dive");
    assert!(obs.hud.is_some(), "a dive has gauges");
    let start_tick = obs.tick;

    let tick = game
        .request_ok(&Request::Act {
            pilot: Some(PilotCommand {
                throttle: 0.4,
                trim: TrimSetting::Negative,
                ..Default::default()
            }),
            ui: Vec::new(),
        })
        .expect("act");
    assert_eq!(tick, start_tick, "act does not advance time");
    let obs = game
        .request_observation(&Request::Step { ticks: 60 })
        .expect("step");
    assert_eq!(obs.tick, start_tick + 60);
    assert!(obs.macro_result.is_none());

    let obs = game
        .request_observation(&Request::Macro {
            action: MacroAction::PingAndListen {
                ping: PingKind::Tick,
                aim_deg: None,
                seconds: 1.0,
            },
        })
        .expect("macro");
    let result = obs
        .macro_result
        .as_ref()
        .expect("a macro answers its result");
    assert!(result.ticks <= 60);
    if result.stop == MacroStop::Elapsed {
        assert_eq!(result.ticks, 60);
    }
    let tick = obs.tick;

    let observed = game
        .request_observation(&Request::Observe)
        .expect("observe");
    assert_eq!(observed.tick, tick);
    assert!(observed.macro_result.is_none());
    assert_eq!(
        game.request_ok(&Request::Note {
            text: "smoke test\nline two".into()
        })
        .expect("note"),
        tick
    );
    game.request_observation(&Request::Step { ticks: 30 })
        .expect("step");

    let path = tmp("smoke.pingrec");
    let _ = std::fs::remove_file(&path);
    game.request_ok(&Request::SaveReplay {
        path: path.to_string_lossy().into_owned(),
    })
    .expect("save_replay");
    // A replay that cannot be written is an error, not a crash.
    assert!(matches!(
        game.request_ok(&Request::SaveReplay {
            path: tmp("no/such/dir/x.pingrec").to_string_lossy().into_owned()
        }),
        Err(ClientError::Game {
            code: ErrorCode::Internal,
            ..
        })
    ));
    let status = game.close().expect("close");
    assert!(status.success(), "{status:?}");

    let rec = PingRec::load(&path).expect("load replay");
    assert_eq!(rec.header.seed, 11);
    assert_eq!(rec.notes.len(), 1);
    assert_eq!(rec.notes[0].text, "smoke test\nline two");
    let out = pinger(&["--headless", "cpu", "--replay"])
        .arg(&path)
        .output()
        .expect("spawn pinger");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("replay ok"), "{stdout}");
    assert!(stdout.contains(&format!("ticks={}", tick + 30)), "{stdout}");
}

/// A TCP server, killed (by its own handle) when dropped.
struct Server {
    child: Child,
    addr: SocketAddr,
}

impl Server {
    fn start(extra: &[&str]) -> Self {
        let mut args = vec![
            "--agent",
            "tcp:0",
            "--headless",
            "cpu",
            "--wave-threads",
            "1",
        ];
        args.extend_from_slice(extra);
        let mut child = pinger(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn pinger");
        let mut line = String::new();
        let read = BufReader::new(child.stdout.take().expect("stdout")).read_line(&mut line);
        let addr = match (read, line.trim().strip_prefix("listening=")) {
            (Ok(_), Some(addr)) => addr.parse().expect("socket address"),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("no listening line: {line:?}");
            }
        };
        Self { child, addr }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Two connections at once are two independent games; the default bind is
/// loopback only; closing one connection leaves the other (and the server).
#[test]
fn tcp_connections_are_independent_sessions_on_localhost() {
    let server = Server::start(&[]);
    assert!(server.addr.ip().is_loopback(), "{}", server.addr);
    assert_ne!(server.addr.port(), 0);

    let connect = |seed: u64| {
        let mut c = TcpClient::connect(server.addr).expect("connect");
        c.hello(&format!("bot-{seed}")).expect("hello");
        c.request_observation(&reset(Some(seed))).expect("reset");
        c
    };
    let mut a = connect(1);
    let mut b = connect(2);
    // Both step at the same time, on their own threads.
    let (a_tick, b_tick) = std::thread::scope(|s| {
        let ta = s.spawn(|| {
            a.request_observation(&Request::Step { ticks: 30 })
                .expect("step a")
                .tick
        });
        let tb = s.spawn(|| {
            b.request_observation(&Request::Step { ticks: 10 })
                .expect("step b")
                .tick
        });
        (ta.join().expect("a"), tb.join().expect("b"))
    });
    assert_eq!((a_tick, b_tick), (30, 10));
    assert_eq!(
        a.request_observation(&Request::Observe).expect("a").tick,
        30
    );

    // A connection's errors and close are its own.
    let resp = a.send_line("{garbage").expect("answered");
    assert!(matches!(
        resp.msg,
        Response::Error {
            code: ErrorCode::BadRequest,
            ..
        }
    ));
    assert_eq!(a.request(&Request::Close).expect("close"), Response::Closed);
    assert!(matches!(
        a.request(&Request::Observe),
        Err(ClientError::Closed)
    ));
    assert_eq!(
        b.request_observation(&Request::Observe).expect("b").tick,
        10
    );

    // A new connection starts from scratch: hello first.
    let mut c = TcpClient::connect(server.addr).expect("connect");
    assert!(matches!(
        c.request(&Request::Step { ticks: 1 }),
        Ok(Response::Error {
            code: ErrorCode::NotReady,
            ..
        })
    ));
}

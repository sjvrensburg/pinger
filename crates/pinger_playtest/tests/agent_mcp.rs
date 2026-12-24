//! P6-09: `pinger-mcp` end to end. The server runs as a child process and
//! this test speaks MCP JSON-RPC to it over stdio, the way Claude Code does:
//! initialize, tools/list, then every tool on one headless-cpu session
//! (observe with and without the image, act, step, hold, wait_until,
//! ping_and_listen, note, end_session with save_replay). The replay must
//! re-run (`pinger --headless cpu --replay`) and hold the note, and nothing
//! the server sends may carry oracle data.
//!
//! The game binary is `$PINGER_GAME` or `pinger` next to `pinger-mcp`
//! (`cargo test --workspace` builds both). Gated (`#[ignore]`, `agent_`
//! prefix): `PINGER_AGENT_TESTS=1 scripts/check.sh`, or by hand
//! `cargo build --release -p pinger && cargo test --release -p pinger_playtest --test agent_mcp -- --ignored --nocapture`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use pinger_agent_protocol::PingRec;
use serde_json::{Value, json};

fn mcp_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pinger-mcp"))
}

fn game_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("PINGER_GAME") {
        return PathBuf::from(p);
    }
    let name = format!("pinger{}", std::env::consts::EXE_SUFFIX);
    mcp_bin().parent().expect("bin dir").join(name)
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

/// An MCP client over a child's stdin/stdout. Every line it reads is kept.
struct Mcp {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    seen: Vec<String>,
}

impl Mcp {
    fn start(out: &Path) -> Self {
        let game = game_bin();
        assert!(
            game.exists(),
            "{} is missing: cargo build --release -p pinger (or set PINGER_GAME)",
            game.display()
        );
        let mut child = Command::new(mcp_bin())
            .arg("--game")
            .arg(&game)
            .arg("--out")
            .arg(out)
            .arg("--asset-root")
            .arg(repo_root())
            .args(["--wave-threads", "1"])
            .current_dir(repo_root())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start pinger-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            stdout,
            next_id: 1,
            seen: Vec::new(),
        }
    }

    fn send(&mut self, msg: &Value) {
        let mut line = serde_json::to_string(msg).expect("encode");
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).expect("write");
        self.stdin.flush().expect("flush");
    }

    /// Send a request and return the response with its id (notifications
    /// and server requests in between are skipped).
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line).expect("read");
            assert!(n > 0, "pinger-mcp closed its stdout");
            if line.trim().is_empty() {
                continue;
            }
            self.seen.push(line.clone());
            let v: Value = serde_json::from_str(&line).expect("a JSON-RPC line");
            if v.get("id") == Some(&json!(id)) && v.get("method").is_none() {
                return v;
            }
        }
    }

    /// Call a tool; the result object (`content`, `isError`).
    fn call(&mut self, name: &str, args: Value) -> Value {
        let resp = self.request("tools/call", json!({"name":name,"arguments":args}));
        resp.get("result")
            .cloned()
            .unwrap_or_else(|| panic!("{name}: no result: {resp}"))
    }

    /// Call a tool that must succeed; its text.
    fn ok(&mut self, name: &str, args: Value) -> String {
        let r = self.call(name, args.clone());
        let text = text_of(&r);
        assert_ne!(r["isError"], json!(true), "{name} {args}: {text}");
        println!("--- {name} {args}\n{text}");
        text
    }
}

fn text_of(result: &Value) -> String {
    result["content"]
        .as_array()
        .map(|c| {
            c.iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn images_of(result: &Value) -> Vec<&Value> {
    result["content"]
        .as_array()
        .map(|c| c.iter().filter(|b| b["type"] == "image").collect())
        .unwrap_or_default()
}

/// `{"seed":3}` etc. are refused (or fail) when they name an oracle field.
fn refused(m: &mut Mcp, name: &str, args: Value) -> bool {
    let resp = m.request("tools/call", json!({"name":name,"arguments":args}));
    resp.get("error").is_some() || resp["result"]["isError"] == json!(true)
}

#[test]
#[ignore = "agent test: plays a session through pinger-mcp and the game binary (PINGER_AGENT_TESTS=1)"]
fn agent_mcp_session_end_to_end() {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-mcp");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("out dir");
    let mut m = Mcp::start(&out);

    let init = m.request(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},
               "clientInfo":{"name":"agent_mcp_test","version":"0"}}),
    );
    let result = &init["result"];
    assert_eq!(result["serverInfo"]["name"], "pinger-mcp", "{init}");
    let instructions = result["instructions"].as_str().unwrap_or_default();
    assert!(
        instructions.contains("`guide`"),
        "the way to the player guide: {instructions}"
    );
    m.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}));

    let list = m.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().expect("tools");
    let mut names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "act",
            "end_session",
            "guide",
            "hold",
            "note",
            "observe",
            "ping_and_listen",
            "start_session",
            "step",
            "turn_to",
            "wait_until"
        ]
    );
    let schemas = serde_json::to_string(tools)
        .expect("schemas")
        .to_lowercase();
    assert!(
        !schemas.contains("oracle"),
        "no tool can ask for the oracle"
    );

    // No way to ask for the oracle channel.
    assert!(refused(
        &mut m,
        "start_session",
        json!({"channel":"oracle"})
    ));
    assert!(refused(&mut m, "observe", json!({})), "no session yet");

    let guide = m.ok("guide", json!({}));
    assert!(guide.contains("choose NEW CAMPAIGN"), "the player guide");
    assert!(guide.contains("| `GUIDANCE` |"), "all of it");

    let start = m.ok("start_session", json!({"seed":3}));
    assert!(
        start.contains("Session s1 started: seed 3, backend cpu"),
        "{start}"
    );
    assert!(start.contains("screen title"), "{start}");
    assert!(start.contains("new_campaign"), "{start}");

    // Without and with the image.
    let plain = m.call("observe", json!({}));
    assert!(images_of(&plain).is_empty());
    m.ok("act", json!({"ui":[{"type":"select","id":"new_dive"}]}));
    let briefing = m.ok("step", json!({"ticks":3}));
    assert!(briefing.contains("screen briefing"), "{briefing}");
    assert!(briefing.contains("start_dive"), "{briefing}");
    m.ok("act", json!({"ui":[{"type":"select","id":"start_dive"}]}));
    let dive = m.ok("step", json!({"ticks":3}));
    assert!(dive.contains("screen dive"), "{dive}");
    assert!(
        dive.contains("DEPTH ") && dive.contains("FATHOMETER "),
        "{dive}"
    );
    let with_image = m.call("observe", json!({"image":true,"grid":true}));
    assert!(text_of(&with_image).contains("SCOPE GRID"));
    let images = images_of(&with_image);
    assert_eq!(images.len(), 1, "{with_image}");
    assert_eq!(images[0]["mimeType"], "image/png");
    let png = pinger_agent_protocol::bytes::decode(images[0]["data"].as_str().expect("data"))
        .expect("base64");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

    let act = m.ok(
        "act",
        json!({"pilot":{"throttle":0.3,"silent_running":true}}),
    );
    assert!(
        act.contains("throttle 0.30") && act.contains("silent running on"),
        "{act}"
    );
    let hold = m.ok("hold", json!({"cmd":{"yaw":0.2},"seconds":2}));
    assert!(
        hold.starts_with("[s1] tick") && hold.contains("RESULT ran"),
        "{hold}"
    );
    // Turning by the compass, there and back; then a ping at a bearing.
    for to in ["090", "350"] {
        let turn = m.ok(
            "turn_to",
            json!({"heading_deg":to.parse::<f32>().expect("deg")}),
        );
        assert!(turn.contains(&format!("-> {to}: done")), "{turn}");
    }
    m.ok(
        "wait_until",
        json!({"events":[{"event":"heard_new_cue"},
                         {"event":"arrived_at_depth","depth_m":5000.0,"tolerance_m":1.0}],
               "max_seconds":1.5}),
    );
    let ping = m.ok(
        "ping_and_listen",
        json!({"kind":"sweep","aim_deg":20,"seconds":1.5}),
    );
    assert!(ping.contains("RESULT ran"), "{ping}");
    let ping = m.ok(
        "ping_and_listen",
        json!({"kind":"sweep","bearing_deg":45,"seconds":5}),
    );
    assert!(ping.contains("ahead on 04"), "{ping}");
    let note = m.ok(
        "note",
        json!({"text":"agent_mcp: the scope lit up to the north"}),
    );
    assert!(note.contains("noted at tick"), "{note}");
    let bad = m.call("step", json!({"ticks":0}));
    assert_eq!(bad["isError"], json!(true), "{bad}");
    m.ok("step", json!({"ticks":30}));

    let end = m.ok("end_session", json!({"save_replay":true}));
    let path = end
        .split("Replay: ")
        .nth(1)
        .and_then(|s| s.split(" (").next())
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("no replay path in {end}"));
    assert!(path.exists(), "{}", path.display());

    // Nothing the server sent carries oracle data.
    for line in &m.seen {
        for key in ["\"oracle\"", "\"x_m\"", "\"creatures\"", "\"sub_nav\""] {
            assert!(!line.contains(key), "{key} in {line}");
        }
    }

    // The replay holds the note, is fair, and re-runs.
    let rec = PingRec::load(&path).expect("pingrec");
    assert_eq!(rec.header.channel, "fair");
    assert_eq!(rec.header.seed, 3);
    assert!(
        rec.notes
            .iter()
            .any(|n| n.text == "agent_mcp: the scope lit up to the north"),
        "{:?}",
        rec.notes
    );
    let replay = Command::new(game_bin())
        .args(["--headless", "cpu", "--replay"])
        .arg(&path)
        .env("BEVY_ASSET_ROOT", repo_root())
        .current_dir(repo_root())
        .output()
        .expect("replay");
    let stdout = String::from_utf8_lossy(&replay.stdout);
    assert!(replay.status.success(), "{stdout}");
    assert!(stdout.contains("replay ok"), "{stdout}");

    // The server survives the session's end; closing its stdin ends it.
    assert!(refused(&mut m, "observe", json!({})));
    drop(m.stdin);
    let status = m.child.wait().expect("wait");
    assert!(status.success(), "{status}");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "agent test: kills a game under pinger-mcp (PINGER_AGENT_TESTS=1)"]
fn agent_mcp_survives_a_dead_game() {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("agent-mcp-dead");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("out dir");
    let mut m = Mcp::start(&out);
    m.request(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},
               "clientInfo":{"name":"agent_mcp_test","version":"0"}}),
    );
    m.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    m.ok("start_session", json!({"seed":1}));
    // Kill the game: the server's only child.
    // (spawned from a worker thread: look at every thread's children).
    let pid = m.child.id();
    let mut children = String::new();
    for task in std::fs::read_dir(format!("/proc/{pid}/task")).expect("tasks") {
        let path = task.expect("task").path().join("children");
        children.push_str(&std::fs::read_to_string(path).unwrap_or_default());
        children.push(' ');
    }
    let game: u32 = children
        .split_whitespace()
        .next()
        .and_then(|s| s.parse().ok())
        .expect("the game process");
    let killed = Command::new("kill")
        .args(["-9", &game.to_string()])
        .status()
        .expect("kill");
    assert!(killed.success());
    let dead = m.call("step", json!({"ticks":10}));
    assert_eq!(dead["isError"], json!(true), "{dead}");
    assert!(text_of(&dead).contains("the game process failed"), "{dead}");
    // The server is still there and can start another game.
    m.ok("end_session", json!({}));
    let again = m.ok("start_session", json!({"seed":2}));
    assert!(again.contains("Session s2 started"), "{again}");
    m.ok("end_session", json!({"save_replay":false}));
    drop(m.stdin);
    assert!(m.child.wait().expect("wait").success());
}

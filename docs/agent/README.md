# Agent protocol

How AI agents and scripted bots play PINGER headlessly (ADR 0008). The Rust
types are the source of truth: `crates/pinger_agent_protocol`.

- **Transport:** JSON lines. One request per line, one response per request.
  `pinger --headless cpu --agent stdio` (P2-15) speaks it on stdin/stdout.
  Logs go to stderr.
- **Handshake:** the first request is `hello` with `protocol_version`. A mismatch
  answers `{"type":"error","code":"version_mismatch",…}`.
- **Time** is paused between requests. Only `reset`, `step` and `macro`
  advance it (60 ticks per game second).
- **Forward compatibility:** unknown fields are ignored and missing optional
  fields take defaults. Agents should skip event types they do not know.
- **Fair vs oracle:** observations are player-fair unless `reset` asked for
  `"channel":"oracle"`. Oracle runs are stamped as such in replays and reports.

Files:

| File | What |
|---|---|
| [`protocol.schema.json`](protocol.schema.json) | JSON Schema of requests, responses and `.pingrec`. Regenerate with `cargo run -p pinger_agent_protocol --bin schema > docs/agent/protocol.schema.json` (a test fails when it is stale). |
| [`examples/requests.jsonl`](examples/requests.jsonl) | one example of every request |
| [`examples/responses.jsonl`](examples/responses.jsonl) | example responses |

Observations grow phase by phase (`scope` in P1-13: the PPI disc as two base64 byte planes, layout and quantisation in `pinger_agent_protocol::scope`; `screenshot` in P1-14: the whole CRT screen with every effect as a base64 PNG, `headless-gpu` only, default 960×540 (`--screen-size`), about 0.9 MB of JSON with the noise floor on, and `screenshot.tick` is the tick it shows, 2 ticks behind the observation; fathometer/HUD in phase 2,
`HeardCue`s in P3-10, `UiScreen` in P6-01). Every new field is optional.

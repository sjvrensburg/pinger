//! P2-15: the session transcript in `docs/agent/examples/transcript.jsonl`
//! is a valid exchange, and the examples in `docs/agent/README.md` are
//! generated from the golden files (so they cannot drift).
//!
//! `PINGER_BLESS=1 cargo test -p pinger_agent_protocol --test examples`
//! rewrites the README's generated section.

use pinger_agent_protocol::codec::{decode_envelope, decode_line, encode_line};
use pinger_agent_protocol::{Envelope, ErrorCode, Request, Response};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const BEGIN: &str = "<!-- BEGIN GENERATED EXAMPLES -->";
const END: &str = "<!-- END GENERATED EXAMPLES -->";

fn example(file: &str) -> String {
    std::fs::read_to_string(format!("{ROOT}/docs/agent/examples/{file}"))
        .unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn lines(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.trim().is_empty()).collect()
}

#[test]
fn transcript_is_a_valid_exchange() {
    let text = example("transcript.jsonl");
    let lines = lines(&text);
    assert!(
        lines.len() >= 16 && lines.len().is_multiple_of(2),
        "request/response pairs"
    );
    let mut seen = Vec::new();
    for pair in lines.chunks(2) {
        let (req, resp) = (pair[0], pair[1]);
        let resp: Envelope<Response> =
            decode_envelope(resp).unwrap_or_else(|e| panic!("{e}\n{resp}"));
        // The derived (flatten) decoder reads the same message.
        assert_eq!(
            decode_line::<Envelope<Response>>(pair[1]).expect("flatten"),
            resp
        );
        let back: Envelope<Response> =
            decode_envelope(&encode_line(&resp).expect("encode")).expect("decode");
        assert_eq!(back, resp);
        match decode_envelope::<Request>(req) {
            Ok(r) => {
                assert_eq!(r.id, resp.id, "the response carries the id: {req}");
                seen.push(r.msg);
            }
            Err(bad) => {
                assert_eq!(bad.id, resp.id, "{req}");
                assert!(
                    matches!(
                        resp.msg,
                        Response::Error {
                            code: ErrorCode::BadRequest,
                            ..
                        }
                    ),
                    "a bad line gets bad_request: {req}"
                );
            }
        }
    }
    assert!(matches!(seen.first(), Some(Request::Hello { .. })));
    assert!(matches!(seen.last(), Some(Request::Close)));
    for kind in ["reset", "act", "step", "macro", "note", "save_replay"] {
        assert!(
            seen.iter().any(|r| encode_line(r)
                .expect("encode")
                .contains(&format!("\"type\":\"{kind}\""))),
            "the transcript shows {kind}"
        );
    }
}

/// The README's generated section, from the golden files.
fn generated() -> String {
    let mut out = String::new();
    out.push_str(
        "<!-- Generated from docs/agent/examples by the test \
         crates/pinger_agent_protocol/tests/examples.rs; do not edit by hand. \
         Rewrite: PINGER_BLESS=1 cargo test -p pinger_agent_protocol --test examples -->\n\n",
    );
    out.push_str("### A session (`examples/transcript.jsonl`)\n\n");
    out.push_str("`→` is a line the agent sent, `←` the game's answer.\n\n```text\n");
    let transcript = example("transcript.jsonl");
    for (i, line) in lines(&transcript).into_iter().enumerate() {
        out.push_str(if i % 2 == 0 { "→ " } else { "← " });
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("```\n\n");
    out.push_str(
        "### Every request (`examples/requests.jsonl`)\n\n\
         Shown without ids; on the wire each may carry one.\n\n```json\n",
    );
    for line in lines(&example("requests.jsonl")) {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("```\n\n### Responses (`examples/responses.jsonl`)\n\n```json\n");
    for line in lines(&example("responses.jsonl")) {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("```\n");
    out
}

#[test]
fn readme_examples_are_generated_from_the_golden_files() {
    let path = format!("{ROOT}/docs/agent/README.md");
    let readme = std::fs::read_to_string(&path).expect("read README");
    let (Some(begin), Some(end)) = (readme.find(BEGIN), readme.find(END)) else {
        panic!("{path} lacks the {BEGIN} / {END} markers");
    };
    assert!(begin < end);
    let current = &readme[begin + BEGIN.len()..end];
    let want = format!("\n{}", generated());
    if current == want {
        return;
    }
    if std::env::var("PINGER_BLESS").is_ok_and(|v| v == "1") {
        let text = format!("{}{BEGIN}{want}{}", &readme[..begin], &readme[end..]);
        std::fs::write(&path, text).expect("write README");
        return;
    }
    panic!(
        "{path}: the generated examples are stale; rewrite them with \
         PINGER_BLESS=1 cargo test -p pinger_agent_protocol --test examples"
    );
}

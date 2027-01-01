#!/usr/bin/env bash
# One dive by an LLM pilot that knows only the player guide (P6-11, docs/playtests/llm-protocol.md).
#
#   scripts/llm-dive.sh MODEL OUT_DIR [pinger-mcp options, e.g. --seed 18 --sector generated]
#
# The pilot is a headless Claude Code (`claude -p`) whose only tools are pinger-mcp's: no files, no
# shell, no settings, no memory. It runs in a bubblewrap namespace where the repository is /mnt and
# OUT_DIR is /srv, so no path of this machine is in what the model reads. The provider comes from the
# environment (ANTHROPIC_BASE_URL and ANTHROPIC_AUTH_TOKEN, or ANTHROPIC_API_KEY).
# For a model that takes no images (GLM) add --text-only.
# PINGER_LLM_TIP=FILE puts one more text between the prompt and the guide: what this pilot is told
# that a new player is not (say so in the report, docs/playtests/llm-protocol.md).
# PINGER_LLM_EFFORT (default high) and PINGER_LLM_TIMEOUT (default 60m) limit it.
#
# OUT_DIR gets stream.jsonl (every message and tool result), result.json and the session's folder
# with its .pingrec. Needs: cargo build --release -p pinger -p pinger_playtest
set -euo pipefail
[ $# -ge 2 ] || { sed -n '2,18p' "$0"; exit 2; }
model=$1 out=$2; shift 2
repo=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$out/config"
out=$(cd "$out" && pwd)
python3 - "$out/mcp.json" "$@" <<'PY'
import json, sys
args = ["--game", "/mnt/target/release/pinger", "--asset-root", "/mnt", "--out", "/srv/sessions", *sys.argv[2:]]
json.dump({"mcpServers": {"pinger": {"command": "/mnt/target/release/pinger-mcp", "args": args}}}, open(sys.argv[1], "w"))
PY
cat "$repo/docs/playtests/llm-pilot-prompt.md" > "$out/system-prompt.md"
printf '\n' >> "$out/system-prompt.md"
if [ -n "${PINGER_LLM_TIP:-}" ]; then
  cat "$PINGER_LLM_TIP" >> "$out/system-prompt.md"
  printf '\n' >> "$out/system-prompt.md"
fi
cat "$repo/docs/agent/llm-player-guide.md" >> "$out/system-prompt.md"
claude=$(readlink -f "$(command -v claude)")
timeout "${PINGER_LLM_TIMEOUT:-60m}" bwrap --dev-bind / / --ro-bind "$repo" /mnt --bind "$out" /srv \
  --chdir /srv --setenv HOME /srv/config --setenv CLAUDE_CONFIG_DIR /srv/config --setenv PWD /srv \
  "$claude" -p "Play one dive of PINGER." --model "$model" --effort "${PINGER_LLM_EFFORT:-high}" \
  --system-prompt-file /srv/system-prompt.md --setting-sources "" --tools "" \
  --strict-mcp-config --mcp-config /srv/mcp.json --allowedTools "mcp__pinger" --permission-mode dontAsk \
  --disable-slash-commands --output-format stream-json --verbose \
  < /dev/null > "$out/stream.jsonl" 2> "$out/stderr.log" || echo "the pilot ended with status $?" >&2
tail -n 1 "$out/stream.jsonl" > "$out/result.json"

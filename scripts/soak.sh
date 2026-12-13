#!/usr/bin/env bash
# The P6-07 soak test: one game process plays dive after dive through the dive flow
# (title -> briefing -> dive -> debrief -> title) for MINUTES of wall-clock time, logging
# frame times, entity and asset counts, RSS and GPU memory (--perf-log), then checks the
# title-screen rows for leaks and writes OUT/soak.md. Release build. Exit status 1 on a leak.
#
#   scripts/soak.sh [MINUTES] [pinger-soak options...]
#
# Default: 30 minutes, headless GPU at 1600x900 (every frame rendered offscreen), the
# completionist in generated sector 0 of campaign 1 (built again for every dive), unpaced
# (as many dives as the machine manages), out/soak. Add --pace-hz 60 for real-time frames,
# --sector test, --headless cpu, --record (save the replay); see pinger-soak --help.
set -euo pipefail
cd "$(dirname "$0")/.."

minutes="${1:-30}"
[[ $# -gt 0 ]] && shift

cargo build --release -p pinger --bin pinger
cargo build --release -p pinger_playtest --bin pinger-soak
target_dir="${CARGO_TARGET_DIR:-target}"
export BEVY_ASSET_ROOT="$PWD"

exec "$target_dir/release/pinger-soak" --minutes "$minutes" "$@"

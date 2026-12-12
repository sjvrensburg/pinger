#!/usr/bin/env bash
# Render a .pingrec as an MP4 you can watch anywhere (a phone): the replay
# viewer (scope + spectator map + notes) exported offscreen frame by frame
# (pinger --headless gpu --export-frames, needs a GPU), encoded with the
# system ffmpeg (an external tool, not a Rust dependency).
#
#   scripts/replay-video.sh FILE OUT.mp4 [SPEED] [extra pinger flags...]
#
# SPEED is game seconds per video second (default 8: a 500 s flight is about
# a minute of video). Extra flags go to pinger, e.g. a clip:
#   scripts/replay-video.sh out/run.pingrec clip.mp4 4 --export-from-s 120 --export-to-s 180
# Environment: PINGER_VIDEO_SIZE (default 1280x720), PINGER_VIDEO_CRF (default 26),
# PINGER_VIDEO_FPS (default 30).
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -lt 2 || "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
fi
file="$1"
out="$2"
speed="${3:-8}"
shift $(( $# >= 3 ? 3 : 2 ))
size="${PINGER_VIDEO_SIZE:-1280x720}"
crf="${PINGER_VIDEO_CRF:-26}"
fps="${PINGER_VIDEO_FPS:-30}"

command -v ffmpeg >/dev/null || { echo "replay-video: ffmpeg not found (install it from your package manager)" >&2; exit 1; }
[[ -f "$file" ]] || { echo "replay-video: no such replay: $file" >&2; exit 1; }

cargo build --release -p pinger --bin pinger
target_dir="${CARGO_TARGET_DIR:-target}"
export BEVY_ASSET_ROOT="$PWD"

mkdir -p out
frames="$(mktemp -d out/video-frames.XXXXXX)"
trap 'rm -rf "$frames"' EXIT

echo "replay-video: exporting frames of $file at ${speed}x, ${fps} fps, $size ..."
env -u DISPLAY -u WAYLAND_DISPLAY "$target_dir/release/pinger" --headless gpu --replay "$file" \
  --export-frames "$frames" --export-speed "$speed" --export-fps "$fps" --screen-size "$size" "$@"

echo "replay-video: encoding $out ..."
mkdir -p "$(dirname "$out")"
# A light denoise keeps the CRT grain from eating the bitrate.
ffmpeg -y -loglevel error -framerate "$fps" -i "$frames/frame_%06d.png" \
  -vf "hqdn3d=3:2:4:3" -c:v libx264 -preset slow -pix_fmt yuv420p -crf "$crf" \
  -movflags +faststart "$out"
size_mb=$(du -m "$out" | cut -f1)
echo "replay-video: wrote $out (${size_mb} MB)"

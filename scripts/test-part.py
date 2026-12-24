#!/usr/bin/env python3
"""One part of `cargo test --workspace`, so that GitHub runs the parts on several machines (Q343).

  scripts/test-part.py units      the unit tests, programs, examples and documentation tests
  scripts/test-part.py 2/5        the second fifth of the test files (crates/*/tests/*.rs)
  scripts/test-part.py 2/5 --list only print their names

Together `units` and 1/N .. N/N run every test exactly once: the files are read from cargo, so a new one
needs nothing here. SECONDS only evens the parts out; a file that is not in it counts as 3 seconds.
"""
import json
import subprocess
import sys

# How long the slower files took on GitHub's machines (2026-12-23), by file name.
SECONDS = {
    "ai_listener": 150, "campaign": 130, "procgen_dive": 99, "carve_props": 97, "snapshots": 92,
    "placement_props": 87, "graph_props": 67, "readability_props": 64, "replay_viewer": 55, "ai_clatter": 47,
    "agent_threat_bots": 41, "moss_comms": 41, "agent_session": 34, "briefing_map": 32, "guidance": 30,
    "recorders": 27, "sonar": 26, "ai_prey": 26, "telemetry": 25, "audio_parity": 25, "ai_latcher": 24,
    "passive_sweep": 18, "wave_cpu": 12, "trench_stream": 11, "faults": 11, "ai_scenarios": 10, "heatmap": 10,
    "agent_oracle": 9, "thermocline": 9, "listener_body": 8, "fathometer_ahead": 7, "creature_echoes": 6,
    "audio_foley": 6, "listeners": 6, "dive_flow": 6, "scope": 5, "hearing": 5, "audio": 5,
}


def files():
    """The name of every test file. Two crates may use the same name; `--test NAME` then runs both."""
    meta = json.loads(subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version", "1"]))
    return {t["name"] for p in meta["packages"] for t in p["targets"] if t["kind"] == ["test"]}


def part(k, n):
    parts = [[0, []] for _ in range(n)]
    for name in sorted(files(), key=lambda f: (-SECONDS.get(f, 3), f)):
        lightest = min(parts, key=lambda p: p[0])
        lightest[0] += SECONDS.get(name, 3)
        lightest[1].append(name)
    return parts[k - 1]


def main():
    args = sys.argv[1:]
    test = ["cargo", "test", "--workspace", "--no-fail-fast"]
    if args == ["units"]:
        runs = [test + ["--lib", "--bins", "--examples"], test + ["--doc"]]
    else:
        try:
            k, n = map(int, args[0].split("/"))
            assert 1 <= k <= n and args[1:] in ([], ["--list"])
        except (IndexError, ValueError, AssertionError):
            sys.exit(__doc__)
        seconds, names = part(k, n)
        print(f"test-part {k}/{n}: about {seconds} s on GitHub: {' '.join(names)}", flush=True)
        if "--list" in args:
            return
        runs = [test + [a for name in names for a in ("--test", name)]]
    # Run them all, then fail if one did.
    sys.exit(max([subprocess.run(r).returncode for r in runs]))


main()

#!/usr/bin/env python3
"""Paired campaign strategies using fair commands, real charges and verified replays.

Build `cargo build --release -p pinger` and
`cargo build --release -p pinger_playtest --example campaign` first. Run once per isolated game/tuning
snapshot, with identical --seeds. Each campaign gets exactly three dive attempts;
losses consume attempts. No outcome is discarded. Uses only Python's stdlib.
"""
import argparse
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess


STRATEGIES = {
    "normal": ("normal", "0"),
    "normal_clatter": ("normal", "1"),
    "sparing": ("sparing", "0"),
    "sparing_clatter": ("sparing", "1"),
}
ROOT = Path(__file__).resolve().parent.parent


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def run(args, env, log, timeout):
    with log.open("w") as output:
        process = subprocess.Popen(args, cwd=ROOT, env=env, stdout=output,
                                   stderr=subprocess.STDOUT, start_new_session=True)
        try:
            return process.wait(timeout=timeout)
        except BaseException:
            os.killpg(process.pid, signal.SIGTERM)
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait()
            raise


def verified_row(seed, strategy, outcome, summary):
    if outcome["seed"] != seed or summary["recording"]["seed"] != seed or outcome["error"]:
        raise RuntimeError("invalid campaign outcome")
    if summary["recording"]["channel"] != "fair":
        raise RuntimeError("non-fair recording")
    verification = summary["replay"]
    if (not verification["comparable"] or verification["compared"] == 0
            or verification["matched"] != verification["compared"]):
        raise RuntimeError("incomplete checksum verification")
    return {
        "seed": seed, "strategy": strategy, "completed": outcome["completed"],
        "decoys": len(outcome["decoy_times_s"]), "replay": verification,
        "dives": [{"outcome": d["outcome"], "sector": d["sector"]["index"],
                   "sector_kind": d["sector"]["kind"],
                   "content_hash": (d["sector"]["content_hash"]
                                    if d["sector"]["kind"] == "generated" else None),
                   "duration_s": (d["end_tick"] - d["start_tick"]) / 60,
                   "resources": d["resources"]} for d in summary["dives"]],
    }


def campaign(args, seed, strategy):
    folder = args.out / f"{strategy}-{seed:04}"
    folder.mkdir(exist_ok=True)
    verified = folder / "verified.json"
    if verified.exists():
        return json.loads(verified.read_text())
    cadence, decoys = STRATEGIES[strategy]
    replay = folder / "campaign.pingrec"
    result = folder / "outcome.json"
    telemetry = folder / "telemetry.json"
    env = os.environ.copy()
    env.update(PINGER_GAME=str(args.game), PINGER_TUNING=str(args.tuning),
               PINGER_CADENCE=cadence, PINGER_DECOYS=decoys, PINGER_ATTEMPTS="3",
               PINGER_REPORT=str(result))
    result.unlink(missing_ok=True)
    code = run([str(args.driver), str(seed), str(replay)], env,
               folder / "play.log", args.timeout)
    outcome = json.loads(result.read_text())
    if outcome["error"] or code != (0 if outcome["completed"] else 1):
        raise RuntimeError(f"{folder.name}: driver error, see play.log")
    code = run([str(args.game), "--headless", "cpu", "--wave-threads", "1",
                "--replay", str(replay), "--summary", str(telemetry)], env,
               folder / "verify.log", args.timeout)
    if code:
        raise RuntimeError(f"{folder.name}: replay failed, see verify.log")
    summary = json.loads(telemetry.read_text())
    row = verified_row(seed, strategy, outcome, summary)
    verified.write_text(json.dumps(row, indent=2) + "\n")
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--game", type=Path, required=True)
    parser.add_argument("--tuning", type=Path, required=True)
    parser.add_argument("--driver", type=Path, default=ROOT / "target/release/examples/campaign")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--seeds", default="1,2,3,4,5,6,7,8")
    parser.add_argument("--jobs", type=int, default=8)
    parser.add_argument("--timeout", type=int, default=3600, help="wall seconds per play/replay")
    args = parser.parse_args()
    for key in ("game", "tuning", "driver", "out"):
        setattr(args, key, getattr(args, key).resolve())
    seeds = sorted(set(int(s) for s in args.seeds.split(",")))
    if not seeds or args.jobs < 1:
        parser.error("need seeds and at least one job")
    args.out.mkdir(parents=True, exist_ok=True)
    manifest = {
        "game": digest(args.game), "driver": digest(args.driver),
        "tuning": {p.name: digest(p) for p in sorted(args.tuning.glob("*.ron"))},
        "seeds": seeds, "strategies": STRATEGIES, "attempts": 3,
    }
    # JSON round-trip normalises tuples before comparing a resumed job.
    manifest = json.loads(json.dumps(manifest))
    meta = args.out / "manifest.json"
    if meta.exists() and json.loads(meta.read_text()) != manifest:
        raise RuntimeError("snapshot changed; use a new output directory")
    meta.write_text(json.dumps(manifest, indent=2) + "\n")
    rows, errors = [], []
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
        futures = {pool.submit(campaign, args, seed, strategy): (seed, strategy)
                   for seed in seeds for strategy in STRATEGIES}
        for future in concurrent.futures.as_completed(futures):
            try:
                row = future.result()
                rows.append(row)
                print(f"{row['strategy']} seed {row['seed']}: "
                      f"{'complete' if row['completed'] else 'incomplete'}, "
                      f"{row['decoys']} charges, replay verified", flush=True)
            except Exception as error:
                errors.append(f"{futures[future]}: {error}")
                print(errors[-1], flush=True)
    rows.sort(key=lambda r: (r["strategy"], r["seed"]))
    (args.out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
    lines = ["# Campaign escape strategies", "", "Three attempts per campaign; fair observations.",
             "", "| Strategy | Completed | Dives extracted | Charges spent |",
             "|---|---:|---:|---:|"]
    for strategy in STRATEGIES:
        group = [r for r in rows if r["strategy"] == strategy]
        dives = [d for r in group for d in r["dives"]]
        lines.append(f"| {strategy} | {sum(r['completed'] for r in group)}/{len(group)} | "
                     f"{sum(d['outcome'] == 'extracted' for d in dives)}/{len(dives)} | "
                     f"{sum(r['decoys'] for r in group)} |")
    lines += ["", "All included recordings verified. Controlled pilot policies; not human difficulty estimates."]
    if errors:
        lines += ["", "## Harness failures (excluded from outcome counts)", "", *errors]
    (args.out / "report.md").write_text("\n".join(lines) + "\n")
    if errors:
        raise SystemExit(1)


if __name__ == "__main__":
    main()

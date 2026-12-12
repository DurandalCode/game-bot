"""Run Rust bots against the Rust arena and benchmark strategy selection."""

import argparse
import gzip
import json
import os
from pathlib import Path
import signal
from statistics import mean, median
import subprocess
from time import perf_counter


ROOT = Path(__file__).resolve().parents[2]
FOCAL = "candidate"


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def profiles():
    base = {
        "mode": "balanced", "reward_weight": 1.3, "collision_weight": 2.0,
        "mobility_weight": 0.5,
        "search": {"depth": 6, "width": 32, "budget_ms": 28, "workers": 1},
    }
    narrower = {**base, "search": {**base["search"], "width": 24}}
    mobile = {**base, "mobility_weight": 0.9}
    return {
        "baseline": base,
        "width24": narrower,
        "mobility09": mobile,
        "width24-mobility09": {**mobile, "search": narrower["search"]},
    }


def play(args, out, seed, profile, strategy, baseline):
    directory = out / f"seed-{seed}-{profile}"
    directory.mkdir()
    strategies = directory / "strategies"
    strategies.mkdir()
    names = [FOCAL, *(f"opponent-{i:02}" for i in range(1, args.players))]
    for seat, name in enumerate(names):
        opponent = {**baseline, "mode": ("balanced", "safe", "greedy")[seat % 3]}
        write_json(strategies / f"{name}.json", strategy if name == FOCAL else opponent)
    roster = directory / "roster.json"
    write_json(roster, {name: {"family": "rust-harness", "backend": "rust"} for name in names})
    workers = directory / "workers"
    worker_argv = [
        str(args.bot), "run", "--contract", "live", "--arena", "{url}",
        "--data", str(workers / "{name}"), "--match-id", "{name}",
        "--seed", "{seed}", "--turns", str(args.turns),
        "--strategy-file", str(strategies / "{name}.json"),
    ]
    command = [
        str(args.arena), "serve", "--roster", str(roster), "--participants", str(args.players),
        "--seed", str(seed), "--turns", str(args.turns), "--size", args.size,
        "--clock", "wall" if args.smoke else "logical", "--tick-ms", str(args.tick_ms),
        "--rule-scenario", "apples-and-collisions", "--logical-timeout-ms", "2000",
        "--ready-timeout-s", "8", "--data-dir", str(directory),
        "--worker-argv", json.dumps(worker_argv), "--bind", args.bind,
    ]
    started = perf_counter()
    timeout = 20 + args.turns * (args.tick_ms / 1000 if args.smoke else 2)
    with (directory / "arena.stderr").open("w", encoding="utf-8") as stderr:
        with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=stderr, text=True,
                              start_new_session=True) as process:
            try:
                stdout, _ = process.communicate(timeout=timeout)
            except (subprocess.TimeoutExpired, KeyboardInterrupt):
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                raise
    if process.returncode:
        raise RuntimeError(f"arena exited with status {process.returncode}; see {directory / 'arena.stderr'}")
    arena = json.loads(stdout)
    elapsed = perf_counter() - started
    if arena["report"] is None:
        raise RuntimeError(f"arena did not produce a complete report; see {arena['directory']}")
    arena_dir = Path(arena["directory"])
    report = json.loads((arena_dir / "report.json").read_text())
    with gzip.open(arena_dir / "match.jsonl.gz", "rt", encoding="utf-8") as journal:
        first = json.loads(next(journal))
    if first["event"] != "match_started" or not first["all_ready"]:
        raise RuntimeError(f"not all workers connected: {arena_dir}")
    if report["commands_missing"] or any(report["rejected"].values()):
        raise RuntimeError(f"missing or rejected REST commands; see {arena_dir / 'report.json'}")

    standing = next(row for row in report["standings"] if row["bot"] == FOCAL)
    if standing["accepted"] == 0:
        raise RuntimeError(f"candidate submitted no commands; see {arena_dir / 'report.json'}")
    with (workers / FOCAL / "matches" / f"{FOCAL}.jsonl").open(encoding="utf-8") as journal:
        samples = []
        for line in journal:
            row = json.loads(line)
            if row["event"] == "turn" and row["submission"] == "accepted":
                samples.append(row["planning_ms"])
    if len(samples) != standing["accepted"]:
        raise RuntimeError(f"candidate journal and arena disagree on accepted commands: {arena_dir}")
    return {
        "seed": seed, "profile": profile, "points": standing["points"],
        "pair_fingerprint": first["start_fingerprint"],
        "collisions": standing["collisions"], "match_seconds": round(elapsed, 4),
        "commands_accepted": report["commands_accepted"], "commands_missing": report["commands_missing"],
        "rejected": report["rejected"], "planning_ms": samples, "engine": arena["engine"],
        "directory": str(arena_dir), "transport": arena["url"],
    }


def rank(rows, names):
    # Starting with baseline makes it the tie-breaker, followed by declared profile order.
    return sorted(names, key=lambda name: -mean(row["points"] for row in rows if row["profile"] == name))


def evaluate(tuning, checkpoints, holdout, names):
    selected = rank(tuning, names)[0]
    by_seed = {}
    for row in holdout:
        by_seed.setdefault(row["seed"], {})[row["profile"]] = row["points"]
    stable = next(
        checkpoint for index, checkpoint in enumerate(checkpoints)
        if all(later["leader"] == selected for later in checkpoints[index:])
    )
    gap = [max(points.values()) - points[selected] for points in by_seed.values()]
    delta = [points[selected] - points["baseline"] for points in by_seed.values()]
    return {
        "winner_on_tuning_seeds": selected,
        "first_seen_winner": next(point for point in checkpoints if point["leader"] == selected),
        "stable_from_in_hindsight": stable,
        "holdout_best_by_mean": rank(holdout, names)[0],
        "holdout_mean_points": {
            name: round(mean(points[name] for points in by_seed.values()), 3) for name in names
        },
        "holdout_mean_delta_vs_baseline": round(mean(delta), 3),
        "holdout_wins_ties_losses_vs_baseline": [sum(d > 0 for d in delta), delta.count(0), sum(d < 0 for d in delta)],
        "holdout_mean_gap_to_best_per_seed": round(mean(gap), 3),
    }


def recorded_report(path):
    # Historical matched runs used the same four parameter sets, with a different arena and roster.
    cases = {"baseline": "base", "width24": "width-24", "mobility09": "mobility-0.9",
             "width24-mobility09": "combo-width24-mobility09"}
    recorded = json.loads(path.read_text(encoding="utf-8"))
    tuning, holdout, checkpoints = [], [], []
    elapsed = 0.0
    for label, rows in (("Прежние сиды", tuning), ("Новые сиды", holdout)):
        raw = recorded[label]["raw"]
        for count, seed in enumerate(sorted(raw, key=int), start=1):
            matches = raw[seed]
            if len({matches[case]["pair_fingerprint"] for case in cases.values()}) != 1:
                raise ValueError(f"different starting conditions on seed {seed}")
            for name, case in cases.items():
                match = matches[case]
                rows.append({"seed": int(seed), "profile": name, "points": match["points"],
                             "match_seconds": match["elapsed_seconds"],
                             "planning_p95_ms": match["planning_ms_p95"]})
                elapsed += match["elapsed_seconds"]
            if rows is tuning:
                checkpoints.append({"seed_count": count, "matches": len(tuning),
                                    "serial_match_seconds": round(elapsed, 2),
                                    "leader": rank(tuning, cases)[0]})
    return {"source": str(path), "selection": evaluate(tuning, checkpoints, holdout, cases),
            "checkpoints": checkpoints, "total_serial_match_seconds": round(elapsed, 2),
            "tuning": tuning, "holdout": holdout}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="New directory for all match artifacts.")
    parser.add_argument("--arena", type=Path, default=ROOT / "engine/target/release/dats-arena")
    parser.add_argument("--bot", type=Path, default=ROOT / "bot/target/release/game-bot-harness")
    parser.add_argument("--size", default="300,300,90")
    parser.add_argument("--players", type=int, default=24)
    parser.add_argument("--turns", type=int, default=120)
    parser.add_argument("--tick-ms", type=int, default=150)
    parser.add_argument("--bind", default="auto", help="auto, stdio, or an explicit loopback TCP address.")
    parser.add_argument("--seed", type=int, default=7011)
    parser.add_argument("--tuning-seeds", type=int, default=6)
    parser.add_argument("--holdout-seeds", type=int, default=6)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--smoke", action="store_true", help="One baseline match with real deadlines.")
    mode.add_argument("--recorded", type=Path, help="Analyze the historical rust-depth-combination.json.")
    args = parser.parse_args()
    if min(args.players, args.turns, args.tick_ms, args.tuning_seeds, args.holdout_seeds) < 1:
        parser.error("players, turns, tick time and seed counts must be positive")
    out = args.out.resolve()
    if not args.recorded:
        args.arena, args.bot = args.arena.resolve(), args.bot.resolve()
        for binary in (args.arena, args.bot):
            if not binary.is_file():
                parser.error(f"binary missing: {binary}")
    out.mkdir(parents=True, exist_ok=False)
    candidates = profiles()
    baseline = candidates["baseline"]
    if args.recorded:
        report = recorded_report(args.recorded.resolve())
    elif args.smoke:
        report = play(args, out, args.seed, "baseline", baseline, baseline)
    else:
        tuning, holdout, checkpoints = [], [], []
        started = perf_counter()
        holdout_start = args.seed + args.tuning_seeds
        for seed in range(args.seed, holdout_start + args.holdout_seeds):
            rows = tuning if seed < holdout_start else holdout
            paired = [play(args, out, seed, name, strategy, baseline) for name, strategy in candidates.items()]
            if len({row["pair_fingerprint"] for row in paired}) != 1:
                raise RuntimeError(f"different starting conditions on seed {seed}")
            rows.extend(paired)
            if rows is tuning:
                checkpoints.append({"seed_count": seed - args.seed + 1, "matches": len(tuning),
                                    "elapsed_seconds": round(perf_counter() - started, 3),
                                    "leader": rank(tuning, candidates)[0]})
        report = {"selection": evaluate(tuning, checkpoints, holdout, candidates),
                  "tuning_seconds": checkpoints[-1]["elapsed_seconds"],
                  "total_seconds": round(perf_counter() - started, 3),
                  "checkpoints": checkpoints, "profiles": candidates, "tuning": tuning, "holdout": holdout}
    write_json(out / "report.json", report)
    if args.smoke:
        print(json.dumps({key: value for key, value in report.items() if key != "planning_ms"}
                         | {"planning_p50_ms": median(report["planning_ms"])}, indent=2))
    else:
        print(json.dumps(report["selection"], indent=2))


if __name__ == "__main__":
    main()

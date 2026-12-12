"""Compare couriers and Customs 2.1 with the 7/8 balance in two opponent fields."""
import argparse
import csv
import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from statistics import mean, median

HERE = Path(__file__).resolve().parent
BENCH = HERE.parents[2]
POLICIES = ("courier", "courier2", "customs21")
MAPS = range(78301, 78311)
MIXED_MAPS = range(78401, 78411)
ELITE = ["customs2"] * 6 + ["customs21"] * 6 + ["ring"] * 3 + ["pack"] * 3
FIELDS = ("seat", "strategy", "score", "coins_delivered", "evacuated", "kills", "deaths",
          "ball_deaths", "trap_hits", "expeditions", "penalties", "distance", "invalid_commands",
          "rank", "tournament_points")


def validate(result, seed, policy):
    c = result["config"]
    mixed = isinstance(policy, int)  # mixed jobs identify the rotation
    rivals = 226 if mixed else 244
    expected = [POLICIES[(i + policy) % 3] if mixed else policy for i in range(6)]
    if mixed and ([p["strategy"] for p in result["field"]] != ELITE or c["rotation"] != policy):
        raise ValueError(f"{seed} {policy}: unexpected rotation or field")
    if (result["engine"], c["map_seed"], c["teams"], result["size"], result["turns"],
            result["squad_size"], result["immunity_turns"], result["rivals"]["teams"]) != (
            "test-server-7x8", seed, 250, 823, 900, 7, 8, rivals):
        raise ValueError(f"{seed} {policy}: unexpected conditions")
    seats = result["seats"]
    if (sorted(p["seat"] for p in seats) != list(range(6))
            or any(p["strategy"] != expected[p["seat"]] or p["invalid_commands"] for p in seats)):
        raise ValueError(f"{seed} {policy}: wrong seats or illegal orders")
    return [dict(seed=seed, **{k: p[k] for k in FIELDS}) for p in seats]


def run(job):
    seed, policy = job
    exe = "arena.exe" if sys.platform == "win32" else "arena"
    if isinstance(policy, int):
        args = ["--lineup", ",".join(POLICIES), "--copies", "2",
                "--population", "server-v2", "--rotation", str(policy)]
    else:
        args = ["--lineup", policy, "--copies", "6", "--population", str(HERE / "opponents.json")]
    raw = subprocess.check_output([
        str(BENCH / "target/release" / exe), "--engine", "test-server-7x8",
        "--map-seed", str(seed), "--teams", "250", *args,
    ])
    return validate(json.loads(raw), seed, policy)


def save(path, rows):
    with path.open("x", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, ("seed", *FIELDS), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def summarize(rows, maps=MAPS):
    paired = {(int(r["seed"]), int(r["seat"]), r["strategy"]): int(r["score"]) for r in rows}
    keys = {(s, i, p) for s in maps for i in range(6) for p in POLICIES}
    if paired.keys() != keys or len(rows) != len(keys):
        raise ValueError("Missing or repeated starts")
    for name in POLICIES:
        by_policy = [r for r in rows if r["strategy"] == name]
        scores = [int(r["score"]) for r in by_policy]
        print(name, "n", len(scores), "mean", round(mean(scores), 2), "median", median(scores),
              "best", max(scores), "with_coins", sum(int(r["coins_delivered"]) > 0 for r in by_policy),
              "coins", sum(int(r["coins_delivered"]) for r in by_policy),
              "evacuated", sum(int(r["evacuated"]) for r in by_policy),
              "mean_points", round(mean(int(r["tournament_points"]) for r in by_policy), 2))
    for control in ("courier", "customs21"):
        diffs = [[paired[s, i, "courier2"] - paired[s, i, control] for i in range(6)] for s in maps]
        delta = [x for group in diffs for x in group]
        print("courier2 vs", control, "mean delta", round(mean(delta), 2),
              "W/D/L", sum(d > 0 for d in delta), delta.count(0), sum(d < 0 for d in delta),
              "maps ahead", sum(sum(group) > 0 for group in diffs))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", type=Path, help="simulate and save to a new CSV")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--mixed", action="store_true", help="three rotations against the PvP field")
    args = parser.parse_args()
    maps = MIXED_MAPS if args.mixed else MAPS
    policies = range(3) if args.mixed else POLICIES
    if args.run:
        if args.run.exists():
            parser.error("Choose a new CSV file")
        subprocess.run(["cargo", "build", "--release", "--locked", "--offline", "--bin", "arena"],
                       cwd=BENCH, check=True)
        with ThreadPoolExecutor(args.jobs) as pool:
            rows = sum(pool.map(run, [(s, p) for s in maps for p in policies]), [])
        save(args.run, rows)
    else:
        with (HERE / ("mixed.csv" if args.mixed else "holdout.csv")).open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
    summarize(rows, maps)

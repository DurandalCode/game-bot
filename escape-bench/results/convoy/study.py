"""Reproduce the six rotations of each Convoy comparison map."""
import argparse
import csv
import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from statistics import mean, median

HERE = Path(__file__).resolve().parent
BENCH = HERE.parents[1]
LINEUP = ["convoy", "convoy-pulse", "convoy-raid", "convoy-wave", "customs21", "courier2"]
MAPS = range(78701, 78707)
FIELDS = ("seat", "strategy", "score", "tournament_points", "rank", "coins_delivered",
          "evacuated", "kills", "deaths", "recalled", "expeditions", "penalties", "invalid_commands")


def extract(raw, seed, rotation, lineup=LINEUP):
    game = json.loads(raw)
    c = game["config"]
    if (game["engine"], c["map_seed"], c["rotation"], c["lineup"], c["teams"], game["size"],
            game["turns"], game["squad_size"], game["immunity_turns"], game["rivals"]["teams"],
            len(game["field"])) != (
            "test-server-7x8", seed, rotation, lineup, 250, 823, 900, 7, 8, 226, 18):
        raise ValueError(f"Unexpected match setup for {seed}/{rotation}")
    seats = game["seats"]
    if sorted(p["seat"] for p in seats) != list(range(6)) or any(
            p["strategy"] != lineup[(p["seat"] + rotation) % len(lineup)]
            or p["invalid_commands"] for p in seats):
        raise ValueError(f"Invalid rotation or commands for {seed}/{rotation}")
    return [dict(seed=seed, rotation=rotation, **{k: p[k] for k in FIELDS}) for p in seats]


def run(job):
    seed, rotation = job
    exe = "arena.exe" if sys.platform == "win32" else "arena"
    raw = subprocess.check_output([
        str(BENCH / "target/release" / exe), "--engine", "test-server-7x8",
        "--map-seed", str(seed), "--teams", "250", "--lineup", ",".join(LINEUP),
        "--copies", "1", "--population", "server-v2", "--rotation", str(rotation),
    ])
    return extract(raw, seed, rotation)


def save(path, rows):
    with path.open("x", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, ("seed", "rotation", *FIELDS), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def summarize(rows):
    by_key = {(int(r["seed"]), int(r["seat"]), r["strategy"]): int(r["score"]) for r in rows}
    keys = {(seed, seat, policy) for seed in MAPS for seat in range(6) for policy in LINEUP}
    if set(by_key) != keys or len(rows) != len(keys):
        raise ValueError("Missing or repeated starts")
    for policy in LINEUP:
        group = [r for r in rows if r["strategy"] == policy]
        scores = [int(r["score"]) for r in group]
        print(policy, "mean", round(mean(scores), 2), "median", median(scores),
              "range", (min(scores), max(scores)), "zeros", scores.count(0),
              "deliveries", sum(int(r["coins_delivered"]) > 0 for r in group),
              "coins", sum(int(r["coins_delivered"]) for r in group),
              "kills", round(mean(int(r["kills"]) for r in group), 2),
              "points", round(mean(int(r["tournament_points"]) for r in group), 2))
        if policy.startswith("convoy"):
            for rival in ("customs21", "courier2"):
                diffs = [[by_key[s, i, policy] - by_key[s, i, rival] for i in range(6)] for s in MAPS]
                print("  vs", rival, "maps ahead", sum(sum(g) > 0 for g in diffs),
                      "starts ahead", sum(d > 0 for g in diffs for d in g))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", type=Path, help="run 36 matches into a new CSV")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    if args.run:
        if args.run.exists() or args.jobs < 1:
            parser.error("Choose a new file and a positive worker count")
        subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "arena"],
                       cwd=BENCH, check=True)
        with ThreadPoolExecutor(args.jobs) as pool:
            rows = sum(pool.map(run, [(s, r) for s in MAPS for r in range(6)]), [])
        save(args.run, rows)
    else:
        with (HERE / "holdout.csv").open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
    summarize(rows)

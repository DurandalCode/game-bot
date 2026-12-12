"""Balanced escort trial. Run the same arms on two disjoint groups of maps."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
from statistics import mean
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "evac-cargo"))
from study import cargo, league, summary, verify_cargo

ARMS = ("customs24", "tide-route", "tide-trace", "tide-window", "tide-guide", "tide-screen")
PHASES = {"pilot": range(87101, 87109), "repeat": range(87201, 87207)}
EXTRA = {
    "guard": range(87301, 87313),
    "near": range(87401, 87411),
}
COUNTS = ("pairs", "shortened", "probes", "followed", "hatch_passes")


def save(path, rows):
    with path.open("x", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def run(args, plan, path, detail):
    digest = hashlib.sha256(args.binary.read_bytes()).hexdigest()
    key = hashlib.sha256(json.dumps(league.command("", 0, 0, plan)).encode()).hexdigest()[:10]
    cache = args.cache / f"{digest}-{key}"
    args.run = path.with_suffix(".raw.csv")
    rows = league.simulate(args, plan)
    for seed, rotation in plan.jobs:
        data = json.loads((cache / f"{seed}-{rotation}.json").read_bytes())
        for row in rows:
            if (row["seed"], row["rotation"]) != (seed, rotation):
                continue
            seat = data["seats"][row["seat"]]
            assert seat["strategy"] == row["strategy"]
            assert ("guidance" in seat) == (row["strategy"] in (*ARMS[3:], "tide-guard", "tide-near"))
            row.update({k: seat.get("guidance", {}).get(k, 0) for k in COUNTS})
    loads = list(cargo(args, plan))
    verify_cargo(rows, loads)
    save(detail, loads)
    save(path, rows)
    args.run.unlink()


def read(path):
    with path.open() as stream:
        return list(csv.DictReader(stream))


def compare(rows, seeds, arms):
    def averages(name, metric):
        return [mean(metric(r) for r in rows if r["strategy"] == name and int(r["seed"]) == s)
                for s in seeds]
    baseline = arms.index("tide-trace")
    for name in arms[baseline + 1:]:
        group = [r for r in rows if r["strategy"] == name]
        assert all(int(r["pairs"]) >= int(r["probes"]) >= int(r["followed"]) for r in group)
        print(name, "totals", {k: sum(int(r[k]) for r in group) for k in COUNTS})
        for control in arms[baseline:arms.index(name)]:
            for label, metric in [("points", lambda r: int(r["tournament_points"])),
                                  ("zero", lambda r: int(int(r["tournament_points"]) == 0)),
                                  ("coins", lambda r: int(r["coins_delivered"]))]:
                diffs = [a-b for a,b in zip(averages(name, metric), averages(control, metric))]
                print(name, "vs", control, label, "mean CI wins ties",
                      *(round(x,3) for x in league.paired(diffs)))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("phase", choices=[*PHASES, "all", *EXTRA])
    p.add_argument("--run", type=Path, help="directory for a new run")
    p.add_argument("--jobs", type=int, default=8)
    p.add_argument("--binary", type=Path, default=league.BENCH / "target/release/arena")
    p.add_argument("--cache", type=Path, default=league.BENCH / "target/evac-guide-cache")
    args = p.parse_args()
    root = args.run or HERE
    root.mkdir(exist_ok=True, parents=True)
    games, loads, seeds = [], [], []
    phases, arms = PHASES, ARMS
    if args.phase in EXTRA:
        phases = {args.phase: EXTRA[args.phase]}
        arms = ("customs24", "tide-trace", "tide-screen", "tide-" + args.phase)
    copies = 12 // len(arms)
    for name, block in phases.items():
        if args.phase not in (name, "all"):
            continue
        path, detail = root / f"{name}.csv", root / f"{name}-loads.csv"
        if args.run:
            if path.exists() or detail.exists():
                raise FileExistsError("choose a new run directory")
            run(args, league.Schedule(block, arms, copies), path, detail)
        games.extend(read(path))
        loads.extend(read(detail))
        seeds.extend(block)
    summary(league.Schedule(seeds, arms, copies), games, loads)
    compare(games, seeds, arms)

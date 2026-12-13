"""One decision-maker per match. Only seat 0 changes policy in each replay."""
import argparse
import csv
from pathlib import Path
from statistics import mean, median
from ball import HERE, league

SEEDS = range(88501, 88525)
ARMS = ("customs24", "tide-freight")


def compare(args):
    groups = []
    root = args.run or HERE
    root.mkdir(exist_ok=True, parents=True)
    for name in ARMS:
        path = root / ("solo-" + name + ".csv")
        plan = league.Schedule(SEEDS, (name,), 1)
        if args.run:
            options = argparse.Namespace(**vars(args))
            options.run = path
            rows = league.simulate(options, plan)
        else:
            with path.open() as stream:
                rows = list(csv.DictReader(stream))
        league.verify(rows, plan)
        assert not any(int(r["invalid_commands"]) for r in rows)
        groups.append({int(r["seed"]): r for r in rows})
        pts = [int(r["tournament_points"]) for r in rows]
        print(name, "points mean median", round(mean(pts), 3), median(pts), "zero", pts.count(0),
              "first", sum(int(r["rank"]) == 1 for r in rows), "coins",
              sum(int(r["coins_delivered"]) for r in rows), flush=True)
    base, trial = groups
    assert all(int(base[s]["initial_room"]) == int(trial[s]["initial_room"]) for s in SEEDS)
    for key in ["tournament_points", "score"]:
        diffs = [int(trial[s][key])-int(base[s][key]) for s in SEEDS]
        print("freight vs customs24", key, "delta CI wins ties",
              *(round(x,3) for x in league.paired(diffs)))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--run", type=Path)
    p.add_argument("--jobs", type=int, default=8)
    p.add_argument("--binary", type=Path, default=league.BENCH / "target/release/arena")
    p.add_argument("--cache", type=Path, default=league.BENCH / "target/evac-ball-cache")
    compare(p.parse_args())

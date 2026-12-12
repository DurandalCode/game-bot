"""Balanced comparisons of courier policies, with per-life ball diagnostics."""
import argparse
from collections import Counter
import csv
from pathlib import Path
from statistics import mean
import sys
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "evac-cargo"))
from study import cargo, league, summary, verify_cargo

PLANS = {
    "holdout": league.Schedule(range(88401, 88413),
        ("customs24", "tide-screen", "tide-phase", "tide-freight", "tide-ferry", "tide-late"), 2),
    "refine": league.Schedule(range(88301, 88309),
        ("customs24", "tide-screen", "tide-phase", "tide-orbit", "tide-flow", "tide-freight"), 2),
    "avoid": league.Schedule(range(88201, 88209),
        ("customs24", "tide-screen", "tide-cure", "tide-phase", "tide-peek", "tide-prism"), 2),
    "audit": league.Schedule(range(88101, 88109), ("tide-screen",), 12),
}


def contacts(loads):
    for name in sorted({r["strategy"] for r in loads}):
        rows = [r for r in loads if r["strategy"] == name and r["outcome"] == "ball"]
        counts = Counter()
        for r in rows:
            counts[r["ball_seen"], r["ball_contact"]] += int(r["coins"])
        print(name, "ball deaths", len(rows), "coins", sum(counts.values()), dict(counts))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("phase", choices=PLANS)
    p.add_argument("--run", type=Path)
    p.add_argument("--jobs", type=int, default=8)
    p.add_argument("--binary", type=Path, default=league.BENCH / "target/release/arena")
    p.add_argument("--cache", type=Path, default=league.BENCH / "target/evac-ball-cache")
    args = p.parse_args()
    plan = PLANS[args.phase]
    source = args.run or HERE / (args.phase + ".csv")
    detail = source.with_name(source.stem + "-loads.csv")
    if args.run:
        rows = league.simulate(args, plan)
        loads = list(cargo(args, plan))
        verify_cargo(rows, loads)
        with detail.open("x", newline="") as out:
            w = csv.DictWriter(out, fieldnames=list(loads[0]), lineterminator="\n")
            w.writeheader()
            w.writerows(loads)
    else:
        with source.open() as f, detail.open() as d:
            rows, loads = list(csv.DictReader(f)), list(csv.DictReader(d))
    if args.phase == "audit":
        league.verify(rows, plan)
        verify_cargo(rows, loads)
    else:
        summary(plan, rows, loads)
    contacts(loads)

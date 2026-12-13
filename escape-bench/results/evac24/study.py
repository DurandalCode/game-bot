"""Reproducible paired comparisons on the 7x8 profile, separate seeds per stage."""
import argparse
import csv
from pathlib import Path
from statistics import mean
import sys
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "evac-lab"))
import league

PLANS = {
    "geometry": league.Schedule(range(85301, 85307),
        ("customs24", "tide-open", "tide-finale", "tide-route"), 3),
    "timing": league.Schedule(range(85101, 85109),
        ("customs24", "tide-weak", "tide-finale", "tide-early", "adaptive", "economist"), 2),
    "trial": league.Schedule(range(85201, 85213),
        ("customs24", "tide-weak", "switch24", "tide-finale", "tide-route", "tide-supply"), 2),
}


def summarize(rows, plan):
    league.verify(rows, plan)
    for name in plan.order:
        g = [r for r in rows if r["strategy"] == name]
        def vals(key):
            return [int(r[key] or 0) for r in g]
        print(name, "n", len(g), "pts score", *(round(mean(vals(k)), 3) for k in ("tournament_points", "score")),
              "zero first top10", vals("tournament_points").count(0), vals("rank").count(1), sum(v<=10 for v in vals("rank")),
              "paid coins empty", sum(v>0 for v in vals("coins_delivered")), sum(vals("coins_delivered")),
              sum(vals("evacuated"))-sum(vals("loaded_mice")), "tried", sum(x>0 for x in vals("attempts")),
              "invalid", sum(vals("invalid_commands")))
        control = "tide-finale" if name in ("tide-early", "tide-route", "tide-supply", "tide-open") else "customs24"
        if name == control:
            continue
        def avg(s, policy):
            return mean(int(r["tournament_points"]) for r in rows if r["strategy"] == policy and int(r["seed"]) == s)
        print("  vs",control,"diff CI wins ties",*(round(x,3) for x in league.paired([avg(s,name)-avg(s,control) for s in plan.seeds])))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("phase", choices=PLANS)
    p.add_argument("--run", type=Path)
    p.add_argument("--jobs", type=int, default=8)
    p.add_argument("--binary", type=Path)
    p.add_argument("--cache", type=Path, default=league.BENCH/"target"/"evac24-cache")
    args = p.parse_args()
    plan = PLANS[args.phase]
    if args.run:
        rows = league.simulate(args, plan)
    else:
        with (HERE/(args.phase+".csv")).open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
    summarize(rows,plan)

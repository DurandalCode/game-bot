"""Reproduce the balanced 7x8 comparison. No game API or live journal required."""
from pathlib import Path
import argparse
import csv
from statistics import mean, median
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "evac-lab"))
import league

ORDER = ("cartographer", "customs22", "atlas-rescue", "tide-weak",
         "atlas-raid", "tide-paid", "economist", "tide-bank")
PLAN = league.Schedule(range(82701, 82713), ORDER, 2)
CLOSING = league.Schedule(range(82801, 82817),
                          ("cartographer", "tide-cash", "customs22", "tide-finale"), 3)


def metric(row, key):
    if key == "14+":
        return int(row["coins_delivered"]) >= 14
    if key == "paid":
        return int(row["coins_delivered"]) > 0
    return int(row[key] or 0)


def summary(rows, plan):
    league.verify(rows, plan)
    grouped = {s: [r for r in rows if r["strategy"] == s] for s in plan.order}
    for s, group in grouped.items():
        def values(key):
            return [metric(r, key) for r in group]

        ticks = [t for t in values("first_delivery_turn") if t]
        multi = sum(int(r["coins_delivered"]) > int(r["best_trip"]) for r in group)
        print(s, "n", len(group), "points", round(mean(values("tournament_points")), 3),
              "score", round(mean(values("score")), 2), "zero", values("tournament_points").count(0),
              "first", values("rank").count(1), "top3", sum(x <= 3 for x in values("rank")),
              "top10", sum(x <= 10 for x in values("rank")), "paid", len(ticks),
              "14+", sum(values("14+")), "coins", sum(values("coins_delivered")),
              "multi", multi, "pair", sum(x >= 2 for x in values("largest_group")),
              "first_turn", median(ticks) if ticks else "-", "attempts", sum(values("attempts")),
              "tried", sum(x > 0 for x in values("attempts")), "invalid", sum(values("invalid_commands")))

    for name in plan.order:
        if name in ("cartographer", "economist", "customs22"):
            continue
        if plan == CLOSING:
            controls = ("cartographer", "customs22")
        else:
            controls = ("cartographer",) if name.startswith("atlas") else ("economist", "customs22")
        for control in controls:
            for key in ("tournament_points", "coins_delivered", "paid", "14+"):
                def by_map(policy, seed):
                    return mean(metric(r, key) for r in grouped[policy] if int(r["seed"]) == seed)

                differences = [by_map(name, seed) - by_map(control, seed) for seed in plan.seeds]
                print(name, control, key, "delta CI wins ties",
                      *(round(x, 4) for x in league.paired(differences)))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--run", type=Path, help="simulate and save to a new CSV")
    p.add_argument("--jobs", type=int, default=6)
    p.add_argument("--binary", type=Path)
    p.add_argument("--cache", type=Path, default=league.BENCH / "target" / "evac-next-cache")
    p.add_argument("--closing", action="store_true", help="evaluate the end-of-round policies")
    args = p.parse_args()
    plan = CLOSING if args.closing else PLAN
    if args.run:
        rows = league.simulate(args, plan)
    else:
        with (HERE / ("closing.csv" if args.closing else "control.csv")).open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
    summary(rows, plan)

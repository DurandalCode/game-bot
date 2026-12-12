"""Compare complete league tables and identical-seat solo counterfactuals."""
import argparse
import csv
from collections import defaultdict
from statistics import mean
from pathlib import Path
from run import HERE, PLANS, analyze, league


def paired(rows):
    by_arm = defaultdict(dict)
    for row in rows:
        key = (int(row["seed"]), int(row["seat"]), int(row["initial_room"]))
        group = by_arm[row["strategy"]]
        assert key not in group
        group[key] = row
    base = by_arm["customs25"]
    for name, group in by_arm.items():
        assert group.keys() == base.keys()
        if name == "customs25":
            continue
        for control in ("customs25", "tide-freight", "tide-cache"):
            if name == control:
                break
            if control not in by_arm:
                continue
            for metric in ("tournament_points", "score", "zero"):
                def value(r):
                    if metric == "zero":
                        return int(int(r["tournament_points"]) == 0)
                    return int(r[metric])
                differences = defaultdict(list)
                for key, row in group.items():
                    differences[key[0]].append(value(row) - value(by_arm[control][key]))
                result = league.paired([mean(differences[s]) for s in sorted(differences)])
                print(name, "vs", control, metric, "mean CI wins ties",
                      *(round(x, 4) for x in result))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", type=Path, default=HERE)
    args = p.parse_args()
    solo = []
    for phase in ("base", "loot", "risk", "holdout", "duel", "solo-pvp", "solo-freight",
                  "solo-cache", "solo-express", "solo-drive"):
        with (args.root / (phase + ".csv")).open() as f:
            rows = list(csv.DictReader(f))
        print(phase)
        analyze(rows, PLANS[phase])
        if phase in ("holdout", "duel"):
            paired(rows)
        if phase.startswith("solo-"):
            solo.extend(rows)
    print("Paired solo")
    paired(solo)

"""Combine the repeated arms, pairing inside each map and its original field."""
from collections import Counter
import csv
from statistics import mean

from study import HERE, PLANS, league


def read(name):
    with (HERE / (name + ".csv")).open() as f:
        return list(csv.DictReader(f))


def compare(phases, arms):
    games, loads = [], []
    for phase in phases:
        rows = read(phase)
        league.verify(rows, PLANS[phase])
        assert all(not int(r["invalid_commands"]) for r in rows)
        games.extend(rows)
        loads.extend(read(phase + "-loads"))
    seeds = sorted({r["seed"] for r in games})
    assert len(seeds) == sum(len(PLANS[p].seeds) for p in phases)
    print("phases", *phases, "maps", len(seeds))
    scores = {}
    for arm in arms:
        group = [r for r in games if r["strategy"] == arm]
        assert len(group) == len(seeds) * 12
        scores[arm] = [mean(int(r["tournament_points"]) for r in group if r["seed"] == seed)
                       for seed in seeds]
        print(arm, len(group), "points", round(mean(scores[arm]), 3),
              "zero first top10", sum(int(r["tournament_points"]) == 0 for r in group),
              sum(int(r["rank"]) == 1 for r in group), sum(int(r["rank"]) <= 10 for r in group),
              "paid coins", sum(int(r["coins_delivered"]) > 0 for r in group),
              sum(int(r["coins_delivered"]) for r in group))
        cargo, close = Counter(), Counter()
        for row in loads:
            if row["strategy"] == arm:
                cargo[row["outcome"]] += int(row["coins"])
                if int(row["nearest"]) <= 100:
                    close[row["outcome"]] += int(row["coins"])
        if cargo:
            print("  total", dict(cargo), "reached radius 100", dict(close))
        for ref in arms:
            if arm == ref:
                break
            diffs = [a-b for a,b in zip(scores[arm], scores[ref])]
            print("  vs", ref, "mean CI wins ties", *(round(x,3) for x in league.paired(diffs)))


if __name__ == "__main__":
    compare(list(PLANS), ["customs24", "tide-route"])
    compare(["safety", "validation"], ["customs24", "tide-route", "tide-shelter", "tide-trace"])
    for phases in [["validation"], ["confirm"], ["validation", "confirm"]]:
        compare(phases, ["customs24", "tide-route", "tide-relay", "tide-salvage"])

"""Audit the existing gate distance test on the first expedition only."""
from collections import Counter
from statistics import mean
import sys
from pooled import read, league, PLANS


def key(row):
    return row["seed"], row["seat"]


def check(phases):
    starts = {key(r): r for r in read("starts")}
    assert len(starts) == sum(p.slots * len(p.seeds) for p in PLANS.values())
    delivered = Counter()
    control, route = {}, {}
    for phase in phases:
        rows = read(phase)
        league.verify(rows, PLANS[phase])
        for r in rows:
            assert starts[key(r)]["initial_room"] == r["initial_room"]
            if r["strategy"] == "customs24":
                control[key(r)] = int(r["tournament_points"])
            if r["strategy"] == "tide-route":
                route[key(r)] = int(r["tournament_points"])
        for r in read(phase + "-loads"):
            if r["strategy"] == "tide-route" and r["born"] == "0" and r["outcome"] == "delivered":
                delivered[key(r)] += int(r["coins"])
    for short in (True, False):
        group = [k for k in route if (int(starts[k]["short_mice"]) >= 5) == short]
        print(*phases, "short", short, "starts", len(group), "avg L1 BFS",
              *(round(mean(int(starts[k][m]) for k in group), 1) for m in ["median_l1", "median_bfs"]),
              "first paid coins",
              sum(delivered[k] > 0 for k in group), sum(delivered[k] for k in group),
              "full round route vs pvp", round(mean(route[k] for k in group), 3),
              round(mean(control[k] for k in group), 3))


if __name__ == "__main__":
    if sys.argv[1:]:
        check(sys.argv[1:])
    else:
        check(["timing", "safety"])
        check(["validation"])
        check(["confirm"])
        check(list(PLANS))

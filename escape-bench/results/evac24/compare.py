"""Pair within each block before pooling. Each map contributes 12 seats per policy."""
import csv
from statistics import mean
from study import HERE, PLANS, league


def compare(rows, name, reference):
    groups = {policy: {(int(r["seed"]), int(r["seat"])): r
                       for r in rows if r["strategy"] == policy}
              for policy in (name, reference)}
    a, b = groups.values()
    paired = sorted(a.keys() & b.keys())
    seeds = sorted({key[0] for key in paired})
    assert paired and len(paired) == 12 * len(seeds)
    assert all(a[k]["initial_room"] == b[k]["initial_room"] for k in paired)
    print(name, reference, len(seeds), "maps", len(paired), "starts each")
    for group in (a,b):
        values = [group[k] for k in paired]
        def ints(key):
            return [int(r[key] or 0) for r in values]
        print(values[0]["strategy"], "pts", round(mean(ints("tournament_points")), 3),
              "score", round(mean(ints("score")), 3), "zeros", ints("tournament_points").count(0),
              "wins", ints("rank").count(1), "paid", sum(c>0 for c in ints("coins_delivered")),
              "coins", sum(ints("coins_delivered")), "tried", sum(x>0 for x in ints("attempts")))
    for field in ("tournament_points", "score", "coins_delivered"):
        deltas = [mean(int(a[k][field])-int(b[k][field]) for k in paired if k[0]==s) for s in seeds]
        print(field, "change 95% CI wins ties", *(round(v,3) for v in league.paired(deltas)))


if __name__ == "__main__":
    rows = []
    seeds = set()
    for block, plan in PLANS.items():
        with (HERE/(block+".csv")).open(encoding="utf-8") as f:
            group = list(csv.DictReader(f))
        league.verify(group, plan)
        assert not seeds.intersection(plan.seeds)
        seeds.update(plan.seeds)
        assert not any(int(r["invalid_commands"]) for r in group)
        rows.extend(group)
    print(len(rows), "starts across", len(seeds), "maps")
    for name in ("tide-weak","tide-route"):
        compare(rows, name, "customs24")
    compare(rows, "tide-route", "tide-finale")
    compare(rows, "tide-open", "tide-route")

"""Recompute paired effects using maps as sampling units, never individual mice."""
from collections import Counter
import csv
from statistics import mean
from ball import HERE, PLANS, league, verify_cargo


def read(name):
    with (HERE / (name + ".csv")).open() as stream:
        return list(csv.DictReader(stream))


def compare(phases, arms):
    games, loads, seeds = [], [], []
    for phase in phases:
        plan = PLANS[phase]
        rows = read(phase)
        detail = read(phase + "-loads")
        league.verify(rows, plan)
        verify_cargo(rows, detail)
        assert not any(int(r["invalid_commands"]) for r in rows)
        assert set(arms) <= set(plan.order)
        games.extend(rows)
        loads.extend(detail)
        seeds.extend(plan.seeds)
    assert len(set(seeds)) == len(seeds)
    print("phases", *phases, "maps", len(seeds))
    stats = {}
    for arm in arms:
        group = [r for r in games if r["strategy"] == arm]
        assert len(group) == 12 * len(seeds)
        purse = Counter()
        for r in loads:
            if r["strategy"] == arm:
                n = int(r["coins"])
                purse[r["outcome"]] += n
                if r["outcome"] == "ball":
                    assert r["ball_seen"] in ("visible", "recent", "older", "unseen", "unknown")
                    assert r["ball_contact"] in ("start", "path", "unknown")
                    purse[r["ball_contact"]] += n
                    purse[r["ball_seen"]] += n
        def values(key):
            return [int(r[key] or 0) for r in group]
        print(arm, len(group), "points", round(mean(values("tournament_points")), 3),
              "zero", values("tournament_points").count(0), "first", values("rank").count(1),
              "paid", sum(x > 0 for x in values("coins_delivered")),
              "trips", sum(values("attempts")), "kills", round(mean(values("kills")), 2))
        if purse:
            print("  terminal cargo", dict(purse))
            def slot(r):
                return r["seed"], r["rotation"], r["seat"]
            zeros = [r for r in group if not int(r["tournament_points"])]
            slots = {slot(r) for r in zeros}
            failed = [r for r in loads if slot(r) in slots and r["strategy"] == arm]
            print("  zero without delivery", sum(not int(r["coins_delivered"]) for r in zeros),
                  "zero with carrier ever within 30 of center",
                  len({slot(r) for r in failed if int(r["nearest"]) <= 30}))
            losses = Counter()
            for r in failed:
                losses[r["outcome"]] += int(r["coins"])
            print("  zero cargo", dict(losses))
        metrics = {
            "points": lambda r: int(r["tournament_points"]),
            "coins": lambda r: int(r["coins_delivered"]),
            "zero": lambda r: int(int(r["tournament_points"]) == 0),
        }
        means = {k: [mean(f(r) for r in group if int(r["seed"]) == s) for s in seeds]
                 for k, f in metrics.items()}
        for name, base in stats.items():
            for metric in metrics:
                if name == "customs24" and metric != "points":
                    continue
                diffs = [a-b for a,b in zip(means[metric],base[metric])]
                print(arm, "vs", name, metric, "mean CI positive ties",
                      *(round(x,3) for x in league.paired(diffs)))
        stats[arm] = means


if __name__ == "__main__":
    compare(["avoid", "refine", "holdout"], ["customs24", "tide-screen", "tide-phase"])
    compare(["refine", "holdout"], ["customs24", "tide-screen", "tide-phase", "tide-freight"])
    compare(["holdout"], PLANS["holdout"].order)

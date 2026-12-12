"""Recompute the historic DatsEscape scoreboard report, offline, with Python 3."""
import json
from collections import defaultdict
from pathlib import Path
from statistics import median, mean

here = Path(__file__).resolve().parent
src = here.parents[1] / "server-v2/site/stats-20261212T0753.json"
data = json.loads(src.read_bytes())
rounds = {int(r["realm"].split("-")[-1]): r["players"] for r in data["realms"].values()}
assert not any(p["score"] for p in rounds[40])
rows = []
for i in range(1, 40):
    players = sorted(rounds[i], key=lambda p: -p["score"])
    assert len({p["player"] for p in players}) == len(players)
    assert sum(p["score"] > 0 for p in players) == 50
    assert len({p["score"] for p in players}) == 51
    for place, p in enumerate(players, 1):
        rows.append(dict(r=i, rank=place, team=p["player"], pts=p["score"], **p["counters"]))


def total(g):
    return sum(p["pts"] for p in g)


def coin(p):
    return p["coinsEvacuated"]


def ranking(window):
    groups = defaultdict(list)
    for p in window:
        groups[p["team"]].append(p)
    return sorted(groups.items(), key=lambda pair: -total(pair[1]))


def diagnostics(window):
    results = ranking(window)
    print("Rounds", window[0]["r"], window[-1]["r"], "starts", len(window), "teams", len(results))
    for label, group in [
        ("winners", [p for p in window if p["rank"] == 1]),
        ("top10", [p for p in window if p["rank"] <= 10]),
        ("top10-no-evac", [p for p in window if p["rank"] <= 10 and not p["miceEvacuated"]]),
        ("coins", [p for p in window if coin(p)]),
        ("7", [p for p in window if coin(p) == 7]),
        ("14-29", [p for p in window if 14 <= coin(p) <= 29]),
        ("14+", [p for p in window if coin(p) >= 14]),
    ]:
        print(label, len(group), "no mice", sum(not p["miceEvacuated"] for p in group),
              "14+", sum(coin(p) >= 14 for p in group), "top3", sum(p["rank"] <= 3 for p in group),
              "mean pts", round(mean(p["pts"] for p in group), 2), "median kills/dist",
              median(p["kills"] for p in group), median(p["distanceTraveled"] for p in group),
              "kills<=5", sum(p["kills"] <= 5 for p in group),
              "full loads", sum(coin(p) == 7 * p["miceEvacuated"] > 0 for p in group))
    for threshold in (1, 14):
        hits = [sum(coin(p) >= threshold for p in g) for _, g in results]
        following = [q for _, g in results for p, q in zip(g, g[1:])
                     if coin(p) >= threshold and q["r"] == p["r"] + 1]
        print("threshold", threshold, "teams", sum(n > 0 for n in hits),
              "teams twice or more", sum(n > 1 for n in hits),
              "next starts", len(following), "any delivery", sum(coin(q) > 0 for q in following),
              "repeat", [q["team"] for q in following if coin(q) >= threshold])
    return results


def show(results):
    for name, g in results:
        print(name, "starts", len(g), "pts", total(g), "zero", sum(p["pts"] == 0 for p in g),
              "evac", sum(bool(p["miceEvacuated"]) for p in g),
              "delivery", sum(coin(p) > 0 for p in g), "14+", sum(coin(p) >= 14 for p in g),
              "coins", sum(map(coin, g)), "kills", sum(p["kills"] for p in g))


overall = diagnostics(rows)
show(overall[:10])
top = sorted(data["total"]["players"], key=lambda p: -p["score"])[:10]
assert [(n, total(g)) for n, g in overall[:10]] == [(p["player"], p["score"]) for p in top]
late = diagnostics([p for p in rows if p["r"] >= 27])
print("All 13 starts", sum(len(g) == 13 for _, g in late))
for name, predicate in [
    ("delivery", lambda g: sum(coin(p) > 0 for p in g) >= 3 and
     2 * total([p for p in g if coin(p)]) > total(g)),
    ("pvp", lambda g: not any(p["miceEvacuated"] for p in g) and median(p["kills"] for p in g) >= 50),
]:
    pool = [(n, g) for n, g in late if len(g) == 13 and predicate(g)]
    show(pool[:5])
    for subset in (pool[:5], pool):
        print(name, "teams", len(subset), "sum", sum(total(g) for _, g in subset),
              "median", median(total(g) for _, g in subset),
              "zero", sum(p["pts"] == 0 for _, g in subset for p in g))
print("Leader", late[0][0], list(map(coin, late[0][1])))

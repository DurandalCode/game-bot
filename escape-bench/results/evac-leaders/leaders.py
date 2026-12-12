"""Leaderboard summary for completed speed-8 rounds. Pass the public ratrace JSON."""
import csv
import json
from pathlib import Path
import runpy
import sys

HERE = Path(__file__).resolve().parent
SITE = runpy.run_path(str(HERE.parent / "customs-22" / "site.py"))
US = SITE["US"]


def summarize(rows):
    def total(k):
        return sum(r[k] for r in rows)

    distance = total("distance")
    print(len(rows), "teams/starts,", total("coins"), "coins,", total("evac"),
          "evacuations,", round(total("coins") / max(1, total("evac")), 2), "per mouse,",
          *(round(10000 * total(k) / distance, 2) for k in ("deaths", "ball_deaths")),
          "deaths and ball deaths per 10k")


def main(source, last):
    data = json.loads(Path(source).read_bytes())
    tables = []
    for n in range(49, last + 1):
        t = SITE["scores"](data, n)
        realm, = [v for v in data["realms"].values() if v["realm"] == f"dats-escape-test-{n}"]
        for p in realm["players"]:
            t[p["player"]].update(ball_deaths=p["counters"]["ballDeaths"],
                                  traps=p["counters"]["trapHits"])
        tables.append(t)
        table = list(t.values())
        print(n, len(t), "teams,", sum(p["coins"] > 0 for p in table), "paid",
              "thresholds 1/10/50", *(table[k]["points"] for k in (0, 9, 49)))
    teams = set.union(*(set(t) for t in tables))
    standings = sorted(teams, key=lambda a: (-sum(t[a]["tournament"] for t in tables if a in t), a))
    selected = set(standings[:10]) | {US}
    for t in tables:
        selected.update(list(t)[:3])
    for name in standings:
        if name in selected:
            group = [t[name] for t in tables if name in t]
            print(name, sum(r["tournament"] for r in group),
                  [(r["rank"], r["coins"], r["evac"], r["deaths"]) for r in group])
    for min_coins in (1, 7, 14):
        print(min_coins, "every round", [a for a in standings if all(
            a in t and t[a]["coins"] >= min_coins for t in tables)])
    for lo, hi in [(1, 6), (7, 13), (14, 27), (28, float("inf"))]:
        g = [p for t in tables for p in t.values() if lo <= p["coins"] <= hi]
        print(lo, hi, "starts", len(g), "top 10/3/1", *(sum(p["rank"] <= k for p in g)
                                                        for k in (10, 3, 1)))
    for top in (1, 3, 10):
        print("top", top)
        summarize([p for t in tables for p in list(t.values())[:top]])
    with (HERE / "leaders.csv").open("w", newline="", encoding="utf-8") as f:
        writer = csv.DictWriter(f, fieldnames=list(tables[0][US]), lineterminator="\n")
        writer.writeheader()
        for t in tables:
            writer.writerows(p for a, p in t.items() if a in selected)


if __name__ == "__main__":
    main(sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 52)

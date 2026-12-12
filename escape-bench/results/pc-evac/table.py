"""Verify complete public test tables and summarize the post-balance period."""

import csv
import json
from pathlib import Path
import runpy
import sys
from statistics import mean

HERE = Path(__file__).resolve().parent
SITE = runpy.run_path(str(HERE.parent / "customs-22/site.py"))
US = SITE["US"]


def save(name, rows):
    with (HERE / name).open("w", newline="", encoding="utf8") as f:
        writer = csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def main(source):
    data = json.loads(Path(source).read_bytes())
    tables, rounds, ball_rates = [], [], []
    for realm in sorted(data["realms"].values(), key=lambda r: r["startedAt"]):
        prefix = "dats-escape-test-"
        if realm["game"] != "ratrace" or not realm["realm"].startswith(prefix):
            continue
        n = int(realm["realm"][len(prefix) :])
        if n < 49:
            continue
        if not any(p["score"] for p in realm["players"]):
            print("pending", n)
            continue
        t = SITE["scores"](data, n)
        for p in realm["players"]:
            t[p["player"]]["ball"] = p["counters"]["ballDeaths"]
        tables.append(t)
        ps = list(t.values())

        for g, players in (
            ("ours", [t[US]] if US in t else []),
            ("winner", ps[:1]),
            ("paid", [p for p in ps if p["coins"] > 0]),
            ("14+", [p for p in ps if p["coins"] >= 14]),
        ):
            sums = {
                k: sum(p[k] for p in players)
                for k in ("ball", "distance", "coins", "evac", "kills", "deaths")
            }
            ball_rates.append(
                dict(
                    round=n,
                    group=g,
                    teams=len(players),
                    **sums,
                    ball_10k=round(10000 * sums["ball"] / max(1, sums["distance"]), 3),
                    our_ball_rank=(
                        1 + sum(p["ball"] > t[US]["ball"] for p in ps)
                        if g == "ours" and US in t
                        else ""
                    ),
                )
            )
        winner = ps[0]
        me = t.get(US, {})
        r = dict(
            round=n,
            teams=len(ps),
            winner=winner["team"],
            score=winner["points"],
            coins=winner["coins"],
            evacuated=winner["evac"],
            top10=ps[9]["points"],
            top50=ps[49]["points"],
            paid=sum(x["coins"] > 0 for x in ps),
            fourteen=sum(x["coins"] >= 14 for x in ps),
            our_rank=me.get("rank"),
            our_points=me.get("points"),
            our_tournament=me.get("tournament"),
        )
        print(r)
        rounds.append(r)
    save("rounds.csv", rounds)
    save("rates.csv", ball_rates)
    # Descriptive subgroup. A failed courier can also have kills and no payout.
    comparison = []
    for summary, table in zip(rounds, tables):
        ps = list(table.values())
        group = [p for p in ps if p["kills"] > 0 and p["coins"] == 0]
        comparison.append(
            dict(
                round=summary["round"],
                top3=sum(p["rank"] <= 3 for p in group),
                top10=sum(p["rank"] <= 10 for p in group),
                top50=sum(p["rank"] <= 50 for p in group),
                best=group[0]["team"] if group else "",
                best_place=group[0]["rank"] if group else "",
                best_tournament=group[0]["tournament"] if group else "",
                # Replace our actual entry with our 88 game points from round 53.
                rank88_first=1 + sum(p["points"] > 88 for p in ps if p["team"] != US),
                rank88_last=1 + sum(p["points"] >= 88 for p in ps if p["team"] != US),
            )
        )
    save("perimeter.csv", comparison)
    teams = set.union(*(set(t) for t in tables))
    standings = []
    for name in sorted(teams):
        group = [t[name] for t in tables if name in t]
        total = sum(r["tournament"] for r in group)
        standings.append(
            dict(
                team=name,
                starts=len(group),
                total=total,
                per_round=round(total / len(tables), 2),
                top10=sum(r["rank"] <= 10 for r in group),
                top50=sum(r["rank"] <= 50 for r in group),
                paid=sum(r["coins"] > 0 for r in group),
                coins=sum(r["coins"] for r in group),
                kills=sum(r["kills"] for r in group),
            )
        )
    standings.sort(key=lambda r: -r["total"])
    selected = {r["team"] for r in standings[:15]} | {
        US,
        "Mont Blanc",
        "Boys and Cups",
        "RapiraCloud",
    }
    save("leaders.csv", [r for r in standings if r["team"] in selected])
    save(
        "history.csv", [r for t in tables for r in t.values() if r["team"] in selected]
    )
    for k in ("top10", "top50", "paid", "fourteen"):
        print(k, round(mean(r[k] for r in rounds), 2))
    for k in (7, 14, 28):
        z = [p for t in tables for p in t.values() if p["coins"] >= k]
        print(
            k,
            len(z),
            "top1/3/10",
            *(sum(x["rank"] <= i for x in z) for i in [1, 3, 10]),
        )


if __name__ == "__main__":
    main(sys.argv[1])

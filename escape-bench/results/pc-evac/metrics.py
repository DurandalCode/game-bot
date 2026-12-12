"""Aggregate independent lobbies separately. CSVs produced by trial.py."""

from collections import Counter
import csv
from pathlib import Path
from statistics import mean, median
from trial import crowd, save

HERE = Path(__file__).parent


def read(name):
    with (HERE / (name + ".csv")).open(encoding="utf-8") as f:
        return list(csv.DictReader(f))


def aggregate(phase):
    rows = read(phase)
    field = read(phase + "-field")
    names = list(dict.fromkeys(r["strategy"] for r in rows))
    seeds = sorted(set(r["seed"] for r in rows))
    assert len(field) == len(seeds) * len(names)
    metrics = []
    diffs = []
    by_map = {}
    for name in names:
        rr = [r for r in rows if r["strategy"] == name]

        def vals(key):
            return [float(r[key]) for r in rr]

        def total(key):
            return int(sum(vals(key)))

        pts = vals("tournament_points")
        coins = vals("coins_delivered")
        distance = total("distance")
        paid = total("paid_trips")
        attempts = total("attempts")
        evacuated = total("evacuated")
        by_map[name] = [
            mean(int(r["tournament_points"]) for r in rr if r["seed"] == s)
            for s in seeds
        ]
        assert len(set(Counter(r["seed"] for r in rr).values())) == 1
        metrics.append(
            dict(
                phase=phase,
                policy=name,
                maps=len(seeds),
                starts=len(rr),
                ev=round(mean(pts), 3),
                score=round(mean(vals("score")), 2),
                median=median(pts),
                **{
                    f"top{i}": sum(k <= i for k in vals("rank")) for i in [1, 3, 10, 50]
                },
                zeros=pts.count(0),
                zero_pct=round(100 * pts.count(0) / len(rr), 2),
                coins=int(sum(coins)),
                evacuated=evacuated,
                coins_per_exit=round(sum(coins) / evacuated, 3) if evacuated else "",
                empty=evacuated - total("loaded_mice"),
                **{f"coins{i}": sum(k >= i for k in coins) for i in [7, 14, 28]},
                deaths10k=round(10000 * total("deaths") / distance, 3),
                ball10k=round(10000 * total("ball_deaths") / distance, 3),
                **{
                    k: total(k)
                    for k in ("hatch", "ball", "pvp", "timeout", "recall", "other")
                },
                paid_trips=paid,
                attempts=attempts,
                paid_pct=round(100 * paid / attempts, 2) if attempts else "",
                decision_us=round(mean(vals("us")), 2),
            )
        )
    for i, name in enumerate(names):
        for ref in names[:i]:
            diff = [x - y for x, y in zip(by_map[name], by_map[ref])]
            ev, lo, hi, w, t = crowd.run.league.paired(diff)
            diffs.append(
                dict(
                    phase=phase,
                    policy=name,
                    ref=ref,
                    maps=len(diff),
                    delta=round(ev, 3),
                    lo=round(lo, 3) if len(diff) > 1 else "",
                    hi=round(hi, 3) if len(diff) > 1 else "",
                    wins=w,
                    ties=t,
                )
            )
    cuts = dict(
        phase=phase,
        games=len(field),
        **{
            k: round(mean(int(r[k]) for r in field), 2)
            for k in ["top1", "top10", "top50", "paid", "fourteen"]
        },
    )
    return metrics, diffs, cuts


if __name__ == "__main__":
    metrics, diffs, cuts = [], [], []
    for phase in ["screen", "check", "holdout", "final", "reflect", "pilot", "cycle", "convoy", "validation"]:
        if not (HERE / (phase + ".csv")).exists():
            continue
        m, d, c = aggregate(phase)
        metrics.extend(m)
        diffs.extend(d)
        cuts.append(c)
        print(c)
    save(HERE / "metrics.csv", metrics)
    save(HERE / "differences.csv", diffs)
    save(HERE / "fields.csv", cuts)

"""Reproduce the leaderboard-inspired trials from CSV or the Rust arena."""
import csv
from pathlib import Path
import sys
from statistics import mean

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "evac-speed8"
sys.path.insert(0, str(BASE))
import run

PLANS = {
    **{"fresh-" + n: run.series(90601, 24, "tide-" + n, 1) for n in ("drive", "topup")},
    "screen": run.series(90101, 8, "customs25 tide-drive tide-clinic tide-basket tide-column tide-sustain", 2),
    "holdout": run.series(90201, 20, "customs25 tide-drive tide-clinic tide-sustain", 3),
    "confirm": run.series(90501, 20, "tide-drive tide-haven", 6),
    "cover": run.series(90401, 16, "tide-drive tide-cove tide-haven", 4),
    "search": run.series(90301, 16, "tide-drive tide-prospect tide-topup", 4),
    **{"solo-" + n: run.series(89701, 32, "tide-" + n, 1) for n in ("sustain", "prospect", "topup", "haven")},
}


def details(rows, plan):
    run.analyze(rows, plan)
    by_map = {}
    for name in plan.order:
        g = [r for r in rows if r["strategy"] == name]

        def total(k):
            return sum(int(r[k]) for r in g)

        print(name, "deaths/10k, ball deaths/10k, coins/exit, empty exits, 14+",
              round(10000 * total("deaths") / total("distance"), 2),
              round(10000 * total("ball_deaths") / total("distance"), 2),
              round(total("coins_delivered") / max(1, total("evacuated")), 2),
              total("evacuated") - total("loaded_mice"),
              sum(int(r["coins_delivered"]) >= 14 for r in g))
        by_map[name] = [
            mean(int(r["tournament_points"]) == 0 for r in g if int(r["seed"]) == seed)
            for seed in plan.seeds
        ]
        if name != "tide-drive" and "tide-drive" in by_map:
            diff = [100 * (x - y) for x, y in zip(by_map[name], by_map["tide-drive"])]
            print(name, "zero rate vs Drive, percentage points with CI",
                  *(round(x, 2) for x in run.league.paired(diff)[:3]))


def compare(root):
    controls = ("solo-pvp", "solo-drive")
    solo = {}
    for name in (*controls, *PLANS):
        origin = BASE if name in controls else root
        plan = run.PLANS[name] if name in controls else PLANS[name]
        with (origin / (name + ".csv")).open() as f:
            rows = list(csv.DictReader(f))
        print(name)
        details(rows, plan)
        if name.startswith(("solo-", "fresh-")):
            group = {(r["seed"], r["seat"], r["initial_room"]): r for r in rows}
            assert len(group) == len(rows)
            solo[name] = group
            if name in controls or name == "fresh-drive":
                continue
            for control in (("fresh-drive",) if name.startswith("fresh-") else controls):
                ref = solo[control]
                assert group.keys() == ref.keys()
                for metric in ("tournament_points", "score", "coins_delivered"):
                    delta = [int(group[k][metric]) - int(ref[k][metric]) for k in sorted(group)]
                    print(name, "vs", control, metric, "mean CI wins ties",
                          *(round(x, 3) for x in run.league.paired(delta)))


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "compare":
        compare(Path(sys.argv[2]) if len(sys.argv) > 2 else HERE)
    else:
        run.HERE = HERE
        run.PLANS = PLANS
        run.main()

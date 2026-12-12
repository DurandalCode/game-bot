"""Balanced block comparisons and terminal cargo, in the calibrated arena."""
from collections import Counter
from pathlib import Path
import argparse
import csv
import hashlib
import json
from statistics import mean
import sys
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "evac-lab"))
import league

PLANS = {
    "confirm": league.Schedule(range(86401, 86407),
        ("customs24", "tide-route", "tide-relay", "tide-salvage"), 3),
    "validation": league.Schedule(range(86301, 86309),
        ("customs24", "tide-route", "tide-shelter", "tide-trace", "tide-relay", "tide-salvage"), 2),
    "safety": league.Schedule(range(86201, 86209),
        ("customs24", "tide-route", "tide-gate", "tide-medic", "tide-shelter", "tide-trace"), 2),
    "timing": league.Schedule(range(86101, 86109),
        ("customs24", "tide-route", "tide-route310", "tide-open310"), 3),
}
OUTCOMES = ("delivered","pvp","hatch","ball","recall","timeout","other")


def cargo(args, plan):
    digest = hashlib.sha256(args.binary.read_bytes()).hexdigest()
    key = hashlib.sha256(json.dumps(league.command("", 0, 0, plan)).encode()).hexdigest()[:10]
    cache = args.cache / f"{digest}-{key}"
    for seed,rot in plan.jobs:
        data = json.loads((cache/f"{seed}-{rot}.json").read_bytes())
        for seat in data["seats"]:
            assert not seat["invalid_orders"]
            if not seat["strategy"].startswith("tide-"):
                continue
            loads = seat["courier_loads"]
            assert all(x["coins"]>0 and x["outcome"] in OUTCOMES for x in loads)
            assert sum(x["coins"] for x in loads if x["outcome"]=="delivered") <= seat["coins_delivered"]
            for x in loads:
                yield dict(seed=seed,rotation=rot,seat=seat["seat"],strategy=seat["strategy"],**x)


def verify_cargo(rows, loads):
    def key(r):
        return int(r["seed"]), int(r["rotation"]), int(r["seat"]), r["strategy"]

    totals = {key(r): int(r["coins_delivered"]) for r in rows}
    delivered = Counter()
    for r in loads:
        assert key(r) in totals and r["strategy"].startswith("tide-")
        assert int(r["coins"]) > 0 and r["outcome"] in OUTCOMES
        assert 0 <= int(r["born"]) < 900 and int(r["nearest"]) >= 0
        if r["outcome"] == "delivered":
            delivered[key(r)] += int(r["coins"])
    # The per-seat total also includes any evacuation during the PvP phase.
    assert all(n <= totals[k] for k, n in delivered.items())


def summary(plan, rows, loads):
    league.verify(rows, plan)
    verify_cargo(rows, loads)
    assert not any(int(r["invalid_commands"]) for r in rows)
    for name in plan.order:
        g = [r for r in rows if r["strategy"]==name]
        def vals(key):
            return [int(r[key] or 0) for r in g]
        print(name,len(g),"pts score",*(round(mean(vals(k)),3) for k in ("tournament_points","score")),
              "zero first top10",vals("tournament_points").count(0),vals("rank").count(1),sum(x<=10 for x in vals("rank")),
              "paid coins",sum(x>0 for x in vals("coins_delivered")),sum(vals("coins_delivered")),
              "tried",sum(x>0 for x in vals("attempts")))
        if name.startswith("tide-"):
            print("  coins",{k:sum(int(r["coins"]) for r in loads if r["strategy"]==name and r["outcome"]==k) for k in OUTCOMES})
        for control in dict.fromkeys(("customs24", plan.order[1])):
            if name in ("customs24",control):
                continue
            def avg(s,n):
                return mean(int(r["tournament_points"]) for r in rows if r["strategy"]==n and int(r["seed"])==s)
            print("  vs",control,"mean CI wins ties",*(round(x,3) for x in league.paired([avg(s,name)-avg(s,control) for s in plan.seeds])))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("phase",choices=PLANS)
    p.add_argument("--run",type=Path)
    p.add_argument("--jobs",type=int,default=6)
    p.add_argument("--binary",type=Path,default=league.BENCH/"target/release/arena")
    p.add_argument("--cache",type=Path,default=league.BENCH/"target/evac-cargo-cache")
    args=p.parse_args()
    plan=PLANS[args.phase]
    source=args.run or HERE/(args.phase+".csv")
    detail=source.with_name(source.stem+"-loads.csv")
    if args.run:
        rows=league.simulate(args,plan)
        loads=list(cargo(args,plan))
        with detail.open("x",newline="") as out:
            w=csv.DictWriter(out,fieldnames=list(loads[0]),lineterminator="\n")
            w.writeheader()
            w.writerows(loads)
    else:
        with source.open() as f, detail.open() as d:
            rows,loads=list(csv.DictReader(f)),list(csv.DictReader(d))
    summary(plan,rows,loads)

"""Counterfactual replays of actual departures, one team changed per game."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import csv
import json
from pathlib import Path
import subprocess
from statistics import mean

from study import HERE, PLANS, league

PLAN = PLANS["trial"]
CHECK = ["score", "tournament_points", "rank", "kills", "deaths", "initial_room", "coins_delivered"]


def run(binary, job):
    seed, rotation, seat, before = job
    lineup = list(PLAN.order) * PLAN.copies
    index = (seat + rotation) % len(lineup)
    assert lineup[index] == "switch24"
    lineup[index] = "customs24"
    changed = league.Schedule(PLAN.seeds, tuple(lineup), 1)
    raw = subprocess.check_output(league.command(binary, seed, rotation, changed))
    after = league.extract(json.loads(raw), seed, rotation, changed)
    assert all(int(x["initial_room"]) == y["initial_room"] for x, y in zip(before, after))
    assert all(x["strategy"] == y["strategy"] for x,y in zip(before,after) if y["seat"] != seat)
    row = after[seat]
    assert row["seat"] == seat and row["strategy"] == "customs24"
    assert not any(x["invalid_commands"] for x in after)
    return dict(seed=seed, rotation=rotation, seat=seat,
                **{f"switch_{k}": before[seat][k] for k in CHECK},
                **{f"pvp_{k}": row[k] for k in CHECK})


def replay(args):
    with args.source.open(encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    league.verify(rows, PLAN)
    jobs = []
    for s, r in PLAN.jobs:
        before = sorted([a for a in rows if int(a["seed"]) == s and int(a["rotation"]) == r],
                        key=lambda a: int(a["seat"]))
        for i, row in enumerate(before):
            if row["strategy"] == "switch24" and int(row["attempts"]):
                jobs.append((s, r, i, before))
    print("departures",len(jobs),flush=True)
    with ThreadPoolExecutor(args.jobs) as pool, args.run.open("x", encoding="utf-8", newline="") as f:
        out = []
        for result in pool.map(lambda job: run(args.binary.resolve(), job), jobs):
            if not out:
                writer = csv.DictWriter(f, fieldnames=result, lineterminator="\n")
                writer.writeheader()
            writer.writerow(result)
            f.flush()
            out.append(result)
    return out


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary", type=Path, default=league.BENCH / "target/release/arena")
    p.add_argument("--source", type=Path, default=HERE / "trial.csv")
    p.add_argument("--run", type=Path)
    p.add_argument("--jobs", type=int, default=6)
    args = p.parse_args()
    if args.run:
        rows = replay(args)
    else:
        with (HERE / "switches.csv").open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
    for label, group in [("all",rows),("paid",[r for r in rows if int(r["switch_coins_delivered"])]),
                         ("empty",[r for r in rows if not int(r["switch_coins_delivered"])])]:
        if not group:
            continue
        a = [int(r["switch_tournament_points"]) for r in group]
        b = [int(r["pvp_tournament_points"]) for r in group]
        print(label,len(group),"switch",mean(a),"customs",mean(b),"delta",mean(a)-mean(b),
              "wins",sum(x>y for x,y in zip(a,b)), "ties",sum(x==y for x,y in zip(a,b)))

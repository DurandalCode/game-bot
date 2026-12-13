"""One replay per departure, substituting only the affected seat."""
from concurrent.futures import ThreadPoolExecutor
from statistics import mean
import argparse
import csv
import json
import subprocess
from pathlib import Path
from study import HERE, PLANS, league

PLAN = PLANS["safety"]


def replay(binary, row):
    seed, rotation, seat = (int(row[k]) for k in ("seed","rotation","seat"))
    lineup = list(PLAN.order)*PLAN.copies
    i = (seat + rotation) % len(lineup)
    assert lineup[i]=="tide-gate"
    lineup[i]="customs24"
    changed = league.Schedule(PLAN.seeds, tuple(lineup), 1)
    result = json.loads(subprocess.check_output(league.command(binary,seed,rotation,changed)))
    after = league.extract(result,seed,rotation,changed)
    assert not any(x["invalid_orders"] for x in result["seats"])
    x=after[seat]
    assert x["strategy"]=="customs24" and x["initial_room"]==int(row["initial_room"])
    return dict(seed=seed,rotation=rotation,seat=seat,initial_room=x["initial_room"],
                coins=int(row["coins_delivered"]),gate=int(row["tournament_points"]),
                pvp=x["tournament_points"],delta=int(row["tournament_points"])-x["tournament_points"])


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary",type=Path,default=league.BENCH/"target/release/arena")
    p.add_argument("--source",type=Path,default=HERE/"safety.csv")
    p.add_argument("--run",type=Path)
    p.add_argument("--jobs",type=int,default=6)
    args=p.parse_args()
    with args.source.open() as f:
        baseline=list(csv.DictReader(f))
    league.verify(baseline,PLAN)
    starts=[r for r in baseline if r["strategy"]=="tide-gate" and int(r["attempts"])]
    if args.run:
        print(len(starts),"departures",flush=True)
        with args.run.open("x",newline="") as out, ThreadPoolExecutor(args.jobs) as pool:
            for i, row in enumerate(pool.map(lambda x: replay(args.binary.resolve(),x),starts)):
                if not i:
                    w=csv.DictWriter(out,fieldnames=list(row),lineterminator="\n")
                    w.writeheader()
                w.writerow(row)
                out.flush()
    with (args.run or HERE/"gate.csv").open() as f:
        pairs=[{k:int(v) for k,v in row.items()} for row in csv.DictReader(f)]
    assert len(pairs)==len(starts)
    for x,y in zip(starts,pairs):
        assert all(int(x[k])==y[k] for k in ("seed","rotation","seat","initial_room"))
        assert int(x["coins_delivered"]) == y["coins"]
        assert int(x["tournament_points"])==y["gate"]==y["pvp"]+y["delta"]
    for name,g in [("all",pairs),("paid",[r for r in pairs if r["coins"]]),("empty",[r for r in pairs if not r["coins"]])]:
        if g:
            print(name,len(g),"gate pvp delta",*(round(mean(r[k] for r in g),3) for k in ("gate","pvp","delta")),
                  "wins ties",sum(r["delta"]>0 for r in g),sum(r["delta"]==0 for r in g))
    # Non-departures keep the identical policy for the whole round. Treat their
    # delta as zero, so a resampled map always represents all 12 starting rooms.
    diffs = [sum(r["delta"] for r in pairs if r["seed"] == seed) / PLAN.slots
             for seed in PLAN.seeds]
    print("per start mean CI wins ties", *(round(x,3) for x in league.paired(diffs)))
    paid = [r["delta"] for r in pairs if r["coins"]]
    empty = [r["delta"] for r in pairs if not r["coins"]]
    if paid and empty and mean(paid) > 0 > mean(empty):
        print("break-even at observed subgroup means", round(-mean(empty)/(mean(paid)-mean(empty)),4))

"""Re-run the same rotation, changing only one team that actually chose evacuation."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import csv
import json
from pathlib import Path
import subprocess
from statistics import mean

from study import HERE, ORDER, PLAN, league

CHECK = ["score", "tournament_points", "rank", "kills", "deaths", "initial_room", "coins_delivered"]


def run(binary, job):
    seed, rotation, seat, before = job
    # Expand all copies first. Replacing a strategy in ORDER directly would change two seats.
    lineup = list(ORDER) * PLAN.copies
    index = (seat + rotation) % len(lineup)
    assert lineup[index] == "tide-weak"
    lineup[index] = "customs22"
    changed = league.Schedule(PLAN.seeds, tuple(lineup), 1)
    raw = subprocess.check_output(league.command(binary, seed, rotation, changed))
    after = league.extract(json.loads(raw), seed, rotation, changed)
    assert all(int(x["initial_room"]) == y["initial_room"] for x, y in zip(before, after))
    row = after[seat]
    assert row["seat"] == seat and row["strategy"] == "customs22"
    assert row["invalid_commands"] == 0
    return dict(seed=seed, rotation=rotation, seat=seat,
                **{f"tide_{k}": before[seat][k] for k in CHECK},
                **{f"pvp_{k}": row[k] for k in CHECK})


def replay(args):
    with (HERE / "control.csv").open(encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    league.verify(rows, PLAN)
    jobs = []
    for s, r in PLAN.jobs:
        before = sorted([a for a in rows if int(a["seed"]) == s and int(a["rotation"]) == r],
                        key=lambda a: int(a["seat"]))
        for i, row in enumerate(before):
            if row["strategy"] == "tide-weak" and int(row["attempts"]):
                jobs.append((s, r, i, before))
    if args.run.exists():
        raise ValueError("Choose a new CSV")
    with ThreadPoolExecutor(args.jobs) as pool:
        out = list(pool.map(lambda job: run(args.binary.resolve(), job), jobs))
    with args.run.open("x", encoding="utf-8", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=out[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(out)
    return out


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary", type=Path, default=league.BENCH / "target/release/arena")
    p.add_argument("--run", type=Path)
    p.add_argument("--jobs", type=int, default=6)
    args = p.parse_args()
    if args.run:
        rows = replay(args)
    else:
        with (HERE / "switches.csv").open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
    print("changed", len(rows), "delivered", sum(int(r["tide_coins_delivered"]) > 0 for r in rows))
    for k in ["tournament_points", "score", "kills", "deaths"]:
        a = [int(r["tide_" + k]) for r in rows]
        b = [int(r["pvp_" + k]) for r in rows]
        print(k, "tide", mean(a), "customs", mean(b), "wins", sum(x>y for x,y in zip(a,b)),
              "ties", sum(x==y for x,y in zip(a,b)))

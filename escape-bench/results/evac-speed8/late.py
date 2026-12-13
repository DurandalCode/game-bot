"""Audit cached results against their CSV and measure actual late deliveries."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
from run import HERE, PLANS, league


def verify(root, cache, phase):
    plan = PLANS[phase]
    with (root / (phase + ".csv")).open() as f:
        rows = list(csv.DictReader(f))
    league.verify(rows, plan)
    key = hashlib.sha256(json.dumps(league.command("", 0, 0, plan)).encode()).hexdigest()[:10]
    folders = [d for d in cache.glob("*-" + key)
               if all((d / f"{s}-{r}.json").exists() for s, r in plan.jobs)]
    # Match the entire table if multiple versions of arena have run.
    for folder in sorted(folders):
        parsed, deliveries = [], []
        for seed, rotation in plan.jobs:
            game = json.loads((folder / f"{seed}-{rotation}.json").read_bytes())
            parsed.extend(league.extract(game, seed, rotation, plan))
            for seat in game["seats"]:
                assert seat["invalid_commands"] == seat["invalid_orders"] == 0
                late = sum(sum(loads) for tick, loads in seat["cargo_by_expedition"].items()
                           if 145 <= game["turns"] - int(tick) < 210)
                if late:
                    deliveries.append(dict(phase=phase, seed=seed, rotation=rotation,
                                           seat=seat["seat"], strategy=seat["strategy"],
                                           late_coins=late, total=seat["coins_delivered"],
                                           points=seat["tournament_points"]))
        if [{k: "" if v is None else str(v) for k, v in r.items()} for r in parsed] == rows:
            print(phase, len(plan.jobs), folder.name, "verified")
            return deliveries
    raise ValueError(f"{phase}: no complete cache matching CSV in {cache}")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", type=Path, default=HERE)
    p.add_argument("--cache", type=Path, default=league.BENCH / "target/evac-speed-cache")
    p.add_argument("--out", type=Path)
    p.add_argument("phases", nargs="*")
    args = p.parse_args()
    late = []
    for phase in args.phases or PLANS:
        rows = verify(args.root, args.cache, phase)
        for arm in sorted({r["strategy"] for r in rows}):
            group = [r for r in rows if r["strategy"] == arm]
            print(arm, "late paid, late coins, only late, scored only late", len(group),
                  sum(r["late_coins"] for r in group),
                  sum(r["late_coins"] == r["total"] for r in group),
                  sum(r["late_coins"] == r["total"] and r["points"] > 0 for r in group))
        late.extend(rows)
    if args.out and late:
        with args.out.open("x", newline="") as out:
            writer = csv.DictWriter(out, list(late[0]), lineterminator="\n")
            writer.writeheader()
            writer.writerows(late)

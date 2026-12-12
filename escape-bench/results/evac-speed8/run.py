"""Speed 8 comparison. Fixed seed sets and individual ranks."""
import argparse
import csv
from pathlib import Path
import shutil
from statistics import mean, median
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "evac-cargo"))
from study import league, cargo, verify_cargo


def series(seed, maps, names, copies):
    return league.Schedule(range(seed, seed + maps), tuple(names.split()), copies,
                           "test-server-7x8-speed8", True)


PLANS = {
    "base": series(89101, 8, "customs25 tide-freight customs24 tide-phase", 3),
    "loot": series(89201, 8, "customs25 tide-freight tide-freight25 tide-first tide-rich tide-cache", 2),
    "risk": series(89301, 8, "customs25 tide-freight25 tide-stock tide-lane tide-march tide-drive", 2),
    "holdout": series(89501, 20, "customs25 tide-freight tide-cache tide-express", 3),
    "duel": series(89601, 20, "customs25 tide-drive", 6),
    "solo-pvp": series(89701, 32, "customs25", 1),
    "solo-freight": series(89701, 32, "tide-freight", 1),
    "solo-cache": series(89701, 32, "tide-cache", 1),
    "solo-express": series(89701, 32, "tide-express", 1),
    "solo-drive": series(89701, 32, "tide-drive", 1),
}


def analyze(rows, plan, *, teams=250):
    league.verify(rows, plan, teams=teams)
    assert not any(int(r["invalid_commands"]) for r in rows)
    stats = {}
    for name in plan.order:
        group = [r for r in rows if r["strategy"] == name]

        def vals(key):
            return [int(r[key] or 0) for r in group]

        pts = vals("tournament_points")
        print(name, len(group), "pts score median", round(mean(pts), 3),
              round(mean(vals("score")), 3), median(pts), "zero first top10",
              pts.count(0), vals("rank").count(1), sum(x <= 10 for x in vals("rank")),
              "paid coins", sum(x > 0 for x in vals("coins_delivered")),
              sum(vals("coins_delivered")), "kills", round(mean(vals("kills")), 2))
        stats[name] = [
            mean(int(r["tournament_points"]) for r in group if int(r["seed"]) == s)
            for s in plan.seeds
        ]
        for control in plan.order[:2]:
            if control not in stats or control == name:
                continue
            delta = [a - b for a, b in zip(stats[name], stats[control])]
            print("  vs", control, "mean CI wins ties",
                  *(round(x, 3) for x in league.paired(delta)))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("phase", choices=PLANS)
    p.add_argument("--out", type=Path, help="simulate into a directory, otherwise read saved CSV")
    p.add_argument("--jobs", type=int, default=8)
    binary = "arena.exe" if sys.platform == "win32" else "arena"
    p.add_argument("--binary", type=Path, default=league.BENCH / "target/release" / binary)
    p.add_argument("--cache", type=Path, default=league.BENCH / "target/evac-speed-cache")
    args = p.parse_args()
    plan = PLANS[args.phase]
    args.run = (args.out or HERE) / (args.phase + ".csv")
    if args.out:
        args.out.mkdir(exist_ok=True, parents=True)
        # A concurrent Cargo rebuild must never change the binary between
        # simulation and cargo verification. Publish only validated results.
        with TemporaryDirectory(dir=args.out) as work:
            args.binary = Path(shutil.copy2(args.binary, work))
            dest = args.run
            if dest.exists():
                raise FileExistsError(dest)
            args.run = Path(work) / dest.name
            rows = league.simulate(args, plan)
            verify_cargo(rows, list(cargo(args, plan)))
            analyze(rows, plan)
            with dest.open("xb") as f:
                f.write(args.run.read_bytes())
    else:
        with args.run.open() as f:
            analyze(list(csv.DictReader(f)), plan)


if __name__ == "__main__":
    main()

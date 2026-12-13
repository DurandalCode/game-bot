"""Aggregate terminal courier loads from an arena cache. A lost coin can be picked up again."""
import argparse
from collections import Counter
import csv
from pathlib import Path
from study_leaders import PLANS, run


def summarize(args):
    with (args.out / "cargo.csv").open("x", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(["phase", "strategy", "closest_manhattan", "outcome", "loads", "coins"])
        for name in args.phase:
            plan = PLANS[name]
            with (args.out / (name + ".csv")).open() as source:
                rows = list(csv.DictReader(source))
            loads = list(run.cargo(args, plan))
            run.verify_cargo(rows, loads)
            counts = Counter()
            coins = Counter()
            for item in loads:
                d = int(item["nearest"])
                band = "0-50" if d <= 50 else "51-150" if d <= 150 else "151+"
                key = (name, item["strategy"], band, item["outcome"])
                counts[key] += 1
                coins[key] += int(item["coins"])
            for key, count in sorted(counts.items()):
                writer.writerow([*key, count, coins[key]])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("phase", nargs="+", choices=list(PLANS))
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--binary", type=Path, required=True)
    p.add_argument("--cache", type=Path, default=run.league.BENCH / "target/evac-speed-cache")
    summarize(p.parse_args())

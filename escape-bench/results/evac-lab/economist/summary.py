"""Summarise the screening runs. Input rows are seat outcomes, not independent games."""
import csv
from pathlib import Path
from statistics import mean, median

SEEDS = range(80301, 80311)
NAMES = ["econ0", "econ60", "econ70", "econ80", "customs21"]


def summarize(rows, seeds):
    assert len(rows) == len(seeds) * 15
    for s in seeds:
        game = sorted([x for x in rows if int(x['seed']) == s], key=lambda x: int(x['seat']))
        assert [int(r["seat"]) for r in game] == list(range(15))
        assert not any(int(r["invalid_commands"]) for r in game)
        assert [r["strategy"] for r in game] == [NAMES[(s-80301+i) % 5] for i in range(15)]
    for name in NAMES:
        group = [r for r in rows if r["strategy"] == name]
        points = [int(r["tournament_points"]) for r in group]
        scores = [int(r["score"]) for r in group]
        print(name, "n", len(group), "assigned", sum(int(r["spent"]) for r in group),
              "delivered", sum(int(r["coins_delivered"]) > 0 for r in group),
              "score", round(mean(scores), 2), "median", median(scores),
              "points", round(mean(points), 2))
    for other in ("customs21","econ0"):
        delta = [sum(int(r["tournament_points"]) * (1 if r["strategy"] == 'econ60' else -1)
                     for r in rows if int(r["seed"]) == s and r["strategy"] in ('econ60', other))
                 for s in seeds]
        print("econ60 vs", other, "map deltas", delta, "ahead", sum(x>0 for x in delta))


if __name__ == "__main__":
    with Path(__file__).with_name("training.csv").open(encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    summarize([r for r in rows if int(r["seed"]) < 80307], SEEDS[:6])
    summarize(rows, SEEDS)

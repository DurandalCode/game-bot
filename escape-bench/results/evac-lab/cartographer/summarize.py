"""Summarize exploratory training results from the three strategy sweeps."""
from collections import defaultdict
from pathlib import Path
from statistics import mean
import csv

groups = defaultdict(list)
with Path(__file__).with_name("training.csv").open(encoding="utf-8") as stream:
    for row in csv.DictReader(stream):
        groups[row["stage"], row["strategy"]].append(row)

for (stage, strategy), rows in groups.items():
    if len(rows) != 24 or any(int(r["invalid_commands"]) for r in rows):
        raise ValueError(f"{stage} {strategy} incomplete or invalid")
    coins = [int(r["coins_delivered"]) for r in rows]
    print(stage, strategy, round(mean(int(r["score"]) for r in rows), 2),
          sum(c > 0 for c in coins), sum(coins), sum(int(r["evacuated"]) for r in rows))

"""Disable the endgame across all three Tide Finale seats. Treat the map as a block."""
import argparse
import csv
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
from statistics import mean
import subprocess

from study import HERE, CLOSING, league

OFF = league.Schedule(CLOSING.seeds, tuple(
    "cartographer" if name == "tide-finale" else name for name in CLOSING.order
), CLOSING.copies)
FIELDS = ("score", "tournament_points", "rank", "coins_delivered", "kills", "invalid_commands")


def extract(raw, seed, rotation, before):
    game = json.loads(raw)
    after = league.extract(game, seed, rotation, OFF)
    pairs = []
    for r in after:
        old = before[seed, rotation, r["seat"]]
        assert int(old["initial_room"]) == r["initial_room"]
        assert int(old["invalid_commands"]) == r["invalid_commands"] == 0
        if old["strategy"] == "tide-finale":
            assert r["strategy"] == "cartographer"
            pairs.append(dict(seed=seed, rotation=rotation, seat=r["seat"], initial_room=r["initial_room"],
                              **{"on_" + k: old[k] for k in FIELDS},
                              **{"off_" + k: r[k] for k in FIELDS}))
        else:
            assert r["strategy"] == old["strategy"]
    assert len(pairs) == CLOSING.copies
    return pairs


def simulate(output, workers, read):
    with (HERE / "closing.csv").open(encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    league.verify(rows, CLOSING)
    before = {(int(r["seed"]), int(r["rotation"]), int(r["seat"])): r for r in rows}

    def handle(job):
        s, r = job
        return extract(read(s, r), s, r, before)

    if output.exists():
        raise ValueError("Choose a new CSV")
    with ThreadPoolExecutor(workers) as pool:
        pairs = [p for batch in pool.map(handle, OFF.jobs) for p in batch]
    with output.open("x", encoding="utf-8", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=pairs[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(pairs)
    return pairs


def summarize(pairs):
    assert len(pairs) == len(OFF.jobs) * OFF.copies
    for key in ("tournament_points", "score", "coins_delivered", "kills"):
        on = [int(p["on_" + key]) for p in pairs]
        off = [int(p["off_" + key]) for p in pairs]
        diffs = [mean(int(p["on_" + key]) - int(p["off_" + key])
                      for p in pairs if int(p["seed"]) == s) for s in OFF.seeds]
        print(key, "on/off", mean(on), mean(off), "w/t/l",
              sum(a > b for a,b in zip(on, off)), sum(a == b for a,b in zip(on, off)),
              sum(a < b for a,b in zip(on, off)), "paired", league.paired(diffs))
    for mode in ("on_", "off_"):
        print(mode, "zero", sum(int(p[mode+"tournament_points"]) == 0 for p in pairs),
              "top3", sum(int(p[mode+"rank"]) <= 3 for p in pairs),
              "first", sum(int(p[mode+"rank"]) == 1 for p in pairs))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary", type=Path, default=league.BENCH / "target/release/arena")
    p.add_argument("--run", type=Path)
    p.add_argument("--jobs", type=int, default=6)
    args = p.parse_args()
    if args.run:
        pairs = simulate(args.run, args.jobs, lambda s, r: subprocess.check_output(
            league.command(args.binary.resolve(), s, r, OFF)))
    else:
        with (HERE / "endgame.csv").open(encoding="utf-8") as f:
            pairs = list(csv.DictReader(f))
    summarize(pairs)

"""Replay the first game per series, comparing all CSV columns to the recorded results."""
from concurrent.futures import ThreadPoolExecutor
import csv
import json
from pathlib import Path
import subprocess
import sys
from study_leaders import BASE, HERE, PLANS, run


def check(name):
    control = name in ("solo-pvp", "solo-drive")
    plan = run.PLANS[name] if control else PLANS[name]
    base = BASE if control else HERE
    seed, rotation = plan.jobs[0]
    cmd = run.league.command(Path(sys.argv[1]).resolve(), seed, rotation, plan)
    result = run.league.extract(json.loads(subprocess.check_output(cmd)), seed, rotation, plan)
    with (base / (name + ".csv")).open() as f:
        expected = [r for r in csv.DictReader(f)
                    if int(r["seed"]) == seed and int(r["rotation"]) == rotation]
    got = [{k: "" if v is None else str(v) for k, v in r.items()} for r in result]
    assert got == expected, name
    return name, len(got)


if __name__ == "__main__":
    with ThreadPoolExecutor(max_workers=4) as pool:
        for name, count in pool.map(check, ("solo-drive", "solo-pvp", *PLANS)):
            print(name, count, "seats reproduced")

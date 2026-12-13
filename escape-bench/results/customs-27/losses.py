"""Влияние потерь на тех же стартах, что и stress. Решения Rust принимаются до отбрасывания."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import statistics as st
import subprocess
from study27 import HERE, t

FROZEN = (HERE / "frozen.txt").read_text(encoding="ascii").strip()
NAMES = {"customs26": "customs26", "customs27": FROZEN}
DROPS = (HERE / "drop-turns.txt").read_text(encoding="ascii").strip()
SEEDS = range(27401, 27411)


def run(job):
    seed, name, missing = job
    args = [t.base.BIN, "--engine", "test-server-7x8-speed8", "--population", "server-v2",
            "--teams", 250, "--size", 823, "--turns", 900, "--player-table",
            "--lineup", name, "--field", t.STRESS_FIELD, "--map-seed", seed,
            "--world-seed", seed, "--rival-seed", seed+10000, "--rotation", 0]
    if missing:
        args += ["--drop-lineup-turns", DROPS]
    data = json.loads(subprocess.check_output(list(map(str, args))))
    assert [data[k] for k in ("squad_size", "immunity_turns", "speed", "turns", "size")] == [7,8,8,900,823]
    assert len({r["player"] for r in data["players"]}) == 250
    entrant, = [r for r in data["players"] if r["source"] == "lineup"]
    assert entrant["strategy"] == name and entrant["seat"] == 0
    assert entrant["invalid_orders"] == entrant["invalid_commands"] == 0
    assert entrant["kills"] - entrant["penalties"] == entrant["score"]
    if missing:
        assert data["config"]["drop_lineup_turns"] == list(map(int, DROPS.split(",")))
        assert entrant["dropped_orders"] + entrant["submitted_orders"] == entrant["active_turns"]
    print(seed, name, entrant.get("dropped_orders",0), flush=True)
    return dict(seed=seed, rotation=0, **entrant)


def main(jobs,compare):
    old = {(int(r["seed"]),r["strategy"]):r for r in t.previous.read("stress-starts")}
    if not compare:
        sha = hashlib.sha256(t.base.BIN.read_bytes()).hexdigest()
        with ThreadPoolExecutor(jobs) as pool:
            # Verify unmasked results even after the registration of customs27.
            for row in pool.map(run, [(SEEDS[0], n, False) for n in NAMES]):
                other = old[row["seed"], NAMES[row["strategy"]]]
                assert all(str(v)==other[k] for k,v in row.items() if k not in ("strategy","player"))
            rows = list(pool.map(run, [(s, n, True) for s in SEEDS for n in NAMES]))
        assert hashlib.sha256(t.base.BIN.read_bytes()).hexdigest() == sha
        t.base.write("losses-build",[dict(sha256=sha, drops=len(DROPS.split(",")))])
        t.base.write("losses-starts",rows)
    rows = t.previous.read("losses-starts")
    assert len(rows)==len(old)==20
    stats, pairs = [], []
    for name in NAMES:
        group = [{k:v if k in ("player","source","strategy") else int(v) for k,v in r.items()}
                 for r in rows if r["strategy"] == name]
        assert sorted(r["seed"] for r in group) == list(SEEDS)
        stats.append(dict(strategy=name,n=len(group),dropped=st.mean(r["dropped_orders"] for r in group),
                          **t.base.summary(group)))
        for r in group:
            baseline = old[r["seed"], NAMES[name]]
            pairs.append(dict(strategy=name,seed=r["seed"],**{k:r[k]-int(baseline[k])
                         for k in ("tournament_points","score","kills","deaths","penalties","attacks","distance")}))
    t.base.write("losses-models",stats)
    t.base.write("losses-pairs",pairs)
    for name in NAMES:
        for k in ("tournament_points","score","kills","deaths","attacks"):
            v = [r[k] for r in pairs if r["strategy"]==name]
            print(name,k, sum(x<0 for x in v), st.mean(v), st.median(v), round(st.stdev(v),2))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--jobs", type=int, default=5)
    p.add_argument("--compare", action="store_true")
    args = p.parse_args()
    main(args.jobs, args.compare)

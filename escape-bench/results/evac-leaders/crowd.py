"""313 teams per arena. The same eight rooms rotate across four contenders."""
import argparse
import os
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import csv
import hashlib
import json
from pathlib import Path
from statistics import mean
import subprocess
from study_leaders import HERE, run

NAMES = ("customs25", "tide-drive", "tide-topup", "tide-express")
PLAN = run.series(90701, 12, " ".join(NAMES), 2)
EXTRA = ("customs24", "customs23", "customs22", "adaptive", "switch24",
         "tide-cache", "tide-sustain", "tide-prospect", "tide-freight", "tide-phase",
         "tide-stock", "tide-clinic", "tide-lane", "tide-march", "tide-ferry", "cartographer")
FIELD = ["customs2"] * 8 + ["customs21"] * 8 + ["ring"] * 4 + ["pack"] * 4 + list(EXTRA)
COLS = ("seat", "initial_room", "strategy", "score", "rank", "tournament_points",
        "kills", "deaths", "ball_deaths", "evacuated", "coins_delivered", "invalid_commands")
CUTS = ("top1", "top10", "top50", "paid", "fourteen")


def command(exe, job):
    cmd = run.league.command(exe, *job, PLAN)
    cmd[cmd.index("--teams") + 1] = "313"
    return cmd + ["--field", ",".join(s + ":1" for s in EXTRA)]


def simulate(exe, jobs, out):
    digest = hashlib.sha256(exe.read_bytes()).hexdigest()
    print("arena", digest, flush=True)
    tag = hashlib.sha256(str(command("", (0, 0))).encode()).hexdigest()[:10]
    cache = run.league.BENCH / "target" / "evac-crowd" / (digest + "-" + tag)
    cache.mkdir(parents=True, exist_ok=True)

    def match(job):
        seed, rotation = job
        path = cache / f"{seed}-{rotation}.json"
        if not path.exists():
            data = subprocess.check_output(command(exe, job))
            tmp = path.with_suffix(".part")
            tmp.write_bytes(data)
            tmp.replace(path)
        doc = json.loads(path.read_bytes())
        c = doc["config"]
        assert (doc["engine"], doc["size"], doc["turns"], doc["squad_size"],
                doc["immunity_turns"], doc["speed"]) == (PLAN.engine, 823, 900, 7, 8, 8)
        assert (c["map_seed"], c["rotation"], c["teams"], c["population"]) == (*job, 313, "server-v2")
        assert [p["strategy"] for p in doc["field"]] == FIELD
        ps = doc["players"]
        assert [p["rank"] for p in ps] == list(range(1, 314))
        assert len({p["seat"] for p in ps}) == 313
        assert all(a["score"] >= b["score"] for a, b in zip(ps, ps[1:]))
        assert not any(p["invalid_commands"] for p in doc["seats"])
        counts = Counter(p["strategy"] for p in ps)
        cuts = dict(top1=ps[0]["score"], top10=ps[9]["score"], top50=ps[49]["score"],
                    paid=sum(p["coins_delivered"] > 0 for p in ps),
                    fourteen=sum(p["coins_delivered"] >= 14 for p in ps))
        return [dict(seed=seed, rotation=rotation, **{k: p[k] for k in COLS})
                for p in doc["seats"]], dict(seed=seed, rotation=rotation, **cuts, **counts)

    rows, fields = [], []
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        for i, (seats, field) in enumerate(pool.map(match, PLAN.jobs), 1):
            rows.extend(seats)
            fields.append(field)
            if i % 4 == 0:
                print(i, "matches", field["top10"], field["top50"], field["paid"], flush=True)
    assert digest == hashlib.sha256(exe.read_bytes()).hexdigest()
    analyze(rows, fields)
    out.mkdir(parents=True, exist_ok=True)
    for name, group in (("crowd", rows), ("fields", fields)):
        columns = list(dict.fromkeys(k for r in group for k in r))
        with (out / (name + ".csv")).open("x", newline="") as f:
            w = csv.DictWriter(f, fieldnames=columns, restval=0, lineterminator="\n")
            w.writeheader()
            w.writerows(group)


def analyze(rows, fields):
    assert [(int(f["seed"]), int(f["rotation"])) for f in fields] == PLAN.jobs
    for f in fields:
        assert sum(int(v) for k, v in f.items() if k not in (*CUTS, "seed", "rotation")) == 313
        for n in NAMES:
            assert int(f[n]) == 2
    print("thresholds", [(k, round(mean(int(f[k]) for f in fields), 2)) for k in CUTS])
    run.analyze(rows, PLAN, teams=313)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path)
    p.add_argument("--jobs", type=int, default=8)
    p.add_argument("--binary", type=Path, default=run.league.BENCH / "target/release" / ("arena.exe" if os.name == "nt" else "arena"))
    args = p.parse_args()
    if args.out:
        simulate(args.binary, args.jobs, args.out)
    else:
        with (HERE / "crowd.csv").open() as a, (HERE / "fields.csv").open() as b:
            analyze(list(csv.DictReader(a)), list(csv.DictReader(b)))

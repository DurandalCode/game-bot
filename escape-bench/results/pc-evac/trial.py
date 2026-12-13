"""Rotated 313-team trials. Run in escape-bench. Cache is binary- and argument-specific."""

import argparse
import csv
import hashlib
import json
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from statistics import mean, median
from collections import Counter

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "evac-leaders"))
import crowd

BENCH = HERE.parents[1]
BINARY = BENCH / "target/release" / ("arena.exe" if os.name == "nt" else "arena")
SCREEN = "tide-drive26 tide-topup customs26 customs25 tide-drive tide-express tide-scout tide-shield tide-harvest tide-flex"
# Independent map blocks reserved before any screening result.
SCHEDULE = {
    "screen": (92101, 2, 2),
    "holdout": (92201, 10, 3),
    "check": (92301, 3, 3),
    "final": (92401, 8, 3),
    "reflect": (92501, 3, 3),
    "pilot": (92601, 3, 3),
    "cycle": (92701, 3, 3),
    "convoy": (92801, 4, 3),
    "validation": (92901, 6, 3),
}
COLS = "seat initial_room strategy rank tournament_points score kills deaths ball_deaths distance evacuated coins_delivered invalid_commands".split()


def save(path, rows):
    with path.open("w", newline="", encoding="utf8") as f:
        writer = csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def run(phase, names, jobs, exe, count=None, cached=False):
    first, n, copies = SCHEDULE[phase]
    plan = crowd.run.series(first, count or n, names, copies)
    if phase in ("check", "final", "reflect", "pilot", "cycle", "convoy", "validation"):
        from dataclasses import replace

        plan = replace(plan, engine="pc54")
    digest = hashlib.sha256(exe.read_bytes()).hexdigest()
    base = BENCH / "target/pc-evac" / digest
    base.mkdir(exist_ok=True, parents=True)
    frozen = base / exe.name
    if not frozen.exists():
        shutil.copy2(exe, frozen)
    assert hashlib.sha256(frozen.read_bytes()).hexdigest() == digest
    print(phase, plan.order, digest, flush=True)

    def simulate(job):
        seed, rotation = job
        cmd = crowd.run.league.command(frozen, seed, rotation, plan)
        cmd[cmd.index("--teams") + 1] = "313"
        # Same fixed field as crowd, replacing duplicate escape bots by ambient rivals.
        # For small holdouts keep ~16 courier seats including fixed rivals.
        n = 5
        if phase in ("holdout", "final", "reflect", "pilot", "cycle", "convoy", "validation"):
            n += max(0, 16 - copies * sum(s.startswith("tide-") for s in names.split()))
        extra = crowd.EXTRA[:n]
        cmd += ["--field", ",".join(extra)]
        key = hashlib.sha256(str(cmd[1:]).encode()).hexdigest()
        path = base / (key + ".json")
        if not path.exists():
            if cached:
                raise FileNotFoundError(f"No completed arena for {job}")
            data = subprocess.check_output(
                cmd + ["--seen-dump", str(path.with_suffix(".seen"))],
                creationflags=getattr(subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0),
            )
            tmp = path.with_suffix(".part")
            tmp.write_bytes(data)
            tmp.replace(path)
        doc = json.loads(path.read_bytes())
        assert (
            doc["engine"],
            doc["size"],
            doc["turns"],
            doc["squad_size"],
            doc["immunity_turns"],
            doc["speed"],
        ) == (plan.engine, 823, 900, 7, 8, 8)
        c = doc["config"]
        assert (c["map_seed"], c["rotation"], c["teams"], c["population"]) == (
            seed,
            rotation,
            313,
            "server-v2",
        )
        assert [p["strategy"] for p in doc["field"]] == crowd.FIELD[:24] + list(extra)
        ps = doc["players"]
        assert len({p["seat"] for p in ps}) == 313
        assert [p["rank"] for p in ps] == list(range(1, 314))
        assert all(a["score"] >= b["score"] for a, b in zip(ps, ps[1:]))
        cuts = dict(
            seed=seed,
            rotation=rotation,
            top1=ps[0]["score"],
            top10=ps[9]["score"],
            top50=ps[49]["score"],
            paid=sum(p["coins_delivered"] > 0 for p in ps),
            fourteen=sum(p["coins_delivered"] >= 14 for p in ps),
            seen=key,
        )
        seats = []
        for p in doc["seats"]:
            lost = Counter()
            for item in p.get("courier_loads", []):
                lost[item["outcome"]] += item["coins"]
            assert p["invalid_commands"] == 0
            assert (
                sum(map(sum, p["cargo_by_expedition"].values())) == p["coins_delivered"]
            )
            seats.append(
                dict(
                    seed=seed,
                    rotation=rotation,
                    **{k: p[k] for k in COLS},
                    attempts=p.get("probes", {}).get("attempts", 0),
                    paid_trips=len(p["cargo_by_expedition"]),
                    loaded_mice=sum(map(len, p["cargo_by_expedition"].values())),
                    first_delivery=p["first_delivery_turn"],
                    hatch=lost["hatch"],
                    ball=lost["ball"],
                    pvp=lost["pvp"],
                    timeout=lost["timeout"],
                    recall=lost["recall"],
                    other=lost["other"],
                    us=round(p["decision_us"], 2),
                )
            )
        print(seed, rotation, round(doc["simulation_time"]["total_s"], 1), flush=True)
        return seats, cuts

    rows, fields = [], []
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        for seats, cuts in pool.map(simulate, plan.jobs):
            rows.extend(seats)
            fields.append(cuts)
    crowd.run.league.verify(rows, plan, teams=313)
    save(HERE / (phase + ".csv"), rows)
    save(HERE / (phase + "-field.csv"), fields)
    analyze(rows)


def analyze(rows):
    print(
        "policy starts EV points median wins top3 top10 top50 zeros coins 7+ 14+ 28+ deaths10k hatch ball pvp timeout recall other paid trips us"
    )
    for name in dict.fromkeys(r["strategy"] for r in rows):
        g = [r for r in rows if r["strategy"] == name]

        def vals(key):
            return [float(r[key]) for r in g]

        def total(key):
            return int(sum(vals(key)))

        pts, ranks, coins = (
            vals("tournament_points"),
            vals("rank"),
            vals("coins_delivered"),
        )
        print(
            name,
            len(g),
            round(mean(pts), 2),
            round(mean(vals("score")), 2),
            median(pts),
            *(sum(r <= k for r in ranks) for k in [1, 3, 10, 50]),
            pts.count(0),
            int(sum(coins)),
            *(sum(c >= k for c in coins) for k in [7, 14, 28]),
            round(10000 * total("deaths") / max(1, total("distance")), 2),
            *(
                total(k)
                for k in "hatch ball pvp timeout recall other paid_trips attempts".split()
            ),
            round(mean(vals("us")), 1),
        )
        for ref in ("tide-topup", "tide-drive26", "customs26", "tide-blind26"):
            if name == ref or not any(r["strategy"] == ref for r in rows):
                continue

            def avg(s, n):
                return mean(
                    int(r["tournament_points"])
                    for r in rows
                    if r["seed"] == s and r["strategy"] == n
                )

            diff = [
                avg(s, name) - avg(s, ref) for s in sorted(set(r["seed"] for r in rows))
            ]
            print("  vs", ref, *(round(x, 2) for x in crowd.run.league.paired(diff)))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("phase", choices=SCHEDULE)
    p.add_argument("--jobs", type=int, default=0, help="0 reads existing CSV")
    p.add_argument("--names", default=SCREEN)
    p.add_argument("--binary", type=Path, default=BINARY)
    p.add_argument("--maps", type=int)
    p.add_argument(
        "--cached",
        action="store_true",
        help="never launch an arena, require every rotation in cache",
    )
    args = p.parse_args()
    if args.jobs:
        run(args.phase, args.names, args.jobs, args.binary, args.maps, args.cached)
    else:
        with (HERE / (args.phase + ".csv")).open() as f:
            analyze(list(csv.DictReader(f)))

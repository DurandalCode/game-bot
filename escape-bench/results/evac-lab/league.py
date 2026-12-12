"""Balanced 250-team tournament. Every rotation is cached by binary digest."""
import argparse
import csv
import hashlib
import json
import random
import shutil
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from pathlib import Path
from statistics import mean, median

HERE = Path(__file__).resolve().parent
BENCH = HERE.parents[1]


@dataclass(frozen=True)
class Schedule:
    seeds: range
    order: tuple
    copies: int
    engine: str = "test-server-7x8"
    player_table: bool = False

    @property
    def slots(self):
        return len(self.order) * self.copies

    @property
    def jobs(self):
        return [(s, r) for s in self.seeds for r in range(len(self.order))]


LEAGUE = Schedule(range(81101, 81121),
                  ("cartographer", "caravan", "economist", "courier2", "convoy-switch", "customs21"), 2)
CONTROL = Schedule(range(81201, 81211), ("economist", "economist-pvp", "customs21"), 4)
METRICS = ("seat", "initial_room", "strategy", "score", "rank", "tournament_points",
           "evacuated", "coins_delivered", "first_delivery_turn", "kills", "deaths",
           "recalled", "expeditions", "penalties", "distance", "trap_hits", "ball_deaths",
           "active_turns", "attacks", "successful_hits", "invalid_commands")
FIELD = ["customs2"] * 6 + ["customs21"] * 6 + ["ring"] * 3 + ["pack"] * 3


def extract(g, seed, rotation, plan):
    c = g["config"]
    if (g["engine"], c["map_seed"], c["rotation"], tuple(c["lineup"]), c["copies"], c["teams"],
            g["size"], g["turns"], g["squad_size"], g["immunity_turns"], c["population"],
            [x["strategy"] for x in g["field"]], g["rivals"]["teams"]) != (
            plan.engine, seed, rotation, plan.order, plan.copies, 250, 823, 900, 7, 8, "server-v2", FIELD, 250 - plan.slots - len(FIELD)):
        raise ValueError(f"{seed}/{rotation}: wrong profile")
    if plan.player_table:
        if sorted(p["rank"] for p in g["players"]) != list(range(1, 251)):
            raise ValueError("Invalid individual standings")
        if plan.engine == "test-server-7x8-speed8" and g["speed"] != 8:
            raise ValueError("Wrong movement speed")
    seats = g["seats"]
    if sorted(x["seat"] for x in seats) != list(range(plan.slots)):
        raise ValueError("Missing or repeated seat")
    rows = []
    for p in seats:
        if p["strategy"] != plan.order[(p["seat"] + rotation) % len(plan.order)] or p["initial_room"] is None:
            raise ValueError(f"{seed}/{rotation}: invalid starting position")
        batches = list(p["cargo_by_expedition"].values())
        loads = [v for batch in batches for v in batch]
        if (sum(loads) != p["coins_delivered"] or len(loads) > p["evacuated"]
                or bool(loads) != bool(p["first_delivery_turn"])):
            raise ValueError(f"{seed}/{rotation}: inconsistent deliveries")
        rows.append(dict(seed=seed, rotation=rotation, **{k: p[k] for k in METRICS},
                         loaded_mice=len(loads), best_trip=max(map(sum, batches), default=0),
                         largest_group=max(map(len, batches), default=0),
                         full_pair=int(any(sum(x >= 7 for x in b) >= 2 for b in batches)),
                         attempts=p.get("probes", {}).get("attempts"),
                         continued=p.get("probes", {}).get("committed")))
    return rows


def command(exe, seed, rotation, plan):
    return [str(exe), "--engine", plan.engine, "--teams", "250", "--population",
            "server-v2", "--lineup", ",".join(plan.order), "--copies", str(plan.copies),
            "--map-seed", str(seed), "--rotation", str(rotation)] + (["--player-table"] if plan.player_table else [])


def match(exe, cache, job, plan):
    seed, rotation = job
    path = cache / f"{seed}-{rotation}.json"
    if path.exists():
        return extract(json.loads(path.read_bytes()), seed, rotation, plan)
    data = subprocess.check_output(command(exe, seed, rotation, plan))
    rows = extract(json.loads(data), seed, rotation, plan)
    tmp = path.with_suffix(".part")
    tmp.write_bytes(data)
    tmp.replace(path)
    return rows


def verify(rows, plan, *, teams=250):
    if len(rows) != len(plan.jobs) * plan.slots:
        raise ValueError("Incomplete league")
    for row in rows:
        rank = int(row["rank"])
        if not (1 <= rank <= teams) or not (0 <= int(row["rotation"]) < len(plan.order)):
            raise ValueError("Rank or rotation out of range")
        pts = (150, 114, 89, 69, 58, 50)[rank-1] if rank <= 6 else max(0, 51-rank)
        if int(row["tournament_points"]) != pts:
            raise ValueError("Invalid rank points")
    for seed in plan.seeds:
        for i in range(plan.slots):
            group = [r for r in rows if int(r["seed"]) == seed and int(r["seat"]) == i]
            if (len(group) != len(plan.order) or len({int(r["initial_room"]) for r in group}) != 1
                    or sorted(r["strategy"] for r in group) != sorted(plan.order)
                    or any(r["strategy"] != plan.order[(i+int(r["rotation"])) % len(plan.order)] for r in group)):
                raise ValueError(f"Unpaired seed {seed}, seat {i}")


def simulate(args, plan):
    if args.run.exists() or args.jobs < 1:
        raise ValueError("Choose a new CSV and a positive worker count")
    if args.binary:
        binary = args.binary.resolve()
    else:
        subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "arena"],
                       cwd=BENCH, check=True)
        binary = BENCH / "target/release" / ("arena.exe" if sys.platform == "win32" else "arena")
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    key = hashlib.sha256(json.dumps(command("", 0, 0, plan)).encode()).hexdigest()[:10]
    cache = args.cache.resolve() / f"{digest}-{key}"
    cache.mkdir(parents=True, exist_ok=True)
    exe = cache / ("arena.exe" if sys.platform == "win32" else "arena")
    if not exe.exists():
        shutil.copy2(binary, exe)
    if hashlib.sha256(exe.read_bytes()).hexdigest() != digest:
        raise ValueError("Cached binary changed")
    print("arena SHA256", digest, flush=True)
    start = time.monotonic()
    results = {}
    with ThreadPoolExecutor(args.jobs) as pool:
        futures = {pool.submit(match, exe, cache, job, plan): job for job in plan.jobs}
        for f in as_completed(futures):
            results[futures[f]] = f.result()
            if len(results) % 6 == 0:
                done = [s for s in plan.seeds if all((s,r) in results for r in range(len(plan.order)))]
                print(len(results), "matches", len(done), "full maps", round(time.monotonic()-start), "s",
                      "invalid", sum(x["invalid_commands"] for group in results.values() for x in group),
                      flush=True)
    rows = [r for job in plan.jobs for r in results[job]]
    verify(rows, plan)
    with args.run.open("x", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    return rows


def run():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--run", type=Path, help="run a series, saving to a new CSV")
    p.add_argument("--jobs", type=int, default=6)
    p.add_argument("--binary", type=Path)
    p.add_argument("--cache", type=Path, default=BENCH/"target"/"evac-lab-cache")
    p.add_argument("--control", action="store_true", help="compare Economist and its pure PvP control")
    args = p.parse_args()
    plan = CONTROL if args.control else LEAGUE
    if args.run:
        rows = simulate(args, plan)
    else:
        with (HERE / ("control.csv" if args.control else "league.csv")).open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
    verify(rows, plan)
    summarize(rows, plan)


def paired(diffs):
    rng = random.Random(73141)
    draws = sorted(sum(rng.choices(diffs, k=len(diffs)))/len(diffs) for _ in range(10000))
    return (mean(diffs), draws[249], draws[9749], sum(v > 0 for v in diffs), diffs.count(0))


def summarize(rows, plan):
    grouped = {name: [r for r in rows if r["strategy"] == name] for name in plan.order}
    for name, group in grouped.items():
        def vals(key):
            return [int(r[key]) for r in group]
        ticks = [int(r["first_delivery_turn"]) for r in group if r["first_delivery_turn"]]
        print(name, "n", len(group), "first", vals("rank").count(1),
              "attempts", sum(int(r["attempts"] or 0) for r in group),
              "continued", sum(int(r["continued"] or 0) for r in group), "points", round(mean(vals("tournament_points")), 3),
              "score", round(mean(vals("score")), 2), "median", median(vals("score")),
              "zero_points", vals("tournament_points").count(0), "top3", sum(r<=3 for r in vals("rank")),
              "top10", sum(r<=10 for r in vals("rank")), "cargo", len(ticks),
              "coins", sum(vals("coins_delivered")), "14+", sum(x>=14 for x in vals("coins_delivered")),
              "pair", sum(x>=2 for x in vals("largest_group")), "7+7", sum(vals("full_pair")),
              "delivery_turn", median(ticks) if ticks else "-", "kills", round(mean(vals("kills")), 2),
              "deaths", round(mean(vals("deaths")), 2), "invalid", sum(vals("invalid_commands")))
        for low, high in ((0, 0), (1, 13), (14, float("inf"))):
            bucket = [r for r in group if low <= int(r["coins_delivered"]) <= high]
            if bucket:
                print("   coins", low, "to", high, "n", len(bucket),
                      "points", round(mean(int(r["tournament_points"]) for r in bucket), 2),
                      "first", sum(int(r["rank"]) == 1 for r in bucket),
                      "top3", sum(int(r["rank"]) <= 3 for r in bucket))
    if plan == CONTROL:
        comparisons = [("economist", ("economist-pvp", "customs21")),
                       ("economist-pvp", ("customs21",))]
    else:
        comparisons = [("cartographer", ("courier2", "customs21")),
                       ("caravan", ("courier2", "customs21")),
                       ("economist", ("convoy-switch", "customs21"))]
    for name, opponents in comparisons:
        for other in opponents:
            for key in ("tournament_points", "coins_delivered", "14+"):
                def metric(r):
                    return int(int(r["coins_delivered"])>=14) if key == "14+" else int(r[key])
                def value(policy, seed):
                    return mean(metric(r) for r in grouped[policy] if int(r["seed"]) == seed)
                diff = [value(name, s)-value(other, s) for s in plan.seeds]
                print(name, other, key, "delta, CI, wins, ties",
                      *(round(x, 4) for x in paired(diff)))


if __name__ == "__main__":
    run()

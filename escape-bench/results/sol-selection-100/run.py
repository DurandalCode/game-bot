"""Run the frozen design into a new results directory."""
import argparse
import concurrent.futures
import csv
import hashlib
import json
import platform
import random
import statistics
import subprocess
import threading
import time
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent


def read(path):
    return json.loads(path.read_text())


def write(path, value):
    with path.open("x") as stream:
        json.dump(value, stream, indent=2, ensure_ascii=False)
        stream.write("\n")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def group(teams, name):
    return next(t for t in teams if t["profile"] == name)


def tally(rows):
    return {k: sum(t[k] for t in rows) for k in ("evac", "coins", "kills", "losses", "invalid", "penalties")}


def rank(games, design):
    incumbent = design["incumbent"]
    profiles = [incumbent, *design["candidates"]]
    scored = defaultdict(list)
    fixed = defaultdict(set)
    for game in games:
        score = group(game["teams"], incumbent)["score"]
        for team in game["teams"]:
            if team["seat"] < 5:
                scored[team["profile"], game["seed"]].append((team["score"] - score, team))
            else:
                fixed[team["profile"]].add(game["seed"])
    ranked = []
    for name in profiles:
        buckets = {str(seed): pairs for (profile, seed), pairs in scored.items() if profile == name}
        assert buckets and all(len(pairs) == (25 if name == incumbent else 5) for pairs in buckets.values())
        deltas = {seed: statistics.mean(d for d, _ in pairs) for seed, pairs in buckets.items()}
        records = [t for pairs in buckets.values() for _, t in pairs]
        ranked.append(dict(
            profile=name,
            delta=statistics.mean(deltas.values()),
            map_deltas=deltas,
            maps=len(deltas),
            fixed_maps=len(fixed[name]),
            all_maps=len(set(map(int, deltas)).union(fixed[name])),
            games=len(records),
            score=statistics.mean(t["score"] for t in records),
            **tally(records),
        ))
    return [ranked[0], *sorted(ranked[1:], key=lambda row: (-row["delta"], row["profile"]))]


def quantile(ordered, probability):
    index = (len(ordered) - 1) * probability
    low = int(index)
    high = min(low + 1, len(ordered) - 1)
    return ordered[low] + (index - low) * (ordered[high] - ordered[low])


def final_stats(games, design, finalist):
    names = [design["incumbent"], finalist]
    maps = []
    results = {name: [] for name in names}
    for spec in design["final"]:
        runs = [game for game in games if game["seed"] == spec["seed"]]
        assert len(runs) == 5
        averages = {}
        for name in names:
            rows = [group(game["teams"], name) for game in runs]
            averages[name] = statistics.mean(t["score"] for t in rows)
            results[name].extend(rows)
        maps.append(dict(**spec, scores=averages, delta=round(averages[names[1]] - averages[names[0]], 8)))
    differences = [row["delta"] for row in maps]
    rng = random.Random(design["bootstrap_seed"])
    boot = sorted(statistics.mean(rng.choices(differences, k=len(maps)))
                  for _ in range(design["bootstrap_replicates"]))
    interval = [quantile(boot, q) for q in (0.025, 0.975)]
    summaries = {name: dict(score=statistics.mean(t["score"] for t in teams), **tally(teams))
                 for name, teams in results.items()}
    return dict(finalist=finalist, maps=maps, delta=statistics.mean(differences), ci95=interval,
                wins={names[0]: sum(d < 0 for d in differences), names[1]: sum(d > 0 for d in differences)},
                ties=differences.count(0), teams=summaries,
                winner=finalist if interval[0] > 0 and not summaries[finalist]["invalid"] else names[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--binary", type=Path, default=HERE / "bin/population")
    options = parser.parse_args()
    binary, out = options.binary.resolve(), options.out.resolve()
    sha = digest(binary)
    if sha != (HERE / "binary.sha256").read_text().split()[0]:
        parser.error("release binary differs from the frozen binary")
    design = read(HERE / "design.json")
    assert set(s["seed"] for s in design["selection"]).isdisjoint(s["seed"] for s in design["final"])
    out.mkdir()
    raw = out / "raw"
    raw.mkdir()
    active = peak = 0
    lock = threading.Lock()

    def game(job):
        nonlocal active, peak
        spec, rotation = job
        seed = spec["seed"]
        args = [str(seed), str(rotation), *spec["rotating"], *spec["fixed"]]
        with lock:
            active += 1
            peak = max(active, peak)
        try:
            completed = subprocess.run([binary, *args], capture_output=True, text=True)
        finally:
            with lock:
                active -= 1
        stem = f'{spec["id"]}-{seed}-r{rotation}'
        if completed.returncode:
            (raw / (stem + ".error")).write_text(completed.stderr)
            raise RuntimeError(f"{stem} failed with {completed.returncode}: {completed.stderr}")
        row = json.loads(completed.stdout)
        expected = spec["rotating"][rotation:] + spec["rotating"][:rotation] + spec["fixed"]
        assert row["turns"] == 900 and row["squad_size"] == 10
        assert row["seed"] == seed and row["rotation"] == rotation
        assert list(range(7)) == [t["seat"] for t in row["teams"]]
        assert expected == [t["profile"] for t in row["teams"]]
        assert len(set(row["initial_zones"])) == 7
        assert all(t["score"] == t["evac"] + 15 * t["coins"] + t["kills"] - t["penalties"]
                   for t in row["teams"])
        row.update(block=spec["id"], binary_sha256=sha, args=args)
        write(raw / (stem + ".json"), row)
        return row

    def stage(specs):
        jobs = [(spec, rotation) for spec in specs for rotation in design["rotations"]]
        with concurrent.futures.ThreadPoolExecutor(max_workers=design["workers"]) as pool:
            games = list(pool.map(game, jobs))
        assert len(games) == 50
        zones = {}
        for row in games:
            assert zones.setdefault(row["seed"], row["initial_zones"]) == row["initial_zones"]
        return games

    print(f"START {sha}", flush=True)
    start = time.monotonic()
    selection = stage(design["selection"])
    selection_seconds = time.monotonic() - start
    ranked = rank(selection, design)
    assert sorted(row["maps"] for row in ranked[1:]) == [1] * 12 + [2] * 14
    finalist = ranked[1]["profile"]
    write(out / "selection.json", ranked)
    write(out / "nomination.json", dict(finalist=finalist, delta=ranked[1]["delta"]))
    print(f"NOMINATION {finalist} {ranked[1]['delta']:+.2f}", flush=True)

    locked_lineups = []
    for spec in design["final"]:
        rivals = [r for r in design["rival_pools"][spec["rivals"]] if r != finalist]
        assert len(rivals) >= 5
        locked_lineups.append(dict(**spec, rotating=[design["incumbent"], finalist, *rivals[:3]], fixed=rivals[3:5]))
    assert digest(binary) == sha
    write(out / "final-lineups.json", locked_lineups)
    final_start = time.monotonic()
    final = stage(locked_lineups)
    end = time.monotonic()
    assert digest(binary) == sha
    summary = final_stats(final, design, finalist)
    games = selection + final
    times = sorted(g["elapsed_ms"] / 1000 for g in games)
    summary.update(matches=len(games), binary_sha256=sha, platform=platform.platform(), timings=dict(
        peak_match_processes=peak, total_seconds=end-start, selection_seconds=selection_seconds,
        final_seconds=end-final_start, matches_per_minute=60*len(games)/(end-start),
        game_p50_s=quantile(times, 0.5), game_p95_s=quantile(times, 0.95),
    ))
    write(out / "summary.json", summary)
    with (out / "teams.csv").open("x") as stream:
        rows = [dict(block=g["block"], seed=g["seed"], rotation=g["rotation"], **t) for g in games for t in g["teams"]]
        writer = csv.DictWriter(stream, fieldnames=rows[0].keys())
        writer.writeheader()
        writer.writerows(rows)
    print(f"FINISH {summary['winner']} {summary['delta']:+.2f} {summary['ci95']}", flush=True)


if __name__ == "__main__":
    main()

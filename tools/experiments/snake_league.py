"""Compare move-selection profiles in simultaneous 600-bot Rust matches."""

import argparse
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
from itertools import product
import json
from pathlib import Path
from random import Random
from statistics import mean, quantiles
import subprocess
from time import perf_counter

from large_snake_strategies import BASELINE, ROSTER, SCENARIOS, TUNING, VALUES, paired_interval


PLAYERS = 600
CONTEXTS = tuple(product((4, 16), SCENARIOS))


def profiles():
    result = {}
    for name in (BASELINE, "rust-guard", "rust-risk", "rust-grazer", "rust-frontier"):
        bot = ROSTER[name]
        result[name] = {**bot.strategy.model_dump(), "depth": bot.depth, "width": bot.width}
    for name, (depth, width, reward, mobility) in TUNING.items():
        if name in {"reward18", "depth7-mobility025"}:
            continue
        result[name] = {
            **result[BASELINE], "depth": depth, "width": width,
            "reward_weight": reward, "mobility_weight": mobility,
        }
    for mode in ("safe", "greedy", "balanced"):
        result[f"{mode}-1"] = {
            **result[BASELINE], "mode": mode, "depth": 1, "width": 1, "reward_weight": 1.0,
        }
    return result


def play(binary, seed, turns, food_per_player, scenario, candidates, rotation=None):
    if PLAYERS % len(candidates):
        raise ValueError("The roster must divide evenly into the lobby")
    names = [name for name in candidates for _ in range(PLAYERS // len(candidates))]
    Random(seed ^ 31719).shuffle(names)
    seats = [f"bot-{seat:03}" for seat in range(PLAYERS)]
    if rotation is not None:
        names = [rotation.get(name, name) for name in names]
    assignments = dict(zip(seats, names, strict=True))
    initial, next_reward = map(VALUES.__getitem__, scenario)
    config = {
        "match_id": f"league-{seed}", "seed": seed, "turns": turns, "participants": seats,
        "options": {
            "layout": "sparse", "size": [300, 300, 90], "food": food_per_player * PLAYERS,
            "rules": {
                "regular_reward": 3, "premium_reward": initial,
                "collision_penalty": 5, "respawn_delay": 3,
            },
            "schedule": [{"effective_tick": turns // 2, "changes": {"premium_reward": next_reward}}]
            if initial != next_reward else [],
        },
    }
    request = {"config": config, "profiles": [candidates[name] for name in names]}
    started = perf_counter()
    proc = subprocess.run(
        [str(binary)], input=json.dumps(request) + "\n", text=True, capture_output=True,
        timeout=120,
    )
    if proc.returncode:
        raise RuntimeError(f"Match {seed} failed: {proc.stderr.strip()}")
    match = json.loads(proc.stdout)
    if {r["name"] for r in match["standings"]} != set(seats) or match["turns"] != turns:
        raise RuntimeError(f"Incomplete lobby on seed {seed}")
    if match["budget_hits"]:
        raise RuntimeError(f"Planner time budget reached on seed {seed}")
    for row in match["standings"]:
        row["profile"] = assignments[row["name"]]
    match.update(food_per_player=food_per_player, scenario=scenario, seconds=perf_counter() - started)
    return match


def confidence(by_context):
    rng = Random(9348)
    means = [mean(value for values in by_context.values()
                  for value in rng.choices(values, k=len(values))) for _ in range(4000)]
    cutoffs = quantiles(means, n=40)
    return [cutoffs[0], cutoffs[-1]]


def summarize(matches, candidates):
    totals = defaultdict(Counter)
    deltas = {name: defaultdict(list) for name in candidates}
    for match in matches:
        standings = match["standings"]
        points_counts = Counter(row["points"] for row in standings)
        ranks, higher = {}, 0
        for points, count in sorted(points_counts.items(), reverse=True):
            ranks[points] = higher + (count + 1) / 2
            higher += count
        best = max(points_counts)
        match_sums = Counter()
        for row in standings:
            name = row["profile"]
            match_sums[name] += row["points"]
            totals[name].update(points=row["points"], collisions=row["collisions"],
                                rank=ranks[row["points"]], entries=1,
                                premium_picks=row["premium_picks"])
            if row["points"] == best:
                totals[name]["wins"] += 1 / points_counts[best]
        context = f'{match["food_per_player"]}-{match["scenario"]}'
        for name in candidates:
            delta = (match_sums[name] - match_sums[BASELINE]) / (PLAYERS // len(candidates))
            deltas[name][context].append(delta)
            totals[name]["lobbies_ahead_of_base"] += delta > 0
        leading_sum = max(match_sums.values())
        leaders = [name for name in candidates if match_sums[name] == leading_sum]
        for name in leaders:
            totals[name]["best_profile_lobbies"] += 1 / len(leaders)
    ranking = []
    for name, values in totals.items():
        entries = values["entries"]
        ranking.append({
            "profile": name,
            "entries": entries,
            "points": values["points"],
            "points_per_bot": values["points"] / entries,
            "mean_place": values["rank"] / entries,
            "collisions_per_bot": values["collisions"] / entries,
            "premium_picks_per_bot": values["premium_picks"] / entries,
            "wins": values["wins"],
            "best_profile_lobbies": values["best_profile_lobbies"],
            "lobbies_ahead_of_base": values["lobbies_ahead_of_base"],
            "delta": (values["points"] - totals[BASELINE]["points"]) / entries,
            "ci95": confidence(deltas[name]),
            "delta_by_context": {context: mean(rows) for context, rows in sorted(deltas[name].items())},
        })
    return sorted(ranking, key=lambda x: -x["points"])


def run_stage(pool, args, seeds, candidates):
    started = perf_counter()
    futures = {
        pool.submit(play, args.binary, seed, args.turns, *CONTEXTS[index % len(CONTEXTS)], candidates): seed
        for index, seed in enumerate(seeds)
    }
    matches = []
    for job in as_completed(futures):
        matches.append(job.result())
        if len(matches) % 4 == 0:
            print(f"{len(matches)}/{len(seeds)} full lobbies", flush=True)
    matches.sort(key=lambda match: match["seed"])
    return {"seconds": perf_counter() - started, "ranking": summarize(matches, candidates), "matches": matches}


def confirm(pool, args, candidates):
    source = json.loads(args.confirm.read_text())
    leaders = [row["profile"] for row in source["holdout"]["ranking"] if row["profile"] != BASELINE]
    finalists = [BASELINE, *leaders[:3]]
    previous_seeds = {match["seed"] for stage in ("selection", "holdout") for match in source[stage]["matches"]}
    seeds = range(args.start, args.start + args.holdout)
    if previous_seeds.intersection(seeds):
        raise ValueError("Seat rotation requires fresh map seeds")
    started = perf_counter()
    jobs = {}
    for index, seed in enumerate(seeds):
        for offset in range(len(finalists)):
            rotated = finalists[offset:] + finalists[:offset]
            rotation = dict(zip(finalists, rotated, strict=True))
            job = pool.submit(play, args.binary, seed, args.turns, *CONTEXTS[index % len(CONTEXTS)],
                              candidates, rotation)
            jobs[job] = offset
    by_seed = defaultdict(list)
    for job in as_completed(jobs):
        match = job.result()
        match["rotation"] = jobs[job]
        by_seed[match["seed"]].append(match)
        completed = sum(map(len, by_seed.values()))
        if completed % 4 == 0:
            print(f"{completed}/{len(jobs)} seat-rotation lobbies", flush=True)

    scores = defaultdict(list)
    for seed, mirrors in sorted(by_seed.items()):
        if len({match["fingerprint"] for match in mirrors}) != 1:
            raise RuntimeError(f"Different worlds across rotations on {seed}")
        seats = defaultdict(set)
        points = defaultdict(list)
        for match in mirrors:
            for entry in match["standings"]:
                name = entry["profile"]
                if name in finalists:
                    seats[name].add(entry["name"])
                    points[name].append(entry["points"])
        if any(seats[name] != seats[BASELINE] for name in finalists):
            raise RuntimeError(f"Unequal starting seats across rotations on {seed}")
        for name in finalists:
            scores[name].append(mean(points[name]))
    ranking = []
    for name in finalists:
        deltas = [score - base for score, base in zip(scores[name], scores[BASELINE], strict=True)]
        ranking.append({"profile": name, "points_per_bot": mean(scores[name]), "delta": mean(deltas),
                        "ci95": paired_interval(deltas), "seeds_ahead": sum(d > 0 for d in deltas)})
    matches = [match for seed in sorted(by_seed) for match in sorted(by_seed[seed], key=lambda m: m["rotation"])]
    return {"seconds": perf_counter() - started, "finalists": finalists,
            "ranking": sorted(ranking, key=lambda x: -x["points_per_bot"]), "matches": matches}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--start", type=int, default=25100)
    parser.add_argument("--selection", type=int, default=16)
    parser.add_argument("--holdout", type=int, default=48)
    parser.add_argument("--turns", type=int, default=180)
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--confirm", type=Path, help="Rotate starting seats of the base and leaders from this report")
    args = parser.parse_args()
    if min(args.selection, args.holdout, args.workers) < 1 or args.turns < 2:
        parser.error("Use positive sample sizes and workers, and at least two turns")
    candidates = profiles()
    report = {"players": PLAYERS, "board": [300, 300, 90], "turns": args.turns, "profiles": candidates}
    args.out.parent.mkdir(parents=True, exist_ok=True)
    next_seed = args.start
    with ThreadPoolExecutor(max_workers=args.workers) as pool:
        if args.confirm:
            report["confirmation"] = confirm(pool, args, candidates)
            args.out.write_text(json.dumps(report, indent=2) + "\n")
            return
        for stage, count in (("selection", args.selection), ("holdout", args.holdout)):
            report[stage] = run_stage(pool, args, range(next_seed, next_seed + count), candidates)
            next_seed += count
            args.out.write_text(json.dumps(report, indent=2) + "\n")
            result = report[stage]
            print(f"{stage}: {result['ranking'][0]['profile']} in {result['seconds']:.1f} s", flush=True)


if __name__ == "__main__":
    main()

"""Compare move-selection profiles on paired seeds in the 300×300×90 Rust arena."""

import argparse
from concurrent.futures import ProcessPoolExecutor
from itertools import product
import json
from pathlib import Path
from random import Random
from statistics import mean, quantiles
from time import perf_counter

from online_reward_model import RewardModel, RustArena, VALUES, searched_move
from game_bot.arena import ArenaRules
from game_bot.domain import RuleEstimate, Strategy, choose_move
from game_bot.live_bot import roster
from game_bot.rust_planner import RustPlanner


SCENARIOS = ("AA", "BB", "AB", "BA")
BASELINE = "rust-depth"
PROFILES = (
    BASELINE, "rust-depth-width24", "rust-guard", "rust-risk", "rust-grazer",
    "rust-frontier", "safe", "greedy", "balanced",
)
ROSTER = roster(mixed=True)
# Depth, width, reward weight, mobility weight. The search budget and collision
# weight stay at rust-depth defaults across the sweep.
TUNING = {
    "depth4": (4, 32, 1.3, 0.5),
    "depth5": (5, 32, 1.3, 0.5),
    "depth7": (7, 32, 1.3, 0.5),
    "depth8": (8, 32, 1.3, 0.5),
    "width16": (6, 16, 1.3, 0.5),
    "rust-depth-width24": (6, 24, 1.3, 0.5),
    "width40": (6, 40, 1.3, 0.5),
    "mobility0": (6, 32, 1.3, 0.0),
    "mobility025": (6, 32, 1.3, 0.25),
    "mobility09": (6, 32, 1.3, 0.9),
    "mobility15": (6, 32, 1.3, 1.5),
    "reward09": (6, 32, 0.9, 0.5),
    "reward18": (6, 32, 1.8, 0.5),
    "reward26": (6, 32, 2.6, 0.5),
    "depth7-width24": (7, 24, 1.3, 0.5),
    "depth8-width40": (8, 40, 1.3, 0.5),
    "depth7-mobility025": (7, 32, 1.3, 0.25),
    "depth7-mobility09": (7, 32, 1.3, 0.9),
}


def play(job):
    arena_bin, analyst_bin, seed, scenario, name, turns = job
    initial, next_reward = map(VALUES.__getitem__, scenario)
    rules = ArenaRules()
    model = RewardModel(initial, confirmations=1)
    if name in ("safe", "greedy", "balanced"):
        strategy = Strategy(mode=name)
        planner = None
    elif name in TUNING:
        depth, width, reward, mobility = TUNING[name]
        profile = ROSTER[BASELINE]
        strategy = profile.strategy.model_copy(update={"reward_weight": reward, "mobility_weight": mobility})
        planner = RustPlanner(analyst_bin, depth, width, profile.search_ms)
    else:
        profile = ROSTER[name]
        strategy = profile.strategy
        planner = RustPlanner(analyst_bin, profile.depth, profile.width, profile.search_ms)

    arena = RustArena(arena_bin, f"strategies-{seed}-{scenario}", seed, turns, initial, next_reward)
    try:
        by_reward = {
            value: strategy.model_copy(update={
                "rule_estimates": (RuleEstimate(rule="premium_reward", value=value),),
            })
            for value in range(1, 21)
        }
        for tick in range(turns):
            observation = arena.observe()
            current = by_reward[model.value]
            if planner:
                action = searched_move(planner, rules, observation, current)
            else:
                action, _ = choose_move(rules, observation, current)
            outcome = arena.advance(action)
            model.observe(observation.state, action, outcome, tick)

        if not arena.frame.get("finished") or arena.frame["tick"] != turns:
            raise RuntimeError(f"Incomplete match for {seed}, {scenario}, {name}")
        final = arena.frame["state"]
        return {
            "seed": seed, "scenario": scenario, "profile": name,
            "points": final["points"], "collisions": final["collisions"],
            "fingerprint": arena.frame["fingerprint"],
            "planner_failures": planner.failures if planner else 0,
        }
    finally:
        if planner:
            planner.close()
        arena.close()


def paired_interval(deltas_by_seed):
    rng = Random(9348)
    means = [mean(rng.choices(deltas_by_seed, k=len(deltas_by_seed))) for _ in range(5000)]
    cutoffs = quantiles(means, n=40)
    return [cutoffs[0], cutoffs[-1]]


def summarize(rows, seeds, profiles, reference):
    matches = {(r["seed"], r["scenario"], r["profile"]): r for r in rows}
    keys = list(product(seeds, SCENARIOS))
    for seed, scenario in keys:
        fingerprints = {matches[seed, scenario, name]["fingerprint"] for name in profiles}
        if len(fingerprints) != 1:
            raise RuntimeError(f"Different starting worlds on {seed}, {scenario}")

    result = []
    for name in profiles:
        sample = [matches[seed, scenario, name] for seed, scenario in keys]
        deltas = {
            (seed, scenario): matches[seed, scenario, name]["points"]
            - matches[seed, scenario, reference]["points"] for seed, scenario in keys
        }
        delta_by_seed = [mean(deltas[seed, scenario] for scenario in SCENARIOS) for seed in seeds]
        result.append({
            "profile": name,
            "total_points": sum(r["points"] for r in sample),
            "mean_points": mean(r["points"] for r in sample),
            "collisions": sum(r["collisions"] for r in sample),
            "delta": mean(deltas.values()),
            "ci95": paired_interval(delta_by_seed),
            "wins_ties_losses": [sum(d > 0 for d in deltas.values()), sum(d == 0 for d in deltas.values()),
                                sum(d < 0 for d in deltas.values())],
            "by_scenario": {scenario: mean(matches[seed, scenario, name]["points"] for seed in seeds)
                            for scenario in SCENARIOS},
        })
    return sorted(result, key=lambda row: -row["total_points"])


def run_stage(pool, args, seeds, profiles):
    matches_per_seed = len(SCENARIOS) * len(profiles)
    jobs = product(
        (args.arena_bin,), (args.analyst_bin,), seeds, SCENARIOS, profiles, (args.turns,),
    )
    staged_at = perf_counter()
    rows = []
    for row in pool.map(play, jobs, chunksize=4):
        if row["planner_failures"]:
            print(f"Retrying {row['seed']} {row['scenario']} {row['profile']} once", flush=True)
            row = play((args.arena_bin, args.analyst_bin, row["seed"], row["scenario"], row["profile"], args.turns))
            if row["planner_failures"]:
                raise RuntimeError(f"Repeated planner failure: {row}")
        rows.append(row)
        if len(rows) % (matches_per_seed * 8) == 0:
            print(f"{len(rows)}/{len(seeds) * matches_per_seed} matches", flush=True)
    return rows, perf_counter() - staged_at


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arena-bin", type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--analyst-bin", type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--start", type=int, default=22400)
    parser.add_argument("--selection", type=int, default=32)
    parser.add_argument("--holdout", type=int, default=96)
    parser.add_argument("--turns", type=int, default=180)
    parser.add_argument("--workers", type=int, default=6)
    parser.add_argument("--tune", action="store_true", help="Sweep rust-depth settings")
    parser.add_argument("--finalists", type=int, default=3, help="Tuned variants to retest with the base")
    args = parser.parse_args()
    if min(args.selection, args.holdout, args.workers, args.finalists) < 1 or args.turns < 2:
        parser.error("Use positive sample sizes and workers, and at least two turns")
    report = {"turns": args.turns, "board": [300, 300, 90], "participants": 24}
    profiles = (BASELINE, *TUNING) if args.tune else PROFILES
    if args.tune:
        report["tuning_columns"] = ["depth", "width", "reward_weight", "mobility_weight"]
        report["tuning"] = TUNING
    args.out.parent.mkdir(parents=True, exist_ok=True)
    stage_start = args.start
    with ProcessPoolExecutor(max_workers=args.workers) as pool:
        for stage, count in (("selection", args.selection), ("holdout", args.holdout)):
            seeds = list(range(stage_start, stage_start + count))
            rows, seconds = run_stage(pool, args, seeds, profiles)
            ranking = summarize(rows, seeds, profiles, BASELINE)
            if stage == "selection":
                report["selected"] = ranking[0]["profile"]
            report[stage] = {
                "seeds": seeds, "seconds": seconds, "ranking": ranking, "matches": rows,
            }
            if stage == "holdout":
                report[stage]["vs_selected"] = summarize(rows, seeds, profiles, report["selected"])
            args.out.write_text(json.dumps(report, indent=2) + "\n")
            print(f"{stage}: {ranking[0]['profile']} after {seconds:.1f} s", flush=True)
            if args.tune and stage == "selection":
                finalists = [row["profile"] for row in ranking if row["profile"] != BASELINE]
                profiles = (BASELINE, *finalists[:args.finalists])
            stage_start += count


if __name__ == "__main__":
    main()

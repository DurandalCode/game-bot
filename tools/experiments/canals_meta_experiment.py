import argparse
from collections import Counter, deque
from concurrent.futures import ProcessPoolExecutor
from copy import deepcopy
from functools import partial
from pathlib import Path
from statistics import mean, median
import json
import time

from game_bot.datssol.arena import Arena, neighbors
from game_bot.datssol.meta import deterministic_review, review_case, verify
from game_bot.datssol.planner import Contract, LEGACY, NAMES, candidates


PLAYER = "meta-fixed"
STYLES = ("base", "harvest", "service")
PROFILES = tuple(f"{style}-{mode}" for style in STYLES for mode in ("fixed", "adaptive"))
CHALLENGES = {
    "stable": ("base-fixed", "harvest-fixed", "service-fixed"),
    "changing": ("base-fixed", "base-adaptive", "harvest-adaptive"),
}
BUDGETS = (12, 24, 48)
TURNS = 180


def strategies_for(initial, player_style):
    strategies = {name: deepcopy(initial) for name in NAMES}
    for name in LEGACY:
        strategies[name]["weights"].update(LEGACY[name][2])
    if player_style != "base":
        source = {"harvest": "canals-orchard", "service": "canals-sentry"}[player_style]
        strategies[PLAYER]["weights"].update(LEGACY[source][2])
    return strategies


def ledger_bonus(option, land, estimates):
    if option["plan"]["action"] != "link":
        return 0
    return .5 * max((estimates[f"{land[p][0]}_yield"]
                    for p in neighbors(tuple(option["plan"]["at"])) if p in land), default=0)


def run_match(job, initial):
    scenario, seed, profile = job
    style, mode = profile.split("-")
    arena = Arena(seed, NAMES, TURNS, shifts=scenario == "changing")
    strategies = strategies_for(initial, style)
    contracts = {name: Contract() for name in NAMES}
    history = deque(maxlen=150)
    observed = set()
    observed_disagreements = set()
    changes = []
    charge_refusals = 0
    started = time.perf_counter()
    for tick in range(TURNS):
        arena.start_tick(tick)
        plans = {}
        for name in NAMES:
            view = arena.snapshot(name)
            relays, _ = contracts[name].parse(view, name, arena.land)
            strategy = strategies[name]
            if name == PLAYER:
                history.extend(view["ledger"])
                for entry in view["ledger"]:
                    key = entry["key"]
                    if key in initial["estimates"] and entry["value"] != initial["estimates"][key]:
                        observed_disagreements.add(key)
                case, proof = review_case(history, strategy["estimates"], tick)
                observed.update(proof)
                if mode == "adaptive" and proof:
                    patch, _ = verify(deterministic_review(case), case, proof, history, tick)
                    strategy["estimates"].update(patch)
                    changes.extend({
                        "tick": tick, "field": key, "value": value,
                        "correct_at_application": value == arena.rules[key],
                        "evidence_ids": [row["id"] for row in case["evidence"].values() if row["key"] == key],
                    } for key, value in patch.items())
            options = candidates(name, view, arena.land, relays, strategy)
            if name == "canals-ledger":
                options.sort(key=lambda row: row["utility"] +
                             ledger_bonus(row, arena.land, strategy["estimates"]), reverse=True)
            plan = options[0]["plan"]
            if not arena.validate(name, plan):
                raise ValueError(f"Invalid plan for {name} at tick {tick}: {plan}")
            plans[name] = plan
        arena.settle(plans)
        charge_refusals += sum(row["key"] == "link_refused" for row in arena.ledger[PLAYER])
    return {
        "scenario": scenario, "seed": seed, "profile": profile, "home": arena.home[PLAYER],
        "points": arena.points[PLAYER],
        "rank": 1 + sum(score > arena.points[PLAYER] for score in arena.points.values()),
        "detected_changes": sorted(observed), "observed_disagreements": sorted(observed_disagreements),
        "revisions": changes, "charge_refusals": charge_refusals,
        "round_wall_s": time.perf_counter() - started,
    }


def measured_schedule(method, budget, seeds, scenario, bank):
    spent = []
    stages = []

    def spend(profiles, seed_slice):
        spent.extend((profile, seed) for seed in seed_slice for profile in profiles)
        stages.append(len(spent))

    def rank(profiles, paired_seeds):
        return sorted(profiles, key=lambda p: (-mean(bank[scenario, s, p]["points"] for s in paired_seeds),
                                              PROFILES.index(p)))

    if method == "uniform":
        paired = seeds[:budget // len(PROFILES)]
        spend(PROFILES, paired)
        selected = rank(PROFILES, paired)[0]
    elif method == "diagnostic":
        pilot = seeds[:3]
        spend(("base-fixed",), pilot)
        confirmed_change = any(bank[scenario, seed, "base-fixed"]["detected_changes"] for seed in pilot)
        shortlist = CHALLENGES["changing" if confirmed_change else "stable"]
        paired = seeds[3:3 + (budget - 3) // len(shortlist)]
        spend(shortlist, paired)
        selected = rank(shortlist, paired)[0]
    elif method == "economic_shortlist":
        shortlist = CHALLENGES["changing"]
        paired = seeds[:budget // len(shortlist)]
        spend(shortlist, paired)
        selected = rank(shortlist, paired)[0]
    else:
        first_count = budget // 12
        first = seeds[:first_count]
        second = seeds[first_count:first_count + (budget - first_count * len(PROFILES)) // 3]
        spend(PROFILES, first)
        shortlist = rank(PROFILES, first)[:3]
        spend(shortlist, second)
        selected = rank(shortlist, first + second)[0]

    assert len(spent) == budget and len(set(spent)) == budget
    return {"selected": selected, "matches_spent": budget, "checkpoints": stages, "training_matches": spent}


def evaluate(path, cache, source, runs):
    initial = json.loads((source / "examples" / "datssol-strategy.json").read_text())
    scenarios = ("stable", "changing")
    training = [list(range(1001 + 20 * idx, 1019 + 20 * idx)) for idx in range(runs)]
    final_seeds = list(range(2001, 2025))
    jobs = [(scenario, seed, profile) for scenario in scenarios
            for seed in [item for block in training for item in block] + final_seeds
            for profile in PROFILES]
    if cache.exists():
        records = json.loads(cache.read_text())
        assert {(r["scenario"], r["seed"], r["profile"]) for r in records} == set(jobs)
    else:
        with ProcessPoolExecutor(max_workers=8) as pool:
            records = list(pool.map(partial(run_match, initial=initial), jobs, chunksize=4))
        cache.write_text(json.dumps(records, ensure_ascii=False))
    bank = {(r["scenario"], r["seed"], r["profile"]): r for r in records}
    for seed in training[0] + final_seeds:
        for style in STYLES:
            assert bank["stable", seed, f"{style}-fixed"]["points"] == bank["stable", seed, f"{style}-adaptive"]["points"]
    assert not any(r["revisions"] for r in records if r["scenario"] == "stable")
    assert all(c["correct_at_application"] for r in records for c in r["revisions"])
    assert all(len({tuple(bank[scenario, seed, p]["home"]) for p in PROFILES}) == 1
               for scenario, seed, _ in jobs)
    heldout = {
        scenario: {
            profile: {seed: bank[scenario, seed, profile] for seed in final_seeds}
            for profile in PROFILES
        }
        for scenario in scenarios
    }
    output = {"turns_per_match": TURNS, "training_blocks": training,
              "final_seeds": final_seeds, "simulated_matches": len(records), "scenarios": {}}
    for scenario in scenarios:
        points = {p: mean(r["points"] for r in heldout[scenario][p].values()) for p in PROFILES}
        best = max(points, key=points.get)
        grouped = {}
        for budget in BUDGETS:
            result = {}
            for method in ("uniform", "diagnostic", "halving", "economic_shortlist"):
                choices = [measured_schedule(method, budget, seeds, scenario, bank) for seeds in training]
                final_rows = [r for c in choices for r in heldout[scenario][c["selected"]].values()]
                final_points = mean(r["points"] for r in final_rows)
                result[method] = {
                    "final_mean_points": final_points, "gap_to_best_in_library": points[best] - final_points,
                    "selections": Counter(c["selected"] for c in choices),
                    "training_match_wall_s_median": median(
                        bank[scenario, s, p]["round_wall_s"] for c in choices for p, s in c["training_matches"]),
                    "checkpoints_in_matches": choices[0]["checkpoints"],
                    "training": choices,
                    "holdout_mean_charge_refusals": mean(r["charge_refusals"] for r in final_rows),
                    "holdout_mean_patches": mean(len(r["revisions"]) for r in final_rows),
                }
                print(scenario, budget, method, round(final_points, 1),
                      round(points[best] - final_points, 1), dict(result[method]["selections"]), flush=True)
            grouped[budget] = result
        output["scenarios"][scenario] = {"heldout_profile_points": points, "best_heldout_profile": best,
                                         "by_budget": grouped}
    path.write_text(json.dumps(output, indent=2, ensure_ascii=False) + "\n")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--source", type=Path, default=Path("work/canals/game-bot"))
    parser.add_argument("--runs", type=int, default=6)
    args = parser.parse_args()
    evaluate(args.out, args.cache, args.source, args.runs)


if __name__ == "__main__":
    main()

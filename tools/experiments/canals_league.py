"""Measure score strategies in simultaneous 600-player Canals matches."""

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


PLAYERS = 600
PROFILES = (
    "harvest", "sentry", "raider", "survey", "clay", "chalk2",
    "chalk4", "chalk6", "chalk8", "adaptive", "clay-raid", "chalk-raid",
)
CONTEXTS = tuple(product(((100, 96), (160, 144)), (False, True)))
SHIFT_CONTEXTS = tuple(product(((100, 96), (160, 144)), (
    "standard", "early-chalk", "late-chalk", "clay-first",
)))
TERRAFORM_PROFILES = (
    "harvest", "sentry", "raider", "survey", "adaptive", "chalk8",
    "terraform", "bonus", "network", "terraform-raid", "lair", "lair-raid",
)


def shift_schedule(seed, regime):
    rng = Random(seed ^ 7211)
    if regime == "early-chalk":
        shifts = ((14, 1, 7), (98, 8, 2))
    elif regime == "late-chalk":
        shifts = ((64, 1, 7), (144, 8, 2))
    elif regime == "clay-first":
        shifts = ((32, 8, 2), (128, 1, 7))
    else:
        raise ValueError(f"Unknown shift regime: {regime}")
    schedule = {
        tick + rng.randint(-3, 3): {"clay_yield": clay, "chalk_yield": chalk}
        for tick, clay, chalk in shifts
    }
    schedule[78 + rng.randint(-3, 3)] = {"link_cost": 7}
    schedule.setdefault(100 + rng.randint(-2, 2), {}).update(contract=2)
    return schedule


def play(binary, seed, size, shifts, turns, params, regime=None, terraform=False):
    roster = TERRAFORM_PROFILES if terraform else PROFILES
    profiles = list(roster) * (PLAYERS // len(roster))
    Random(seed ^ 2581).shuffle(profiles)
    request = {
        "seed": seed, "width": size[0], "height": size[1],
        "shifts": shifts, "turns": turns, "params": params, "profiles": profiles,
    }
    if terraform:
        request["terraform"] = regime
    elif regime is not None and regime != "standard":
        request["schedule"] = shift_schedule(seed, regime)
    completed = subprocess.run(
        [str(binary)], input=json.dumps(request) + "\n", text=True,
        capture_output=True, check=True, timeout=90,
    )
    match = json.loads(completed.stdout)
    if len(match["points"]) != PLAYERS or len({tuple(p) for p in match["homes"]}) != PLAYERS:
        raise RuntimeError(f"Incomplete 600-seat match on seed {seed}")
    if match["turns"] != turns or match["invalid"]:
        raise RuntimeError(f"Unfinished match or invalid plan on seed {seed}: {match['invalid']}")
    match["profiles"] = profiles
    if regime is not None:
        match["regime"] = regime
    return match


def ci95(groups):
    rng = Random(9348)
    means = [mean(x for values in groups.values() for x in rng.choices(values, k=len(values)))
             for _ in range(4000)]
    limits = quantiles(means, n=40)
    return [limits[0], limits[-1]]


def ranking(matches):
    groups = defaultdict(lambda: defaultdict(list))
    totals = Counter()
    tournament = Counter()
    profiles = sorted(set(matches[0]["profiles"]))
    for match in matches:
        scores = Counter()
        places = Counter(match["points"])
        awards, place = {}, 1
        for points, ties in sorted(places.items(), reverse=True):
            podium = (150, 114, 89, 69, 58, 50)
            awards[points] = (
                (podium[place - 1] if place <= len(podium) else max(1, 51 - place))
                if points > 0 else 0
            )
            place += ties
        for profile, points in zip(match["profiles"], match["points"], strict=True):
            scores[profile] += points
            tournament[profile] += awards[points]
        for profile in profiles:
            groups[profile][(*match["size"], match.get("regime", match["shifts"]))].append(
                (scores[profile] - scores["harvest"]) / (PLAYERS // len(profiles)),
            )
        totals.update(scores)
    games = len(matches) * (PLAYERS // len(profiles))
    return [
        {"profile": profile, "points": value, "mean": value / games,
         "tournament_mean": tournament[profile] / games,
         "delta": (value - totals["harvest"]) / games, "ci95": ci95(groups[profile])}
        for profile, value in totals.most_common()
    ]


def run_stage(pool, args, seeds, params):
    start = perf_counter()
    contexts = [(size, True, regime) for size, regime in SHIFT_CONTEXTS] if args.shifts_only else [
        (size, shifts, None) for size, shifts in CONTEXTS
    ]
    if args.terraform:
        contexts = [(size, False, version) for size, version in product(
            ((100, 96), (160, 144)), ("early", "late"),
        )]
    jobs = []
    for i, seed in enumerate(seeds):
        size, shifts, regime = contexts[i % len(contexts)]
        jobs.append(pool.submit(play, args.binary, seed, size, shifts, args.turns, params, regime, args.terraform))
    matches = []
    for job in as_completed(jobs):
        matches.append(job.result())
        if len(matches) % 4 == 0:
            print(f"{len(matches)}/{len(seeds)} full lobbies", flush=True)
    matches.sort(key=lambda m: m["seed"])
    groups = defaultdict(list)
    for match in matches:
        key = match.get("regime", "shifting" if match["shifts"] else "stable")
        groups[key].append(match)
    by_regime = {key: ranking(group) for key, group in groups.items()}
    return {"seconds": perf_counter() - start, "matches": matches, "ranking": ranking(matches),
            "by_regime": by_regime}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--params", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--start", type=int, default=32100)
    parser.add_argument("--turns", type=int, default=180)
    parser.add_argument("--selection", type=int, default=16)
    parser.add_argument("--holdout", type=int, default=48)
    parser.add_argument("--workers", type=int, default=6)
    parser.add_argument("--shifts-only", action="store_true", help="Compare four changing schedules")
    parser.add_argument("--terraform", action="store_true", help="Compare DatsSol scoring on the Canals board")
    args = parser.parse_args()
    if min(args.turns, args.selection, args.holdout, args.workers) < 1:
        parser.error("Use positive sample sizes, turns and workers")
    if args.shifts_only and args.turns < 148:
        parser.error("The shifting schedules need at least 148 turns")
    if args.shifts_only and args.terraform:
        parser.error("Choose either Canals income shifts or DatsSol scoring")
    params = json.loads(args.params.read_text())
    report = {"players": PLAYERS, "turns": args.turns, "mode": "terraform" if args.terraform else "canals",
              "profiles": TERRAFORM_PROFILES if args.terraform else PROFILES, "params": params}
    args.out.parent.mkdir(parents=True, exist_ok=True)
    seed = args.start
    with ThreadPoolExecutor(max_workers=args.workers) as pool:
        for stage, count in (("selection", args.selection), ("holdout", args.holdout)):
            report[stage] = run_stage(pool, args, range(seed, seed + count), params)
            seed += count
            args.out.write_text(json.dumps(report, indent=2) + "\n")
            top = report[stage]["ranking"][0]["profile"]
            print(f"{stage}: {top} after {report[stage]['seconds']:.1f} s", flush=True)


if __name__ == "__main__":
    main()

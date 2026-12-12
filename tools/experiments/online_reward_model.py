"""Compare online reward inference with the same Rust planner in all arms."""

import argparse
from concurrent.futures import ProcessPoolExecutor
from itertools import product
import json
from pathlib import Path
from random import Random
from statistics import mean, median
import subprocess
import sys
from time import perf_counter

from game_bot.arena import Arena, ArenaRules, DIRECTIONS, OPPONENTS, destination, distance
from game_bot.arena_config import RulePatch, RuleSet, ScheduledRules
from game_bot.domain import Observation, RuleEstimate, Strategy, choose_move
from game_bot.rust_planner import RustPlanner

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "components/rule-detector"))
from detect import ConfirmedTurn, food_pickup


VALUES = {"A": 2, "B": 12}
ARMS = ("fixed", "first", "two", "rivals", "probe", "hybrid", "oracle")
PREMIUM_KIND = 5


class RewardModel:
    def __init__(self, value, confirmations):
        self.value = value
        self.confirmations = confirmations
        self.pending = None
        self.count = 0
        self.last_pickup = None

    def observe(self, observation, action, outcome, tick):
        pickup = food_pickup(ConfirmedTurn("local", "player", tick, action, observation, outcome))
        if pickup is None or pickup[0] != PREMIUM_KIND or not 1 <= pickup[1] <= 20:
            return False
        return self.record(pickup[1], tick)

    def record(self, reward, tick):
        self.last_pickup = tick
        if reward == self.value:
            self.pending = None
            self.count = 0
            return False
        self.count = self.count + 1 if self.pending == reward else 1
        self.pending = reward
        if self.count < self.confirmations:
            return False
        self.value = reward
        self.pending = None
        self.count = 0
        return True

    def probe(self, tick, observation, normal_action):
        state = observation.state
        if self.value >= 8 or not state["body"] or tick - (self.last_pickup or 0) < 24:
            return None
        if state["turns_remaining"] <= 12 or normal_action == "wait":
            return None
        head, size = state["body"][0], state["size"]
        wrap = state["public_rules"]["horizontal_wrap"]
        nearby = [item["position"] for item in state["food"] if item["kind"] == PREMIUM_KIND]
        if not nearby:
            return None
        target = min(nearby, key=lambda cell: (distance(head, cell, size, wrap), cell))
        current_distance = distance(head, target, size, wrap)
        normal_next = destination(head, DIRECTIONS[normal_action], size, wrap)
        if current_distance > 3 or distance(normal_next, target, size, wrap) < current_distance:
            return None
        return target


def strategy_for(value):
    return Strategy(reward_weight=1.3, rule_estimates=(RuleEstimate(rule="premium_reward", value=value),))


def searched_move(planner, rules, observation, strategy):
    fallback, candidates = choose_move(rules, observation, strategy)
    action = planner.plan(observation, strategy, fallback).action
    for candidate in candidates:
        if candidate["action"] == action and not candidate["fatal"]:
            return action
    return fallback


def rival_reward(before, after):
    """Infer a premium pickup only when both rival heads and the food were visible."""
    premium = {item["position"] for item in before["food"] if item["kind"] == PREMIUM_KIND}
    if not premium:
        return None
    rewards = set()
    size, wrap = before["size"], before["public_rules"]["horizontal_wrap"]
    for name, previous in before["opponents"].items():
        start, head = previous["head"], after["opponents"][name]["head"]
        if start is None or head not in premium or distance(start, head, size, wrap) != 1:
            continue
        delta = after["scores"][name] - before["scores"][name]
        if 1 <= delta <= 20:
            rewards.add(delta)
    return next(iter(rewards)) if len(rewards) == 1 else None


class RustArena:
    def __init__(self, binary, match_id, seed, turns, initial, next_reward):
        self.match_id = match_id
        self.process = subprocess.Popen([str(binary)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        text=True)
        self.send({"match_id": match_id, "seed": seed, "turns": turns,
                   "participants": ["player", *(f"rival-{i:02}" for i in range(1, 24))],
                   "options": {
                       "layout": "sparse", "size": [300, 300, 90],
                       "rules": {"regular_reward": 3, "premium_reward": initial,
                                 "collision_penalty": 5, "respawn_delay": 3},
                       "schedule": [{"effective_tick": turns // 2, "changes": {"premium_reward": next_reward}}]
                       if initial != next_reward else [],
                   }})
        self.frame = self.read()

    def send(self, value):
        self.process.stdin.write(json.dumps(value) + "\n")
        self.process.stdin.flush()

    def read(self):
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError(f"Rust arena stopped during {self.match_id}")
        frame = json.loads(line)
        for item in frame["state"]["food"]:
            item["position"] = tuple(item["position"])
        for rival in frame["state"]["opponents"].values():
            if rival["head"] is not None:
                rival["head"] = tuple(rival["head"])
        return frame

    def observe(self):
        return Observation(self.match_id, self.frame["tick"], self.frame["state"], self.frame.get("finished", False))

    def advance(self, action):
        self.send(action)
        self.frame = self.read()
        return self.frame["outcome"]

    def close(self):
        self.process.stdin.close()
        self.process.stdout.close()
        try:
            self.process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def play(job):
    binary, seed, scenario, arm, turns, wide, rust_arena_bin = job
    switch_tick = turns // 2
    initial, next_reward = map(VALUES.__getitem__, scenario)
    match_id = f"{seed}-{scenario}-{arm}"
    opponents = dict(OPPONENTS)
    if rust_arena_bin:
        arena = RustArena(rust_arena_bin, match_id, seed, turns, initial, next_reward)
    elif wide:
        opponents.update({f"extra-{i}": Strategy(mode=mode)
                          for i, mode in enumerate(("safe", "greedy", "balanced", "safe"))})
        seats = list(product((5, 26), (5, 26), (2, 5)))
        spawns = {name: seats[(i + seed) % len(seats)]
                  for i, name in enumerate(("player", *opponents))}
        arena = Arena(match_id, seed, turns, size=(32, 32, 8), spawns=spawns,
                      obstacle_count=180, food_count=64)
    else:
        arena = Arena(match_id, seed, turns, seat=seed % 4)
    if not rust_arena_bin:
        arena.rules = RuleSet(regular_reward=3, premium_reward=initial, collision_penalty=5, respawn_delay=3)
        arena.public_rules = arena.rules
        if initial != next_reward:
            arena.schedule_rules(ScheduledRules(
                effective_tick=switch_tick, changes=RulePatch(premium_reward=next_reward), visibility="hidden"
            ))
    rules = ArenaRules()
    model = RewardModel(initial, confirmations=2 if arm == "two" else 1)
    planner = RustPlanner(Path(binary), depth=6, width=24, budget_ms=28)
    strategies = {value: strategy_for(value) for value in range(1, 21)}
    revisions = []
    first_post_switch_pickup = None
    post_switch_points = probes = accurate = 0
    previous_observation = None
    started = perf_counter()
    try:
        for tick in range(turns):
            observation = arena.observe() if rust_arena_bin else arena.observe("player")
            if arm in ("rivals", "hybrid") and previous_observation is not None and model.last_pickup != tick - 1:
                reward = rival_reward(previous_observation, observation.state)
                if reward is not None and model.record(reward, tick - 1):
                    revisions.append({"tick": tick, "value": model.value, "source": "rival"})
            previous_observation = observation.state
            if arm == "oracle" and tick == switch_tick and initial != next_reward:
                model.value = next_reward
                revisions.append({"tick": tick, "value": model.value})
            true_reward = initial if tick < switch_tick else next_reward
            accurate += (model.value == true_reward) if tick >= switch_tick else 0
            chosen = searched_move(planner, rules, observation, strategies[model.value])
            target = model.probe(tick, observation, chosen) if arm in ("probe", "hybrid") else None
            if target is not None:
                alternative = searched_move(planner, rules, observation, strategies[8])
                if alternative != chosen and alternative in DIRECTIONS:
                    state = observation.state
                    head, size = state["body"][0], state["size"]
                    wrap = state["public_rules"]["horizontal_wrap"]
                    cell = destination(head, DIRECTIONS[alternative], size, wrap)
                    contested = any(
                        destination(tuple(opponent["head"]), delta, size, wrap) == cell
                        for opponent in state["opponents"].values() if opponent["head"] is not None
                        for delta in DIRECTIONS.values()
                    )
                    if not contested and distance(cell, target, size, wrap) < distance(head, target, size, wrap):
                        chosen = alternative
                        probes += 1
            if rust_arena_bin:
                outcome = arena.advance(chosen)
            else:
                world = arena.snapshot()
                actions = {name: choose_move(rules, arena.observe(name, world), strat)[0]
                           for name, strat in opponents.items()}
                outcome = arena.advance({**actions, "player": chosen})["player"]
            if arm not in ("fixed", "oracle") and model.observe(observation.state, chosen, outcome, tick):
                revisions.append({"tick": tick + 1, "value": model.value, "source": "own"})
            if tick >= switch_tick:
                if first_post_switch_pickup is None:
                    pickup = food_pickup(ConfirmedTurn("local", "player", tick, chosen, observation.state, outcome))
                    if pickup is not None and pickup[0] == PREMIUM_KIND:
                        first_post_switch_pickup = tick + 1
                post_switch_points += outcome["points_delta"]
    finally:
        planner.close()
        if rust_arena_bin:
            arena.close()
    if planner.failures:
        raise RuntimeError(f"{planner.failures} Rust planner failures in seed {seed} {scenario} {arm}")
    first_correct = next((row["tick"] for row in revisions
                          if switch_tick <= row["tick"] < turns and row["value"] == next_reward), None)
    final = arena.frame["state"] if rust_arena_bin else vars(arena.snakes["player"])
    if rust_arena_bin and not arena.frame.get("finished"):
        raise RuntimeError(f"Rust arena did not finish {match_id}")
    return {
        "seed": seed, "scenario": scenario, "arm": arm, "points": final["points"],
        "post_switch_points": post_switch_points, "collisions": final["collisions"],
        "fingerprint": arena.frame["fingerprint"] if rust_arena_bin else None,
        "probe_moves": probes, "revisions": revisions,
        "pickup_delay": None if first_post_switch_pickup is None else first_post_switch_pickup - switch_tick,
        "model_delay": None if first_correct is None else first_correct - switch_tick,
        "post_switch_accuracy": accurate / (turns - switch_tick),
        "seconds": round(perf_counter() - started, 4),
    }


def summarize(rows, seeds):
    result = {}
    for scenario, arm in product(("AA", "BB", "AB", "BA"), ARMS):
        selected = [row for row in rows if row["seed"] in seeds and row["scenario"] == scenario]
        by_arm = {name: {row["seed"]: row for row in selected if row["arm"] == name} for name in ARMS}
        sample = list(by_arm[arm].values())
        delta = [row["points"] - by_arm["fixed"][row["seed"]]["points"] for row in sample]
        delta_first = [row["points"] - by_arm["first"][row["seed"]]["points"] for row in sample]
        delays = [row["model_delay"] for row in sample if row["model_delay"] is not None]
        pickup_delays = [row["pickup_delay"] for row in sample if row["pickup_delay"] is not None]
        result.setdefault(scenario, {})[arm] = {
            "mean_points": round(mean(row["points"] for row in sample), 2),
            "delta_vs_fixed": round(mean(delta), 2),
            "delta_vs_first": round(mean(delta_first), 2),
            "wins_ties_losses": [sum(d > 0 for d in delta), delta.count(0), sum(d < 0 for d in delta)],
            "detected": len(delays), "total": len(sample),
            "median_detection_delay": median(delays) if delays else None,
            "median_pickup_delay": median(pickup_delays) if pickup_delays else None,
            "mean_post_switch_accuracy": round(mean(row["post_switch_accuracy"] for row in sample), 3),
            "mean_probe_moves": round(mean(row["probe_moves"] for row in sample), 2),
            "false_updates": sum(len(row["revisions"]) for row in sample) if scenario[0] == scenario[1] else None,
        }
    return result


def paired_results(reports):
    groups = {"small": {}, "wide": {}, "rust-300": {}}
    for path in reports:
        report = json.loads(path.read_text(encoding="utf-8"))
        holdout = set(report["holdout_seeds"])
        group = groups[report.get("board") or ("wide" if report["wide"] else "small")]
        for row in report["matches"]:
            if row["seed"] not in holdout:
                continue
            key = row["scenario"], row["seed"], row["arm"]
            if key in group:
                raise ValueError(f"duplicate holdout match in {path}: {key}")
            group[key] = row

    comparisons = (("first", "fixed"), ("two", "first"), ("rivals", "first"),
                   ("probe", "first"), ("hybrid", "rivals"), ("hybrid", "fixed"))
    result = {}
    for scenario, (arm, control) in product(("AA", "BB", "AB", "BA"), comparisons):
        deltas = {}
        candidate, baseline = [], []
        for board, group in groups.items():
            pairs = [(row, group[case, seed, control]) for (case, seed, name), row in group.items()
                     if case == scenario and name == arm]
            if pairs:
                deltas[board] = [a["points"] - b["points"] for a, b in pairs]
                candidate.extend(a for a, _ in pairs)
                baseline.extend(b for _, b in pairs)
        pooled = [delta for scores in deltas.values() for delta in scores]
        if not pooled:
            raise ValueError(f"no pairs for {scenario} {arm} vs {control}")
        rng = Random(87)
        bootstrap = sorted(sum(sum(rng.choices(scores, k=len(scores))) for scores in deltas.values()) / len(pooled)
                           for _ in range(5000))
        delays = [[row["model_delay"] for row in sample if row["model_delay"] is not None]
                  for sample in (candidate, baseline)]
        result.setdefault(scenario, {})[f"{arm}-{control}"] = {
            "pairs": len(pooled), "mean_delta": round(mean(pooled), 2),
            "ci95": [round(bootstrap[125], 2), round(bootstrap[4874], 2)],
            "mean_delta_by_board": {board: round(mean(scores), 2) for board, scores in deltas.items()},
            "wins_ties_losses": [sum(d > 0 for d in pooled), pooled.count(0), sum(d < 0 for d in pooled)],
            "detected_candidate_control": [len(sample) for sample in delays],
            "median_delay_candidate_control": [median(sample) if sample else None for sample in delays],
            "false_updates_candidate": sum(len(row["revisions"]) for row in candidate)
            if scenario[0] == scenario[1] else None,
        }
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--rust-bin", type=Path)
    source.add_argument("--aggregate", type=Path, nargs="+", help="Compare paired holdout results from JSON reports.")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--start", type=int, default=7631)
    parser.add_argument("--pilot", type=int, default=4)
    parser.add_argument("--holdout", type=int, default=16)
    parser.add_argument("--turns", type=int, default=180)
    parser.add_argument("--workers", type=int, default=4)
    board = parser.add_mutually_exclusive_group()
    board.add_argument("--wide", action="store_true", help="Use a 32×32×8 board with eight players.")
    board.add_argument("--rust-arena", type=Path, help="Use dats-snake-stdio on 300×300×90 with 24 players.")
    args = parser.parse_args()
    args.out.parent.mkdir(parents=True, exist_ok=True)
    if args.aggregate:
        report = paired_results(args.aggregate)
        args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(json.dumps({scenario: report[scenario] for scenario in ("AB", "BA")}, indent=2))
        return
    if min(args.pilot, args.holdout, args.workers) < 1 or args.turns < 24:
        parser.error("pilot, holdout and workers must be positive, with at least 24 turns")
    binary = args.rust_bin.resolve()
    if not binary.is_file():
        parser.error(f"binary missing: {binary}")
    rust_arena = args.rust_arena.resolve() if args.rust_arena else None
    if rust_arena and not rust_arena.is_file():
        parser.error(f"binary missing: {rust_arena}")
    pilot = range(args.start, args.start + args.pilot)
    holdout = range(pilot.stop, pilot.stop + args.holdout)
    jobs = [(binary, seed, scenario, arm, args.turns, args.wide, rust_arena)
            for seed, scenario, arm in product(range(pilot.start, holdout.stop), ("AA", "BB", "AB", "BA"), ARMS)]
    started = perf_counter()
    rows = []
    with ProcessPoolExecutor(args.workers) as pool:
        for row in pool.map(play, jobs):
            rows.append(row)
            if len(rows) % 224 == 0:
                print(f"{len(rows)}/{len(jobs)} matches", file=sys.stderr, flush=True)
    if rust_arena:
        fingerprints = {}
        for row in rows:
            key = row["seed"], row["scenario"]
            if fingerprints.setdefault(key, row["fingerprint"]) != row["fingerprint"]:
                raise RuntimeError(f"Rust matches started from different worlds: {key}")
    report = {"turns": args.turns, "wide": args.wide, "seconds": round(perf_counter() - started, 2),
              "board": "rust-300" if rust_arena else "wide" if args.wide else "small",
              "pilot_seeds": list(pilot), "holdout_seeds": list(holdout),
              "pilot": summarize(rows, pilot), "holdout": summarize(rows, holdout), "matches": rows}
    args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({key: value for key, value in report.items() if key not in ("pilot", "matches")}, indent=2))


if __name__ == "__main__":
    main()

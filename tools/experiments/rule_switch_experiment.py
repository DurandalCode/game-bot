import argparse
from concurrent.futures import ProcessPoolExecutor
from itertools import product
import json
from pathlib import Path
from statistics import mean

from game_bot.arena import Arena, ArenaRules, OPPONENTS
from game_bot.arena_config import RulePatch, RuleSet, ScheduledRules
from game_bot.domain import RuleEstimate, Strategy, choose_move


def run_match(args):
    seed, scenario, profile, turns, regular, low, high, opponents = args
    switch_tick = turns // 2
    seat = seed % 4
    spawns = None if opponents else {"player": (2, 2, 2)}
    arena = Arena(f"{seed}-{scenario}-{profile}", seed, turns, seat=seat, spawns=spawns)
    initial = low if scenario[0] == "A" else high
    next_value = low if scenario[1] == "A" else high
    arena.rules = RuleSet(regular_reward=regular, premium_reward=initial, collision_penalty=5, respawn_delay=3)
    arena.public_rules = arena.rules
    if next_value != initial:
        arena.schedule_rules(ScheduledRules(
            effective_tick=switch_tick, changes=RulePatch(premium_reward=next_value), visibility="hidden"
        ))
    rules = ArenaRules()
    strategies = {
        label: Strategy(rule_estimates=(RuleEstimate(rule="premium_reward", value=value),))
        for label, value in (("low", low), ("high", high))
    }
    active = ("low" if scenario[0] == "A" else "high") if profile == "instant" else profile
    phases = [0, 0]
    premium_events = []
    transitions = []
    for tick in range(turns):
        frame = arena.observe("player")
        if profile == "instant" and tick == switch_tick and next_value != initial:
            active = "low" if scenario[1] == "A" else "high"
            transitions.append({"tick": tick, "profile": active})
        snapshot = arena.snapshot()
        commands = {
            name: choose_move(rules, frame if name == "player" else arena.observe(name, snapshot),
                              strategies[active] if name == "player" else OPPONENTS[name])[0]
            for name in arena.snakes
        }
        outcome = arena.advance(commands)["player"]
        phases[tick >= switch_tick] += outcome["points_delta"]
        if outcome["reward"] > 0 and any(
            item["kind"] == 5 and item["position"] == outcome["head"] for item in frame.state["food"]
        ):
            premium_events.append({"tick": tick, "reward": outcome["reward"]})
    player = arena.snakes["player"]
    assert sum(phases) == player.points
    return {
        "seed": seed, "scenario": scenario, "profile": profile, "spawn": snapshot_spawn(seat, opponents),
        "points": player.points, "phase_points": phases, "collisions": player.collisions,
        "change_tick": switch_tick if initial != next_value else None,
        "first_post_switch_premium_tick": next((event["tick"] for event in premium_events
                                                if event["tick"] >= switch_tick), None),
        "premium_events": premium_events, "profile_transitions": transitions,
    }


def snapshot_spawn(seat, opponents):
    from game_bot.arena import SEATS
    return SEATS[seat] if opponents else (2, 2, 2)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--start", type=int, default=201)
    parser.add_argument("--seeds", type=int, default=12)
    parser.add_argument("--turns", type=int, default=240)
    parser.add_argument("--regular", type=int, default=3)
    parser.add_argument("--low", type=int, default=2)
    parser.add_argument("--high", type=int, default=12)
    parser.add_argument("--solo", action="store_true")
    parser.add_argument("--switch", action="store_true")
    args = parser.parse_args()
    scenarios = {"AA": ("low", "high"), "BB": ("low", "high")}
    if args.switch:
        scenarios.update({"AB": ("low", "high", "instant"), "BA": ("low", "high", "instant")})
    seeds = list(range(args.start, args.start + args.seeds))
    jobs = [
        (seed, scenario, profile, args.turns, args.regular, args.low, args.high, not args.solo)
        for scenario, profiles in scenarios.items() for seed, profile in product(seeds, profiles)
    ]
    with ProcessPoolExecutor(max_workers=8) as pool:
        rows = list(pool.map(run_match, jobs))
    args.out.write_text(json.dumps({
        "turns": args.turns, "regular_reward": args.regular, "premium_reward_low": args.low,
        "premium_reward_high": args.high, "opponents": not args.solo, "seeds": seeds, "runs": rows,
    }, ensure_ascii=False, indent=2) + "\n")
    for scenario, profiles in scenarios.items():
        by_profile = {
            profile: [row["points"] for row in rows if row["scenario"] == scenario and row["profile"] == profile]
            for profile in profiles
        }
        delta = [high - low for low, high in zip(by_profile["low"], by_profile["high"], strict=True)]
        print(scenario, {profile: round(mean(values), 2) for profile, values in by_profile.items()},
              f"high minus low={mean(delta):+.2f}", f"high wins={sum(v>0 for v in delta)}/{len(delta)}")


if __name__ == "__main__":
    main()

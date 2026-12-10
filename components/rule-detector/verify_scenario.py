"""Replay the four local Snake scenarios and compare outputs to the test oracle."""

import argparse
from concurrent.futures import ProcessPoolExecutor
from itertools import product
import json
from pathlib import Path
from statistics import median
from uuid import uuid4

from game_bot.arena import Arena, ArenaRules, OPPONENTS
from game_bot.arena_config import RulePatch, RuleSet, ScheduledRules
from game_bot.domain import RuleEstimate, Strategy, choose_move

from arena_input import arena_turns
from detect import detect


VALUES = {"A": 2, "B": 12}
TURNS = 240
SWITCH_TICK = 120
SCENARIOS = ("AA", "BB", "AB", "BA")


def play(seed: int, old_value: int, new_value: int) -> list[dict]:
    match_id = uuid4().hex
    arena = Arena(match_id, seed, TURNS, seat=seed % 4)
    arena.rules = RuleSet(regular_reward=3, premium_reward=old_value, collision_penalty=5, respawn_delay=3)
    arena.public_rules = arena.rules
    if old_value != new_value:
        arena.schedule_rules(ScheduledRules(effective_tick=SWITCH_TICK,
            changes=RulePatch(premium_reward=new_value), visibility="hidden"))

    rules = ArenaRules()
    strategies = {**OPPONENTS, "player": Strategy(rule_estimates=(
        RuleEstimate(rule="premium_reward", value=old_value),
    ))}
    rows = []
    for tick in range(TURNS):
        observation = arena.observe("player")
        snapshot = arena.snapshot()
        commands = {
            name: choose_move(rules, observation if name == "player" else arena.observe(name, snapshot), strategy)[0]
            for name, strategy in strategies.items()
        }
        outcome = arena.advance(commands)["player"]
        rows.append({
            "event": "turn", "round_id": match_id, "bot_id": "player", "submission": "confirmed",
            "tick": tick, "action": commands["player"], "observation": observation.state, "outcome": outcome,
        })
    return rows


def verify_case(job: tuple[str, int]) -> dict:
    scenario, seed = job
    old_value, new_value = (VALUES[phase] for phase in scenario)
    rows = play(seed, old_value, new_value)
    events = list(detect(arena_turns(rows, "player")))
    hypotheses = [event for event in events if event["event"] == "rule_change"]

    # Keep the schedule and independent pickup counts on the evaluation side.
    premium = [row["tick"] for row in rows if row["outcome"]["head"] is not None and any(
        item["kind"] == 5 and item["position"] == row["outcome"]["head"]
        for item in row["observation"]["food"]
    ) and row["outcome"]["reward"] > 0]
    before = [tick for tick in premium if tick < SWITCH_TICK]
    after = [tick for tick in premium if tick >= SWITCH_TICK]
    assert premium == [event["tick"] for event in events if event["event"] == "food_reward_witness"
                       and event["food_kind"] == 5], job
    expected = []
    if old_value != new_value and len(before) >= 2:
        expected = [(status, tick, after[:count]) for count, (status, tick) in enumerate(
            zip(("suspected", "confirmed"), after), start=1
        )]
    assert len(hypotheses) == len(expected), (job, hypotheses, expected)
    result = {"scenario": scenario, "seed": seed, "premium_pickups_before": len(before),
              "premium_pickups_after": len(after), "suspected": None, "confirmed": None}
    for event, (status, tick, new_ticks) in zip(hypotheses, expected, strict=True):
        assert event["status"] == status and event["food_kind"] == 5, (job, event)
        assert (event["old_value"], event["new_value"]) == (old_value, new_value), (job, event)
        assert event["evidence_ticks"] == {"old": before[-2:], "new": new_ticks}, (job, event)
        assert event["tick"] == tick and event["available_at_tick"] == tick + 1, (job, event)
        result[status] = {"delay_ticks": event["available_at_tick"] - SWITCH_TICK,
                          "evidence_ticks": event["evidence_ticks"]}
    return result


def summarize(results: list[dict]) -> dict:
    summary = {}
    for scenario in SCENARIOS:
        cases = [result for result in results if result["scenario"] == scenario]
        summary[scenario] = {"matches": len(cases)}
        for status in ("suspected", "confirmed"):
            delays = [case[status]["delay_ticks"] for case in cases if case[status] is not None]
            summary[scenario][status] = {"count": len(delays), "median_delay_ticks": median(delays) if delays else None,
                                         "max_delay_ticks": max(delays, default=None)}
    return summary


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--start", type=int, default=301)
    parser.add_argument("--seeds", type=int, default=24)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    if args.seeds < 1:
        parser.error("--seeds must be positive")
    jobs = list(product(SCENARIOS, range(args.start, args.start + args.seeds)))
    with ProcessPoolExecutor(max_workers=min(6, len(jobs))) as pool:
        results = list(pool.map(verify_case, jobs))
    summary = summarize(results)
    if args.out is not None:
        report = {"turns": TURNS, "switch_tick": SWITCH_TICK, "premium_rewards": VALUES,
                  "summary": summary, "runs": results}
        args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()

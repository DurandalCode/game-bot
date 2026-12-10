import asyncio
import json

import pytest

from game_bot.arena import Arena, ArenaRules, BOTS
from game_bot.domain import Strategy, choose_move
from game_bot.service import MatchOptions, new_match
from game_bot.storage import Store


def test_simultaneous_collision_and_respawn():
    arena = Arena("test", 4, 8)
    arena.obstacles.clear()
    arena.food.clear()
    for name in BOTS:
        arena.snakes[name].body = []
        arena.snakes[name].respawn_tick = 99
    arena.snakes["player"].body = [(2, 2, 2)]
    arena.snakes["safe"].body = [(4, 2, 2)]
    arena.snakes["player"].points = 5
    with pytest.raises(ValueError):
        arena.advance({"player": "x+"})
    result = arena.advance({"player": "x+", "safe": "x-", "greedy": "wait", "balanced": "wait"})
    assert result["player"]["collision"] and result["safe"]["collision"]
    assert result["player"]["points_delta"] == -3
    for _ in range(3):
        result = arena.advance(dict.fromkeys(BOTS, "wait"))
    assert result["player"]["respawned"] and arena.snakes["player"].body


def test_growth_and_reverse_is_illegal():
    arena = Arena("test", 4, 8)
    arena.obstacles.clear()
    arena.food = {(3, 2, 2): 5}
    result = arena.advance(dict.fromkeys(BOTS, "x+"))
    assert result["player"]["reward"] == 5
    assert len(arena.snakes["player"].body) == 2
    assert "x-" not in [c.action for c in ArenaRules().candidates(arena.observe("player"), Strategy())]
    with pytest.raises(ValueError, match="reverse"):
        arena.advance(dict.fromkeys(BOTS, "x-"))


def test_known_fatal_move_cannot_beat_a_valid_move():
    arena = Arena("test", 4, 8)
    arena.obstacles = {(3, 2, 2)}
    arena.food = {(3, 2, 2): 5}
    action, candidates = choose_move(ArenaRules(), arena.observe("player"), Strategy(mode="greedy"))
    assert action != "x+"
    assert next(item for item in candidates if item["action"] == "x+")["fatal"]


def test_same_seed_replays_200_turns(tmp_path):
    async def play():
        store = Store(tmp_path)
        games = []
        try:
            for _ in range(2):
                match = new_match(store, MatchOptions(seed=17, interval=0), None)
                summary = await match.run()
                events = [
                    json.loads(line)
                    for line in (store.logs / f"{match.id}.jsonl").read_text().splitlines()
                ]
                for event in events:
                    for key in ("match_id", "round_id", "turn_id", "planning_ms"):
                        event.pop(key, None)
                    if "summary" in event:
                        for key in ("round_id", "planning_p50_ms", "planning_p95_ms"):
                            event["summary"].pop(key, None)
                for key in ("round_id", "planning_p50_ms", "planning_p95_ms"):
                    summary.pop(key)
                assert summary["turns"] == 200 and len(summary["scores"]) == 4
                assert len(events[1]["frame"]["opponents"]) == 3
                games.append((summary, events))
            assert games[0] == games[1]
        finally:
            store.close()

    asyncio.run(play())


def test_hidden_reward_change_is_inferred_from_the_outcome(tmp_path):
    from game_bot.analyst import HeuristicAnalyst
    from game_bot.arena_config import RulePatch, ScheduledRules

    async def play():
        store = Store(tmp_path)
        try:
            match = new_match(
                store, MatchOptions(turns=5, interval=0), HeuristicAnalyst(), wait_for_reviews=True,
            )
            arena = match.adapter.arena
            arena.obstacles.clear()
            arena.food = {(3, 2, 2): 5}
            arena.schedule_rules(ScheduledRules(
                effective_tick=0, changes=RulePatch(premium_reward=10), reason="private operator reason",
            ))
            summary = await match.run()
            assert summary["rule_mismatches"] >= 1
            estimates = store.revision(match.id).strategy.rule_estimates
            assert [(entry.rule, entry.value) for entry in estimates] == [("premium_reward", 10)]
            events = [json.loads(line) for line in (store.logs / f"{match.id}.jsonl").read_text().splitlines()]
            first = next(event for event in events if event["event"] == "turn")
            assert first["observation"]["food"][0]["value"] == 5
            assert first["frame"]["world"]["food"][0]["value"] == 10
            assert first["outcome"]["reward"] == 10
            assert first["rule_mismatch"] == {
                "rule": "premium_reward", "expected": 5, "observed": 10, "estimate": 10,
            }
            case = next(event["case"] for event in events if event["event"] == "review_requested")
            assert "private operator reason" not in json.dumps(case)
            assert case["evidence"]["turn:0"]["rule_mismatch"]["observed"] == 10
        finally:
            store.close()

    asyncio.run(play())


def test_announcing_a_rule_does_not_disclose_previous_hidden_changes():
    from game_bot.arena_config import RulePatch, ScheduledRules

    arena = Arena("test", 4, 8)
    arena.schedule_rules(ScheduledRules(
        effective_tick=0, changes=RulePatch(premium_reward=10)
    ))
    arena.schedule_rules(ScheduledRules(
        effective_tick=1, changes=RulePatch(collision_penalty=8), visibility="announced"
    ))
    with pytest.raises(ValueError, match="already"):
        arena.schedule_rules(ScheduledRules(
            effective_tick=1, changes=RulePatch(horizontal_wrap=True)
        ))
    arena.advance(dict.fromkeys(BOTS, "x+"))
    state = arena.observe("player").state
    assert arena.rule_status()["rules"]["premium_reward"] == 10
    assert state["public_rules"]["premium_reward"] == 5
    assert state["public_rules"]["collision_penalty"] == 8
    assert state["public_rule_revision"] == 1
    assert state["public_rule_change"]["changes"] == {"collision_penalty": 8}


def test_wrap_hypothesis_changes_move_evaluation():
    from game_bot.arena_config import RulePatch, ScheduledRules
    from game_bot.domain import RuleEstimate

    arena = Arena("test", 4, 8)
    arena.obstacles.clear()
    arena.snakes["player"].body = [(15, 2, 2)]
    arena.food = {(0, 2, 2): 5}
    arena.schedule_rules(ScheduledRules(effective_tick=0, changes=RulePatch(horizontal_wrap=True)))
    observation = arena.observe("player")
    rules = ArenaRules()
    original = {candidate.action: candidate for candidate in rules.candidates(observation, Strategy())}
    assert original["x+"].fatal
    strategy = Strategy(rule_estimates=(RuleEstimate(rule="horizontal_wrap", value=True),))
    updated = {candidate.action: candidate for candidate in rules.candidates(observation, strategy)}
    assert not updated["x+"].fatal and updated["x+"].reward == 0
    assert arena.advance(dict.fromkeys(BOTS, "x+"))["player"]["reward"] == 5

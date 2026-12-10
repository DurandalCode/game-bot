import asyncio

from game_bot.domain import Strategy
from game_bot.live_evidence import NumericEvidence
from game_bot.live_match import SharedArena
from game_bot.live_target import LiveAnalyst, LiveHypothesis, NumericRulePatch
from game_bot.motion_discovery import MotionTrace


def row(tick, *, reward=0, kind=None, points=12, delta=0, collision=False, respawned=False, alive=True):
    head = (2, 2, 2) if alive else None
    return {
        "tick": tick, "action": "x+" if alive else "wait",
        "observation": {"head": head, "points": points, "food_kind": kind},
        "outcome": {"head": head, "collision": collision, "reward": reward,
                    "points_delta": delta, "respawned": respawned},
    }


def test_hidden_rule_changes_alter_rewards_but_keep_the_original_public_schema():
    arena = SharedArena("match", 1, 600, ["test"], "apples-and-collisions")
    assert list(arena.scheduled) == [100, 200, 300, 400, 500]
    for tick in list(arena.scheduled):
        arena.tick = tick
        arena.activate_rules()
        world = arena.snapshot()
        public = arena.observe("test", world).state["public_rules"]
        assert public["regular_reward"] == 1
        assert public["collision_penalty"] == 3
        assert not world["rules"]["horizontal_wrap"]
        assert world["rule_change"]["visibility"] == "hidden"
    assert arena.rules.regular_reward == 2 and arena.rules.premium_reward == 9
    assert arena.rules.collision_penalty == 2 and arena.rules.respawn_delay == 1


def test_shuffled_schedule_is_reproducible_without_reseeding_the_map():
    def arena(seed: int, shuffled: bool):
        return SharedArena("match", seed, 600, ["test"], "apples-and-collisions", shuffle_rules=shuffled)

    original = arena(2, False)
    mixed = arena(2, True)
    assert mixed.scheduled == arena(2, True).scheduled
    assert mixed.scheduled != arena(3, True).scheduled
    assert mixed.food == original.food and mixed.obstacles == original.obstacles
    assert len(mixed.scheduled) == 5
    assert list(mixed.scheduled) == sorted(mixed.scheduled)
    assert sorted(str(change.changes) for change in mixed.scheduled.values()) == sorted(
        str(change.changes) for change in original.scheduled.values()
    )


def test_penalty_and_respawn_require_unambiguous_consecutive_evidence():
    measured = NumericEvidence()
    assert measured.record(row(1, points=3, delta=-3, collision=True)) == {}
    assert measured.record(row(3, alive=False, respawned=True)) == {}
    assert measured.record(row(4, delta=-7, collision=True))["collision_penalty"].value == 7
    assert measured.record(row(5, alive=False)) == {}
    respawn = measured.record(row(6, alive=False, respawned=True))["respawn_delay"]
    assert (respawn.value, respawn.start_tick, respawn.tick) == (2, 4, 6)


def test_unchanged_apple_measurements_do_not_repeat_background_triggers():
    trace = MotionTrace(6)
    advertised = {"regular_reward": 1}
    trace.record(row(1, kind=1, reward=4), None, advertised)
    trace.record(row(2, kind=1, reward=4), None, advertised)
    assert trace.triggers == [1]
    trace.requested()
    trace.record(row(3, kind=1, reward=4), None, advertised)
    trace.record(row(4, kind=1, reward=2), None, advertised)
    assert trace.triggers == [4]


def test_model_can_only_apply_the_latest_measured_reward(monkeypatch):
    candidate = 4

    async def fake_model(*args):
        return LiveHypothesis(mode=None, horizontal_wrap=None, numeric_rules=NumericRulePatch(regular_reward=candidate),
                              evidence=[4], reason="The recorded apple shows the current reward."), {}

    monkeypatch.setattr("game_bot.live_target.codex_structured", fake_model)
    case = {
        "movement_trace": {"size": [32, 32, 8], "turns": [row(3, kind=1, reward=4), row(4, kind=1, reward=2)]},
        "strategy": Strategy().model_dump(), "match_context": {}, "summary_id": "summary:5",
    }
    analyst = LiveAnalyst("fixture", None)
    rejected = asyncio.run(analyst.review(case))
    assert not rejected.verification["passed"] and rejected.decision.strategy is None
    candidate = 2
    accepted = asyncio.run(analyst.review(case))
    assert accepted.verification["numeric_updates"] == {"regular_reward": 2}
    assert accepted.decision.strategy.rule_estimates[0].value == 2

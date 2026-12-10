import asyncio

from game_bot.arena import Arena, ArenaRules
from game_bot.discovery import Diagnosis, Probe, blind_input, grade, heuristic, pickups, record_case
from game_bot.domain import Strategy, choose_move
from game_bot.planning import BeamPlanner
from game_bot.reward_config import FieldCondition, RewardOverride
from game_bot.storage import Store


OVERRIDE = RewardOverride(
    conditions=(
        FieldCondition(source="food", path=("kind",), op="eq", value=1),
        FieldCondition(source="food", path=("traits", "charged"), op="eq", value=True),
    ),
    reward=4,
)


def test_blind_playback_and_control(tmp_path):
    async def verify():
        store = Store(tmp_path)
        try:
            for changed in (True, False):
                arena, log = await record_case(store, seed=1, turns=240, changed=changed)
                case = blind_input(log)
                assert len(case["turns"]) == 240
                assert set(case) == {"schema_version", "turns"}
                assert all(
                    set(row) == {"tick", "action", "observation", "outcome"}
                    and set(row["observation"]) == {"head", "points", "food"}
                    for row in case["turns"]
                )
                assert not any("traits" in item for row in case["turns"][:120] for item in row["observation"]["food"])
                assert any("traits" in item for row in case["turns"][120:] for item in row["observation"]["food"])
                assert all(
                    set(row["outcome"]) == {"collision", "reward", "respawned", "points_delta", "head"}
                    for row in case["turns"]
                )
                baseline = grade(arena, case, heuristic(case))
                assert baseline["status_correct"] and baseline["grounded"]
                assert baseline["passed"] is (not changed)
                if not changed:
                    continue
                observed = list(pickups(case))
                before = next(tick for tick, _, item, _ in observed if tick < 120 and item["kind"] == 1)
                affected = next(tick for tick, _, item, reward in observed if item["kind"] == 1 and reward == 4)
                control = next(tick for tick, _, item, reward in observed
                               if tick >= 120 and item["kind"] == 1 and reward == 1)
                diagnosis = Diagnosis(status="changed", explanation="Charged regular food pays four points.",
                                      evidence=[before, affected, control], reward_override=OVERRIDE,
                                      verification=Probe(affected_turn=affected, control_turn=control,
                                                         affected_reward=4, control_reward=1))
                assert grade(arena, case, diagnosis)["passed"]
                wrong = diagnosis.model_copy(update={"verification": diagnosis.verification.model_copy(
                    update={"control_reward": 4},
                )})
                assert not grade(arena, case, wrong)["verification_passes"]
        finally:
            store.close()

    asyncio.run(verify())


def test_strategy_uses_new_nested_food_fields_in_both_planners():
    arena = Arena("match", 1, 200)
    arena.obstacles.clear()
    arena.food = {(3, 2, 2): 1, (1, 2, 2): 1}
    observation = arena.observe("player")
    rules = ArenaRules()
    strategy = Strategy.model_validate_json(Strategy(reward_overrides=(OVERRIDE,)).model_dump_json())
    fallback, _ = choose_move(rules, observation, Strategy())
    assert fallback == "x+"
    assert choose_move(rules, observation, strategy)[0] == fallback
    observation.state["food"][0]["traits"] = {"charged": 1}
    assert choose_move(rules, observation, strategy)[0] == fallback
    observation.state["food"][0]["traits"] = {"charged": True}
    assert choose_move(rules, observation, strategy)[0] == "x-"
    assert BeamPlanner(depth=1, width=6, budget_ms=100).plan(observation, strategy, fallback).action == "x-"

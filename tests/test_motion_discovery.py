import asyncio
import json

from game_bot.arena import ArenaRules
from game_bot.discovery import record_case
from game_bot.domain import Strategy, choose_move
from game_bot.motion_arena import CompoundMovementArena, MovementArena
from game_bot.motion_config import MotionOverride
from game_bot.motion_discovery import (
    MovementDiagnosis, MovementProbe, blind_input, grade, heuristic, redirected, successful_steps,
)
from game_bot.motion_recovery import VerifiedMotionAnalyst
from game_bot.planning import BeamPlanner
from game_bot.service import MatchOptions, new_match
from game_bot.storage import Store


OVERRIDE = MotionOverride.model_validate({
    "tiles_path": ["tiles"],
    "entry_path": ["conduit", "entry"],
    "exit_path": ["conduit", "exit"],
    "equalities": [{"left": ["signal", "local"], "right": ["signal", "remote"]}],
})
CLOCK = {"left": ["clock", "source"], "right": ["clock", "sink"]}


def test_compound_movement_discovery_and_inert_field_control(tmp_path):
    async def verify():
        store = Store(tmp_path)
        try:
            for changed in (True, False):
                arena, log = await record_case(store, 1, 400, changed, CompoundMovementArena)
                case = blind_input(log)
                assert set(case) == {"schema_version", "size", "turns"}
                assert len(case["turns"]) == 400
                assert all(row["observation"].get("tiles") is None for row in case["turns"][:200])
                steps = successful_steps(case)
                assert all(len(row["observation"]["tiles"]) == 1 for row in steps if row["tick"] >= 200)

                baseline = grade(arena, case, heuristic(case))
                assert baseline["status_correct"] and baseline["grounded"]
                assert baseline["passed"] is (not changed)
                if not changed:
                    continue
                before = next(row for row in steps if row["tick"] < 200)
                affected = next(row for row in steps if redirected(row))
                control = next(row for row in steps if row["tick"] >= 200
                               and row["action"] == affected["action"] and not redirected(row))
                rule = MotionOverride.model_validate({
                    **OVERRIDE.model_dump(),
                    "equalities": [*OVERRIDE.model_dump()["equalities"], CLOCK],
                })
                result = MovementDiagnosis(
                    status="changed", explanation="The redirect requires both tile comparisons.",
                    evidence=[row["tick"] for row in (before, affected, control)],
                    motion_override=rule,
                    verification=MovementProbe(
                        affected_turn=affected["tick"], control_turn=control["tick"],
                        affected_landing=affected["outcome"]["head"], control_landing=control["outcome"]["head"],
                    ),
                )
                assert grade(arena, case, result)["passed"]
                incomplete = result.model_copy(update={"motion_override": OVERRIDE})
                assert not grade(arena, case, incomplete)["override_matches_holdout"]
        finally:
            store.close()

    asyncio.run(verify())


def test_motion_settings_drive_both_planners_and_collision_prediction():
    arena = MovementArena("test", 1, 40, True)
    arena.tick = arena.rollout_tick
    head = (2, 2, 2)
    exit_position = (2, 3, 2)
    arena.tiles[head] = {
        "position": head,
        "conduit": {"entry": "x+", "exit": "y+"},
        "signal": {"local": 2, "remote": 2},
    }
    arena.obstacles.clear()
    arena.food = {exit_position: 5}
    for bot, snake in arena.snakes.items():
        snake.body = [head] if bot == "player" else []
        snake.respawn_tick = arena.turns

    rules = ArenaRules()
    observation = arena.observe("player")
    strategy = Strategy.model_validate_json(Strategy(motion_overrides=(OVERRIDE,)).model_dump_json())
    assert choose_move(rules, observation, Strategy())[0] == "y+"
    assert choose_move(rules, observation, strategy)[0] == "x+"
    planner = BeamPlanner(depth=1, width=6, budget_ms=100)
    assert planner.plan(observation, strategy, "y+").action == "x+"
    arena.obstacles.add(exit_position)
    observation = arena.observe("player")
    predicted = {candidate.action: candidate for candidate in rules.candidates(observation, strategy)}
    assert predicted["x+"].fatal
    assert planner.plan(observation, strategy, "x-").action != "x+"
    actions = {bot: "x+" if bot == "player" else "wait" for bot in arena.snakes}
    assert arena.advance(actions)["player"]["collision"]


def test_match_rejects_bad_motion_hypothesis_then_applies_verified_json_at_turn_boundary(tmp_path):
    async def verify():
        store = Store(tmp_path)
        try:
            config = MatchOptions(rule_scenario="movement-compound", analyst="verified-motion", turns=400, interval=0)
            match = new_match(store, config, None)
            calls = 0

            async def diagnose(wire):
                nonlocal calls
                calls += 1
                payload = json.loads(wire)
                assert set(payload) == {"schema_version", "size", "turns"}
                assert all("rule_mismatch" not in row for row in payload["turns"])
                steps = successful_steps(payload)
                affected = next(row for row in reversed(steps) if redirected(row))
                control = next((row for row in reversed(steps) if row["observation"].get("tiles")
                                and row["action"] == affected["action"] and not redirected(row)), None)
                before = next(row for row in steps if not row["observation"].get("tiles"))
                rule = MotionOverride.model_validate({
                    **OVERRIDE.model_dump(),
                    "equalities": [*OVERRIDE.model_dump()["equalities"], CLOCK],
                }) if calls > 1 else OVERRIDE
                probe = MovementProbe(
                    affected_turn=affected["tick"], control_turn=control["tick"],
                    affected_landing=affected["outcome"]["head"], control_landing=control["outcome"]["head"],
                ) if control else None
                return MovementDiagnosis(
                    status="changed", explanation="The fixture proposes a direction substitution.",
                    evidence=[before["tick"], affected["tick"]], motion_override=rule, verification=probe,
                ), {"input_tokens": 1}

            match.analyst = VerifiedMotionAnalyst(match.adapter.arena, "fixture", "codex", diagnose)
            summary = await match.run()
            assert summary["strategy_changes"] == 1
            assert summary["reviews"] == calls >= 2
            path = store.logs / f"{match.id}.jsonl"
            events = [json.loads(line) for line in path.read_text().splitlines()]
            first_request = next(event for event in events if event["event"] == "review_requested")
            first_detection = next(event for event in events if event["event"] == "turn" and event["rule_mismatch"])
            assert first_request["case"]["trigger_ticks"] == [first_detection["tick"]]
            assert first_request["tick"] == first_detection["tick"] + 1
            rejected = next(event for event in events if event.get("disposition") == "verification_rejected")
            assert rejected["strategy_revision"] == 1
            applied = next(event for event in events if event.get("disposition") == "applied")
            index = next(
                index for index, event in enumerate(events)
                if event["event"] == "review_verification" and event["verification"]["passed"]
            )
            revision, decision, turn = events[index + 1:index + 4]
            assert revision["event"] == "strategy"
            assert decision == applied
            assert turn["event"] == "turn" and turn["strategy_revision"] == 2
            assert revision["tick"] == applied["tick"] == turn["tick"]
            assert turn["strategy"]["motion_overrides"]
        finally:
            store.close()

    asyncio.run(verify())

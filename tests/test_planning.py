import asyncio
from dataclasses import replace
import threading

import pytest

from game_bot.arena import Arena, ArenaRules
from game_bot.arena_config import RulePatch, ScheduledRules
from game_bot.domain import SearchResult, Strategy, choose_move
from game_bot.planning import BeamPlanner
from game_bot.service import MatchOptions, new_match
from game_bot.storage import Store


def test_lookahead_avoids_expensive_food_in_a_dead_end():
    arena = Arena("trap", 7, 4)
    head = (7, 7, 2)
    open_cells = {(x, y, 2) for x in range(2, 7) for y in range(4, 11)}
    open_cells.update({head, (7, 6, 2), (8, 7, 2), (9, 7, 2), (10, 7, 2)})
    arena.obstacles = set(arena.cells) - open_cells
    arena.food = {(8, 7, 2): 5, (6, 7, 2): 1, (4, 8, 2): 5}
    for snake in arena.snakes.values():
        snake.body = []
        snake.respawn_tick = 99
    arena.snakes["player"].body = [head, (7, 6, 2)]
    observation = arena.observe("player")
    strategy = Strategy()
    fallback, _ = choose_move(ArenaRules(), observation, strategy)
    result = BeamPlanner(6, 24, 500).plan(observation, strategy, fallback)
    assert fallback == "x+" and result.action == "x-"
    assert result.depth_reached == 4 and result.expanded_states > 1

    expired = BeamPlanner(6, 24, 500).plan(replace(observation, deadline=0), strategy, fallback)
    assert expired == SearchResult(fallback, 0, 0, "time_budget")


def test_stop_while_the_planner_is_working_does_not_send_a_move(tmp_path):
    async def scenario():
        started = threading.Event()
        release = threading.Event()

        class ControlledPlanner:
            def plan(self, observation, strategy, fallback):
                started.set()
                if not release.wait(5):
                    raise TimeoutError("Test did not release its planner.")
                return SearchResult(fallback, 1, 1, "horizon")

        store = Store(tmp_path)
        try:
            match = new_match(store, MatchOptions(turns=3, interval=0), None)
            match.planner = ControlledPlanner()
            task = asyncio.create_task(match.run())
            try:
                assert await asyncio.to_thread(started.wait, 1)
                with pytest.raises(ValueError, match="observation"):
                    match.adapter.arena.schedule_rules(ScheduledRules(
                        effective_tick=0, changes=RulePatch(premium_reward=10),
                    ))
                match.stop()
            finally:
                release.set()
                summary = await task
            assert summary["turns"] == 0
            assert store.get_match(match.id)["status"] == "stopped"
        finally:
            store.close()

    asyncio.run(scenario())

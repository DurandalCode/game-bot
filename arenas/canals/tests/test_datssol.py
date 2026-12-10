import asyncio
import time

import pytest

from game_bot.datssol.arena import Arena, BASE_RULES
from game_bot.datssol.experiment import Match
from game_bot.datssol.planner import Contract, NAMES


def test_shadow_rollout_across_shift_keeps_live_rules_unchanged():
    arena = Arena(101, NAMES, 52, smoke=True)
    arena.start_tick(2)
    fork = arena.fork()
    fork.start_tick(4)
    fork.settle({})
    assert fork.rules["clay_yield"] == 1
    assert arena.rules == BASE_RULES
    assert arena.tick == 2
    assert not any(arena.points.values())


def test_contract_recovery_requires_owned_home_and_unique_coordinates():
    arena = Arena(101, NAMES, 52, smoke=True)
    name = NAMES[0]
    contract = Contract()
    initial, _ = contract.parse(arena.snapshot(name), name, arena.land)
    arena.start_tick(15)
    changed = arena.snapshot(name)
    changed["relays"] = changed["relays"] + changed["relays"][:1]
    with pytest.raises(ValueError, match="duplicate relay record"):
        contract.parse(changed, name, arena.land)
    assert contract.revision == 1
    migrated, event = contract.parse(arena.snapshot(name), name, arena.land)
    assert migrated == initial
    assert event["revision"] == 2


def test_event_loop_stall_does_not_consume_the_following_window():
    async def verify_clock():
        match = Match(101, 2, .08, NAMES, smoke=False, shifts=False)
        match.ready.update(NAMES)
        async with asyncio.TaskGroup() as tasks:
            tasks.create_task(match.run(0))
            first = await match.observe(NAMES[0], -1)
            assert first["tick"] == 0
            time.sleep(.2)
            following = await match.observe(NAMES[0], 0)
            assert following["tick"] == 1
            assert following["remaining_ms"] > 40
        assert match.frames[0]["close_lateness_ms"] > 80

    asyncio.run(verify_clock())

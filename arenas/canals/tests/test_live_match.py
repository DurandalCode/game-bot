import asyncio
import io
import json
import time

import httpx

from game_bot.arena import Arena, Snake
from game_bot.live_bot import roster
from game_bot.live_match import Frame, LiveMatch, SharedArena


def test_http_rejects_late_and_duplicate_moves_even_before_resolution(tmp_path):
    async def verify():
        profile = roster()["orchard"]
        arena = Arena("match", 1, 4)
        arena.snakes = {"orchard": Snake([(2, 2, 2)])}
        log = io.StringIO()
        match = LiveMatch(tmp_path, arena, {"orchard": profile}, 300, log)
        match.frame = Frame(0, time.monotonic() + 10, {"orchard": arena.observe("orchard").state})
        token = next(iter(match.tokens))
        async with httpx.AsyncClient(
            base_url="http://test",
            transport=httpx.ASGITransport(app=match.app),
            headers={"Authorization": f"Bearer {token}"},
        ) as client:
            response = await client.post("/move", json={"tick": 0, "action": "x+"})
            assert response.json()["accepted"]
            rejected = await client.post("/move", json={"tick": 0, "action": "y+"})
            assert rejected.json()["error"] == "duplicate"
            match.frame.deadline = time.monotonic() - 0.001
            late = await client.post("/move", json={"tick": 0, "action": "y+"})
            assert late.json()["error"] == "late"
            assert match.frame.commands["orchard"]["action"] == "x+"
        assert token not in log.getvalue()

    asyncio.run(verify())


def test_shared_arena_applies_move_changes_at_same_boundary_for_all_players(tmp_path):
    names = ["orchard", "sugar"]
    arena = SharedArena("match", 1, 6, names)
    arena.tick = 3
    arena.snakes["orchard"].body = [(0, 0, 0)]
    arena.snakes["sugar"].body = [(30, 0, 0)]
    arena.snakes["sugar"].collisions = arena.lives - 1
    arena.obstacles.clear()
    arena.food.clear()
    arena.activate_rules()
    world = arena.snapshot()
    bots = {name: roster()[name] for name in names}
    log = io.StringIO()
    match = LiveMatch(tmp_path, arena, bots, 300, log)
    views = {name: arena.observe(name, world).state for name in names}
    assert all(not view["public_rules"]["horizontal_wrap"] for view in views.values())
    frame = Frame(3, time.monotonic(), views, commands={"orchard": {"action": "x-"}, "sugar": {"action": "x+"}})
    match.resolve(frame, world, time.monotonic())
    row = json.loads(log.getvalue())
    assert row["targets"]["orchard"] == row["targets"]["sugar"] == [31, 0, 0]
    assert all("same_target" in report for report in row["collision_causes"].values())
    assert all(outcome["collision"] for outcome in row["outcomes"].values())
    assert arena.snakes["sugar"].collisions == arena.lives
    arena.snakes["sugar"].respawn_tick = arena.tick + 1
    arena.advance({"orchard": "wait", "sugar": "wait"})
    assert not arena.snakes["sugar"].body

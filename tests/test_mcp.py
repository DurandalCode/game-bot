import asyncio

import httpx
from mcp import ClientSession
from mcp.client.streamable_http import streamable_http_client

from game_bot.mcp_server import create_app


async def call(session, name, arguments):
    result = await session.call_tool(name, arguments)
    assert not result.isError, result.content
    return result.structuredContent


def test_reconnect_controls_same_background_match(tmp_path):
    async def scenario():
        app = create_app(tmp_path, 8765)
        async with app.router.lifespan_context(app):
            async with httpx.AsyncClient(
                transport=httpx.ASGITransport(app=app), base_url="http://127.0.0.1:8765",
            ) as http_client:
                async with streamable_http_client(
                    "http://127.0.0.1:8765/mcp", http_client=http_client,
                ) as (read, write, _):
                    async with ClientSession(read, write) as session:
                        await session.initialize()
                        started = await call(session, "start_match", {
                            "config": {
                                "turns": 100, "interval": 0.02, "analyst": "heuristic",
                                "planner": "beam", "search_depth": 4, "beam_width": 8,
                            },
                        })
                        match_id = started["match_id"]
                await asyncio.sleep(0.08)
                async with streamable_http_client(
                    "http://127.0.0.1:8765/mcp", http_client=http_client,
                ) as (read, write, _):
                    async with ClientSession(read, write) as session:
                        await session.initialize()
                        args = {"match_id": match_id}
                        result = await call(session, "pause_match", args)
                        assert result["status"] == "paused" and result["summary"]["tick"] > 0
                        assert result["summary"]["planner"] == "beam"
                        await asyncio.sleep(0.03)
                        paused = await call(session, "match_status", args)
                        assert paused["summary"]["tick"] == result["summary"]["tick"]
                        changed = await call(session, "replace_strategy", {
                            **args, "expected_revision": 1, "strategy": {"mode": "greedy"}, "reason": "test",
                        })
                        assert changed["strategy_revision"] == 2
                        stale = await session.call_tool("replace_strategy", {
                            **args, "expected_revision": 1, "strategy": {"mode": "safe"}, "reason": "test",
                        })
                        assert stale.isError
                        rolled_back = await call(session, "rollback_strategy", {
                            **args, "expected_revision": 2, "target_revision": 1,
                        })
                        assert rolled_back["strategy_revision"] == 3
                        assert rolled_back["strategy"]["mode"] == "balanced"
                        scheduled = await call(session, "schedule_rule_change", {
                            **args, "change": {
                                "effective_tick": paused["summary"]["tick"] + 3,
                                "changes": {"premium_reward": 12},
                            },
                        })
                        assert scheduled["scheduled"][0]["visibility"] == "hidden"
                        queued = await call(session, "review_strategy", args)
                        assert queued["queued"]
                        assert not (await call(session, "review_strategy", args))["queued"]
                        assert (await call(session, "resume_match", args))["status"] == "running"
                        await asyncio.sleep(0.08)
                        history = await call(session, "strategy_history", args)
                        assert [row["revision"] for row in history["result"]] == [3, 2, 1]
                        events = await call(session, "recent_events", {**args, "limit": 1})
                        assert len(events["result"]) == 1
                        await call(session, "stop_match", args)
                        async with asyncio.timeout(1):
                            while (await call(session, "match_status", args))["status"] != "stopped":
                                await asyncio.sleep(0.01)

    asyncio.run(scenario())

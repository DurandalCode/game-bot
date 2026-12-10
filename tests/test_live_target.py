import asyncio
import json

import httpx

from game_bot.arena import Arena, ArenaRules
from game_bot.domain import Strategy
from game_bot.engine import Match
from game_bot.live_target import AnalysisPatch, LiveAdapter, LiveAnalyst, LiveHypothesis, SearchPatch, TacticsPatch
from game_bot.storage import Store
from game_bot.strategy_config import SearchSettings


def test_target_accepts_moves_while_analyst_is_running_and_applies_next_revision(tmp_path, monkeypatch):
    async def verify():
        arena = Arena("round", 1, 8, spawns={"player": (3, 3, 2)}, food_count=0, obstacle_count=0)
        store = Store(tmp_path)
        store.create("player", 1, 8, Strategy(search=SearchSettings(depth=3, width=8)))
        release = asyncio.Event()
        last = None

        async def fake_model(payload, model, prompt, output):
            data = json.loads(payload)
            await release.wait()
            assert data["planning"]["recent"]
            return LiveHypothesis(
                mode="greedy", horizontal_wrap=None, tactics=TacticsPatch(reward_weight=2),
                search=SearchPatch(depth=1, width=5), analysis=AnalysisPatch(review_every=10, evidence_window=4),
                evidence=[data["turns"][-1]["tick"]], reason="Use a shorter, cheaper search.",
            ), {}

        async def request_wire(request):
            nonlocal last
            observed = arena.observe("player")
            if request.method == "GET":
                return httpx.Response(200, json={
                    "message": "observed", "match_id": "round", "tick": observed.tick,
                    "state": observed.state, "finished": observed.finished, "eliminated": False,
                    "remaining_ms": 200, "last": last,
                })
            move = json.loads(request.content)
            assert move["tick"] == observed.tick
            outcome = arena.advance({"player": move["action"]})["player"]
            last = {"tick": observed.tick, "action": move["action"], "outcome": outcome}
            if observed.tick == 3:
                release.set()
            await asyncio.sleep(.001)
            return httpx.Response(200, json={"accepted": True, "tick": observed.tick})

        monkeypatch.setattr("game_bot.live_target.codex_structured", fake_model)
        try:
            async with httpx.AsyncClient(base_url="http://test", transport=httpx.MockTransport(request_wire)) as client:
                match = Match(
                    "player", LiveAdapter(client, lambda: 0), ArenaRules(), store,
                    LiveAnalyst("fixture", None), interval=0, review_every=1, review_timeout=1,
                    verified_motion=True, periodic_verified_motion=True,
                )
                await match.run()
            rows = [json.loads(line) for line in (store.logs / "player.jsonl").read_text().splitlines()]
            turns = [row for row in rows if row["event"] == "turn"]
            assert [row["tick"] for row in turns if row["submission"] == "accepted"] == list(range(8))
            assert any(row["review_pending"] and row["tick"] < 4 for row in turns)
            assert [row["tick"] for row in rows if row["event"] == "turn_outcome"] == list(range(8))
            revision = next(row for row in rows if row["event"] == "strategy")
            assert revision["tick"] >= 4
            assert turns[1]["search"]["depth_reached"] == 3
            assert turns[revision["tick"]]["strategy_revision"] == 2
            assert turns[revision["tick"]]["search"]["depth_reached"] == 1
            assert revision["strategy"]["reward_weight"] == 2
            assert revision["strategy"]["search"]["budget_ms"] == 20
            assert revision["strategy"]["analysis"]["evidence_window"] == 4
            assert sum(row["event"] == "review_requested" for row in rows) == 1
        finally:
            store.close()

    asyncio.run(verify())


def test_failed_model_uses_native_rule_evidence(monkeypatch, tmp_path):
    async def fake_model(*args):
        raise TimeoutError

    async def fake_rust(command, payload):
        assert command[-1] == "live"
        assert [json.loads(row)["operation"] for row in payload.splitlines()] == ["wrap_evidence", "numeric_evidence"]
        return b'{"ticks":[4]}\n{}\n'

    monkeypatch.setattr("game_bot.live_target.codex_structured", fake_model)
    monkeypatch.setattr("game_bot.live_target.subprocess_json", fake_rust)
    row = {
        "tick": 4, "action": "x+", "observation": {"head": [31, 4, 2]},
        "outcome": {"head": [0, 4, 2], "collision": False},
    }
    trace = {"size": [32, 32, 8], "turns": [row]}
    analyst = LiveAnalyst("fixture", tmp_path / "rust")
    result = asyncio.run(analyst.review({
        "movement_trace": trace, "strategy": Strategy().model_dump(), "match_context": {},
        "summary_id": "summary:5",
    }))
    assert result.verification["source"] == "rust_fallback" and result.verification["passed"]
    assert result.decision.strategy.rule_estimates[0].rule == "horizontal_wrap"
    assert result.decision.evidence == ["turn:4"]

import asyncio
import json

from game_bot.analyst import ReviewResult
from game_bot.domain import Candidate, Observation, ReviewDecision, Strategy, Submission
from game_bot.engine import Match
from game_bot.storage import Store


class Rules:
    def candidates(self, observation, strategy):
        return [Candidate("move", 1, 0, 1)]

    def validate_strategy(self, strategy):
        pass

    def detect_mismatch(self, observation, strategy, action, outcome):
        return None


class ScriptedAdapter:
    def __init__(self, ticks=8, ambiguous=False):
        self.tick = 0
        self.ticks = ticks
        self.ambiguous = ambiguous
        self.submissions = []
        self.show_stale_once = False

    async def observe(self):
        tick = self.tick - 1 if self.show_stale_once else self.tick
        self.show_stale_once = False
        return Observation("round", tick, {
            "bot_id": "player", "points": tick, "scores": {"player": tick, "rival": 0},
            "turns_remaining": self.ticks - tick,
        }, finished=tick >= self.ticks)

    async def submit(self, turn_id, action):
        assert turn_id == f"round:{self.tick}"
        self.submissions.append(turn_id)
        self.tick += 1
        if self.ambiguous and self.tick == 1:
            self.show_stale_once = True
            raise TimeoutError
        return Submission({"points_delta": 1})


class TestAnalyst:
    __test__ = False

    def __init__(self, gate=None, evidence=None):
        self.started = asyncio.Event()
        self.gate = gate
        self.evidence = evidence
        self.calls = 0

    async def review(self, case):
        self.calls += 1
        self.started.set()
        if self.gate:
            await self.gate.wait()
        return ReviewResult(ReviewDecision(
            decision="replace", strategy=Strategy(mode="safe"),
            reason="Use safer moves.", evidence=[self.evidence or case["summary_id"]],
        ), "test", 12, 4)

    async def close(self):
        pass


def read_log(store):
    return [json.loads(line) for line in (store.logs / "id.jsonl").read_text().splitlines()]


def test_background_review_applies_on_boundary_and_keeps_moving(tmp_path):
    async def scenario():
        store = Store(tmp_path)
        store.create("id", 1, 8, Strategy())
        gate = asyncio.Event()
        analyst = TestAnalyst(gate)
        adapter = ScriptedAdapter()
        match = Match("id", adapter, Rules(), store, analyst, review_every=4, interval=0.01)
        assert match.request_review()
        task = asyncio.create_task(match.run())
        await analyst.started.wait()
        assert not match.request_review()
        while len(adapter.submissions) < 2:
            await asyncio.sleep(0.001)
        assert store.revision("id").number == 1
        gate.set()
        summary = await task
        events = read_log(store)
        changes = [event for event in events if event["event"] == "strategy"]
        turns = {event["tick"]: event for event in events if event["event"] == "turn"}
        assert len(changes) == 1 and changes[0]["tick"] >= 2
        assert turns[changes[0]["tick"] - 1]["strategy_revision"] == 1
        assert turns[changes[0]["tick"]]["strategy_revision"] == 2
        assert summary["input_tokens"] == analyst.calls * 12
        store.close()

    asyncio.run(scenario())


def test_manual_change_wins_over_pending_review(tmp_path):
    async def scenario():
        store = Store(tmp_path)
        store.create("id", 1, 4, Strategy())
        gate = asyncio.Event()
        analyst = TestAnalyst(gate)
        match = Match("id", ScriptedAdapter(4), Rules(), store, analyst, interval=0.01)
        match.request_review()
        task = asyncio.create_task(match.run())
        await analyst.started.wait()
        match.replace(1, Strategy(mode="greedy"), "operator", "manual")
        gate.set()
        await task
        assert store.revision("id").strategy.mode == "greedy"
        assert any(event.get("disposition") == "stale_revision" for event in read_log(store))
        store.close()

    asyncio.run(scenario())


def test_timeout_invalid_evidence_and_unconfirmed_moves(tmp_path):
    async def scenario(directory, analyst, disposition):
        store = Store(directory)
        store.create("id", 1, 4, Strategy())
        adapter = ScriptedAdapter(ticks=4, ambiguous=True)
        match = Match("id", adapter, Rules(), store, analyst, review_timeout=0.008, interval=0.012)
        match.request_review()
        summary = await match.run()
        assert summary["turns"] == 4 and summary["unconfirmed_moves"] == 1
        assert adapter.submissions == [f"round:{i}" for i in range(4)]
        assert store.revision("id").number == 1
        assert any(event.get("disposition") == disposition for event in read_log(store))
        store.close()

    async def cases():
        await scenario(tmp_path / "timeout", TestAnalyst(asyncio.Event()), "error:TimeoutError")
        await scenario(tmp_path / "evidence", TestAnalyst(evidence="missing"), "invalid_evidence")

    asyncio.run(cases())


def test_invalid_strategy_response_leaves_revision_intact(tmp_path):
    class InvalidAnalyst(TestAnalyst):
        async def review(self, case):
            Strategy(reward_weight=99)

    async def scenario():
        store = Store(tmp_path)
        store.create("id", 1, 3, Strategy())
        match = Match("id", ScriptedAdapter(3), Rules(), store, InvalidAnalyst(), interval=0.01)
        match.request_review()
        summary = await match.run()
        assert summary["review_errors"] == 1
        assert store.revision("id").number == 1
        store.close()

    asyncio.run(scenario())


def test_store_redacts_secrets_and_uses_compare_and_swap(tmp_path, monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", "not-a-real-secret-key")
    store = Store(tmp_path)
    store.create("id", 1, 1, Strategy())
    store.log("id", "example", token="sensitive", nested={
        "authorization": "sensitive", "reason": "value not-a-real-secret-key", "input_tokens": 2,
    })
    assert read_log(store) == [{
        "match_id": "id", "event": "example", "nested": {"reason": "value [redacted]", "input_tokens": 2},
    }]
    assert store.replace("id", 1, Strategy(mode="safe"), "test", "reason").number == 2
    assert store.replace("id", 1, Strategy(), "test", "stale writer") is None
    store.close()

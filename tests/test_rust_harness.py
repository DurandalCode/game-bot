"""Recovery checks from docs/reliable-run.md, run against the Rust bot (bot/).

Each check plays the practice arena over the live-match contract. The binary is built with cargo
when available; set GAME_BOT_HARNESS_BIN to use a prebuilt one. Without either, the module is skipped.
"""

import asyncio
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

import pytest

from game_bot.harness import AnalystBridge, ControlClient, ControlError, bot_command, control_file
from game_bot.analyst import HeuristicAnalyst
from game_bot.harness_arena import PracticeArena


ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture(scope="session")
def rust_bot() -> Path:
    prebuilt = os.environ.get("GAME_BOT_HARNESS_BIN")
    if prebuilt:
        return Path(prebuilt)
    if shutil.which("cargo") is None:
        pytest.skip("cargo is not installed and GAME_BOT_HARNESS_BIN is not set")
    subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path", str(ROOT / "bot/Cargo.toml")],
                   check=True)
    return ROOT / "bot/target/release/game-bot-harness"


def run_bot(binary, data, arena, *, fault="", match_id="harness", extra=(), timeout=30):
    env = {**os.environ, "GAME_BOT_LIVE_TOKEN": arena.token, "GAME_BOT_HARNESS_FAULT": fault}
    return subprocess.run(bot_command(binary, data, match_id, arena.url, extra=extra), env=env,
                          capture_output=True, text=True, timeout=timeout)


def events(data, match_id="harness"):
    path = data / "matches" / f"{match_id}.jsonl"
    return [json.loads(line) for line in path.read_text().splitlines()]


def named(rows, name):
    return [row for row in rows if row["event"] == name]


@pytest.fixture
def arena():
    created = []

    def make(**options):
        options = {"tick_ms": 500, **options}
        practice = PracticeArena("local-round-1", 771, options.pop("turns", 8), **options).start()
        created.append(practice)
        return practice

    yield make
    for practice in created:
        practice.close()


def test_normal_run_and_repeat_does_not_play_again(rust_bot, tmp_path, arena):
    practice = arena()
    first = run_bot(rust_bot, tmp_path, practice)
    assert first.returncode == 0, first.stderr
    assert sorted(practice.accepted) == list(range(8))
    assert max(practice.attempts.values()) == 1 and not practice.rejected and not practice.missed
    report = (tmp_path / "matches/harness.report.md").read_text()
    assert "local-round-1" in report
    turns = named(events(tmp_path), "turn")
    assert [row["submission"] for row in turns] == ["accepted"] * 8
    assert {row["strategy_revision"] for row in turns} == {1}

    second = run_bot(rust_bot, tmp_path, practice)
    assert second.returncode == 0, second.stderr
    assert sum(practice.attempts.values()) == 8
    assert len(named(events(tmp_path), "round_finished")) == 1


def test_planner_failure_uses_fallback_move_once(rust_bot, tmp_path, arena):
    practice = arena()
    result = run_bot(rust_bot, tmp_path, practice, fault="planner_fail@0")
    assert result.returncode == 0, result.stderr
    fallback = named(events(tmp_path), "planner_fallback")
    assert [row["tick"] for row in fallback] == [0] and fallback[0]["injected"]
    assert practice.attempts[0] == 1 and practice.accepted[0] == fallback[0]["action"]
    assert sorted(practice.accepted) == list(range(8))


def test_lost_reply_after_acceptance_is_not_resent(rust_bot, tmp_path, arena):
    practice = arena(drop_response_at=2)
    result = run_bot(rust_bot, tmp_path, practice)
    assert result.returncode == 0, result.stderr
    assert practice.dropped == [2]
    assert practice.attempts[2] == 1 and max(practice.attempts.values()) == 1
    assert sorted(practice.accepted) == list(range(8))
    rows = events(tmp_path)
    turn = next(row for row in named(rows, "turn") if row["tick"] == 2)
    assert turn["submission"] == "unconfirmed"
    reconciled = named(rows, "reconciled")
    assert reconciled[0]["tick"] == 2 and reconciled[0]["result"] == "uncertain_advanced"
    assert reconciled[0]["arbiter_tick"] == 3 and reconciled[0]["applied_action"] == practice.accepted[2]


def test_stop_before_report_is_restored_from_journal(rust_bot, tmp_path, arena):
    practice = arena()
    crashed = run_bot(rust_bot, tmp_path, practice, fault="stop_before_report")
    assert crashed.returncode == 75
    assert len(named(events(tmp_path), "round_finished")) == 1
    assert not (tmp_path / "matches/harness.report.md").exists()
    attempts = sum(practice.attempts.values())

    restored = run_bot(rust_bot, tmp_path, practice, fault="stop_before_report")
    assert restored.returncode == 0, restored.stderr
    assert sum(practice.attempts.values()) == attempts == 8
    assert "local-round-1" in (tmp_path / "matches/harness.report.md").read_text()
    rebuilt = named(events(tmp_path), "report_rebuilt")
    assert rebuilt[-1]["round_already_journaled"] is True
    assert len(named(events(tmp_path), "round_finished")) == 1


def test_second_sender_is_blocked(rust_bot, tmp_path, arena):
    practice = arena(turns=12, min_interval=0.08)
    env = {**os.environ, "GAME_BOT_LIVE_TOKEN": practice.token}
    first = subprocess.Popen(bot_command(rust_bot, tmp_path, "harness", practice.url), env=env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    try:
        path = control_file(tmp_path, "harness")
        deadline = time.monotonic() + 5
        while not path.exists() and time.monotonic() < deadline:
            time.sleep(0.01)
        second = run_bot(rust_bot, tmp_path, practice)
        assert second.returncode == 3
        assert "SLOT_BUSY" in second.stderr
        assert first.wait(timeout=20) == 0
    finally:
        if first.poll() is None:
            first.kill()
    assert sorted(practice.accepted) == list(range(12))
    assert max(practice.attempts.values()) == 1


def test_restart_after_crash_continues_from_journal_without_resending(rust_bot, tmp_path, arena):
    practice = arena(turns=10, tick_ms=400)
    crashed = run_bot(rust_bot, tmp_path, practice, fault="crash_after_send@3")
    assert crashed.returncode == 75
    assert practice.attempts[3] == 1
    resumed = run_bot(rust_bot, tmp_path, practice)
    assert resumed.returncode == 0, resumed.stderr
    assert max(practice.attempts.values()) == 1, practice.attempts
    assert 3 in practice.accepted and 9 in practice.accepted
    rows = events(tmp_path)
    resume = named(rows, "resumed")[0]
    assert resume["highest_sent"] == {"local-round-1": 3}
    assert resume["unconfirmed"] == [{"round_id": "local-round-1", "tick": 3, "action": practice.accepted[3]}]
    assert [row["tick"] for row in named(rows, "send")].count(3) == 1


def test_revision_applies_at_turn_boundary_and_bridge_runs_analyst(rust_bot, tmp_path, arena):
    practice = arena(turns=40, min_interval=0.03)

    async def scenario():
        env = {**os.environ, "GAME_BOT_LIVE_TOKEN": practice.token}
        process = await asyncio.create_subprocess_exec(
            *bot_command(rust_bot, tmp_path, "harness", practice.url, analyst=True, review_every=5), env=env,
            stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL,
        )
        from game_bot.harness import wait_for_control
        client = await wait_for_control(control_file(tmp_path, "harness"), process)
        bridge = asyncio.create_task(AnalystBridge(client, HeuristicAnalyst(), 5).run())
        while (await client.status())["summary"]["tick"] < 5:
            await asyncio.sleep(0.01)
        current = (await client.status())["strategy_revision"]
        changed = await client.replace(current, {"mode": "safe"}, "test")
        assert changed["strategy_revision"] == current + 1
        with pytest.raises(ControlError):
            await client.replace(current, {"mode": "greedy"}, "test")
        with pytest.raises(ControlError):
            await client.replace(current + 1, {"search": {"depth": 30}}, "test")
        assert await process.wait() == 0
        await asyncio.wait_for(bridge, 5)
        await client.close()
        return changed["strategy_revision"]

    revision = asyncio.run(scenario())
    rows = events(tmp_path)
    strategy_event = next(row for row in named(rows, "strategy") if row["strategy_revision"] == revision)
    later = [row for row in named(rows, "turn") if row["tick"] > strategy_event["tick"]]
    assert later and all(row["strategy_revision"] >= revision for row in later)
    assert all(row["strategy_revision"] < revision for row in named(rows, "turn") if row["tick"] < strategy_event["tick"])
    assert named(rows, "review_requested") and named(rows, "review_result")
    assert sorted(practice.accepted) == list(range(40)) and not practice.missed


def test_mcp_flag_controls_rust_bot(rust_bot, tmp_path):
    import httpx
    from mcp import ClientSession
    from mcp.client.streamable_http import streamable_http_client
    from game_bot.mcp_server import create_app

    async def call(session, name, arguments):
        result = await session.call_tool(name, arguments)
        assert not result.isError, result.content
        return result.structuredContent

    async def scenario():
        app = create_app(tmp_path, 8765, rust_bot=rust_bot)
        async with app.router.lifespan_context(app):
            async with httpx.AsyncClient(transport=httpx.ASGITransport(app=app),
                                         base_url="http://127.0.0.1:8765") as http_client:
                async with streamable_http_client("http://127.0.0.1:8765/mcp", http_client=http_client) as (r, w, _):
                    async with ClientSession(r, w) as session:
                        await session.initialize()
                        started = await call(session, "start_match", {"config": {
                            "turns": 400, "interval": 0.02, "analyst": "heuristic",
                            "planner": "beam", "search_depth": 4, "beam_width": 8,
                        }})
                        args = {"match_id": started["match_id"]}
                        assert started["strategy_revision"] == 1
                        async with asyncio.timeout(5):
                            while (await call(session, "match_status", args))["summary"]["tick"] < 3:
                                await asyncio.sleep(0.02)
                        paused = await call(session, "pause_match", args)
                        assert paused["status"] == "paused" and paused["summary"]["planner"] == "rust-beam"
                        changed = await call(session, "replace_strategy", {
                            **args, "expected_revision": 1, "strategy": {"mode": "greedy"}, "reason": "test"})
                        assert changed["strategy_revision"] == 2
                        stale = await session.call_tool("replace_strategy", {
                            **args, "expected_revision": 1, "strategy": {"mode": "safe"}, "reason": "test"})
                        assert stale.isError
                        rolled_back = await call(session, "rollback_strategy", {
                            **args, "expected_revision": 2, "target_revision": 1})
                        assert rolled_back["strategy_revision"] == 3
                        assert rolled_back["strategy"]["mode"] == "balanced"
                        status = await call(session, "match_status", args)
                        first = status["arena_rules"]["first_schedulable_tick"]
                        scheduled = await call(session, "schedule_rule_change", {**args, "change": {
                            "effective_tick": first + 5, "changes": {"premium_reward": 12}}})
                        assert scheduled["scheduled"][0]["visibility"] == "hidden"
                        assert (await call(session, "review_strategy", args))["queued"]
                        assert not (await call(session, "review_strategy", args))["queued"]
                        assert (await call(session, "resume_match", args))["status"] == "running"
                        async with asyncio.timeout(5):
                            while not any(row["event"] == "review_result" for row in
                                          (await call(session, "recent_events", {**args, "limit": 20}))["result"]):
                                await asyncio.sleep(0.05)
                        history = await call(session, "strategy_history", args)
                        assert [row["revision"] for row in history["result"]][-3:] == [3, 2, 1]
                        assert len((await call(session, "recent_events", {**args, "limit": 1}))["result"]) == 1
                        await call(session, "stop_match", args)
                        async with asyncio.timeout(3):
                            while (await call(session, "match_status", args))["status"] != "stopped":
                                await asyncio.sleep(0.02)
                        final = await call(session, "match_status", args)
                        assert final["summary"]["accepted"] >= 3 and final["summary"]["unconfirmed_moves"] == 0

    asyncio.run(scenario())

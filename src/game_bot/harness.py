"""Python side of the Rust bot: process launcher, control client, analyst bridge and MCP backend.

The Rust bot (`bot/`, binary `game-bot-harness`) owns the game loop, the journal and strategy
revisions. Python talks to it only through the local control interface described in
`docs/rust-harness.md`. Analysts stay in Python: the bridge takes review cases from the bot, runs the
analyst, and posts the result. The bot checks it at the next turn boundary and never waits for it.
"""

import asyncio
import json
import logging
import os
from pathlib import Path
import subprocess
import time
from typing import Any
from uuid import uuid4

import httpx

from .analyst import Analyst, HeuristicAnalyst, OpenAIAnalyst, evidence_is_valid
from .arena import ArenaRules
from .arena_config import ScheduledRules
from .domain import Strategy
from .harness_arena import PracticeArena
from .rust_planner import RustPlanner
from .service import MatchOptions
from .storage import tail_events


LOG = logging.getLogger(__name__)
ACTIVE = ("running", "paused")


class ControlError(ValueError):
    """The bot rejected a control request (stale revision, invalid strategy, inactive match)."""


def control_file(data_dir: Path, match_id: str) -> Path:
    return data_dir / "matches" / f"{match_id}.control.json"


class ControlClient:
    """Async client for one running bot."""

    def __init__(self, port: int, token: str, timeout: float = 5):
        self.http = httpx.AsyncClient(base_url=f"http://127.0.0.1:{port}", timeout=timeout, trust_env=False,
                                      headers={"X-Control-Token": token})

    @classmethod
    def from_file(cls, path: Path) -> "ControlClient":
        info = json.loads(path.read_text())
        return cls(info["port"], info["token"])

    async def close(self) -> None:
        await self.http.aclose()

    async def call(self, method: str, path: str, body: dict | None = None, *, timeout: float | None = None) -> Any:
        response = await self.http.request(method, path, json=body, timeout=timeout or self.http.timeout)
        if response.status_code == 204:
            return None
        payload = response.json()
        if response.status_code >= 400:
            raise ControlError(payload.get("message") or payload.get("error") or f"HTTP {response.status_code}")
        return payload

    async def status(self) -> dict:
        return await self.call("GET", "/status")

    async def events(self, limit: int) -> list[dict]:
        return await self.call("GET", f"/events?limit={limit}")

    async def history(self, limit: int) -> list[dict]:
        return await self.call("GET", f"/history?limit={limit}")

    async def pause(self) -> dict:
        return await self.call("POST", "/pause")

    async def resume(self) -> dict:
        return await self.call("POST", "/resume")

    async def stop(self) -> dict:
        return await self.call("POST", "/stop")

    async def replace(self, expected: int, strategy: dict, reason: str, source: str = "operator") -> dict:
        return await self.call("POST", "/strategy", {
            "expected_revision": expected, "strategy": strategy, "reason": reason, "source": source,
        })

    async def rollback(self, expected: int, target: int) -> dict:
        return await self.call("POST", "/rollback", {"expected_revision": expected, "target_revision": target})

    async def request_review(self) -> dict:
        return await self.call("POST", "/review/request")

    async def next_review(self, wait_ms: int = 1000) -> dict | None:
        return await self.call("GET", f"/review/next?wait_ms={wait_ms}", timeout=wait_ms / 1000 + 5)

    async def review_result(self, result: dict) -> dict:
        return await self.call("POST", "/review/result", result)


def bot_command(binary: Path, data_dir: Path, match_id: str, arena_url: str, *, strategy_file: Path | None = None,
                analyst: bool = False, review_every: int = 20, review_timeout: float = 15,
                contract: str = "live", extra: tuple[str, ...] = ()) -> list[str]:
    command = [str(binary), "run", "--data", str(data_dir), "--match-id", match_id, "--arena", arena_url,
               "--contract", contract, "--review-every", str(review_every), "--review-timeout-s", str(review_timeout)]
    if strategy_file is not None:
        command += ["--strategy-file", str(strategy_file)]
    if analyst:
        command.append("--analyst")
    return command + list(extra)


async def wait_for_control(path: Path, process: asyncio.subprocess.Process | subprocess.Popen, timeout: float = 10) -> ControlClient:
    """Wait until the started process publishes its control endpoint."""
    deadline = time.monotonic() + timeout
    pid = process.pid
    while time.monotonic() < deadline:
        returncode = process.returncode if isinstance(process, asyncio.subprocess.Process) else process.poll()
        if returncode is not None:
            raise RuntimeError(f"The Rust bot exited with code {returncode} before it was ready.")
        try:
            info = json.loads(path.read_text())
            if info.get("pid") == pid:
                return ControlClient(info["port"], info["token"])
        except (OSError, ValueError, KeyError):
            pass
        await asyncio.sleep(0.02)
    raise TimeoutError("The Rust bot did not publish its control endpoint.")


class AnalystBridge:
    """Feed review cases from the bot to a Python analyst and return the results.

    Runs as a background task. The bot keeps playing with the last accepted strategy while this
    waits for the model; a late or invalid answer is rejected by the bot at the turn boundary.
    """

    def __init__(self, client: ControlClient, analyst: Analyst, timeout: float):
        self.client, self.analyst, self.timeout = client, analyst, timeout

    async def run(self) -> None:
        try:
            while True:
                try:
                    item = await self.client.next_review(wait_ms=1000)
                except (httpx.HTTPError, ControlError):
                    await asyncio.sleep(0.2)
                    continue
                if item is None:
                    status = await self.client.status()
                    if status["status"] not in ACTIVE:
                        return
                    continue
                await self.handle(item)
        except (httpx.HTTPError, asyncio.CancelledError):
            return
        finally:
            await self.analyst.close()

    async def handle(self, item: dict) -> None:
        case = item["case"]
        started = time.monotonic()
        payload: dict[str, Any] = {"review_id": item["review_id"]}
        try:
            async with asyncio.timeout(self.timeout):
                result = await self.analyst.review(case)
            decision = result.decision
            payload.update({
                "decision": decision.model_dump(mode="json"), "model": result.model,
                "input_tokens": result.input_tokens, "output_tokens": result.output_tokens,
                "verification": result.verification,
            })
            if decision.strategy is not None:
                # Validate with the Python schema too, so the bot sees the same strategy as pydantic.
                payload["decision"]["strategy"] = Strategy.model_validate(decision.strategy).model_dump(mode="json")
            if not evidence_is_valid(decision, case):
                payload["error_detail"] = "invalid_evidence"
        except Exception as error:  # Any analyst failure keeps the current strategy.
            payload.update({"error": type(error).__name__, "decision": None})
        payload["elapsed_seconds"] = round(time.monotonic() - started, 6)
        try:
            await self.client.review_result(payload)
        except ControlError:
            pass  # The bot dropped the review (timeout or finished match).


def validate_native(strategy: Strategy) -> dict:
    ArenaRules().validate_strategy(strategy)
    RustPlanner.validate_strategy(strategy)
    if strategy.motion_overrides or strategy.reward_overrides:
        raise ValueError("The Rust bot does not support conditional overrides.")
    return strategy.model_dump(mode="json")


class RustMatch:
    def __init__(self, match_id: str, process: asyncio.subprocess.Process, client: ControlClient,
                 arena: PracticeArena | None, bridge: asyncio.Task | None):
        self.id, self.process, self.client, self.arena, self.bridge = match_id, process, client, arena, bridge


class RustService:
    """MCP backend that runs each match in a Rust bot process against a practice arena."""

    def __init__(self, directory: Path, binary: Path):
        self.directory = directory.resolve()
        self.binary = binary.resolve()
        if not self.binary.is_file():
            raise ValueError(f"Rust bot binary not found: {self.binary}")
        (self.directory / "matches").mkdir(parents=True, exist_ok=True)
        self.matches: dict[str, RustMatch] = {}

    async def start(self, config: MatchOptions) -> dict:
        if config.rule_scenario not in ("fixed", "hidden", "announced"):
            raise ValueError("The Rust bot plays the fixed, hidden and announced scenarios.")
        if config.analyst == "verified-motion":
            raise ValueError("Verified motion analysis runs in the Python bot.")
        strategy = config.strategy
        if strategy.search is None:
            from .strategy_config import SearchSettings
            strategy = strategy.model_copy(update={"search": SearchSettings(
                depth=min(config.search_depth, 8), width=min(config.beam_width, 40),
                budget_ms=min(config.search_budget_ms, 45),
            )})
        native = validate_native(strategy)
        match_id = uuid4().hex
        strategy_file = self.directory / "matches" / f"{match_id}.initial-strategy.json"
        strategy_file.write_text(json.dumps(native), encoding="utf-8")
        arena = PracticeArena(match_id, config.seed, config.turns, seat=config.seat, rule_scenario=config.rule_scenario,
                              tick_ms=max(300, int(config.interval * 1000) + 200), min_interval=config.interval).start()
        analyst: Analyst | None = None
        if config.analyst == "openai":
            analyst = OpenAIAnalyst(config.model, config.profile)
        elif config.analyst == "heuristic":
            analyst = HeuristicAnalyst()
        timeout = config.review_timeout or 15
        command = bot_command(self.binary, self.directory, match_id, arena.url, strategy_file=strategy_file,
                              analyst=analyst is not None, review_every=config.review_every,
                              review_timeout=timeout + 5, extra=("--seed", str(config.seed), "--turns", str(config.turns)))
        log = (self.directory / "matches" / f"{match_id}.stderr").open("ab")
        process = await asyncio.create_subprocess_exec(
            *command, env={**os.environ, "GAME_BOT_LIVE_TOKEN": arena.token},
            stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.DEVNULL, stderr=log,
        )
        log.close()
        try:
            client = await wait_for_control(control_file(self.directory, match_id), process)
        except Exception:
            arena.close()
            raise
        bridge = asyncio.create_task(AnalystBridge(client, analyst, timeout).run()) if analyst else None
        match = RustMatch(match_id, process, client, arena, bridge)
        self.matches[match_id] = match
        asyncio.create_task(self._reap(match))
        status = await client.status()
        return {"match_id": match_id, "status": status["status"], "strategy_revision": status["strategy_revision"]}

    async def _reap(self, match: RustMatch) -> None:
        await match.process.wait()
        if match.bridge is not None:
            match.bridge.cancel()
        if match.arena is not None:
            match.arena.close()

    def _file(self, match_id: str, suffix: str) -> Path:
        if not match_id.isalnum():
            raise ValueError(f"Unknown match: {match_id}")
        return self.directory / "matches" / f"{match_id}{suffix}"

    def _known(self, match_id: str) -> None:
        if not self._file(match_id, ".revisions.jsonl").is_file():
            raise ValueError(f"Unknown match: {match_id}")

    async def _client(self, match_id: str) -> ControlClient:
        self._known(match_id)
        match = self.matches.get(match_id)
        if match is None or match.process.returncode is not None:
            raise ValueError(f"Match {match_id} is {self._stored_status(match_id)['status']}.")
        return match.client

    def _stored_status(self, match_id: str) -> dict:
        path = self._file(match_id, ".status.json")
        if path.is_file():
            return json.loads(path.read_text())
        return {"match_id": match_id, "status": "interrupted"}

    async def status(self, match_id: str) -> dict:
        self._known(match_id)
        match = self.matches.get(match_id)
        if match is not None and match.process.returncode is None:
            try:
                status = await match.client.status()
            except httpx.HTTPError:
                status = self._stored_status(match_id)
            if match.arena is not None:
                status["arena_rules"] = match.arena.arena.rule_status()
            return status
        return self._stored_status(match_id)

    async def events(self, match_id: str, limit: int) -> list[dict]:
        self._known(match_id)
        return await asyncio.to_thread(tail_events, self._file(match_id, ".jsonl"), limit)

    async def history(self, match_id: str, limit: int) -> list[dict]:
        self._known(match_id)
        rows = [json.loads(line) for line in self._file(match_id, ".revisions.jsonl").read_text().splitlines() if line]
        return [{key: row[key] for key in ("revision", "strategy", "source", "reason")} for row in reversed(rows)][:limit]

    async def pause(self, match_id: str) -> dict:
        await (await self._client(match_id)).pause()
        return await self.status(match_id)

    async def resume(self, match_id: str) -> dict:
        await (await self._client(match_id)).resume()
        return await self.status(match_id)

    async def stop(self, match_id: str) -> dict:
        await (await self._client(match_id)).stop()
        return await self.status(match_id)

    async def review(self, match_id: str) -> dict:
        return await (await self._client(match_id)).request_review()

    async def replace(self, match_id: str, expected: int, strategy: Strategy, reason: str) -> dict:
        client = await self._client(match_id)
        return await client.replace(expected, validate_native(strategy), reason)

    async def rollback(self, match_id: str, expected: int, target: int) -> dict:
        return await (await self._client(match_id)).rollback(expected, target)

    async def schedule_rules(self, match_id: str, change: ScheduledRules) -> dict:
        await self._client(match_id)
        arena = self.matches[match_id].arena
        with arena.lock:
            arena.arena.schedule_rules(change)
            return arena.arena.rule_status()

    async def close(self) -> None:
        for match in list(self.matches.values()):
            if match.process.returncode is None:
                try:
                    await match.client.stop()
                except (httpx.HTTPError, ControlError):
                    pass
        for match in list(self.matches.values()):
            try:
                async with asyncio.timeout(5):
                    await match.process.wait()
            except TimeoutError:
                match.process.kill()
                await match.process.wait()
            if match.bridge is not None:
                match.bridge.cancel()
                await asyncio.gather(match.bridge, return_exceptions=True)
            await match.client.close()
            if match.arena is not None:
                match.arena.close()


class PythonControls:
    """The same async control surface over the in-process Python `Service`."""

    def __init__(self, service):
        self.service = service

    async def start(self, config: MatchOptions) -> dict:
        return self.service.start(config)

    async def status(self, match_id: str) -> dict:
        return self.service.status(match_id)

    async def events(self, match_id: str, limit: int) -> list[dict]:
        return await self.service.events(match_id, limit)

    async def history(self, match_id: str, limit: int) -> list[dict]:
        return self.service.store.history(match_id, limit)

    async def pause(self, match_id: str) -> dict:
        self.service.active(match_id).pause()
        return self.service.status(match_id)

    async def resume(self, match_id: str) -> dict:
        self.service.active(match_id).resume()
        return self.service.status(match_id)

    async def stop(self, match_id: str) -> dict:
        self.service.active(match_id).stop()
        return self.service.status(match_id)

    async def review(self, match_id: str) -> dict:
        match = self.service.active(match_id)
        return {"queued": match.request_review(), "analyst_enabled": match.analyst is not None}

    async def replace(self, match_id: str, expected: int, strategy: Strategy, reason: str) -> dict:
        revision = self.service.active(match_id).replace(expected, strategy, "operator", reason)
        return {"strategy_revision": revision.number, "strategy": revision.strategy.model_dump()}

    async def rollback(self, match_id: str, expected: int, target: int) -> dict:
        match = self.service.active(match_id)
        if target >= expected:
            raise ValueError("Rollback must target an earlier revision.")
        target_strategy = self.service.store.revision(match_id, target)
        revision = match.replace(expected, target_strategy.strategy, "operator", f"Restored revision {target}.")
        return {"strategy_revision": revision.number, "strategy": revision.strategy.model_dump()}

    async def schedule_rules(self, match_id: str, change: ScheduledRules) -> dict:
        return self.service.schedule_rules(match_id, change)

    async def close(self) -> None:
        await self.service.close()

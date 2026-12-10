import asyncio
from collections import Counter
from dataclasses import asdict, dataclass
import json
import os
from pathlib import Path
from random import Random
import sys
import time

import httpx

from .arena import ArenaRules, DIRECTIONS, add, distance, estimated_rules
from .domain import Observation, RuleEstimate, Strategy, choose_move
from .live_evidence import NumericEvidence
from .motion_discovery import motion_row
from .planning import BeamPlanner
from .rust_planner import RustPlanner


@dataclass(frozen=True)
class BotProfile:
    name: str
    family: str
    strategy: Strategy
    delay_ms: int
    spike_probability: float = 0.0
    depth: int = 0
    width: int = 0
    search_ms: float = 0
    adaptive: bool = False
    backend: str = "python"
    model: str | None = None


def roster(mixed: bool = False) -> dict[str, BotProfile]:
    profiles = [
        BotProfile("orchard", "hunter", Strategy(mode="greedy", reward_weight=2), 8),
        BotProfile("sugar", "hunter", Strategy(mode="greedy", reward_weight=3.5, collision_weight=1.6), 15),
        BotProfile("forager", "hunter", Strategy(reward_weight=2.3, mobility_weight=0.9), 28, .015),
        BotProfile("rush", "hunter", Strategy(mode="greedy", reward_weight=4, collision_weight=.5), 46, .035),
        BotProfile("sentry", "cautious", Strategy(mode="safe", collision_weight=6, mobility_weight=.8), 7),
        BotProfile("bastion", "cautious", Strategy(mode="safe", reward_weight=.65, mobility_weight=2.2), 18),
        BotProfile("keeper", "cautious", Strategy(collision_weight=5, mobility_weight=1.6), 35, .02),
        BotProfile("tortoise", "cautious", Strategy(mode="safe", collision_weight=7, mobility_weight=3), 78, .04),
        BotProfile("pincer", "interceptor", Strategy(mode="greedy", collision_weight=1), 11),
        BotProfile("shadow", "interceptor", Strategy(collision_weight=2.8), 25),
        BotProfile("cutoff", "interceptor", Strategy(reward_weight=1.5, mobility_weight=.7), 36, .02),
        BotProfile("raider", "interceptor", Strategy(mode="greedy", collision_weight=.8), 59, .035),
        BotProfile("survey", "scout", Strategy(reward_weight=.85, mobility_weight=1.2), 12, adaptive=True),
        BotProfile("coast", "scout", Strategy(mode="safe", mobility_weight=.8), 20, adaptive=True),
        BotProfile("wander", "scout", Strategy(reward_weight=.55, collision_weight=2.5), 43, .025),
        BotProfile("perimeter", "scout", Strategy(reward_weight=1.2, mobility_weight=.3), 65, .04, adaptive=True),
        BotProfile("horizon", "search", Strategy(), 7, depth=4, width=20, search_ms=12),
        BotProfile("ledger", "search", Strategy(mode="greedy"), 15, depth=5, width=28, search_ms=20),
        BotProfile("lookout", "search", Strategy(mode="safe"), 30, .015, 6, 32, 30, True),
        BotProfile("deep", "search", Strategy(reward_weight=1.5, mobility_weight=.7), 54, .025, 8, 48, 45, True),
        BotProfile("tuner", "adaptive", Strategy(reward_weight=1.15), 8, adaptive=True),
        BotProfile("auditor", "adaptive", Strategy(mode="safe", reward_weight=1.35), 24, .01, adaptive=True),
        BotProfile("reactor", "adaptive", Strategy(mode="greedy", mobility_weight=1.1), 38, .025, adaptive=True),
        BotProfile("sentinel", "adaptive", Strategy(collision_weight=3.2, mobility_weight=1.2), 70, .04, adaptive=True),
    ]
    if mixed:
        profiles.extend([
            BotProfile("rust-grazer", "hunter", Strategy(mode="greedy"), 11,
                       depth=2, width=12, search_ms=12, adaptive=True, backend="rust"),
            BotProfile("rust-guard", "cautious", Strategy(mode="safe", mobility_weight=1.5), 14,
                       depth=3, width=18, search_ms=14, adaptive=True, backend="rust"),
            BotProfile("rust-frontier", "scout", Strategy(reward_weight=1.1, mobility_weight=1.3), 9,
                       depth=4, width=25, search_ms=20, adaptive=True, backend="rust"),
            BotProfile("rust-risk", "interceptor", Strategy(mode="greedy", collision_weight=.5), 21,
                       depth=4, width=28, search_ms=20, adaptive=True, backend="rust"),
            BotProfile("rust-depth", "search", Strategy(reward_weight=1.3), 12,
                       depth=6, width=32, search_ms=28, adaptive=True, backend="rust"),
            BotProfile("llm-sol", "analyst", Strategy(), 14, depth=4, width=22, search_ms=15,
                       backend="llm", model="gpt-6.2-sol"),
            BotProfile("llm-terra", "analyst", Strategy(), 14, depth=4, width=22, search_ms=15,
                       backend="llm", model="gpt-6.1-terra"),
            BotProfile("llm-luna", "analyst", Strategy(), 14, depth=4, width=22, search_ms=15,
                       backend="llm", model="gpt-6-luna"),
            BotProfile("super-sol-rust", "hybrid", Strategy(), 14, depth=5, width=30, search_ms=20,
                       backend="hybrid", model="gpt-6.2-sol"),
        ])
    return {profile.name: profile for profile in profiles}


class Policy:
    def __init__(self, profile: BotProfile, seed: int):
        self.profile = profile
        self.rules = ArenaRules()
        self.rng = Random(f"{seed}:{profile.name}")
        self.strategy = profile.strategy
        self.visits: Counter = Counter()
        self.probes = 0
        self.previous: Observation | None = None
        self.numeric = NumericEvidence()
        self.planner = (
            BeamPlanner(profile.depth, profile.width, profile.search_ms) if profile.depth else None
        )

    def learn(self, tick: int, last: dict | None) -> dict | None:
        if not self.profile.adaptive or not last or self.previous is None or self.previous.tick != tick - 1:
            return None
        outcome = dict(last["outcome"])
        if outcome["head"] is not None:
            outcome["head"] = tuple(outcome["head"])
        row = motion_row(self.previous.tick, last["action"], self.previous.state, outcome)
        measured = self.numeric.record(row)
        signal = (self.rules.detect_mismatch(self.previous, self.strategy, last["action"], outcome)
                  if self.previous.state["body"] and last["action"] != "wait" else None)
        if "respawn_delay" in measured:
            duration = measured["respawn_delay"]
            expected = estimated_rules(self.previous.state, self.strategy).respawn_delay
            if expected != duration.value:
                signal = {"rule": "respawn_delay", "expected": expected,
                          "observed": duration.value, "estimate": duration.value}
        if signal is None or signal["estimate"] is None:
            return None
        estimates = {item.rule: item for item in self.strategy.rule_estimates}
        estimates[signal["rule"]] = RuleEstimate(rule=signal["rule"], value=signal["estimate"])
        self.strategy = self.strategy.model_copy(update={"rule_estimates": tuple(estimates.values())})
        return signal

    def choose(self, observation: Observation, last: dict | None) -> tuple[str, dict]:
        learned = self.learn(observation.tick, last)
        self.previous = observation
        action, candidates = choose_move(self.rules, observation, self.strategy)
        reason = "weighted one-step score"
        detail = {"candidates": candidates, "learned": learned}
        head = tuple(observation.state["body"][0])
        available = [candidate for candidate in candidates if not candidate["fatal"]]
        if self.planner is not None:
            planned = self.planner.plan(observation, self.strategy, action)
            detail["search"] = asdict(planned)
            if any(candidate["action"] == planned.action for candidate in available):
                action, reason = planned.action, "beam search"
        elif self.profile.family == "interceptor" and available:
            rivals = [rival["head"] for rival in observation.state["opponents"].values() if rival["head"] is not None]
            if rivals:
                action = max(available, key=lambda move: move["score"] + 2.0 / (1 + min(
                    distance(add(head, DIRECTIONS[move["action"]]), rival) for rival in rivals
                )))["action"]
                reason = "approach a visible rival"
        elif self.profile.family == "scout":
            size = observation.state["size"]
            probes = [
                move for move in candidates if any(
                    not 0 <= coordinate < limit for coordinate, limit in zip(
                        add(head, DIRECTIONS[move["action"]])[:2], size[:2], strict=True,
                    )
                )
            ]
            if probes and self.probes < 3 and self.rng.random() < .08:
                action, reason = probes[0]["action"], "probe a horizontal edge"
                self.probes += 1
            elif available:
                self.visits[head] += 1
                action = max(available, key=lambda move: (
                    move["score"] - 0.35 * self.visits[add(head, DIRECTIONS[move["action"]])]
                    + self.rng.uniform(0, .35)
                ))["action"]
                reason = "seek newly visited cells"
        detail["reason"] = reason
        return action, detail

    def delay(self, tick_ms: int) -> float:
        delay = self.profile.delay_ms + self.rng.uniform(0, 12)
        if self.rng.random() < self.profile.spike_probability:
            delay += self.rng.uniform(tick_ms * .8, tick_ms * 1.4)
        return delay / 1000


async def play(base_url: str, profile: BotProfile, seed: int, tick_ms: int, token: str) -> None:
    policy = Policy(profile, seed)
    if profile.backend in {"llm", "hybrid"}:
        from .live_target import run_target

        native = Path(os.environ["GAME_BOT_RUST_PLANNER"]) if profile.backend == "hybrid" else None
        await run_target(base_url, profile, policy, seed, tick_ms, token,
                         Path(os.environ["GAME_BOT_TARGET_LOG"]), native)
        return
    rust = (RustPlanner(Path(os.environ["GAME_BOT_RUST_PLANNER"]), profile.depth, profile.width, profile.search_ms)
            if profile.backend == "rust" else None)
    last_tick = -1
    try:
        async with httpx.AsyncClient(base_url=base_url, timeout=None, trust_env=False,
                                     headers={"Authorization": f"Bearer {token}"}) as client:
            while True:
                response = await client.get("/arena", params={"after": last_tick})
                response.raise_for_status()
                message = response.json()
                if message["finished"] or message["eliminated"]:
                    return
                last_tick, state = message["tick"], message["state"]
                deadline = time.monotonic() + message["remaining_ms"] / 1000
                observation = Observation(message["match_id"], last_tick, state, deadline=deadline)
                if not state["body"]:
                    policy.learn(last_tick, message["last"])
                    policy.previous = observation
                    continue
                started = time.monotonic()
                if rust is None:
                    action, detail = policy.choose(observation, message["last"])
                else:
                    learned = policy.learn(last_tick, message["last"])
                    policy.previous = observation
                    fallback, candidates = choose_move(policy.rules, observation, policy.strategy)
                    failures = rust.failures
                    planned = await asyncio.to_thread(rust.plan, observation, policy.strategy, fallback)
                    action, detail = planned.action, {
                        "reason": "Rust planner", "candidates": candidates, "learned": learned,
                        "search": asdict(planned), "native_failure": rust.failures > failures,
                    }
                detail["planning_ms"] = round((time.monotonic() - started) * 1000, 4)
                if policy.strategy.rule_estimates:
                    detail["rule_estimates"] = [estimate.model_dump() for estimate in policy.strategy.rule_estimates]
                delay = policy.delay(tick_ms)
                detail["scheduled_client_delay_ms"] = round(delay * 1000, 3)
                await asyncio.sleep(delay)
                await client.post("/move", json={"tick": last_tick, "action": action, "decision": detail})
    finally:
        if rust is not None:
            rust.close()


if __name__ == "__main__":
    url, name, seed, tick_ms = sys.argv[1:]
    profiles = roster(mixed=True)
    if name == "--group":
        tokens = json.load(sys.stdin)

        async def group():
            async with asyncio.TaskGroup() as players:
                for bot, token in tokens.items():
                    players.create_task(play(url, profiles[bot], int(seed), int(tick_ms), token))

        asyncio.run(group())
    else:
        asyncio.run(play(url, profiles[name], int(seed), int(tick_ms), os.environ["GAME_BOT_LIVE_TOKEN"]))

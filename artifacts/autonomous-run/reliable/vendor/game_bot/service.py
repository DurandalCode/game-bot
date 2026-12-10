import asyncio
import logging
from pathlib import Path
from typing import Literal
from uuid import uuid4

from pydantic import BaseModel, ConfigDict, Field

from .analyst import Analyst, HeuristicAnalyst, OpenAIAnalyst, PROFILES, DEFAULT_MODEL
from .arena import Arena, ArenaAdapter, ArenaRules
from .arena_config import ScheduledRules
from .domain import Strategy
from .engine import Match
from .motion_arena import MOTION_ARENAS, MovementArena
from .motion_recovery import VerifiedMotionAnalyst
from .storage import Store, tail_events
from .strategy_config import AnalysisSettings, SearchSettings


LOG = logging.getLogger(__name__)


class MatchOptions(BaseModel):
    model_config = ConfigDict(extra="forbid")

    seed: int = Field(default=1, ge=0, le=2**63 - 1)
    turns: int = Field(default=200, ge=1, le=10000)
    seat: int = Field(default=0, ge=0, le=3)
    strategy: Strategy = Field(default_factory=Strategy)
    rule_scenario: Literal["fixed", "hidden", "announced", "movement", "movement-compound"] = "fixed"
    analyst: Literal["off", "heuristic", "openai", "verified-motion"] = "off"
    motion_provider: Literal["codex", "openai"] = "codex"
    planner: Literal["one-step", "beam"] = "one-step"
    search_depth: int = Field(default=6, ge=1, le=40)
    beam_width: int = Field(default=24, ge=1, le=512)
    search_budget_ms: float = Field(default=35.0, gt=0, le=500)
    model: str = DEFAULT_MODEL
    profile: Literal["score-v1", "risk-v1"] = PROFILES[0]
    review_every: int = Field(default=20, ge=1, le=1000)
    review_timeout: float | None = Field(default=None, gt=0, le=180)
    interval: float = Field(default=0.2, ge=0, le=2)


def new_match(
    store: Store,
    config: MatchOptions,
    analyst: Analyst | None,
    *,
    wait_for_reviews: bool = False,
    managed: bool = False,
) -> Match:
    match_id = uuid4().hex
    rules = ArenaRules()
    rules.validate_strategy(config.strategy)
    if config.strategy.search is not None and config.strategy.search.workers > 1:
        raise ValueError("Parallel search requires a Rust planner.")
    if config.rule_scenario in MOTION_ARENAS:
        arena = MOTION_ARENAS[config.rule_scenario](
            match_id, config.seed, config.turns, changed=True, seat=config.seat,
        )
    else:
        arena = Arena(match_id, config.seed, config.turns, config.seat, config.rule_scenario)
    verified_motion = config.analyst == "verified-motion"
    if verified_motion:
        if not isinstance(arena, MovementArena):
            raise ValueError("Verified motion analysis requires a movement scenario.")
        if analyst is None:
            analyst = VerifiedMotionAnalyst(arena, config.model, config.motion_provider)
    strategy = config.strategy
    settings = {}
    if config.planner == "beam" and strategy.search is None:
        settings["search"] = SearchSettings(
            depth=config.search_depth, width=config.beam_width, budget_ms=config.search_budget_ms,
        )
    if analyst is not None and strategy.analysis is None:
        settings["analysis"] = AnalysisSettings(review_every=config.review_every, evidence_window=20)
    store.create(match_id, config.seed, config.turns, strategy.model_copy(update=settings), managed=managed)
    return Match(
        match_id, ArenaAdapter(arena, rules), rules, store, analyst,
        review_every=config.review_every, review_timeout=config.review_timeout or (60 if verified_motion else 15),
        interval=config.interval, wait_for_reviews=wait_for_reviews or verified_motion, verified_motion=verified_motion,
    )


class Service:
    def __init__(self, directory: Path):
        self.store = Store(directory)
        self.store.interrupt_previous()
        self.matches: dict[str, Match] = {}
        self.tasks: dict[str, asyncio.Task] = {}

    def start(self, config: MatchOptions) -> dict:
        if config.analyst == "openai":
            analyst = OpenAIAnalyst(config.model, config.profile)
        elif config.analyst == "heuristic":
            analyst = HeuristicAnalyst()
        else:
            analyst = None
        match = new_match(self.store, config, analyst, managed=True)
        self.matches[match.id] = match
        task = asyncio.create_task(match.run(), name=f"match-{match.id}")
        self.tasks[match.id] = task
        task.add_done_callback(lambda completed: self._finish(match.id, completed))
        return {"match_id": match.id, "status": match.status, "strategy_revision": 1}

    def _finish(self, match_id: str, task: asyncio.Task) -> None:
        self.tasks.pop(match_id, None)
        self.matches.pop(match_id, None)
        if not task.cancelled() and (error := task.exception()) is not None:
            LOG.error("Match %s failed: %s", match_id, type(error).__name__)

    def active(self, match_id: str) -> Match:
        record = self.store.get_match(match_id)
        match = self.matches.get(match_id)
        if match is None or match.status not in ("running", "paused"):
            status = match.status if match is not None else record["status"]
            raise ValueError(f"Match {match_id} is {status}.")
        return match

    def status(self, match_id: str) -> dict:
        record = self.store.get_match(match_id)
        revision = self.store.revision(match_id)
        if match := self.matches.get(match_id):
            record["status"] = match.status
            record["summary"] = match.summary()
            record["review_pending"] = match.pending is not None or match.review_requested
            if isinstance(match.adapter, ArenaAdapter):
                record["arena_rules"] = match.adapter.arena.rule_status()
        return {**record, "strategy_revision": revision.number, "strategy": revision.strategy.model_dump()}

    def schedule_rules(self, match_id: str, change: ScheduledRules) -> dict:
        match = self.active(match_id)
        if not isinstance(match.adapter, ArenaAdapter):
            raise ValueError("Rule changes are available in the local arena.")
        arena = match.adapter.arena
        arena.schedule_rules(change)
        self.store.log(
            match_id, "arena_rules_scheduled", round_id=arena.round_id, tick=arena.tick,
            change=change.model_dump(exclude_none=True),
        )
        return arena.rule_status()

    async def events(self, match_id: str, limit: int) -> list[dict]:
        self.store.get_match(match_id)
        return await asyncio.to_thread(tail_events, self.store.logs / f"{match_id}.jsonl", limit)

    async def close(self) -> None:
        for match in self.matches.values():
            match.stop()
        await asyncio.gather(*self.tasks.values(), return_exceptions=True)
        self.store.close()

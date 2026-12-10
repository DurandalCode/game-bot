import asyncio
from collections import Counter, deque
from dataclasses import asdict, dataclass
from statistics import median, quantiles
import time
from typing import Any

from .analyst import Analyst, ReviewResult, evidence_is_valid
from .arena import estimated_rules
from .domain import ContractUnrecovered, GameAdapter, GameRules, MovePlanner, Observation, Strategy, choose_move
from .motion_discovery import MotionTrace, motion_row
from .planning import BeamPlanner
from .storage import Revision, Store, clean


@dataclass(frozen=True)
class CompletedReview:
    result: ReviewResult | None
    elapsed: float
    error: str | None = None


@dataclass(frozen=True)
class PendingReview:
    round_id: str
    tick: int
    revision: int
    public_rule_revision: int | None
    case: dict
    task: asyncio.Task[CompletedReview]


class Match:
    def __init__(
        self,
        match_id: str,
        adapter: GameAdapter,
        rules: GameRules,
        store: Store,
        analyst: Analyst | None,
        *,
        planner: MovePlanner | None = None,
        review_every: int = 20,
        review_timeout: float = 15,
        interval: float = 0.2,
        wait_for_reviews: bool = False,
        verified_motion: bool = False,
        periodic_verified_motion: bool = False,
        submit_timeout: float = 5,
        verified_review_budget: int = 4,
    ):
        self.id = match_id
        self.adapter = adapter
        self.rules = rules
        self.store = store
        self.analyst = analyst
        self.planner = planner
        self.review_every = review_every
        self.review_timeout = review_timeout
        self.interval = interval
        self.wait_for_reviews = wait_for_reviews
        self.submit_timeout = submit_timeout
        self.motion_trace = MotionTrace(verified_review_budget) if verified_motion else None
        self.verified_review_budget = verified_review_budget
        self.periodic_verified_motion = periodic_verified_motion
        self.awaiting_outcome: tuple[Observation, int, Strategy] | None = None
        self.status = "running"
        self.ready = asyncio.Event()
        self.ready.set()
        self.stopping = False
        self.last_observation: Observation | None = None
        self.recent: deque[dict] = deque(maxlen=240)
        self.pending: PendingReview | None = None
        self.review_requested = False
        self.last_review_turn: str | None = None
        self.last_review_tick = 0
        self.highest_tick: dict[str, int] = {}
        self.counts: Counter[str] = Counter()
        self.review_seconds = 0.0
        self.planning_ms: list[float] = []
        self.planning_samples: deque[dict] = deque(maxlen=240)
        self.last_mismatch: dict | None = None

    def pause(self) -> None:
        if self.status == "running":
            self.status = "paused"
            self.ready.clear()
            self.store.set_status(self.id, self.status)

    def resume(self) -> None:
        if self.status == "paused":
            self.status = "running"
            self.store.set_status(self.id, self.status)
            self.ready.set()

    def stop(self) -> None:
        if self.status in ("running", "paused"):
            self.stopping = True
            self.status = "stopping"
            self.ready.set()
            if self.pending is not None:
                self.pending.task.cancel()

    def request_review(self) -> bool:
        if self.analyst is None or self.pending is not None or self.review_requested:
            return False
        if self.motion_trace is not None and not self.motion_trace.triggers:
            return False
        self.review_requested = True
        return True

    def replace(self, expected: int, strategy: Strategy, source: str, reason: str) -> Revision:
        self.rules.validate_strategy(strategy)
        if strategy.search and strategy.search.workers > 1 and not getattr(self.planner, "supports_parallel", False):
            raise ValueError("This planner does not support parallel search.")
        if validate := getattr(self.planner, "validate_strategy", None):
            validate(strategy)
        revision = self.store.replace(self.id, expected, strategy, source, reason)
        if revision is None:
            raise ValueError(f"Strategy revision {expected} is stale.")
        observation = self.last_observation
        self.store.log(
            self.id, "strategy", bot_id="player", round_id=observation.round_id if observation else None,
            tick=observation.tick if observation else None, strategy_revision=revision.number,
            parent_revision=expected, strategy=strategy.model_dump(), source=source, reason=reason,
        )
        self.counts["strategy_changes"] += 1
        return revision

    def summary(self) -> dict:
        state = self.last_observation.state if self.last_observation else {}
        scores = state.get("scores", {})
        points = state.get("points", 0)
        bot_id = state.get("bot_id", "player")
        higher = sum(score > points for name, score in scores.items() if name != bot_id)
        tied = sum(score == points for name, score in scores.items() if name != bot_id)
        p95 = (
            quantiles(self.planning_ms, n=100, method="inclusive")[94]
            if len(self.planning_ms) > 1
            else next(iter(self.planning_ms), 0.0)
        )
        return {
            "planner": "beam" if self.planner is not None or self.store.revision(self.id).strategy.search else "one-step",
            "planning_p50_ms": round(median(self.planning_ms), 3) if self.planning_ms else 0.0,
            "planning_p95_ms": round(p95, 3),
            "search_expanded_states": self.counts["search_expanded_states"],
            "search_budget_hits": self.counts["search_budget_hits"],
            "round_id": self.last_observation.round_id if self.last_observation else None,
            "tick": self.last_observation.tick if self.last_observation else 0,
            "points": points,
            "place": 1 + higher + tied / 2 if scores else None,
            "win": bool(scores) and not higher and not tied,
            "scores": scores,
            "collisions": state.get("collisions", 0),
            "turns": self.counts["turns"],
            "rule_mismatches": self.counts["rule_mismatches"],
            "unconfirmed_moves": self.counts["unconfirmed_moves"],
            "strategy_changes": self.counts["strategy_changes"],
            "reviews": self.counts["reviews"],
            "review_errors": self.counts["review_errors"],
            "review_seconds": round(self.review_seconds, 6),
            "input_tokens": self.counts["input_tokens"],
            "output_tokens": self.counts["output_tokens"],
        }

    def make_case(self, observation: Observation, revision: Revision) -> dict:
        state = observation.state
        evidence_window = revision.strategy.analysis.evidence_window if revision.strategy.analysis else None
        planning_context = {
            "remaining_ms": max(0, (observation.deadline - time.monotonic()) * 1000)
            if observation.deadline is not None else None,
            "recent": list(self.planning_samples)[-(evidence_window or 32):],
        }
        if self.motion_trace is not None:
            trace = self.motion_trace.payload(state["size"])
            summary_id = f"summary:{observation.tick}"
            return {
                "round_id": observation.round_id, "tick": observation.tick,
                "strategy_revision": revision.number, "strategy": revision.strategy.model_dump(),
                "summary_id": summary_id, "trigger_ticks": list(self.motion_trace.triggers),
                "movement_trace": trace,
                "match_context": {key: state.get(key) for key in ("points", "scores", "collisions", "turns_remaining")},
                "planning_context": planning_context,
                "evidence": {summary_id: {"trigger_ticks": list(self.motion_trace.triggers)},
                             **{f"turn:{row['tick']}": {"tick": row["tick"]} for row in trace["turns"]}},
            }
        scores = state.get("scores", {})
        player_id = state.get("bot_id", "player")
        rival_scores = {key: value for key, value in scores.items() if key != player_id}
        points = state.get("points", 0)
        summary_id = f"summary:{observation.tick}"
        recent = list(self.recent)[-(evidence_window or 20):]
        proven_outcomes = [row for row in recent if row["confirmed"]]
        recent_scores = [row["scores"] for row in recent if row["scores"]]

        def leader(board: dict) -> str | None:
            return max(board, key=board.__getitem__) if board else None

        metrics = {
            "turns_remaining": state.get("turns_remaining"),
            "leader_gap": max(rival_scores.values(), default=points) - points,
            "leader_changed": bool(recent_scores) and leader(recent_scores[0]) != leader(scores),
            "recent_points": sum(row["points_delta"] for row in proven_outcomes),
            "recent_collisions": sum(row["collision"] for row in proven_outcomes),
            "recent_confirmed_turns": len(proven_outcomes),
            "rule_mismatches": [
                {"id": row["id"], **row["rule_mismatch"]}
                for row in proven_outcomes if row.get("rule_mismatch")
            ],
            "reachable_high_value_reward": any(
                choice.reward >= 2.0 and not choice.fatal
                for choice in self.rules.candidates(observation, revision.strategy)
            ),
        }
        return {
            "round_id": observation.round_id,
            "tick": observation.tick,
            "strategy_revision": revision.number,
            "strategy": revision.strategy.model_dump(),
            "summary_id": summary_id,
            "metrics": metrics,
            "planning_context": planning_context,
            "evidence": {
                summary_id: metrics,
                f"observation:{observation.tick}": state,
                **{row["id"]: row for row in recent},
            },
        }

    async def _review(self, case: dict) -> CompletedReview:
        started = time.monotonic()
        assert self.analyst is not None
        try:
            async with asyncio.timeout(self.review_timeout):
                result = await self.analyst.review(case)
                return CompletedReview(result, time.monotonic() - started)
        except Exception as error:
            return CompletedReview(None, time.monotonic() - started, type(error).__name__)

    def _start_review(self, observation: Observation, revision: Revision) -> None:
        case = clean(self.make_case(observation, revision), self.store.secrets)
        self.pending = PendingReview(
            observation.round_id, observation.tick, revision.number,
            observation.state.get("public_rule_revision"), case,
            asyncio.create_task(self._review(case)),
        )
        self.last_review_turn = observation.turn_id
        self.last_review_tick = observation.tick
        self.review_requested = False
        if self.motion_trace is not None:
            self.motion_trace.requested()
        self.store.log(
            self.id, "review_requested", bot_id="player", round_id=observation.round_id,
            tick=observation.tick, strategy_revision=revision.number, case=case,
        )

    def _accept_review(self, observation: Observation, *, finished: bool = False) -> None:
        pending = self.pending
        if pending is None or not pending.task.done():
            return
        self.pending = None
        self.counts["reviews"] += 1
        result = None
        elapsed = 0.0
        if pending.task.cancelled():
            disposition = "cancelled"
        else:
            completion = pending.task.result()
            result, elapsed = completion.result, completion.elapsed
            if result is not None and result.verification is not None:
                self.store.log(
                    self.id, "review_verification", bot_id="player", round_id=pending.round_id,
                    tick=observation.tick, requested_tick=pending.tick, strategy_revision=pending.revision,
                    model=result.model, verification=result.verification,
                )
            if completion.error:
                disposition = f"error:{completion.error}"
                self.counts["review_errors"] += 1
            elif finished:
                disposition = "match_finished"
            elif pending.round_id != observation.round_id:
                disposition = "stale_round"
            elif pending.public_rule_revision != observation.state.get("public_rule_revision"):
                disposition = "stale_public_rules"
            elif self.store.revision(self.id).number != pending.revision:
                disposition = "stale_revision"
            elif not evidence_is_valid(result.decision, pending.case):
                disposition = "invalid_evidence"
                self.counts["review_errors"] += 1
            elif self.motion_trace is not None and not (result.verification or {}).get("passed"):
                disposition = "verification_rejected"
            elif self.motion_trace is not None and any(
                rule not in self.motion_trace.numeric.latest or self.motion_trace.numeric.latest[rule].value != value
                for rule, value in (result.verification or {}).get("numeric_updates", {}).items()
            ):
                disposition = "stale_evidence"
            elif result.decision.strategy is None:
                disposition = "kept"
            elif result.decision.strategy == self.store.revision(self.id).strategy:
                disposition = "unchanged_parameters"
            else:
                try:
                    self.replace(pending.revision, result.decision.strategy, "analyst", result.decision.reason)
                    disposition = "applied"
                except ValueError:
                    disposition = "invalid_strategy"
                    self.counts["review_errors"] += 1

        self.review_seconds += elapsed
        if result is not None:
            self.counts["input_tokens"] += result.input_tokens
            self.counts["output_tokens"] += result.output_tokens
        self.store.log(
            self.id, "review_result", bot_id="player", round_id=pending.round_id,
            tick=observation.tick, requested_tick=pending.tick, strategy_revision=pending.revision,
            disposition=disposition, elapsed_seconds=round(elapsed, 6),
            response=result.decision.model_dump() if result else None, model=result.model if result else None,
            input_tokens=result.input_tokens if result else 0, output_tokens=result.output_tokens if result else 0,
        )

    def _record_outcome(self, observation: Observation, strategy: Strategy, revision: int,
                        action: str, outcome: dict | None) -> dict | None:
        mismatch = self.rules.detect_mismatch(observation, strategy, action, outcome) if outcome else None
        if self.motion_trace is not None and outcome is not None:
            expected = (estimated_rules(observation.state, strategy).model_dump()
                        if self.periodic_verified_motion and "public_rules" in observation.state else None)
            self.motion_trace.record(motion_row(observation.tick, action, observation.state, outcome), mismatch, expected)
            self.review_requested = bool(self.motion_trace.triggers)
        if mismatch is not None:
            self.counts["rule_mismatches"] += 1
            if self.motion_trace is None and self.analyst is not None and mismatch != self.last_mismatch:
                self.review_requested = True
                self.last_mismatch = mismatch
        evidence = {
            "id": f"turn:{observation.tick}",
            "action": action,
            "strategy_revision": revision,
            "confirmed": outcome is not None,
            "points_delta": (outcome or {}).get("points_delta", 0),
            "collision": (outcome or {}).get("collision", False),
            "respawned": (outcome or {}).get("respawned", False),
            "rule_mismatch": mismatch,
            "scores": observation.state.get("scores", {}),
        }
        if self.recent and self.recent[-1]["id"] == evidence["id"]:
            self.recent.pop()
        self.recent.append(evidence)
        return mismatch

    def _reconcile_outcome(self, observation: Observation) -> None:
        if self.awaiting_outcome is None:
            return
        prior, revision, strategy = self.awaiting_outcome
        if observation.round_id == prior.round_id and observation.tick <= prior.tick:
            return
        self.awaiting_outcome = None
        observed = observation.last_move
        if observed is None or observed.tick != prior.tick or observation.round_id != prior.round_id:
            return
        mismatch = self._record_outcome(prior, strategy, revision, observed.action, observed.outcome)
        self.store.log(
            self.id, "turn_outcome", tick=prior.tick, round_id=prior.round_id,
            strategy_revision=revision, action=observed.action, outcome=observed.outcome, rule_mismatch=mismatch,
        )

    async def _take_turn(self, observation: Observation) -> None:
        revision = self.store.revision(self.id)
        started = time.monotonic()
        fallback, candidates = choose_move(self.rules, observation, revision.strategy)
        action = fallback
        search = None
        review_pending = self.pending is not None and not self.pending.task.done()
        planner = self.planner
        if planner is None and revision.strategy.search is not None:
            settings = revision.strategy.search
            planner = BeamPlanner(settings.depth, settings.width, settings.budget_ms)
        if planner is not None:
            search = await asyncio.to_thread(planner.plan, observation, revision.strategy, fallback)
            if self.stopping or not self.ready.is_set():
                return
            if any(move["action"] == search.action and not move["fatal"] for move in candidates):
                action = search.action
            self.counts["search_expanded_states"] += search.expanded_states
            self.counts["search_budget_hits"] += search.stop_reason == "time_budget"
        elapsed_ms = (time.monotonic() - started) * 1000
        self.planning_ms.append(elapsed_ms)
        self.planning_samples.append({
            "tick": observation.tick, "strategy_revision": revision.number,
            "planning_ms": round(elapsed_ms, 3), "search": asdict(search) if search else None,
        })
        self.highest_tick[observation.round_id] = observation.tick
        outcome = None
        frame = None
        try:
            remaining = self.submit_timeout
            if observation.deadline is not None:
                remaining = min(remaining, observation.deadline - time.monotonic())
            if remaining <= 0:
                status = "deadline_missed"
            else:
                async with asyncio.timeout(remaining):
                    submission = await self.adapter.submit(observation.turn_id, action)
                    outcome, frame = submission.outcome, submission.frame
                    status = "confirmed" if outcome is not None else "accepted"
        except ContractUnrecovered:
            status = "contract_rejected"
            self.counts["contract_rejections"] += 1
            self.stopping = True
        except (TimeoutError, ConnectionError):
            status = "unconfirmed"
            self.counts["unconfirmed_moves"] += 1

        if outcome is None:
            self.awaiting_outcome = (observation, revision.number, revision.strategy)
        mismatch = self._record_outcome(observation, revision.strategy, revision.number, action, outcome)
        self.counts["turns"] += 1
        self.store.log(
            self.id, "turn", bot_id="player", round_id=observation.round_id, tick=observation.tick,
            turn_id=observation.turn_id, strategy_revision=revision.number, strategy=revision.strategy.model_dump(),
            observation=observation.state, candidates=candidates, action=action,
            planning_ms=round(elapsed_ms, 3), one_step_action=fallback,
            search=asdict(search) if search else None,
            review_pending=review_pending,
            submission=status, outcome=outcome, rule_mismatch=mismatch, frame=frame,
        )

    async def run(self) -> dict:
        observation_failures = 0
        try:
            self.store.log(self.id, "match_started")
            while not self.stopping:
                await self.ready.wait()
                if self.stopping:
                    break
                try:
                    async with asyncio.timeout(5):
                        observation = await self.adapter.observe()
                    observation_failures = 0
                except (TimeoutError, ConnectionError) as error:
                    observation_failures += 1
                    self.store.log(self.id, "observation_error", consecutive_failures=observation_failures,
                                   error=type(error).__name__)
                    if observation_failures >= 3:
                        raise
                    await asyncio.sleep(max(self.interval, 0.05))
                    continue
                previous = self.last_observation
                if previous and previous.round_id != observation.round_id:
                    self.recent.clear()
                    self.planning_samples.clear()
                    self.last_review_tick = 0
                    self.last_mismatch = None
                    if self.motion_trace is not None:
                        self.motion_trace = MotionTrace(self.verified_review_budget)
                        self.review_requested = False
                if previous and previous.round_id == observation.round_id and observation.tick < previous.tick:
                    await asyncio.sleep(max(self.interval, 0.02))
                    continue
                self.last_observation = observation
                self._reconcile_outcome(observation)
                change = observation.state.get("public_rule_change")
                if change and (
                    previous is None or previous.round_id != observation.round_id
                    or observation.state["public_rule_revision"] != previous.state.get("public_rule_revision")
                ):
                    active = self.store.revision(self.id)
                    preserved = tuple(
                        estimate for estimate in active.strategy.rule_estimates
                        if estimate.rule not in change["changes"]
                    )
                    if preserved != active.strategy.rule_estimates:
                        self.replace(
                            active.number, active.strategy.model_copy(update={"rule_estimates": preserved}),
                            "announced_rules", "Replaced hypotheses for rules announced by the arena.",
                        )
                    if self.analyst is not None and self.motion_trace is None:
                        self.review_requested = True
                if observation.finished:
                    break
                if not self.ready.is_set() or self.stopping:
                    continue
                if observation.tick <= self.highest_tick.get(observation.round_id, -1):
                    await asyncio.sleep(max(self.interval, 0.02))
                    continue

                self._accept_review(observation)
                periodic = self.motion_trace is None or self.periodic_verified_motion
                review_budget = self.motion_trace is None or self.motion_trace.attempts < self.motion_trace.budget
                revision = self.store.revision(self.id)
                cadence = revision.strategy.analysis.review_every if revision.strategy.analysis else self.review_every
                scheduled = periodic and (
                    observation.tick - self.last_review_tick >= cadence if revision.strategy.analysis
                    else observation.tick > 0 and observation.tick % cadence == 0
                )
                if (
                    self.analyst is not None and self.pending is None and review_budget
                    and self.last_review_turn != observation.turn_id
                    and (self.review_requested or scheduled)
                ):
                    self._start_review(observation, revision)
                    if self.wait_for_reviews:
                        await asyncio.wait({self.pending.task})
                        if self.stopping or not self.ready.is_set():
                            continue
                        self._accept_review(observation)
                await self._take_turn(observation)
                await asyncio.sleep(self.interval)
            if self.counts["contract_rejections"]:
                self.status = "contract_rejected"
            else:
                self.status = "stopped" if self.stopping else "finished"
        except asyncio.CancelledError:
            self.status = "interrupted"
            raise
        except Exception as error:
            self.status = "failed"
            self.store.log(self.id, "match_error", error=type(error).__name__)
            raise
        finally:
            if self.pending is not None and self.last_observation is not None:
                self.pending.task.cancel()
                await asyncio.gather(self.pending.task, return_exceptions=True)
                self._accept_review(self.last_observation, finished=True)
            if self.analyst is not None:
                await self.analyst.close()
            summary = self.summary()
            self.store.log(self.id, "match_finished", status=self.status, summary=summary)
            self.store.set_status(self.id, self.status, summary)
        return summary

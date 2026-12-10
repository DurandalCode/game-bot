"""Background rule detector, adviser, and the gameplay-side application boundary."""
from collections import Counter, deque
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
import json
from pathlib import Path
from time import perf_counter_ns, sleep

import adviser
from detect import ConfirmedTurn, Detector


PROFILE_REVISION = "snake-v1"
PROFILES = {name: {"name": name, "revision": PROFILE_REVISION} for name in ("low", "high")}


@dataclass(frozen=True)
class Request:
    turn: dict
    profile: str
    generation: int
    source_tick: int
    earliest_tick: int


class RuleWorker:
    def __init__(self, policy_path: Path, turns: int, fault: str):
        self.policy = adviser.Policy.read(json.loads(policy_path.read_bytes()))
        self.turns = turns
        self.fault = fault
        self.detector = Detector()

    def process(self, request: Request):
        started = perf_counter_ns()
        projected = request.turn
        turn = ConfirmedTurn(**{key: projected[key] for key in ConfirmedTurn.__dataclass_fields__})
        events = self.detector.consume(turn)
        hints = []
        for event in events:
            update = adviser.snake_update(event, turn.match_id, turn.player, self.turns)
            if update is None:
                continue
            tick, signal = update
            if tick >= self.turns:
                continue
            snapshot = adviser.Snapshot(
                turn.match_id, turn.player, tick, self.turns - tick,
                adviser.Profile.read(PROFILES[request.profile]), signal,
            )
            recommendation = adviser.recommend(self.policy, snapshot)
            hints.append(recommendation)
        delay = self.fault == "delay" and any(hint["action"] == "switch" for hint in hints)
        if delay:
            sleep(.5)
        dropped = self.fault == "drop" and any(hint["action"] == "switch" for hint in hints)
        if dropped:
            hints = [hint for hint in hints if hint["action"] != "switch"]
        return {
            "events": events, "hints": hints, "dropped": dropped,
            "worker_ms": (perf_counter_ns() - started) / 1e6,
            "started_ns": started, "completed_ns": perf_counter_ns(),
        }


class ProfileController:
    def __init__(self, match_id, player, initial, policy_revision):
        self.match_id = match_id
        self.player = player
        self.active = initial
        self.generation = 1
        self.policy_revision = policy_revision

    def accept(self, hint, expected_generation, tick):
        target = hint["recommended_profile"]
        if hint["action"] != "switch":
            return "keep"
        if (hint["round_id"], hint["subject"], hint["policy_revision"]) != (
            self.match_id, self.player, self.policy_revision,
        ):
            return "wrong_scope"
        if not hint["at_tick"] <= tick < hint["expires_at_tick"]:
            return "expired_or_future"
        if expected_generation != self.generation or hint["current_profile"] != PROFILES[self.active]:
            return "stale_revision"
        if PROFILES.get(target["name"]) != target or target["name"] == self.active:
            return "unsupported_profile"
        self.active = target["name"]
        self.generation += 1
        return "applied"


class Background:
    """The game only polls completed work. Logical simulation fences outside the tick executor."""
    def __init__(self, controller, policy_path, turns, clock, fault):
        self.controller = controller
        self.clock = clock
        self.worker = RuleWorker(policy_path, turns, fault)
        self.pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix="rule-and-profile")
        self.pending = deque()
        self.counters = Counter()

    def submit(self, turn):
        source = turn["tick"] + 1
        request = Request(turn, self.controller.active, self.controller.generation, source,
                          source + (self.clock == "logical"))
        self.pending.append((request, self.pool.submit(self.worker.process, request)))
        self.counters["confirmed_inputs"] += 1

    def logical_fence(self, next_tick):
        if self.clock == "logical":
            for request, future in self.pending:
                if request.earliest_tick > next_tick:
                    break
                future.exception(timeout=3)

    def poll(self, tick, emit, *, finished=False):
        transitions = []
        while self.pending:
            request, future = self.pending[0]
            if not future.done() or (request.earliest_tick > tick and not finished):
                break
            self.pending.popleft()
            try:
                payload = future.result()
            except Exception as error:
                self.counters["worker_errors"] += 1
                emit({"event": "worker_error", "tick": tick, "source_tick": request.source_tick,
                      "error": repr(error)})
                continue
            if payload["events"] or payload["hints"] or payload["dropped"]:
                emit({"event": "background_result", "received_tick": tick, "source_tick": request.source_tick,
                      "request_generation": request.generation, **payload})
            if payload["dropped"]:
                self.counters["dropped_recommendations"] += 1
            for hint in payload["hints"]:
                self.counters[f"recommendation_{hint['action']}"] += 1
                status = "round_finished" if finished and hint["action"] == "switch" else (
                    self.controller.accept(hint, request.generation, tick)
                )
                self.counters[f"decision_{status}"] += 1
                row = {"event": "application", "tick": tick, "status": status,
                       "profile_now": self.controller.active, "generation_now": self.controller.generation,
                       "expected_generation": request.generation, "recommendation": hint}
                emit(row)
                if status == "applied":
                    signal = hint["basis"]["signal"]
                    transitions.append({"tick": tick, "profile": self.controller.active,
                                        "evidence_tick": signal["observed_tick"],
                                        "revision": self.controller.generation, "source": "adviser"})
        if not finished and self.pending and not self.pending[0][1].done():
            self.counters["ticks_worker_pending"] += 1
        return transitions

    def close(self):
        self.pool.shutdown(wait=True, cancel_futures=False)

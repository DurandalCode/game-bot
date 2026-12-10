from collections import deque
import json
from pathlib import Path
from typing import Literal

from pydantic import BaseModel, ConfigDict, Field, StrictInt

from .arena import DIRECTIONS, MotionMap, Point, SIZE, add
from .domain import Strategy
from .live_evidence import NumericEvidence
from .motion_arena import MovementArena
from .motion_config import MotionOverride


PROMPT = """Check these player-visible 3D game records for an unannounced movement change.
Use only the supplied JSON. Each row has a commanded direction, pre-move head and raw tile
metadata for its starting position (when present), plus the actual outcome. Normally x+/x-,
y+/y-, z+/z- move one cell along the named axis. Collisions can obscure where a move would land.
New metadata can be present without changing gameplay. Check comparable moves and explain the
smallest rule that fits. Cite at most eight exact turn IDs, including moves before and after the
suspected change. Keep the explanation under 1000 characters.
If you find a conditional redirection, return a motion_override as follows. tiles_path points
to the tile array relative to observation. entry_path and exit_path point to fields in one tile.
If the commanded direction equals that tile's entry value and all equalities match, substitute
the direction at exit_path before testing for collisions. Each equality has left and right paths
relative to the same tile. Missing fields are ignored. Use arrays of JSON keys for paths.
For verification, cite two successful post-change turns with the same commanded direction:
one affected and one unaffected. Predict the resulting head coordinates for each in an empty
arena. Explain why the two moves distinguish the rule. Use null for unsupported settings or probes."""


class MovementProbe(BaseModel):
    model_config = ConfigDict(extra="forbid")

    affected_turn: int
    control_turn: int
    affected_landing: list[StrictInt] = Field(min_length=3, max_length=3)
    control_landing: list[StrictInt] = Field(min_length=3, max_length=3)


class MovementDiagnosis(BaseModel):
    model_config = ConfigDict(extra="forbid")

    status: Literal["changed", "unchanged", "insufficient_evidence"]
    explanation: str = Field(min_length=1, max_length=2400)
    evidence: list[int] = Field(max_length=12)
    motion_override: MotionOverride | None
    verification: MovementProbe | None


def motion_row(tick: int, action: str, state: dict, outcome: dict) -> dict:
    head = state["body"][0] if state["body"] else None
    observation = {"head": head}
    if "tiles" in state and head is not None:
        observation["tiles"] = [tile for tile in state["tiles"] if tuple(tile["position"]) == tuple(head)]
    details = {"head": outcome["head"], "collision": outcome["collision"]}
    if "reward" in outcome:
        details.update({key: outcome.get(key) for key in ("reward", "points_delta", "respawned")})
        observation["points"] = state.get("points")
        if outcome["head"] is not None and outcome["reward"] > 0:
            observed_head = tuple(outcome["head"])
            observation["food_kind"] = next((
                item["kind"] for item in state.get("food", ()) if tuple(item["position"]) == observed_head
            ), None)
    return {
        "tick": tick, "action": action, "observation": observation,
        "outcome": details,
    }


class MotionTrace:
    def __init__(self, budget: int = 4):
        self.early: list[dict] = []
        self.recent: deque[dict] = deque(maxlen=240)
        self.seen: set[tuple] = set()
        self.triggers: list[int] = []
        self.attempts = 0
        self.budget = budget
        self.numeric = NumericEvidence()

    def record(self, row: dict, mismatch: dict | None, expected: dict | None = None) -> None:
        if len(self.early) < 8:
            self.early.append(row)
        self.recent.append(row)
        previous = self.numeric.latest.copy()
        observed = self.numeric.record(row)
        if self.attempts >= self.budget:
            return
        if (mismatch is not None and mismatch["rule"] in {"conditional_motion", "horizontal_wrap"}
                and row["outcome"]["head"] is not None):
            key = (tuple(row["observation"]["head"]), row["action"], tuple(row["outcome"]["head"]))
            if key not in self.seen:
                self.seen.add(key)
                self.triggers.append(row["tick"])
        if expected is not None and any(
            expected.get(rule) != witness.value and (rule not in previous or previous[rule].value != witness.value)
            for rule, witness in observed.items()
        ) and row["tick"] not in self.triggers:
            self.triggers.append(row["tick"])

    def payload(self, size: tuple) -> dict:
        rows = {row["tick"]: row for row in (*self.early, *self.recent)}
        return {"schema_version": 1, "size": size, "turns": list(rows.values())}

    def requested(self) -> None:
        self.attempts += 1
        self.triggers.clear()


def blind_input(log: Path) -> dict:
    rows = []
    with log.open(encoding="utf-8") as file:
        for line in file:
            event = json.loads(line)
            if event["event"] != "turn" or event["submission"] != "confirmed":
                continue
            rows.append(motion_row(event["tick"], event["action"], event["observation"], event["outcome"]))
    return {"schema_version": 1, "size": SIZE, "turns": rows}


def successful_steps(payload: dict) -> list[dict]:
    return [
        row for row in payload["turns"] if row["action"] in DIRECTIONS
        and not row["outcome"]["collision"] and row["outcome"]["head"] is not None
    ]


def redirected(row: dict) -> bool:
    nominal = add(tuple(row["observation"]["head"]), DIRECTIONS[row["action"]])
    return tuple(row["outcome"]["head"]) != nominal


def heuristic(payload: dict) -> MovementDiagnosis:
    steps = successful_steps(payload)
    deviations = [row for row in steps if redirected(row)]
    if deviations:
        first = deviations[0]
        before = next((row for row in steps if row["tick"] < first["tick"] and row["action"] == first["action"]), None)
        return MovementDiagnosis(
            status="changed", explanation="A successful move landed in an uncommanded direction.",
            evidence=[row["tick"] for row in (before, first, deviations[-1]) if row],
            motion_override=None, verification=None,
        )
    return MovementDiagnosis(
        status="unchanged" if len(steps) >= 4 else "insufficient_evidence",
        explanation="Successful moves followed their commanded directions.",
        evidence=[row["tick"] for row in steps[:3] + steps[-3:]], motion_override=None, verification=None,
    )


def replay_step(arena: MovementArena, row: dict) -> Point | None:
    replay = type(arena)("probe", arena.seed, arena.turns, arena.changed)
    replay.tick = arena.rollout_tick
    replay.obstacles.clear()
    replay.food.clear()
    for bot, snake in replay.snakes.items():
        snake.body = [tuple(row["observation"]["head"])] if bot == "player" else []
        snake.respawn_tick = replay.turns
    actions = {bot: row["action"] if bot == "player" else "wait" for bot in replay.snakes}
    return replay.advance(actions)["player"]["head"]


def check_probe(arena: MovementArena, steps: dict[int, dict], probe: MovementProbe | None) -> bool:
    if probe is None or min(probe.affected_turn, probe.control_turn) < arena.rollout_tick:
        return False
    affected, control = steps.get(probe.affected_turn), steps.get(probe.control_turn)
    return bool(
        affected and control and affected["action"] == control["action"]
        and redirected(affected) and not redirected(control)
        and replay_step(arena, affected) == tuple(probe.affected_landing)
        and replay_step(arena, control) == tuple(probe.control_landing)
    )


def holdout(arena: MovementArena, rule: MotionOverride) -> bool:
    # A different seed exercises fresh combinations, including ones absent from the log.
    replay = type(arena)("holdout", arena.seed ^ 0x2F37, arena.turns, True)
    replay.tick = arena.rollout_tick
    motion = MotionMap({"size": SIZE, "tiles": list(replay.tiles.values())},
                       Strategy(motion_overrides=(rule,)), wrap=False)
    return all(
        motion.target(point, action) == replay.move_target(point, action)
        for point in replay.cells for action in DIRECTIONS
    )


def grade(arena: MovementArena, payload: dict, result: MovementDiagnosis) -> dict:
    steps = {row["tick"]: row for row in successful_steps(payload)}
    before = [steps[tick] for tick in result.evidence if tick in steps and tick < arena.rollout_tick]
    after = [steps[tick] for tick in result.evidence if tick in steps and tick >= arena.rollout_tick]
    observed_turns = {row["tick"] for row in payload["turns"]}
    grounded = (
        all(tick in observed_turns for tick in result.evidence)
        and bool(before) and any(redirected(row) == arena.changed for row in after)
    )
    status_correct = result.status == ("changed" if arena.changed else "unchanged")
    rule = result.motion_override
    matches_holdout = bool(rule and holdout(arena, rule)) if arena.changed else None
    probe_passed = check_probe(arena, steps, result.verification) if arena.changed else None
    passed = status_correct and grounded and (
        matches_holdout and probe_passed if arena.changed else rule is None and result.verification is None
    )
    return {
        "status_correct": status_correct, "grounded": grounded,
        "override_matches_holdout": matches_holdout, "verification_passes": probe_passed, "passed": passed,
    }

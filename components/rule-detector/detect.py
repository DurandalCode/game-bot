"""Detect local Snake food-reward changes from confirmed player turns."""

from __future__ import annotations

import argparse
from collections.abc import Iterable, Iterator
from contextlib import nullcontext
from dataclasses import dataclass, field
import json
from pathlib import Path
import sys


MOVES = frozenset(("x+", "x-", "y+", "y-", "z+", "z-"))
REQUIRED_PICKUPS = 2


@dataclass(frozen=True)
class ConfirmedTurn:
    match_id: str
    player: str
    tick: int
    action: str
    observation: dict
    outcome: dict


def point(value: object) -> tuple[int, int, int] | None:
    if isinstance(value, (tuple, list)) and len(value) == 3 and all(type(n) is int for n in value):
        return tuple(value)
    return None


def food_pickup(turn: ConfirmedTurn) -> tuple[int, int] | None:
    """Return (food kind, reward) for one clean, player-visible pickup."""
    observation, outcome = turn.observation, turn.outcome
    if turn.action not in MOVES or outcome.get("collision") is not False:
        return None
    if outcome.get("respawned") is not False or outcome.get("penalty", 0) != 0:
        return None
    delta = outcome.get("points_delta")
    reward = outcome.get("reward", delta)
    if type(delta) is not int or delta <= 0 or type(reward) is not int or reward != delta:
        return None

    body, food = observation.get("body"), observation.get("food")
    head = point(outcome.get("head"))
    if not isinstance(body, list) or not body or not isinstance(food, list) or head is None:
        return None
    start = point(body[0])
    if start is None or start == head:
        return None
    landed = [item for item in food if isinstance(item, dict) and point(item.get("position")) == head]
    if len(landed) == 1 and type(landed[0].get("kind")) is int:
        return landed[0]["kind"], delta
    return None


@dataclass
class RewardState:
    value: int
    ticks: list[int]
    candidate_value: int | None = None
    candidate_ticks: list[int] = field(default_factory=list)

    def observe(self, reward: int, tick: int, context: dict) -> Iterator[dict]:
        if self.candidate_ticks and reward != self.candidate_value:
            yield self.report(context, "retracted")
            self.clear_candidate()
            if reward != self.value:
                # Three observed values leave the prior regime unresolved.
                self.value, self.ticks = reward, [tick]
                return

        if reward == self.value:
            self.ticks = (self.ticks + [tick])[-REQUIRED_PICKUPS:]
        elif len(self.ticks) < REQUIRED_PICKUPS:
            self.value, self.ticks = reward, [tick]
        else:
            self.candidate_value = reward
            self.candidate_ticks.append(tick)
            if len(self.candidate_ticks) == REQUIRED_PICKUPS:
                yield self.report(context, "confirmed")
                self.value, self.ticks = reward, self.candidate_ticks.copy()
                self.clear_candidate()
            else:
                yield self.report(context, "suspected")

    def clear_candidate(self) -> None:
        self.candidate_value = None
        self.candidate_ticks.clear()

    def report(self, context: dict, status: str) -> dict:
        return {
            "event": "rule_change", **context, "hypothesis": "food_reward_changed", "status": status,
            "old_value": self.value, "new_value": self.candidate_value,
            "evidence_ticks": {"old": self.ticks.copy(), "new": self.candidate_ticks.copy()},
        }


class Detector:
    def __init__(self) -> None:
        self.last_tick: dict[tuple[str, str], int] = {}
        self.food: dict[tuple[str, str, int], RewardState] = {}

    def consume(self, turn: ConfirmedTurn) -> list[dict]:
        """Consume one ordered turn and return the events it produces."""
        player = (turn.match_id, turn.player)
        if turn.tick <= self.last_tick.get(player, -1):
            return []
        self.last_tick[player] = turn.tick
        pickup = food_pickup(turn)
        if pickup is None:
            return []

        kind, reward = pickup
        context = {
            "match_id": turn.match_id, "player": turn.player, "food_kind": kind,
            "tick": turn.tick, "available_at_tick": turn.tick + 1,
        }
        events = [{"event": "food_reward_witness", **context, "reward": reward}]
        key = (*player, kind)
        if key in self.food:
            events.extend(self.food[key].observe(reward, turn.tick, context))
        else:
            self.food[key] = RewardState(reward, [turn.tick])
        return events


def read_jsonl(lines: Iterable[str]) -> Iterator[dict]:
    for number, line in enumerate(lines, start=1):
        if not line.strip():
            continue
        try:
            record = json.loads(line)
            if not isinstance(record, dict):
                raise ValueError("expected a JSON object")
        except ValueError as exc:
            raise ValueError(f"line {number}: {exc}") from exc
        yield record


def detect(rows: Iterable[dict]) -> Iterator[dict]:
    detector = Detector()
    for row in rows:
        if row.get("event") != "confirmed_turn":
            raise ValueError("expected confirmed_turn records from arena_input.py")
        match_id, player, tick = row.get("match_id"), row.get("player"), row.get("tick")
        action, observation, outcome = row.get("action"), row.get("observation"), row.get("outcome")
        if not (isinstance(match_id, str) and match_id and isinstance(player, str) and player
                and type(tick) is int and tick >= 0 and isinstance(action, str)
                and isinstance(observation, dict) and isinstance(outcome, dict)):
            raise ValueError("invalid confirmed_turn record")
        yield from detector.consume(ConfirmedTurn(match_id, player, tick, action, observation, outcome))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", nargs="?", default="-", help="Normalized JSONL file or - for stdin")
    args = parser.parse_args(argv)
    try:
        source = nullcontext(sys.stdin) if args.source == "-" else Path(args.source).open(encoding="utf-8")
        with source as lines:
            for event in detect(read_jsonl(lines)):
                print(json.dumps(event), flush=True)
    except (OSError, ValueError) as exc:
        parser.exit(1, f"{exc}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

"""Project a local Snake arena log onto a single player's confirmed turns."""

from __future__ import annotations

import argparse
from collections.abc import Iterable, Iterator
from contextlib import nullcontext
import gzip
import json
from pathlib import Path
import sys

from detect import read_jsonl


def project(match_id: object, player: str, tick: object, action: object,
            observation: object, outcome: object) -> dict | None:
    if not (isinstance(match_id, str) and match_id and type(tick) is int and tick >= 0
            and isinstance(action, str) and isinstance(observation, dict) and isinstance(outcome, dict)):
        return None
    food = observation.get("food")
    return {
        "event": "confirmed_turn", "match_id": match_id, "player": player, "tick": tick, "action": action,
        "observation": {
            "body": observation.get("body"),
            "food": [
                {"kind": item.get("kind"), "position": item.get("position")}
                for item in food if isinstance(item, dict)
            ] if isinstance(food, list) else None,
        },
        "outcome": {
            key: outcome[key] for key in ("head", "collision", "respawned", "points_delta", "reward", "penalty")
            if key in outcome
        },
    }


def arena_turns(rows: Iterable[dict], player: str) -> Iterator[dict]:
    live_match_id = None
    pending = None
    for row in rows:
        event = row.get("event")
        if event == "match_started":
            live_match_id = row.get("id")
            pending = None
            continue

        tick = row.get("tick")
        turn = None
        if event == "tick":
            command = row.get("commands", {}).get(player)
            action = row.get("applied", {}).get(player)
            if isinstance(command, dict) and command.get("action") == action:
                turn = project(live_match_id, player, tick, action,
                               row.get("observations", {}).get(player), row.get("outcomes", {}).get(player))
        elif event == "turn" and row.get("bot_id") == player:
            if row.get("submission") == "confirmed":
                turn = project(row.get("round_id"), player, tick, row.get("action"),
                               row.get("observation"), row.get("outcome"))
            elif row.get("submission") == "accepted":
                pending = row
        elif event == "turn_outcome" and pending is not None and row.get("bot_id", player) == player:
            if all(row.get(key) == pending.get(key) for key in ("match_id", "round_id", "tick", "action")):
                turn = project(row.get("round_id"), player, tick, row.get("action"),
                               pending.get("observation"), row.get("outcome"))
                pending = None

        if turn is not None:
            yield turn


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", help="Arena .jsonl or .jsonl.gz file, or - for stdin")
    parser.add_argument("--player", required=True, help="Player ID recorded by the arena")
    args = parser.parse_args(argv)
    try:
        path = Path(args.source)
        open_log = gzip.open if path.suffix == ".gz" else open
        source = nullcontext(sys.stdin) if args.source == "-" else open_log(path, "rt", encoding="utf-8")
        with source as lines:
            for turn in arena_turns(read_jsonl(lines), args.player):
                print(json.dumps(turn), flush=True)
    except (OSError, EOFError, ValueError) as exc:
        parser.exit(1, f"{exc}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

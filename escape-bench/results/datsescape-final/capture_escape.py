"""Play the showcase Escape match and capture a single team's view."""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "pc-evac"))
import trial

def capture(arena, output):
    seed, rotation, seat = 92201, 2, 3
    expected_strategy = "tide-flex"
    plan = trial.crowd.run.series(seed, 1, "tide-drive26 customs26 tide-flex", 3)
    command = trial.crowd.run.league.command(arena, seed, rotation, plan)
    command[command.index("--teams") + 1] = "313"
    field = trial.crowd.FIELD[:24] + list(trial.crowd.EXTRA[:15])
    trace = output / f"{expected_strategy}.jsonl"
    command += ["--field", ",".join(field), "--replay-seat", str(seat), str(trace)]
    raw = subprocess.check_output(
        command, creationflags=getattr(subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0)
    )
    match = json.loads(raw)
    record = next(player for player in match["seats"] if player["seat"] == seat)
    if record["strategy"] != expected_strategy or record["invalid_commands"]:
        raise ValueError(f"Unexpected result on map {seed}, seat {seat}")
    if record["coins_delivered"] <= 0:
        raise ValueError(f"No coins delivered by {expected_strategy} on map {seed}")
    info = {
        "strategy": expected_strategy,
        "seed": seed,
        "rotation": rotation,
        "seat": seat,
        "profile": match["engine"],
        "turns": match["turns"],
        "trace": trace.name,
        "result": {
            "place": record["rank"],
            "teams": match["config"]["teams"],
            "points": record["score"],
            "tour": record["tournament_points"],
            "kills": record["kills"],
            "deaths": record["deaths"],
            "coins": record["coins_delivered"],
            "evacuated": record["evacuated"],
        },
    }
    print(expected_strategy, info["result"], flush=True)
    return info


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arena", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    arena = args.arena.resolve()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    cases = [capture(arena, output)]
    (output / "captures.json").write_text(json.dumps(cases, indent=2), encoding="utf-8")

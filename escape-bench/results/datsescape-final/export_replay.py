"""Export an offline replay from our DatsEscape journal and arena captures.

The export contains observed positions, anonymous mouse numbers and public
results only. Source records, request bodies and server identifiers stay local.
"""

import argparse
import base64
import csv
import gzip
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROUND_TURNS = 900
STATUS = {
    "accepted": 1,
    "skipped_wait": 2,
    "unconfirmed": 3,
    "not_sent": 4,
    "deadline_missed": 4,
    "simulation": 5,
}
DIRECTIONS = {"up": 0, "right": 1, "down": 2, "left": 3}


def read_csv(path):
    with path.open(encoding="utf-8", newline="") as stream:
        return list(csv.DictReader(stream))


class Round:
    def __init__(self, number, turns, expected_frames, result, simulation=None):
        self.number = number
        self.expected_frames = expected_frames
        self.simulation = simulation
        self.result = (
            {
                key: int(result[key])
                for key in ("place", "teams", "points", "tour", "kills", "deaths", "coins", "evacuated")
                if key in result
            }
            if result
            else None
        )
        self.size = None
        self.frames = [None] * turns
        self.terrain = {}
        self.labels = {}

    def label(self, identifier):
        return self.labels.setdefault(identifier, len(self.labels) + 1)

    def add(self, row, deliveries=()):
        observation = row["observation"]
        turn = row["tick"]
        width, height = observation["size"]
        if self.size is None:
            self.size = [width, height]
        if observation["size"] != self.size or not 1 <= turn <= len(self.frames):
            raise ValueError(f"Unexpected size or turn in round {self.number}")
        if observation["turnNo"] != turn or self.frames[turn - 1] is not None:
            raise ValueError(f"Conflicting observations in round {self.number}, turn {turn}")

        for layer, key in enumerate(("cells", "walls")):
            for x, y in observation.get(key, []):
                if 0 <= x < width and 0 <= y < height:
                    index = y * width + x
                    self.terrain.setdefault((index, layer), turn)

        mice = [
            [
                self.label(mouse["id"]),
                *mouse["position"],
                mouse["hp"],
                DIRECTIONS.get(mouse["facing"], -1),
                mouse["pocket"]["coins"],
            ]
            for mouse in observation.get("mice", [])
        ]
        enemies = [mouse["position"] for mouse in observation.get("enemy", [])]
        events = []
        for movement in observation.get("moves", []):
            if movement.get("reason") == "dead":
                kind = 1
            elif movement.get("action") == "recall":
                kind = 2
            elif movement.get("action") == "dash" and movement.get("steps", 0) > 0:
                kind = 3
            else:
                continue
            events.append([kind, self.label(movement["mouseId"]), *movement["position"]])
        events.extend(
            [4, self.label(item["mouse"]), *item["position"], item["coins"]]
            for item in deliveries
        )

        state = row["submission"]
        if state.startswith("already_accepted:"):
            status = STATUS["accepted"]
        else:
            status = STATUS.get(state, STATUS["unconfirmed"])
        frame = [status, mice, enemies, events]
        if self.simulation:
            balls = [
                ball["position"]
                for ball in observation.get("traps", [])
                if ball["type"] == "ball" and ball.get("active", True)
            ]
            coins = [
                pile["position"] if isinstance(pile, dict) else pile[:2]
                for pile in observation.get("coins", [])
            ]
            frame.extend([balls, coins])
        self.frames[turn - 1] = frame

    def payload(self):
        if sum(frame is not None for frame in self.frames) != self.expected_frames:
            raise ValueError(f"Unexpected frame count for recording {self.number}")
        if self.size is None:
            raise ValueError(f"No observations for round {self.number}")
        terrain = sorted(
            (turn, index, layer) for (index, layer), turn in self.terrain.items()
        )
        payload = {
            "number": self.number,
            "size": self.size,
            "result": self.result,
            "frames": self.frames,
            "terrain": terrain,
        }
        if self.simulation:
            delivered = [event for frame in self.frames for event in frame[3] if event[0] == 4]
            if len(delivered) != self.result["evacuated"] or sum(e[4] for e in delivered) != self.result["coins"]:
                raise ValueError(f"Delivery events disagree with the scoreboard for {self.simulation['strategy']}")
            payload["simulation"] = self.simulation
        return payload


def load_simulations(manifest):
    cases = json.loads(manifest.read_text(encoding="utf-8"))
    rounds = []
    for number, case in enumerate(cases, 1):
        metadata = {k: case[k] for k in ("strategy", "seed", "rotation", "seat", "profile")}
        round_ = Round(number, case["turns"], case["turns"], case["result"], simulation=metadata)
        with (manifest.parent / case["trace"]).open(encoding="utf-8") as stream:
            for line in stream:
                row = json.loads(line)
                round_.add(
                    {
                        "tick": row["tick"],
                        "submission": "simulation",
                        "observation": {**row["observation"], "size": row["size"]},
                    },
                    deliveries=row["deliveries"],
                )
        rounds.append(round_)
    return rounds


def export(journal, output, escape_captures):
    results = {row["round"]: row for row in read_csv(HERE / "rounds.csv")}
    rounds = {
        row["rid"]: Round(int(row["round"]), ROUND_TURNS, int(row["observed"]), results.get(row["round"]))
        for row in read_csv(HERE / "connectivity.csv")
    }
    with journal.open(encoding="utf-8") as stream:
        for line in stream:
            row = json.loads(line)
            if row["event"] == "turn" and row["round_id"] in rounds:
                rounds[row["round_id"]].add(row)

    simulations = load_simulations(escape_captures) if escape_captures else []
    recordings = [*rounds.values(), *simulations]
    payload = [round_.payload() for round_ in recordings]
    # Keep one portable HTML with no requests for assets or data.
    data = json.dumps(payload, separators=(",", ":"), ensure_ascii=True).encode("ascii")
    packed = base64.b64encode(gzip.compress(data, mtime=0)).decode("ascii")
    template = (HERE / "replay-template.html").read_text(encoding="utf-8")
    if template.count("__REPLAY_DATA__") != 1:
        raise ValueError("Expected one replay data marker in template")
    output.write_text(
        template.replace("__REPLAY_DATA__", packed), encoding="utf-8", newline="\n"
    )
    print(f"{len(rounds)} final rounds · {len(simulations)} simulations · "
          f"{sum(r.expected_frames for r in recordings)} frames · {output.stat().st_size:,} bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("journal", type=Path)
    parser.add_argument("--out", type=Path, default=HERE / "final-replay.html")
    parser.add_argument("--escape-captures", type=Path, help="captures.json from capture_escape.py")
    args = parser.parse_args()
    export(args.journal, args.out, args.escape_captures)

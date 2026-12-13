"""Export an offline replay from our local DatsEscape journal.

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
}
DIRECTIONS = {"up": 0, "right": 1, "down": 2, "left": 3}


def read_csv(path):
    with path.open(encoding="utf-8", newline="") as stream:
        return list(csv.DictReader(stream))


class Round:
    def __init__(self, timing, result):
        self.number = int(timing["round"])
        self.expected_frames = int(timing["observed"])
        self.result = (
            {key: int(result[key]) for key in ("place", "teams", "points", "tour", "kills", "deaths")}
            if result
            else None
        )
        self.size = None
        self.frames = [None] * ROUND_TURNS
        self.terrain = {}
        self.labels = {}

    def label(self, identifier):
        return self.labels.setdefault(identifier, len(self.labels) + 1)

    def add(self, row):
        observation = row["observation"]
        turn = row["tick"]
        width, height = observation["size"]
        if self.size is None:
            self.size = [width, height]
        if observation["size"] != self.size or not 1 <= turn <= ROUND_TURNS:
            raise ValueError(f"Unexpected size or turn in round {self.number}")
        if observation["turnNo"] != turn or self.frames[turn - 1] is not None:
            raise ValueError(f"Conflicting observations in round {self.number}, turn {turn}")

        for layer, key in enumerate(("cells", "walls")):
            for x, y in observation.get(key, []):
                if 0 <= x < width and 0 <= y < height:
                    self.terrain.setdefault((y * width + x, layer), turn)

        mice = [
            [
                self.label(mouse["id"]),
                *mouse["position"],
                mouse["hp"],
                DIRECTIONS.get(mouse["facing"], -1),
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

        state = row["submission"]
        if state.startswith("already_accepted:"):
            status = STATUS["accepted"]
        else:
            status = STATUS.get(state, STATUS["unconfirmed"])
        self.frames[turn - 1] = [status, mice, enemies, events]

    def payload(self):
        if sum(frame is not None for frame in self.frames) != self.expected_frames:
            raise ValueError(f"Frame count differs from connectivity.csv for round {self.number}")
        if self.size is None:
            raise ValueError(f"No observations for round {self.number}")
        terrain = sorted(
            (turn, index, layer) for (index, layer), turn in self.terrain.items()
        )
        return {
            "number": self.number,
            "size": self.size,
            "result": self.result,
            "frames": self.frames,
            "terrain": terrain,
        }


def export(journal, output):
    results = {row["round"]: row for row in read_csv(HERE / "rounds.csv")}
    rounds = {
        row["rid"]: Round(row, results.get(row["round"]))
        for row in read_csv(HERE / "connectivity.csv")
    }
    with journal.open(encoding="utf-8") as stream:
        for line in stream:
            row = json.loads(line)
            if row["event"] == "turn" and row["round_id"] in rounds:
                rounds[row["round_id"]].add(row)

    payload = [round_.payload() for round_ in rounds.values()]
    # Keep one portable HTML with no requests for assets or data.
    data = json.dumps(payload, separators=(",", ":"), ensure_ascii=True).encode("ascii")
    packed = base64.b64encode(gzip.compress(data, mtime=0)).decode("ascii")
    template = (HERE / "replay-template.html").read_text(encoding="utf-8")
    if template.count("__REPLAY_DATA__") != 1:
        raise ValueError("Expected one replay data marker in template")
    output.write_text(
        template.replace("__REPLAY_DATA__", packed), encoding="utf-8", newline="\n"
    )
    print(f"{len(payload)} rounds · {sum(r.expected_frames for r in rounds.values())} frames · {output.stat().st_size:,} bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("journal", type=Path)
    parser.add_argument("--out", type=Path, default=HERE / "final-replay.html")
    args = parser.parse_args()
    export(args.journal, args.out)

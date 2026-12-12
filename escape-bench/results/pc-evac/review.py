"""Create a synchronized local, private audit of one round. No network."""

from collections import Counter
import csv
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from math import hypot
import navigation
import hazards
from digest import digest

HERE = Path(__file__).resolve().parent
BANDS = (0, 100, 160, 250, 350, 385, 412)


def write_csv(path, rows):
    with path.open("w", newline="", encoding="utf8") as f:
        writer = csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def counts(world):
    def rad(p):
        return hypot(p[0] - 411, p[1] - 411)

    def histogram(points):
        values = [rad(p) for p in points]
        return [sum(a <= x < b for x in values) for a, b in zip(BANDS, BANDS[1:])]

    return {
        k: histogram(world[k])
        for k in ("cells", "walls", "coins", "cheese", "traps", "bags")
    }


def compare(rows, out, field):
    # Compare like with like: distinct sightings on known floor accumulated
    # across an observation trajectory. A rolling ball can visit many cells.
    real = {k: set() for k in ("cells", "walls", "coins", "cheese", "traps", "bags")}
    for r in rows.values():
        for k, seen in real.items():
            for point in r["observation"].get(k, []):
                seen.add(
                    tuple(point["position"] if isinstance(point, dict) else point[:2])
                )
    sources = {"live": [counts(real)]}
    if field:
        files = sorted(Path(field).glob("*.seen"))
        for f in files:
            result = f.with_suffix(".json")
            if result.exists():
                seat = json.loads(result.read_bytes())["seats"][0]["strategy"]
                if seat.startswith("tide-"):
                    value = counts(json.loads(f.read_bytes()))
                    sources.setdefault("sim_tide", []).append(value)
                    if seat == "tide-drive26":
                        sources.setdefault("sim_drive26", []).append(value)
    table = []
    for source, runs in sources.items():
        for i, (lo, hi) in enumerate(zip(BANDS, BANDS[1:])):
            raw = {k: sum(r[k][i] for r in runs) for k in real}
            densities = {
                k + "_10k": round(10000 * n / raw["cells"], 1) if raw["cells"] else None
                for k, n in raw.items()
                if k not in ("cells", "walls")
            }
            table.append(
                dict(source=source, rounds=len(runs), lo=lo, hi=hi, **raw, **densities)
            )
    write_csv(out / "density.csv", table)


def audit(log, rid, out, field):
    rows, policy, meta = navigation.load(log, rid)
    out.mkdir(parents=True, exist_ok=True)
    # Freeze this snapshot locally so that all three analyses see the same last turn.
    with tempfile.TemporaryDirectory(dir=out) as d:
        path = Path(d) / "round.jsonl"
        with path.open("w", encoding="utf8") as f:
            print(
                json.dumps(dict(round_id=rid, event="round_policy", policy=policy)),
                file=f,
            )
            for r in rows.values():
                print(json.dumps(r, separators=(",", ":")), file=f)
        for script in ("economy", "survival", "navigation", "balls"):
            subprocess.run(
                [sys.executable, "-B", HERE / (script + ".py"), path, rid, out],
                check=True,
                stdout=subprocess.DEVNULL,
            )
    compare(rows, out, field)
    hazards.analyze(rows, out / "hazards.csv")

    def read(name):
        with (out / (name + ".csv")).open(encoding="utf8") as f:
            return list(csv.DictReader(f))

    def load(name):
        return json.loads((out / (name + ".json")).read_bytes())

    nav, econ, surv = map(load, ("navigation", "economy", "survival"))
    lives = read("navigation")
    health = {(r["squad"], r["mouse"]): r for r in read("survival_lives")}
    money = {(r["squad"], r["mouse"]): r for r in read("economy_mice")}
    joint = []
    for life in lives:
        key = tuple(life["mouse"].split("."))
        h, m = health[key], money[key]
        assert life["first"] == h["first"] == m["start"]
        joint.append(
            {
                **life,
                **{
                    "health_" + k: v
                    for k, v in h.items()
                    if k not in ("squad", "mouse")
                },
                **{
                    "cargo_" + k: v for k, v in m.items() if k not in ("squad", "mouse")
                },
            }
        )
    assert len(lives) == len(health) == len(money)
    write_csv(out / "lives.csv", joint)
    digest(out)

    def total(k):
        return sum(int(r[k]) for r in lives)

    steps = total("steps")
    print(policy, len(rows), min(rows), max(rows), dict(meta), nav["submissions"])
    print(
        "lives",
        len(lives),
        "closest",
        nav["closest"],
        "exit",
        nav["center_tick"],
        "steps",
        steps,
        "walk efficiency",
        round(steps / max(1, total("move_budget")), 3),
        "lower",
        round(steps / max(1, total("budget")), 3),
    )
    print(
        {
            k: total(k)
            for k in (
                "planned",
                "return",
                "reverse",
                "loop8",
                "old_squad",
                "team_only",
                "memory",
                "walls",
                "collisions",
                "teleports",
                "excess",
            )
        }
    )
    print(surv["fates"], surv["diagnostics"])
    print(
        {
            k: econ.get(k, 0)
            for k in (
                "gained",
                "dead_coins",
                "recall_coins",
                "exit_coins",
                "last_frame_coins",
                "missing_coins",
                "repeated_bag_no_change",
            )
        }
    )
    print(
        "common loss coordinates",
        Counter(
            (r["health_x"], r["health_y"])
            for r in joint
            if r["cargo_outcome"] == "dead"
        ).most_common(5),
    )


if __name__ == "__main__":
    audit(
        Path(sys.argv[1]),
        sys.argv[2],
        Path(sys.argv[3]),
        sys.argv[4] if len(sys.argv) > 4 else None,
    )

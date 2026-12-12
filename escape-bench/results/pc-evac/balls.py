"""Audit actual ball sightings, kinematics, and visibility. Read-only and offline."""

import csv
import json
from collections import Counter
import sys
from pathlib import Path
from survival import DELTA, read_round, position


def roll(b, walls, n):
    x, y = position(b)
    dx, dy = DELTA[b["facing"]]
    result = [(x, y)]
    hits = 0
    for _ in range(n):
        if (x + dx, y + dy) in walls:
            dx, dy = -dx, -dy
            hits += 1
        if (x + dx, y + dy) not in walls:
            x, y = x + dx, y + dy
        result.append((x, y))
    return result, (dx, dy), hits


def audit(rows, out):
    obs = {t: r["observation"] for t, r in rows.items()}
    balls = {
        t: [b for b in a.get("traps", []) if b["type"] == "ball"]
        for t, a in obs.items()
    }
    walls = set()
    full = {tuple(q) for a in obs.values() for q in a.get("walls", [])}
    samples = []
    victims = []
    # Reconstruct only fully known corridors. Forget a disproved prediction,
    # even if a fresh sighting happens to coincide later on.
    tracks = []

    def confirmed(b):
        dx, dy = DELTA[b["facing"]]
        x, y = position(b)
        for side in (-1, 1):
            for i in range(1, 73):
                q = x + dx * i * side, y + dy * i * side
                if q in walls:
                    break
                if q not in floor:
                    return False
            else:
                return False
        return True

    prev = set()
    floor = set()
    proposals = Counter()
    for t, a in obs.items():
        prior = prev
        walls.update(map(tuple, a.get("walls", [])))
        prev = (
            {p for b in balls[t] for p in roll(b, walls, 12)[0][6:]}
            if t + 1 in obs
            else set()
        )
        floor.update(map(tuple, a.get("cells", [])))
        here = balls[t]
        if t - 1 not in obs:
            tracks.clear()
        visible = set(map(tuple, a.get("cells", []))) | {position(b) for b in here}
        tracks = [
            (first, path)
            for first, path in tracks
            if t - first <= 12 and path[(t - first) * 6] not in visible
        ]
        for b in here:
            if confirmed(b) and b.get("active") is not False:
                tracks.append((t, roll(b, walls, 78)[0]))
        closed = {}
        for first, path in tracks:
            i = 6 * (t - first)
            for cell in path[i : i + 7]:
                closed[cell] = t - first

        def alternatives(b):
            path, d, k = roll(b, walls, 6)
            yield path, d
            if k:
                return
            for q in path[1:]:
                if q not in floor:
                    p, d, _ = roll(b, walls | {q}, 6)
                    yield p, d

        possible = {q for b in here for path, _ in alternatives(b) for q in path}
        for b in here:
            p = position(b)
            axis = int(DELTA[b["facing"]][0] != 0)

            def same(c):
                return position(c)[axis] == p[axis] and DELTA[c["facing"]][axis] == 0

            linked = [c for c in balls.get(t + 1, []) if same(c)]
            if len(linked) != 1 or sum(map(same, here)) != 1:
                continue
            c = linked[0]
            target = position(c)
            facing = DELTA[c["facing"]]

            def match(w, n):
                path, d, _ = roll(b, w, n)
                return int(path[-1] == target and d == facing)

            path, d, k = roll(b, walls, 6)
            samples.append(
                dict(
                    t=t,
                    origin=p,
                    start=b["facing"],
                    end=target,
                    direction=c["facing"],
                    predicted=path[-1],
                    reflections=k,
                    position6=int(path[-1] == target),
                    full6=match(full, 6),
                    possible6=int(
                        any(
                            ps[-1] == target and dir == facing
                            for ps, dir in alternatives(b)
                        )
                    ),
                    **{f"v{n}": match(walls, n) for n in range(1, 13)},
                )
            )
        nxt = obs.get(t + 1, {})
        after = {m["id"]: m for m in nxt.get("mice", [])}
        moves = {m["mouseId"]: m for m in nxt.get("moves", [])}
        action = rows[t].get("action") or ""
        cmd = json.loads(action) if action.startswith("{") else {}
        orders = {m["id"]: m for m in cmd.get("mice", [])}

        def lane(age):
            return {
                p
                for b in balls.get(t - age, [])
                for p in roll(b, walls, 6 * (age + 1))[0][age * 6 :]
            }

        recent = [lane(age) for age in range(13)]
        seen = recent[0]
        for i, m in enumerate(a.get("mice", []), 1):
            mid = m["id"]
            start = position(m)
            result = moves.get(mid, {})
            end = position(result or after.get(mid) or m)
            why = result.get("reason", "")
            if why == "recalled" or result.get("action") == "recall":
                continue
            dead = mid not in after
            d = m["hp"] - after[mid]["hp"] if not dead else None
            order = list(map(tuple, orders.get(mid, {}).get("path", [])))
            path = [start] + order[: result.get("steps", 0)]
            if path[-1] != end:
                path = [start, end]
            proposals["paths"] += int(bool(order))
            proposals["visible"] += int(bool(set(order) & seen))
            proposals["possible"] += int(bool(set(order) & possible))
            if t + 1 not in obs or (not dead and d != 75 and not set(path) & seen):
                continue
            age = next((k for k, L in enumerate(recent) if end in L), None)
            status = (
                "in_start"
                if start in seen
                else (
                    "on_route"
                    if end in seen
                    else (
                        "path_only"
                        if set(path) & seen
                        else "memory" if age else "unseen"
                    )
                )
            )
            victims.append(
                dict(
                    t=t,
                    slot=i,
                    start=start,
                    end=end,
                    hp=m["hp"],
                    cargo=m["pocket"]["coins"],
                    dead=int(dead),
                    damage=d,
                    reason=why,
                    submission=rows[t]["submission"],
                    status=status,
                    age=age,
                    confirmed_age=closed.get(end),
                    prev_end_forecast=int(start in prior),
                    end_in_lane=int(end in seen),
                    entered=int(bool(set(order) & seen)),
                    possible_hit=int(end in possible),
                    enemies=len(a.get("enemy", [])),
                )
            )
    for name, records in [("ball_pairs", samples), ("ball_risk", victims)]:
        with (out / (name + ".csv")).open("w", newline="", encoding="utf-8") as f:
            if records:
                w = csv.DictWriter(f, fieldnames=records[0])
                w.writeheader()
                w.writerows(records)
    print("PLANS", dict(proposals))
    print(
        "SIGHTINGS",
        sum(map(len, balls.values())),
        Counter(b.get("active", "missing") for bs in balls.values() for b in bs),
    )
    print(
        "PAIRS",
        len(samples),
        {
            k: sum(r[k] for r in samples)
            for k in ["position6", "full6", "possible6"]
            + [f"v{i}" for i in range(1, 13)]
        },
    )
    print("BOUNCE", Counter((r["reflections"], r["v6"]) for r in samples))
    print(
        "MISMATCH",
        [
            (r["t"], r["origin"], r["end"], r["predicted"], r["full6"])
            for r in samples
            if not r["v6"]
        ],
    )
    for key, group in [
        ("lost", [r for r in victims if r["dead"]]),
        ("damage75", [r for r in victims if r["damage"] == 75]),
    ]:
        print(
            key,
            Counter(r["status"] for r in group),
            Counter(
                (r["status"], r["prev_end_forecast"])
                for r in group
                if r["status"] == "in_start"
            ),
        )


if __name__ == "__main__":
    audit(read_round(Path(sys.argv[1]), sys.argv[2]), Path(sys.argv[3]))

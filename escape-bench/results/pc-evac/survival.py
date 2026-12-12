"""Read-only life and trap audit. Usage: survival.py LOG ROUND_ID OUTPUT_DIR

Only observed adjacent frames are compared. A missing active flag is unknown.
Forecasts model a six-step ball, with no simulator IDs, on the team's observed
walls, treating unknown corridors as open. A forecast is not a proven cause.
"""

import argparse
import csv
import json
from collections import Counter, defaultdict
from pathlib import Path

DELTA = {"right": (1, 0), "left": (-1, 0), "up": (0, -1), "down": (0, 1)}
EQUIP = ("cap", "belt", "boots", "armor")


def read_round(path, rid):
    rows = {}
    with path.open("rb") as src:
        for line in src:
            if rid.encode() not in line or not line.endswith(b"\n"):
                continue
            r = json.loads(line)
            if r.get("event") == "turn" and r.get("round_id") == rid:
                rows.setdefault(r["tick"], r)
    if not rows:
        raise ValueError(f"No turn records for {rid}")
    return dict(sorted(rows.items()))


def position(p):
    return tuple(p["position"] if isinstance(p, dict) else p[:2])


def dist(p, q):
    return abs(p[0] - q[0]) + abs(p[1] - q[1])


def forecast(b, walls, size, steps):
    """Include the ball's starting cell, then roll with reflection."""
    p = position(b)
    dx, dy = DELTA[b["facing"]]
    result = [p]
    for _ in range(steps):
        for _ in range(2):
            q = p[0] + dx, p[1] + dy
            if q not in walls and all(0 <= v < n for v, n in zip(q, size)):
                p = q
                break
            dx, dy = -dx, -dy
        result.append(p)
    return result


def near_cheese(a, m, avoid):
    """Visible cheese reachable via seen floor this turn, ignoring occupancy."""
    goal = set(map(position, a.get("cheese", [])))
    if not goal:
        return None
    floor = set(map(tuple, a.get("cells", []))) - avoid
    seen = {position(m)}
    front = seen
    for d in range(1, m["speed"] + 1):
        front = {
            (x + dx, y + dy) for x, y in front for dx, dy in DELTA.values()
        } & floor - seen
        if goal & front:
            return d
        seen |= front
    return None


def audit(rows):
    lives, events, counts = [], [], Counter()
    walls, traps, visits = set(), {}, defaultdict(list)
    previous, party, active, last = {}, 0, {}, -100
    for t, r in rows.items():
        a = r["observation"]
        size = a["size"]
        center = tuple(n // 2 for n in size)
        walls.update(map(tuple, a.get("walls", [])))
        walls.add(center)
        mice = {m["id"]: m for m in a.get("mice", [])}
        if mice and (
            not active
            or (
                t - last > 5
                and not a.get("moves")
                and all(m["hp"] == 100 for m in mice.values())
                and max(
                    dist(position(m), position(next(iter(mice.values()))))
                    for m in mice.values()
                )
                <= 5
            )
        ):
            party += 1
            active = {}
        action = r.get("action") or ""
        cmd = json.loads(action) if action.startswith("{") else {}
        orders = {x["id"]: x for x in cmd.get("mice", [])}
        nxt = rows.get(t + 1, {}).get("observation", {})
        after = {x["id"]: x for x in nxt.get("mice", [])}
        moves = {x["mouseId"]: x for x in nxt.get("moves", [])}
        hits = defaultdict(list)
        for e in nxt.get("trapEvents", []):
            hits[e["mouseId"]].append(e)
        balls = [
            b
            for b in a.get("traps", [])
            if b.get("type") == "ball" and b.get("facing") in DELTA
        ]
        for b in balls:
            counts["active_" + str(b.get("active", "missing"))] += 1
        danger, future = set(), set()
        for b in balls:
            if b.get("active") is False:
                continue
            line = forecast(b, walls, size, 12)
            danger.update(line[:7])
            future.update(line[6:])
        next_balls = [b for b in nxt.get("traps", []) if b.get("type") == "ball"]
        # Compare displacements only for unique matching lines through both observations.
        for b in balls:
            axis = 0 if DELTA[b["facing"]][0] else 1
            same = (
                lambda c: c["position"][1 - axis] == b["position"][1 - axis]
                and abs(DELTA[c["facing"]][axis]) == 1
            )
            matches = [c for c in next_balls if same(c)]
            if len(matches) == 1 and sum(map(same, balls)) == 1:
                q = position(matches[0])
                counts["axis_pairs"] += 1
                counts["axis_displacement_" + str(dist(position(b), q))] += 1
                for speed in [4, 6, 8]:
                    counts[f"predicted_{speed}"] += int(
                        forecast(b, walls, size, speed)[-1] == q
                    )
        pending = []
        for mid, m in mice.items():
            if mid not in active:
                life = dict(
                    squad=party,
                    mouse=len(active) + 1,
                    first=t,
                    frames=0,
                    fate="open",
                    confirmed_heals=0,
                    cheese_spent_healing=0,
                    cheese_for_boost=0,
                    hurt_with_cheese=0,
                    heal_skipped=0,
                    reachable_cheese_skipped=0,
                    risky_stops=0,
                    ball_crossings=0,
                    hp_lost_seen=0,
                    **{k + "_frames": 0 for k in EQUIP},
                )
                active[mid] = life
                lives.append(life)
            life = active[mid]
            pocket, eq = m["pocket"], m["equipment"]
            start, hp, cheese = position(m), m["hp"], pocket["cheese"]
            life.update(
                last=t,
                hp=hp,
                cheese=cheese,
                coins=pocket["coins"],
                x=start[0],
                y=start[1],
            )
            life["frames"] += 1
            for key in EQUIP:
                life[key + "_frames"] += int(bool(eq.get(key)))
            if not nxt:
                life["fate"] = "gap" if t < max(rows) else "open"
                continue
            life["fate"] = "open"
            move, order, survivor = (
                moves.get(mid, {}),
                orders.get(mid, {}),
                after.get(mid),
            )
            reason, steps = move.get("reason", ""), move.get("steps", 0)
            end = position(move or survivor or m)
            walk = [start] + list(map(tuple, order.get("path", [])[:steps]))
            if walk[-1] != end and reason != "teleport":
                walk = [start, end]
            contact = next((p for p in walk if p in danger), None)
            old_forecast = previous.get(t - 1, set())
            delta = hp - survivor["hp"] if survivor else None
            heal = (
                order.get("heal", 0)
                if move.get("action") == "heal" and move.get("completed")
                else 0
            )
            life["confirmed_heals"] += int(bool(heal))
            life["cheese_spent_healing"] += heal
            life["cheese_for_boost"] += int(
                bool(order.get("boost")) and move.get("action") == "dash"
            )
            life["hp_lost_seen"] += max(0, delta or 0)
            life["ball_crossings"] += int(bool(contact))
            life["risky_stops"] += int(
                bool(survivor) and end in future and not eq["cap"]
            )
            if hp <= 75 and cheese:
                life["hurt_with_cheese"] += 1
                life["heal_skipped"] += int(not heal)
            opportunity = None
            if hp <= 75 and not cheese and not eq["cap"] and a.get("cheese"):
                opportunity = near_cheese(a, m, danger | set(traps))
                if opportunity and end not in map(position, a["cheese"]):
                    life["reachable_cheese_skipped"] += 1
            kinds = [e["type"] for e in hits[mid]]
            if kinds:
                cause = "+".join(kinds)
                for e in hits[mid]:
                    counts["trap_event_" + e["type"]] += 1
            elif reason == "trap":
                if contact or delta == 75:
                    cause = "ball_likely"
                elif delta == 50 and steps < move.get("requested", 0):
                    cause = "hatch_likely"
                else:
                    cause = "trap_unknown"
            elif reason == "teleport":
                cause = "teleport"
            elif delta == 75 and contact:
                cause = "ball_likely"
            else:
                cause = ""
            if not survivor:
                if reason == "recalled" or move.get("action") == "recall":
                    fate = "recall"
                elif (
                    end == center
                    and move.get("completed")
                    and move.get("alive") is False
                ):
                    fate = "evac"
                elif move.get("alive") is False:
                    fate = cause or (
                        "pvp_likely"
                        if reason == "dead" and a.get("enemy")
                        else "death_unknown"
                    )
                else:
                    fate = "missing"
                life.update(fate=fate, x=end[0], y=end[1])
            if not (
                cause
                or not survivor
                or contact
                or heal
                or opportunity
                or delta
                or end in future
            ):
                continue
            trap = next((position(e) for e in hits[mid] if e["type"] == "hatch"), None)
            if reason == "teleport" or cause == "hatch_likely":
                trap = walk[-1]
            point = trap or (position(hits[mid][-1]) if hits[mid] else contact or end)
            prior = traps.get(point)
            if trap:
                pending.append(trap)
            events.append(
                dict(
                    squad=party,
                    mouse=life["mouse"],
                    turn=t,
                    fate=life["fate"],
                    cause=cause,
                    reason=reason,
                    steps=steps,
                    hp=hp,
                    hp_drop=delta,
                    coins=pocket["coins"],
                    cheese=cheese,
                    heal=heal,
                    cheese_dist=opportunity,
                    cap=eq["cap"],
                    x=point[0],
                    y=point[1],
                    end_x=end[0],
                    end_y=end[1],
                    start_in_lane=int(start in danger),
                    path_in_lane=int(bool(contact)),
                    forecast_start_prev=int(start in old_forecast),
                    forecast_stop_now=int(end in future),
                    prior_trap_age=t - prior if prior is not None else None,
                    allies_here_5t=sum(
                        u >= t - 5 and (p, j) != (party, mid)
                        for u, p, j in visits[point]
                    ),
                    visible_enemies=len(a.get("enemy", [])),
                )
            )
        for mid, m in mice.items():
            result = moves.get(mid, {})
            for p in {
                position(m),
                *map(
                    tuple, orders.get(mid, {}).get("path", [])[: result.get("steps", 0)]
                ),
            }:
                visits[p].append((t, party, mid))
        traps.update(dict.fromkeys(pending, t))
        previous = {t: future}
        if not mice:
            active = {}
        last = t
    summary = dict(
        first=min(rows),
        last=max(rows),
        frames=len(rows),
        squads=party,
        fates=Counter(l["fate"] for l in lives),
        diagnostics=counts,
        totals=(
            {
                k: sum(l[k] for l in lives)
                for k in lives[0]
                if k.endswith("_frames")
                or k
                in (
                    "confirmed_heals",
                    "cheese_spent_healing",
                    "cheese_for_boost",
                    "heal_skipped",
                    "reachable_cheese_skipped",
                    "risky_stops",
                    "ball_crossings",
                )
            }
            if lives
            else {}
        ),
    )
    return lives, events, summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("round_id")
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    lives, events, summary = audit(read_round(args.log, args.round_id))
    args.out.mkdir(exist_ok=True, parents=True)
    for name, records in (("lives", lives), ("events", events)):
        with (args.out / f"survival_{name}.csv").open(
            "w", newline="", encoding="utf-8"
        ) as file:
            if records:
                writer = csv.DictWriter(file, fieldnames=records[0])
                writer.writeheader()
                writer.writerows(records)
    data = json.dumps(summary, indent=2)
    (args.out / "survival.json").write_text(data + "\n", encoding="utf-8")
    print(data)


if __name__ == "__main__":
    main()

"""Read-only navigation audit. python navigation.py log.jsonl round_id output_dir

Files contain local team trajectories. Keep the output directory private.
No actions are sent. A turn's movement is reconstructed only from its own
command AND a matching move report in the next consecutive observation.

navigation.csv uses a 1-based squad.slot life key. min_r is the smallest
Euclidean distance at any confirmed step or observed endpoint. min_l1 is
the equivalent Manhattan distance. radial_per_turn is mean radius reduction
across adjacent frames with a known endpoint (including teleports). stuck is
the longest observed streak without a new radial minimum. route_tick is the
first turn with a known continuous floor route to the exit, ignoring hazards.

use_move = steps/sum(speed) for matched movement results. use_floor uses
the same numerator but all visible mouse-turns in the denominator, a lower
bound including gaps, idle, healing and recalls. return, loop8 and reverse
count revisited positions, visits in the last eight positions, and A-B-A
steps. excess counts geometric detours to the same endpoint. team_only counts
steps previously seen in allies' paths but new to this mouse. old_squad and
old_floor count steps already walked or observed before this squad. memory
counts steps through known floor outside team sight on the order frame.
These are overlap indicators. They do not prove which data drove decisions.

squads.csv: samples counts floor/wall sightings, unique distinct tiles per
squad, novel new tiles for the team, repeat = 1 - novel/samples. geometry.csv
counts visible tiles by radius. Room and corner errors compare Cartographer's
lattice with direct sightings. Mixed blocks violate 2x2 terrain symmetry.
propagate.csv tests the isolated 2x2 extrapolation against first direct
observations on strictly later turns. It ignores failed orders and other
sources of information that can correct the guess before a decision.
"""

import argparse
import csv
import json
from collections import Counter, defaultdict, deque
from math import dist
from pathlib import Path


def load(path, rid):
    rows, counts = {}, Counter()
    policy = resumed = None
    with path.open("rb") as f:
        for line in f:
            if rid.encode() not in line and not any(
                event in line for event in (b'"event":"resumed"', b'"event":"started"')
            ):
                continue
            try:
                r = json.loads(line)
            except json.JSONDecodeError:
                counts["malformed"] += 1
                continue
            if r.get("event") in ("started", "resumed") and r.get("policy"):
                if rows:
                    resumed = r["policy"]
                else:
                    policy = r["policy"]
                continue
            if r.get("round_id") != rid:
                continue
            if r.get("event") == "round_policy":
                policy = r.get("policy")
            if r.get("event") != "turn":
                continue
            t = r["observation"]["turnNo"]
            if resumed:
                policy = f"{policy or '?'} -> {resumed} @ {t}"
                resumed = None
            if t in rows:
                counts["duplicates"] += 1
                if rows[t].get("submission") == "accepted":
                    continue
            rows[t] = r
    if not rows:
        raise SystemExit("No matching turn records")
    return dict(sorted(rows.items())), policy, counts


def orders(r):
    a = r.get("action")
    if not a or (isinstance(a, str) and not a.startswith("{")):
        return {}
    if isinstance(a, str):
        a = json.loads(a)
    return {m["id"]: m for m in a.get("mice", [])}


def man(p, q):
    return abs(p[0] - q[0]) + abs(p[1] - q[1])


def excess(start, path, known):
    # Shortest *geometric* route to the same endpoint through known floor
    # or the confirmed path itself. Ignores pickups, traps and occupancy.
    if not path or man(start, path[-1]) == len(path):
        return 0
    frontier, seen = {start}, {start}
    for d in range(len(path)):
        if path[-1] in frontier:
            return len(path) - d
        frontier = {
            p
            for x, y in frontier
            for p in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1))
            if p not in seen and (p in known or p in path)
        }
        seen |= frontier
    return 0


def result(start, cmd, move):
    planned = list(map(tuple, cmd.get("path", [])))
    if "target" in cmd:
        planned = planned[:-1]  # dash target itself is not a step
    if not move or move["action"] not in ("move", "dash"):
        return planned, None
    n = move["steps"]
    path = planned[:n]
    if (
        move["requested"] != len(planned)
        or not 0 <= n <= len(planned)
        or (move["action"] == "dash") != ("target" in cmd)
        or any(man(p, q) != 1 for p, q in zip([start] + path, path))
        or (
            move.get("reason") != "teleport"
            and (path[-1] if path else start) != tuple(move["position"])
        )
    ):
        return planned, None
    return planned, path


def save_csv(file, rows):
    if not rows:
        return
    with file.open("w", encoding="utf-8", newline="") as f:
        w = csv.DictWriter(f, fieldnames=rows[0].keys())
        w.writeheader()
        w.writerows(rows)


def geometry(rows, size, center, floor, walls, output):
    """Test 2x2 symmetry and the room lattice with direct observations only.

    The first three rows use escape-engine/bin/map_stats radial bands.
    Later rows subdivide inner. No extrapolation to unsampled corridors.
    """
    half = size[0] / 2
    cx, cy = center
    samples = [dict(), dict()]
    first_check = None
    retry, retry_tick, excluded = {}, None, set()
    held_out = Counter()
    inferred, checked = {}, Counter()
    observed, tracks, hidden, through, scout = set(), set(), set(), set(), set()

    def predict(p):
        r = int(dist(p, center) + 0.5)
        if r <= 7 or r >= cx - 26 or abs(r - (cx - 18) // 2) <= 7:
            return None
        a, b = ((x - y) % 4 < 2 for x, y in zip(p, center))
        return a if a == b else None

    for t, r in rows.items():
        a = r["observation"]
        for k in ("cells", "walls"):
            for q in a.get(k, []):
                p = tuple(q)
                guess = predict(p)
                if first_check is not None and guess is not None and p not in observed:
                    held_out["rooms" if guess else "corners"] += 1
                    if guess != (k == "cells"):
                        held_out["bad_rooms" if guess else "bad_corners"] += 1
                if p not in observed:
                    if p in inferred:
                        tick, source = inferred[p]
                        if tick < t:
                            block = ("corner", "connector", "room")[
                                sum((v - c) % 4 < 2 for v, c in zip(p, center))
                            ]
                            checked[block, source, k] += 1
                    else:
                        radius = int(dist(p, center) + 0.5)
                        if 5 < radius < cx - 24 and abs(radius - (cx - 18) // 2) > 5:
                            x, y = (v - (v - c) % 2 for v, c in zip(p, center))
                            for z in [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]:
                                if z not in observed and z != p:
                                    inferred.setdefault(z, (t, k))
                observed.add(p)
                if (
                    first_check is not None
                    and guess is False
                    and len(retry) < 24
                    and int(dist(p, center) + 0.5) < 365
                    and p not in samples[0]
                    and p not in excluded
                ):
                    retry[p] = k == "walls"
                    if len(retry) == 24:
                        retry_tick = t
                if guess is not None and len(samples[guess]) < 24:
                    samples[guess][p] = guess == (k == "cells")
        if first_check is None and all(len(s) == 24 for s in samples):
            first_check = t
            excluded = {tuple(p) for key in ("cells", "walls") for p in a.get(key, [])}
        for e in a.get("enemy", []):
            path = list(map(tuple, e.get("walked", [])))
            if (
                not 2 <= len(path) <= 4
                or path[-1] != tuple(e["position"])
                or any(man(x, y) != 1 for x, y in zip(path, path[1:]))
            ):
                continue
            for j, p in enumerate(path):
                tracks.add(p)
                if p not in observed:
                    hidden.add(p)
                if 0 < j < len(path) - 1:
                    through.add(p)
                    if int(dist(p, center) + 0.5) < cx - 16:
                        scout.add(p)

    by_band = []
    domain = floor | walls
    bands = [
        ("rim", 0.935 * half, 2 * half),
        ("mid", 0.85 * half, 0.935 * half),
        ("inner", 0, 0.85 * half),
        ("inner_250+", 250, 0.85 * half),
        ("inner_150_250", 150, 250),
        ("inner_50_150", 50, 150),
        ("inner_0_50", 0, 50),
    ]
    for name, lo, hi in bands:
        region = {p for p in domain | tracks if lo <= dist(p, center) < hi}
        if not region:
            continue
        open_cells, wall_cells = floor & region, walls & region
        deg = Counter()
        for x, y in open_cells:
            nbr = {(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)}
            if nbr <= domain:
                deg[len(nbr & floor)] += 1
        blocks = set()
        mixed = 0
        for x, y in region & domain:
            x, y = x - (x - cx) % 2, y - (y - cy) % 2
            q = {(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)}
            if (x, y) not in region or (x, y) in blocks or not q <= domain:
                continue
            r = int(dist((x, y), center) + 0.5)
            if 5 < r < cx - 24 and abs(r - (cx - 18) // 2) > 5:
                blocks.add((x, y))
                mixed += bool(q & floor) and bool(q & walls)
        rooms = {p for p in domain & region if predict(p) is True}
        corners = {p for p in domain & region if predict(p) is False}
        by_band.append(
            dict(
                band=name,
                floor=len(open_cells),
                walls=len(wall_cells),
                known_neighbors=sum(deg.values()),
                deg1=deg[1],
                deg2=deg[2],
                deg3plus=deg[3] + deg[4],
                complete_blocks=len(blocks),
                mixed=mixed,
                rooms=len(rooms),
                room_errors=len(rooms & walls),
                corners=len(corners),
                corner_errors=len(corners & floor),
                enemy_track=len(region & tracks),
                early_floor=len(region & hidden),
                intermediate=len(region & through),
                scout_candidates=len(region & scout),
            )
        )
    save_csv(output / "geometry.csv", by_band)
    save_csv(
        output / "propagate.csv",
        [
            dict(
                block=kind,
                prediction=k,
                correct=checked[kind, k, k],
                errors=checked[kind, k, "cells" if k == "walls" else "walls"],
            )
            for kind in ("room", "connector", "corner")
            for k in ("cells", "walls")
        ],
    )
    return dict(
        first_check=first_check,
        room_n=len(samples[1]),
        corner_n=len(samples[0]),
        room_errors=sum(not x for x in samples[1].values()),
        corner_errors=sum(not x for x in samples[0].values()),
        enabled=first_check is not None and all(sum(s.values()) >= 22 for s in samples),
        new_rooms=held_out["rooms"],
        new_room_errors=held_out["bad_rooms"],
        new_corners=held_out["corners"],
        new_corner_errors=held_out["bad_corners"],
        retry_tick=retry_tick,
        retry_n=len(retry),
        retry_errors=sum(not x for x in retry.values()),
    )


def routes(goal, floor, added, lengths):
    """Update shortest paths to the exit as new passages are seen.

    Distances require a fully observed path. No lattice guesses, no hazards.
    """
    if goal not in floor:
        return
    q = deque(added)
    while q:
        p = x, y = q.popleft()
        nbr = [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]
        d = (
            0
            if p == goal
            else 1
            + min((lengths[n] for n in nbr if n in lengths), default=float("inf"))
        )
        if d < lengths.get(p, float("inf")):
            lengths[p] = d
            q.extend(n for n in nbr if n in floor and lengths.get(n, d + 2) > d + 1)


def audit(rows, policy, output):
    size = next(
        r["observation"]["size"] for r in rows.values() if "size" in r["observation"]
    )
    center = tuple(v // 2 for v in size)
    floor, walls, crossed, own = set(), set(), set(), defaultdict(set)
    resources, series, data = defaultdict(set), [], {}
    distances, center_tick = {}, None
    surveys, squads = [], {}
    prev_ids, final = set(), max(rows)
    squad = 0
    prior, known_at_spawn = set(), set()
    for t, r in rows.items():
        a = r["observation"]
        mice, cmd = a.get("mice", []), orders(r)
        nxt = rows.get(t + 1, {}).get("observation", {})
        moves = {m["mouseId"]: m for m in nxt.get("moves", [])}
        alive = {m["id"]: m for m in nxt.get("mice", [])}
        events = {e["mouseId"]: e["type"] for e in nxt.get("trapEvents", [])}
        ids = {m["id"] for m in mice}
        # Dead mice may reappear later with identical IDs. A respawn
        # follows an empty frame or new IDs after a recording gap.
        fresh = ids and not ids.issubset(prev_ids)
        prev_ids = ids
        if fresh:
            squad += 1
            prior, known_at_spawn = crossed.copy(), floor.copy()
            squads[squad] = dict(
                squad=squad,
                first=t,
                last=t,
                samples=0,
                novel=0,
                seen=set(),
                reused=0,
                walked=0,
            )
        cells, rock = (set(map(tuple, a.get(k, []))) for k in ("cells", "walls"))
        visible = cells | rock
        novel = len(visible - floor - walls)
        surveys.append(
            dict(
                tick=t,
                squad=squad if mice else "",
                visible=len(visible),
                novel=novel,
                mice=len(mice),
                submission=r.get("submission"),
            )
        )
        added = cells - floor
        floor.update(cells)
        routes(center, floor, added, distances)
        if center in added:
            center_tick = t
        walls.update(rock)
        for k in ("coins", "cheese", "bags", "boots", "caps", "belts"):
            for item in a.get(k, []):
                p = item["position"] if isinstance(item, dict) else item
                resources[k].add(tuple(p[:2]))
        if not mice:
            continue
        s = squads[squad]
        s["last"] = t
        s["samples"] += len(visible)
        s["novel"] += novel
        s["seen"].update(visible)
        walked_this_turn = set()
        for m in mice:
            i, start = m["id"], tuple(m["position"])
            life = squad, i
            if life not in data:
                num = 1 + sum(z["squad"] == squad for z in data.values())
                data[life] = dict(
                    squad=squad,
                    mouse=f"{squad}.{num}",
                    first=t,
                    last=t,
                    start_r=dist(start, center),
                    min_r=dist(start, center),
                    closest_tick=t,
                    min_l1=man(start, center),
                    fate="unknown",
                    route_tick=None,
                    route_steps=None,
                    counts=Counter(),
                    recent=[],
                    streak=0,
                    stuck=0,
                    previous=None,
                )
            d = data[life]
            c = d["counts"]
            if start in distances and d["route_tick"] is None:
                d["route_tick"], d["route_steps"] = t, distances[start]
            d["last"] = t
            c["frames"] += 1
            c["budget"] += m["speed"]
            mv = moves.get(i)
            planned, path = result(start, cmd.get(i, {}), mv)
            end = tuple((mv or alive[i])["position"]) if mv or i in alive else None
            reason = (
                mv.get("reason") or mv["action"]
                if mv
                else ("no_result" if nxt else "gap")
            )
            if mv and mv.get("alive") is False:
                d["fate"] = (
                    "recall"
                    if reason == "recalled"
                    else (
                        "exit"
                        if mv["action"] == "move" and mv["completed"] and end == center
                        else events.get(i, "trap" if reason == "trap" else "dead")
                    )
                )
            elif t == final:
                d["fate"] = "open"
            c["planned"] += len(planned)
            c["orders"] += bool(planned)
            c["unmatched"] += bool(planned) and path is None
            c["collisions"] += reason == "collision"
            c["walls"] += reason in ("wall", "border", "spawn")
            c["teleports"] += reason == "teleport"
            c["unchanged"] += bool(planned) and end == start
            if end is not None:
                c["pairs"] += 1
                c["gain"] += dist(start, center) - dist(end, center)

            if path is not None:
                c["matched"] += 1
                c["move_budget"] += m["speed"]
                c["steps"] += len(path)
                c["excess"] += excess(start, path, floor)
                c["cut"] += len(planned) - len(path)
                s["walked"] += len(path)
            if d["previous"] != (t, start):
                d["recent"] = [start]
                d["streak"] = 0
            d["previous"] = (t + 1, end)
            own[life].add(start)
            for p in path or []:
                c["return"] += p in own[life]
                c["team_only"] += p in crossed and p not in own[life]
                c["old_squad"] += p in prior
                c["old_floor"] += p in known_at_spawn
                c["memory"] += p in floor and p not in cells
                c["unknown"] += p not in floor
                c["reverse"] += len(d["recent"]) >= 2 and p == d["recent"][-2]
                c["loop8"] += p in d["recent"]
                d["recent"] = d["recent"][-7:] + [p]
                own[life].add(p)
                walked_this_turn.add(p)
                s["reused"] += p in prior
            if (
                end is not None
                and (path is None or reason == "teleport")
                and end != start
            ):
                d["recent"] = [end]
            points = [start] + (path or []) + ([end] if end is not None else [])
            low = min(dist(p, center) for p in points)
            d["min_l1"] = min(d["min_l1"], min(man(p, center) for p in points))
            if low < d["min_r"]:
                d["min_r"], d["closest_tick"] = low, t
                d["streak"] = 0
            elif end is not None:
                d["streak"] += 1
                d["stuck"] = max(d["stuck"], d["streak"])
            series.append(
                dict(
                    tick=t,
                    mouse=d["mouse"],
                    x=start[0],
                    y=start[1],
                    route_steps=distances.get(start),
                    radius=round(dist(start, center), 2),
                    coins=m["pocket"]["coins"],
                    hp=m["hp"],
                    speed=m["speed"],
                    planned=len(planned),
                    steps=len(path) if path is not None else "",
                    reason=reason,
                    end_x=end[0] if end else "",
                    end_y=end[1] if end else "",
                    path=path or [],
                    fate=d["fate"],
                )
            )
        crossed.update(walked_this_turn)

    def ratio(a, b):
        return round(a / b, 3) if b else None

    summary = []
    for life, d in data.items():
        c = d["counts"]
        out = {
            k: round(v, 2) if isinstance(v, float) else v
            for k, v in d.items()
            if k not in ("counts", "recent", "streak", "previous")
        }
        for k in (
            "frames budget orders planned matched steps cut unmatched walls collisions "
            "teleports unchanged return reverse loop8 excess team_only old_squad "
            "old_floor memory unknown pairs move_budget"
        ).split():
            out[k] = c[k]
        out.update(
            radial_per_turn=ratio(c["gain"], c["pairs"]),
            use_move=ratio(c["steps"], c["move_budget"]),
            use_floor=ratio(c["steps"], c["budget"]),
            unique_positions=len(own[life]),
        )
        summary.append(out)
    for k, s in squads.items():
        team = [r for r in summary if r["squad"] == k]
        s.update(
            mice=len(team),
            min_r=min(r["min_r"] for r in team),
            exits=sum(r["fate"] == "exit" for r in team),
            within150=sum(r["min_r"] <= 150 for r in team),
            plan=sum(r["planned"] for r in team),
            unique=len(s.pop("seen")),
            reuse=ratio(s["reused"], s["walked"]),
            repeat=ratio(s["samples"] - s["novel"], s["samples"]),
        )
    save_csv(output / "navigation.csv", summary)
    save_csv(output / "squads.csv", list(squads.values()))
    save_csv(output / "steps.csv", series)
    save_csv(output / "survey.csv", surveys)
    payload = dict(
        size=size,
        center=center,
        floor=sorted(floor),
        walls=sorted(walls),
        items={k: sorted(v) for k, v in resources.items()},
        mice=summary,
        steps=[
            [
                r[k]
                for k in (
                    "tick",
                    "mouse",
                    "x",
                    "y",
                    "radius",
                    "coins",
                    "hp",
                    "path",
                    "end_x",
                    "end_y",
                    "fate",
                )
            ]
            for r in series
        ],
    )
    html = Path(__file__).with_name("navigation.html").read_text(encoding="utf-8")
    content = json.dumps(payload, separators=(",", ":")).replace("<", r"<")
    (output / "map.html").write_text(
        html.replace("__DATA__", content), encoding="utf-8"
    )
    return dict(
        policy=policy,
        first=min(rows),
        last=max(rows),
        frames=len(rows),
        lattice=geometry(rows, size, center, floor, walls, output),
        gaps=sorted(set(range(min(rows), max(rows) + 1)) - rows.keys()),
        submissions=dict(Counter(r.get("submission") for r in rows.values())),
        squads=len(squads),
        mice=len(data),
        floor=len(floor),
        walls=len(walls),
        conflicts=len(floor & walls),
        center_seen=center in floor,
        center_tick=center_tick,
        closest=min((m["min_r"] for m in summary), default=None),
        total_steps=sum(m["steps"] for m in summary),
        unique_walked=len(crossed),
        items={k: len(v) for k, v in resources.items()},
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("round_id")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    records, policy, counts = load(args.log, args.round_id)
    info = audit(records, policy, args.output)
    info.update(counts)
    report = json.dumps(info, ensure_ascii=False, indent=2)
    (args.output / "navigation.json").write_text(report, encoding="utf-8")
    print(report)

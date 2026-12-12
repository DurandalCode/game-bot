"""Audit observed pocket changes. CLI: economy.py LOG ROUND_ID OUT_DIR.

No hidden contents are inferred from the zeroes in bag records. Pickup is at
the end of a move only. Opportunities are geometric, not promises of survival
or counterfactual scores. Mouse IDs can recur after a squad respawn.
'free' means no planned allied endpoint and no current occupant. The measured
inward progress uses Manhattan distance. 'topup_geometry' counts frames with
an observed route <= 6 turns, eligible cargo/HP and time, before checking the
policy's remembered terrain, detours, branch availability, timers or hazards.
'loaded_ticks' counts observed starts of turns with nonzero cargo. 'gains'
are observed coin increments by source at the end of the preceding turn. Any
gain across a gap remains unlocated. 'exit_coins' uses the last visible pocket
on a completed move to the center with alive=false. Corroborate with standings.
economy_stops.csv describes planned moves ending on visible loot and repeat
orders to a bag previously observed under that mouse. For two
matched moves, extra_steps compares actual steps via the stop with a shortest
route from the start to the next endpoint on observed floor. This geometric
comparison ignores risk, occupancy and alternative discoveries.
"""

import argparse
import csv
import json
import math
from collections import Counter, defaultdict, deque
from pathlib import Path


def frames(source, rid):
    by_tick = {}
    tag = rid.encode()
    with source.open("rb") as src:
        for raw in src:
            if tag not in raw:
                continue
            try:
                event = json.loads(raw)
            except ValueError:
                if not raw.endswith(b"\n"):  # reading during an append
                    break
                raise
            if event.get("event") != "turn" or event.get("round_id") != rid:
                continue
            obs = event["observation"]
            cmd = event.get("action") or "wait"
            if isinstance(cmd, str):
                cmd = json.loads(cmd) if cmd.startswith("{") else {}
            by_tick[obs["turnNo"]] = obs, cmd
    if not by_tick:
        raise ValueError(f"No turn observations for {rid}")
    return dict(sorted(by_tick.items()))


def visible(obs):
    coins = {tuple(p[:2]) for p in obs.get("coins", [])}
    bags = {tuple(b["position"]) for b in obs.get("bags", [])}
    return coins, bags


def dist(p, q):
    return abs(p[0] - q[0]) + abs(p[1] - q[1])


def reachable(start, floor, limit, stop):
    """Shortest path over observed floor only. Never traverse the exit."""
    distance = {start: 0}
    queue = deque([start])
    while queue:
        p = x, y = queue.popleft()
        if distance[p] >= limit or p == stop:
            continue
        for q in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
            if q in floor and q not in distance:
                queue.append(q)
                distance[q] = distance[p] + 1
    return distance


def cargo(m):
    return m.get("pocket", {}).get("coins", 0)


def outcome(next_frame, mid, center):
    if next_frame is None:
        return "missing", None
    obs = next_frame[0]
    for r in obs.get("moves", []):
        if r["mouseId"] != mid or r.get("alive") is not False:
            continue
        p = tuple(r["position"])
        if r["action"] == "recall" or r.get("reason") == "recalled":
            return "recall", p
        if p == center:
            if (
                r["action"] == "move"
                and r.get("completed")
                and r.get("reason") not in ("dead", "trap")
            ):
                return "exit", p
            return "center_uncertain", p
        return "dead", p
    return "missing", None


def point(p):
    return f"{p[0]},{p[1]}" if p is not None else ""


def pile_samples(data, center):
    """Match adjacent sightings of a picker and a previously visible pile.

    A gain need not equal the original pile size: a pocket can fill up,
    somebody may already have taken part of it, or a death can drop a bag.
    Include enemy observations for calibration, never in the team balance.
    """
    for t, (o, _) in data.items():
        piles, bags = visible(o)
        if not piles or t + 1 not in data:
            continue
        nxt = data[t + 1][0]
        later, later_bags = visible(nxt)
        for group in ("mice", "enemy"):
            before = {m["id"]: m for m in o.get(group, [])}
            for m in nxt.get(group, []):
                p = tuple(m["position"])
                old = before.get(m["id"])
                if not old or p not in piles or p in bags or cargo(m) <= cargo(old):
                    continue
                cap = 7 + 2 * int(old.get("equipment", {}).get("belt", 0) > 0)
                yield dict(
                    tick=t + 1,
                    group=group,
                    xy=point(p),
                    radius=round(math.dist(p, center), 2),
                    prior=cargo(old),
                    gain=cargo(m) - cargo(old),
                    at_cap=cargo(m) >= cap,
                    remains=p in later,
                    possible_bag=p in later_bags,
                )


def visible_stops(data, center, observations, lives, by_key):
    """Stop results after one turn, detour geometry over two moves."""
    checked = defaultdict(dict)
    for key, t, p, c, _, path, _, coins, bags, _, _ in observations:
        now = data[t][0]
        memory = checked[key]
        if memory:
            cells = set(map(tuple, now.get("cells", [])))
            for q in list(memory):
                if q in cells and q not in bags:
                    del memory[q]
        if p in bags:
            memory[p] = t
        if not path:
            continue
        endpoint = path[-1]
        loot = [
            name
            for name, items in (("coins", coins), ("bags", bags))
            if endpoint in items
        ]
        if endpoint in memory and endpoint not in bags:
            loot.append("remembered_bag")
        for name in ("cheese", "caps", "boots", "belts", "armors"):
            if any(tuple(item[:2]) == endpoint for item in now.get(name, [])):
                loot.append(name)
        if not loot:
            continue
        mid = by_key[key]

        def mouse(o):
            return next((m for m in o.get("mice", []) if m["id"] == mid), None)

        def move(o):
            return next((r for r in o.get("moves", []) if r["mouseId"] == mid), None)

        old = mouse(now)
        after = data.get(t + 1, ({},))[0]
        new = mouse(after)
        reached = bool(new and tuple(new["position"]) == endpoint)
        stop = move(after)
        following = data.get(t + 2, ({},))[0]
        second = move(following)
        extra = ""
        if (
            reached
            and stop
            and second
            and all(
                r["action"] == "move" and r.get("completed") and r.get("alive") is True
                for r in (stop, second)
            )
        ):
            steps = stop["steps"] + second["steps"]
            ground = {
                tuple(p)
                for frame in (now, after, following)
                for p in frame.get("cells", [])
            }
            finish = tuple(second["position"])
            shortest = reachable(p, ground, steps, center).get(finish)
            if shortest is not None:
                extra = steps - shortest
        yield dict(
            squad=key[0],
            mouse=key[1],
            start_hp=old["hp"],
            start_coins=c,
            tick=t,
            kind="+".join(loot),
            xy=point(endpoint),
            steps=len(path),
            inward=dist(p, center) - dist(endpoint, center),
            extra_steps=extra,
            reached=int(reached) if new or stop else "",
            reason=stop.get("reason", "") if stop else "",
            previous_bag=memory.get(endpoint, ""),
            equipment_changed=(
                int(new.get("equipment") != old.get("equipment")) if reached else ""
            ),
            gain=cargo(new) - c if reached else "",
            cheese_delta=(
                new["pocket"]["cheese"] - old["pocket"]["cheese"] if reached else ""
            ),
            fate=lives[key]["outcome"],
        )


def audit(data, rid, out):
    out.mkdir(exist_ok=True, parents=True)
    center = tuple(n // 2 for n in next(iter(data.values()))[0]["size"])
    number = 0
    prev = set()
    lives = {}
    squads = defaultdict(dict)
    observations = []
    floor = set()
    all_coins = set()
    all_bags = set()
    ticks = list(data)
    for t, (o, cmd) in data.items():
        mice = {m["id"]: m for m in o.get("mice", [])}
        if mice and (prev.isdisjoint(mice) or not mice.keys() <= prev):
            number += 1
        prev = set(mice)
        coins, bags = visible(o)
        all_coins.update(coins)
        all_bags.update(bags)
        ground = set(map(tuple, o.get("cells", [])))
        ground.update(tuple(m["position"]) for m in mice.values())
        floor.update(ground)
        paths = {}
        for order in cmd.get("mice", []):
            path = list(map(tuple, order.get("path") or []))
            # The last coordinate of a dash is the enemy's position.
            paths[order["id"]] = path[:-1] if order.get("target") else path
        occupied = {tuple(m["position"]) for m in o.get("enemy", [])}
        occupied.update(tuple(m["position"]) for m in mice.values())
        planned = {path[-1] for path in paths.values() if path}
        for mid, m in mice.items():
            squad = squads[number]
            slot = squad.setdefault(mid, len(squad) + 1)
            key = number, slot
            p = tuple(m["position"])
            c = cargo(m)
            life = lives.setdefault(
                key,
                dict(
                    squad=number,
                    mouse=slot,
                    start=t,
                    first_loaded="",
                    loaded_ticks=0,
                    coin_ticks=0,
                    min_distance=dist(p, center),
                    gained=0,
                    unlocated=0,
                    max_load=c,
                    pile_gains=0,
                    bag_gains=0,
                    topup_geometry=0,
                    free_coin_ticks=0,
                    free_bag_ticks=0,
                    own_spill_ticks=0,
                    reused_next="",
                    outcome="missing",
                    end_pos="",
                    end=t,
                    balance=0,
                ),
            )
            delta = c - life["balance"]
            if delta < 0:
                raise ValueError(f"Unexplained pocket decrease at {t} for {key}")
            if c > 0 and not life["first_loaded"]:
                life["first_loaded"] = t
            life["loaded_ticks"] += int(c > 0)
            life["coin_ticks"] += c
            life["min_distance"] = min(life["min_distance"], dist(p, center))
            life["gained"] += delta
            life["max_load"] = max(life["max_load"], c)
            life.update(balance=c, end=t, end_pos=point(p))
            speed = m["speed"]
            left = 901 - t
            if (
                (c == 0 or (c <= 3 and m["hp"] > 50))
                and dist(p, center) <= 6 * speed
                and center in floor
            ):
                d = reachable(p, floor, 6 * speed, center).get(center)
                if d is not None and left > (d + speed - 1) // speed + 4:
                    life["topup_geometry"] += 1
            targets = {}
            cap = 7 + 2 * int(m.get("equipment", {}).get("belt", 0) > 0)
            if c < cap and coins | bags:
                nearby = {
                    q for q in coins | bags if q not in occupied and dist(q, p) <= speed
                }
                if nearby:
                    walk = reachable(p, ground, speed, center)
                    targets = {q: walk[q] for q in nearby if q in walk and q != center}
            path = paths.get(mid, [])
            observations.append(
                (key, t, p, c, delta, path, planned, coins, bags, targets, m["hp"])
            )

    # Interpret results only on consecutive frames. A surviving mouse with an
    # unobserved end of life does not prove a death, a recall, or a delivery.
    spills = defaultdict(list)
    totals = Counter()
    for (n, slot), life in lives.items():
        mid = list(squads[n])[slot - 1]
        t = life["end"]
        fate, p = outcome(data.get(t + 1), mid, center)
        if t == ticks[-1]:
            fate = "last_frame"
        life["outcome"] = fate
        if p is not None:
            life["end_pos"] = point(p)
        if fate == "dead" and life["balance"]:
            spills[p].append((t, life["balance"]))
        totals[fate + "_mice"] += 1
        totals[fate + "_coins"] += life["balance"]
        if n + 1 in squads:
            life["reused_next"] = int(mid in squads[n + 1])
            totals[fate + "_with_next"] += 1
            totals[fate + "_reused"] += life["reused_next"]

    events = []
    prior = {}
    by_key = {(n, slot): mid for n, ids in squads.items() for mid, slot in ids.items()}
    for key, t, p, c, gain, path, planned, coins, bags, targets, hp in observations:
        life = lives[key]
        old_t, old_coins, old_bags = prior.get(key, (None, set(), set()))
        prior[key] = t, coins, bags
        if gain:
            source = "unlocated"
            if old_t == t - 1:
                if p in old_coins - old_bags:
                    source = "pile_gains"
                elif p in old_bags - old_coins:
                    source = "bag_gains"
            life[source] += gain
            events.append((*key, t, source, point(p), gain, c, hp, "", "", "", "", ""))
        for resource, locations in (("coin", coins), ("bag", bags)):
            free = (targets.keys() & locations) - planned
            if free:
                life["free_" + resource + "_ticks"] += 1
        spill_seen = False
        nxt = data.get(t + 1)
        after = (
            next((m for m in nxt[0].get("mice", []) if m["id"] == by_key[key]), None)
            if nxt and targets
            else None
        )
        for q, steps in sorted(targets.items()):
            known = (
                max((v for k, v in spills.get(q, []) if 0 < t - k <= 12), default=0)
                if q in bags
                else 0
            )
            spill_seen |= known > 0
            order = (
                "target"
                if path and path[-1] == q
                else "teammate" if q in planned else "passed" if q in path else "open"
            )
            delta = cargo(after) - c if after and tuple(after["position"]) == q else ""
            kind = "pile+bag" if q in coins & bags else "pile" if q in coins else "bag"
            events.append(
                (
                    *key,
                    t,
                    kind,
                    point(q),
                    delta,
                    c,
                    hp,
                    steps,
                    order,
                    known,
                    dist(p, center) - dist(q, center),
                    len(path),
                )
            )
        life["own_spill_ticks"] += int(spill_seen)

    expeditions = []
    for n, ids in squads.items():
        party = [lives[n, slot] for slot in ids.values()]
        first = min(m["start"] for m in party)
        last = max(m["end"] for m in party)
        expeditions.append(
            dict(
                squad=n,
                first=first,
                last=last,
                left_at_start=901 - first,
                mice=len(party),
                min_distance=min(m["min_distance"] for m in party),
                loaded_mice=sum(m["max_load"] > 0 for m in party),
                gained=sum(m["gained"] for m in party),
                dead_coins=sum(m["balance"] for m in party if m["outcome"] == "dead"),
                recalled_coins=sum(
                    m["balance"] for m in party if m["outcome"] == "recall"
                ),
                exit_mice=sum(m["outcome"] == "exit" for m in party),
                exit_coins=sum(m["balance"] for m in party if m["outcome"] == "exit"),
                missing_coins=sum(
                    m["balance"]
                    for m in party
                    if m["outcome"] in ("missing", "center_uncertain")
                ),
                last_frame_coins=sum(
                    m["balance"] for m in party if m["outcome"] == "last_frame"
                ),
                topup_mice=sum(m["topup_geometry"] > 0 for m in party),
                with_14_plus=sum(m["balance"] for m in party if m["outcome"] == "exit")
                >= 14,
            )
        )
    samples = list(pile_samples(data, center))
    stops = list(visible_stops(data, center, observations, lives, by_key))
    for name, rows in [
        ("mice", list(lives.values())),
        ("squads", expeditions),
        ("piles", samples),
        ("stops", stops),
    ]:
        with (out / f"economy_{name}.csv").open("w", newline="", encoding="utf-8") as f:
            if rows:
                writer = csv.DictWriter(f, fieldnames=rows[0].keys())
                writer.writeheader()
                writer.writerows(rows)
    with (out / "economy_events.csv").open("w", newline="", encoding="utf-8") as f:
        writer = csv.writer(f)
        writer.writerow(
            "squad mouse tick kind xy gained load hp distance order recent_spill inward planned_steps".split()
        )
        writer.writerows(events)
    for fate in ("dead", "recall", "exit", "center_uncertain", "missing", "last_frame"):
        for suffix in ("mice", "coins"):
            totals.setdefault(fate + "_" + suffix, 0)
    summary = dict(
        round_id=rid,
        first=ticks[0],
        last=ticks[-1],
        frames=len(ticks),
        gaps=ticks[-1] + 1 - ticks[0] - len(ticks),
        squads=len(squads),
        lives=len(lives),
        visible_coin_locations=len(all_coins),
        visible_bag_locations=len(all_bags),
        pile_samples=len(samples),
        planned_stops=len(stops),
        repeated_bag_orders=sum(row["previous_bag"] != "" for row in stops),
        repeated_bag_arrivals=sum(
            row["previous_bag"] != "" and row["reached"] == 1 for row in stops
        ),
        repeated_bag_planned_steps=sum(
            row["steps"] for row in stops if row["previous_bag"] != ""
        ),
        repeated_bag_no_change=sum(
            row["previous_bag"] != ""
            and row["gain"] == row["equipment_changed"] == row["cheese_delta"] == 0
            for row in stops
        ),
        center_seen=center in floor,
        **totals,
    )
    for field in (
        "gained",
        "unlocated",
        "pile_gains",
        "bag_gains",
        "loaded_ticks",
        "topup_geometry",
        "free_coin_ticks",
        "free_bag_ticks",
        "own_spill_ticks",
    ):
        summary[field] = sum(m[field] for m in lives.values())
    summary["squads_with_delivery"] = sum(s["exit_coins"] > 0 for s in expeditions)
    summary["topup_mice"] = sum(s["topup_mice"] for s in expeditions)
    assert (
        summary["gained"]
        == summary["pile_gains"] + summary["bag_gains"] + summary["unlocated"]
    )
    assert summary["gained"] == sum(
        s["dead_coins"]
        + s["recalled_coins"]
        + s["exit_coins"]
        + s["missing_coins"]
        + s["last_frame_coins"]
        for s in expeditions
    )
    (out / "economy.json").write_text(
        json.dumps(summary, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(summary, ensure_ascii=False))
    return summary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("journal", type=Path)
    parser.add_argument("round_id")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    audit(frames(args.journal, args.round_id), args.round_id, args.output)

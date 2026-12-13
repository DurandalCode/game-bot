"""Раунд 53 до t550. Только агрегаты по принятым ходам."""

import sys
from pathlib import Path
from collections import Counter, defaultdict

GAP = Path(__file__).resolve().parents[2] / "customs-27/gap"
sys.path.insert(0, str(GAP))
from contacts import ROUND, data, pairs, dist
from sweep import direction, tangent, touch, reverse

R = 53
ROUND.clear()
ROUND["18562-d36d9e"] = R, "customs26", 550


def nearby(a, x):
    return min(
        [dist(x["position"], m["position"]) for m in a["mice"] if x["id"] != m["id"]]
        or [9999]
    )


def future(f, t, i, scout, ids):
    """Префиксы без пропусков. Исчезновение мыши обрывает окно."""
    out = {}
    flags = set()
    for k in range(1, 5):
        g = f.get((R, t + k))
        if not g or g[0] != f[R, t][0]:
            break
        _, a, orders = g
        mine = [m for m in a.get("mice", []) if m["id"] == i]
        if len(mine) != 1:
            break
        p = mine[0]["position"]
        if touch(a, p):
            flags.add("contact")
        if orders.get(i, {}).get("target"):
            flags.add("attack")
        if any(
            e["id"] in ids and dist(p, e["position"]) <= 17 for e in a.get("enemy", [])
        ):
            flags.add("same")
        if scout and any(
            x["id"] == scout["id"] and touch(a, x["position"])
            for x in a.get("mice", [])
        ):
            flags.add("scout")
        out[k] = flags.copy()
    return out


def evaluate(f):
    counts = defaultdict(Counter)
    turns = defaultdict(set)
    history = {}
    for n, t, a, b, m, end, z, orders, _ in pairs(f):
        i = m["id"]
        p, q = m["position"], end["position"]
        enemies = [e for e in a.get("enemy", []) if e["immunityTurns"] <= 1]
        if any(dist(p, e["position"]) <= 32 for e in enemies):
            continue
        prev = history.get((t - 1, i))
        history[t, i] = p
        sign = direction(p, m["facing"])
        tags = ["blind"]
        if prev:
            tags.append("loop" if dist(prev, q) <= 5 else "advance")
        if not a.get("enemy"):
            tags.append("no_enemy")
            if prev:
                tags.append("empty_loop" if dist(prev, q) <= 5 else "empty_advance")
            if nearby(a, m) <= 14:
                tags.append("empty_separate" if nearby(b, end) > 14 else "empty_stay")
            if sign != direction(q, end["facing"]):
                tags.append("empty_turn")
        if sign != direction(q, end["facing"]):
            tags.append("turn")
        if nearby(a, m) <= 14:
            tags.append("separate" if nearby(b, end) > 14 else "stay")
        else:
            tags.append("isolated")
        scout = min(
            (x for x in a["mice"] if x["id"] != i and touch(a, x["position"])),
            key=lambda x: (dist(p, x["position"]), x["position"]),
            default=None,
        )
        ids = set()
        alt = q
        if scout:
            pos = scout["position"]
            ids = {e["id"] for e in enemies if dist(pos, e["position"]) <= 17}
            zone = "near" if dist(p, pos) <= 48 else "far"
            away = tangent(p, pos) * sign < 0
            tags.append(zone + ("_away" if away else "_toward"))
            if away:
                alt = reverse(a, orders, p, min(m["speed"], 8), -sign)
        out = future(f, t, i, scout, ids)
        for tag in tags:
            c = counts[tag]
            turns[tag].add(t)
            c["steps"] += z["steps"]
            c["n"] += 1
            if scout and tag.startswith(("near_", "far_")):
                c["farther"] += dist(q, pos) > dist(p, pos)
                c["possible"] += dist(alt, pos) < dist(p, pos)
                c["gain"] += dist(q, pos) - dist(alt, pos)
            for k, events in out.items():
                c[f"n{k}"] += 1
                for event in events:
                    c[event + str(k)] += 1
    print("frames", len(f), "accepted", sum(bool(v) for v in f.values()))
    columns = "n steps farther possible gain n1 contact1 scout1 n2 contact2 n3 contact3 n4 contact4 attack4 same4".split()
    print("group turns", *columns)
    for tag, c in sorted(counts.items()):
        print(tag, len(turns[tag]), *(c[k] for k in columns))


if __name__ == "__main__":
    evaluate(data())

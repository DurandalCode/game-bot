"""Обычные перемещения без локального контакта. Печать только агрегатов."""
import math
from collections import Counter, defaultdict, deque

from contacts import D, data, dist, pairs, rad


def direction(p, h):
    x, y = p[0] - 411, p[1] - 411
    dx, dy = D[h]
    return -1 if x * dy < y * dx else 1


def tangent(p, q):
    x, y = p[0] - 411, p[1] - 411
    return (x * (q[1] - p[1]) - y * (q[0] - p[0])) / max(1, math.hypot(x, y))


def touch(a, p):
    return any(
        e["immunityTurns"] <= 1 and dist(e["position"], p) <= 17
        for e in a.get("enemy", [])
    )


def reverse(a, orders, p, speed, sign):
    """Возможная точка по касательной на видимом полу, без просмотра следующего кадра."""
    cells = {tuple(x) for x in a["cells"]}
    occupied = {tuple(e["position"]) for e in a["mice"] + a.get("enemy", [])}
    occupied.update(tuple(e["position"]) for e in a.get("traps", []))
    for o in orders.values():
        path = o.get("path", [])
        if path and not o.get("target"):
            occupied.add(tuple(path[-1]))
        if len(path) >= 2 and o.get("target"):
            occupied.add(tuple(path[-2]))
    cells -= occupied
    queue = deque([(tuple(p), 0)])
    best = 0
    stop = p
    while queue:
        q, k = queue.popleft()
        if abs(rad(q)) <= 2 and sign * tangent(p, q) > best:
            best = sign * tangent(p, q)
            stop = q
        if k >= speed:
            continue
        for dx, dy in D.values():
            v = (q[0] + dx, q[1] + dy)
            if v in cells:
                cells.remove(v)
                queue.append((v, k + 1))
    return stop


def patrol(f):
    tags = defaultdict(Counter)
    hist = {}
    ticks = defaultdict(set)
    for n, t, a, b, m, end, z, orders, _ in pairs(f):
        i = m["id"]
        p = m["position"]
        q = end["position"]
        if touch(a, p):
            continue
        seen = touch(b, q)
        sign = direction(p, m["facing"])
        prev = hist.get((n, t - 1, i))
        hist[n, t, i] = p
        far = [
            e
            for e in a.get("enemy", [])
            if 17 < dist(p, e["position"]) <= 32 and e["immunityTurns"] <= 1
        ]
        ahead = any(tangent(p, e["position"]) * sign > 0 for e in far)
        behind = any(tangent(p, e["position"]) * sign < 0 for e in far)
        tag = "ahead" if ahead else "behind" if behind else "neither"
        visible = [k for e in far for k in b.get("enemy", []) if k["id"] == e["id"]]
        retained = bool(visible)
        actual = any(dist(q, k["position"]) <= 17 for k in visible)
        old = min([dist(p, e["position"]) for e in far] or [99])
        new = min([dist(q, e["position"]) for e in far] or [99])
        goal = min((e["position"] for e in far), key=lambda x: (dist(p, x), x), default=p)
        rally = m["speed"] + 9 < old <= m["speed"] + 23
        alt = reverse(a, orders, p, min(m["speed"], 8), -sign) if tag == "behind" else q
        gain = any(dist(alt, k["position"]) <= 17 for k in visible)
        for label in ["all", tag] + ([tag + "_25"] if old <= 25 else []):
            key = n, label
            ticks[key].add(t)
            tags[key].update(
                n=1,
                seen=int(seen),
                steps=z["steps"],
                retained=int(retained),
                actual=int(actual),
                delta=new - old,
                alt=int(gain),
                ring=int(abs(rad(q)) <= 2),
                back=int(prev is not None and dist(prev, q) <= 5),
                rally=int(rally),
                deep=int(rally and rad(goal) < -7),
                away=int(rally and dist(q, goal) > old),
            )
    print("round group turns n seen steps retained actual delta alt ring back rally deep away")
    for k, c in sorted(tags.items()):
        print(*k, len(ticks[k]), *c.values())


if __name__ == "__main__":
    patrol(data())

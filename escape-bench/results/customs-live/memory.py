"""Find new dash options from prior floor observations, with current personal sight."""
from audit_moves import audit, DIR, Counter
from collections import deque
from math import hypot


def route(start, end, target, cells, extra):
    queue = deque([(start, [])])
    seen = {target, start}
    while queue:
        p, path = queue.popleft()
        if p == end:
            return path
        if len(path) == 8:
            continue
        for dx, dy in DIR.values():
            q = p[0]+dx, p[1]+dy
            if q not in seen and (q in cells or q in extra):
                seen.add(q)
                queue.append((q, path+[q]))
    return None


def analyze(f):
    history, c, examples = {}, Counter(), []
    for t, a in sorted(f.items()):
        if not a.get("mice"):
            history.clear()
            continue
        floor = set(map(tuple, a["cells"]))
        history.update({q:t for q in floor if 390.5 <= hypot(q[0]-411, q[1]-411) < 395.5})
        if a["issued"].get("recall") or a["submission"] != "accepted":
            continue
        extra = {q for q, last in history.items() if t-last <= 8} - floor
        team = {m["id"]: m for m in a["mice"]}
        orders = audit.commands(a)
        busy = {tuple(m["position"]) for m in [*team.values(), *a.get("enemy", [])]}
        for v in orders:
            if "path" in v:
                path = v["path"][:-1] if "target" in v else v["path"]
                if path:
                    busy.add(tuple(path[-1]))
        for e in a.get("enemy", []):
            if e["immunityTurns"] or e["equipment"]["armor"] or any(v.get("target")==e["id"] for v in orders):
                continue
            target = tuple(e["position"])
            best = None
            for v in orders:
                m = team[v["id"]]
                if m["dashCooldown"] or "target" in v or m["id"] not in e["seenBy"]:
                    continue
                start = tuple(m["position"])
                dx, dy = DIR[m["facing"]]
                end = target[0]-dx, target[1]-dy
                if end in busy or audit.distance(start,end) > 8:
                    continue
                if route(start, end, target, floor, set()) is not None:
                    continue
                path = route(start, end, target, floor, extra)
                if path is None:
                    continue
                dmg = 50 if DIR[e["facing"]] == (dx,dy) else 20 if DIR[e["facing"]] == (-dx,-dy) else 30
                option = dmg, start, path
                best = option if best is None else max(best, option)
            if best:
                dmg, start, path = best
                c["options"] += 1
                if dmg >= e["hp"]:
                    c["potential_finish"] += 1
                    c["on_cd"] += e["dashCooldown"] > 0
                    examples.append((t, start, path, target, e["hp"], dmg, e["dashCooldown"]))
    return c, examples


if __name__ == "__main__":
    audit.ROUNDS.clear()
    audit.ROUNDS.update({"18529-a773f4": 20, "18530-9d16a8": 21})
    for n, f in audit.read().items():
        c, cases = analyze(f)
        print(n, c, cases[:6])

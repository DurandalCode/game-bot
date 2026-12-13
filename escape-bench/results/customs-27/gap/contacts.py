"""Aggregate ordinary moves, grouped by the policy selected for the round."""

import json, math
from collections import Counter, defaultdict
from pathlib import Path

LOG = Path(__file__).resolve().parents[4] / Path(
    ".game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl"
)
ROUND = {
    "18560-230905": (51, "customs25", 898),
    "18561-68a7eb": (52, "customs25", 899),
    "18562-d36d9e": (53, "customs26", 173),
}
D = {"left": (-1, 0), "right": (1, 0), "up": (0, -1), "down": (0, 1)}


def data():
    f = {}
    with LOG.open(encoding="utf8") as stream:
        for line in stream:
            if not line.endswith("\n"):
                break
            d = json.loads(line)
            if d.get("event") in ("resumed", "match_started"):
                policy = d["policy"]
                run = d["pid"]
                active = None
            if d.get("event") == "round_policy":
                policy = d["policy"]
                active = d["round_id"]
            if d.get("event") != "turn" or d.get("round_id") not in ROUND:
                continue
            a = d["observation"]
            r, t = a["roundId"], a["turnNo"]
            n, p, limit = ROUND[r]
            if t > limit:
                continue
            assert (
                d["round_id"] == r
                and d["tick"] == t
                and policy == p
                and active == (r if n == 53 else None)
            )
            if (n, t) in f or d["submission"] != "accepted":
                f[n, t] = None
                continue
            cmd = json.loads(d["action"]).get("mice", [])
            if len({c["id"] for c in cmd}) != len(cmd):
                f[n, t] = None
                continue
            f[n, t] = (
                (run, policy, d["strategy_revision"]),
                a,
                {c["id"]: c for c in cmd},
            )
    return f


def dist(p, q):
    return abs(p[0] - q[0]) + abs(p[1] - q[1])


def rad(p):
    return round(math.hypot(p[0] - 411, p[1] - 411)) - 393


def cone(e, q, h):
    dx, dy = e["position"][0] - q[0], e["position"][1] - q[1]
    fx, fy = D[h]
    return dx * fx + dy * fy >= 0 and abs(dx - fx) + abs(dy - fy) <= 8


def pairs(f):
    for (n, t), v in sorted(f.items()):
        g = f.get((n, t + 1))
        if not v or not g or g[0] != v[0]:
            continue
        _, a, orders = v
        _, b, next_orders = g
        for m in a.get("mice", []):
            i = m["id"]
            o = orders.get(i)
            if not o or o.get("target") or not o.get("path") or m["immunityTurns"] > 1:
                continue
            nxt = [x for x in b.get("mice", []) if x["id"] == i]
            z = [x for x in b.get("moves", []) if x["mouseId"] == i]
            if len(z) != 1 or len(nxt) != 1:
                continue
            z = z[0]
            end = nxt[0]
            if z["action"] != "move" or z["requested"] != len(o["path"]):
                continue
            if m["dashCooldown"] > 1:
                continue
            yield n, t, a, b, m, end, z, orders, next_orders


def analyze(f):
    stats = defaultdict(Counter)
    for n, t, a, b, m, end, z, orders, next_orders in pairs(f):
        i = m["id"]
        if i not in next_orders:
            continue
        p = m["position"]
        q = end["position"]
        h = end["facing"]
        candidates = [
            e
            for e in a.get("enemy", [])
            if e["immunityTurns"] <= 1 and dist(e["position"], p) <= 17
        ]
        ready = [e for e in candidates if cone(e, q, h)]
        target = next_orders[i].get("target")
        same = any(e["id"] == target for e in ready)
        if not z["completed"] or len(candidates) < 2:
            continue
        tag = (min(4, len(candidates)), min(2, len(ready)))
        stats[n, tag].update(
            n=1, attack=int(bool(target)), same=int(same), steps=z["steps"]
        )
    print("round candidates cone n attack same steps pct")
    for (n, tag), s in sorted(stats.items()):
        print(n, *tag, *s.values(), round(100 * s["attack"] / s["n"], 1))


if __name__ == "__main__":
    analyze(data())

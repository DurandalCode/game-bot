"""Aggregate adjacent turns only. Never write per-mouse or raw observations."""

import collections
import csv
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
LOG = HERE.parents[3] / ".game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl"
LIMIT = {"18558-993201": 898, "18559-03e935": 899, "18560-230905": 529}
DIR = {"left": (-1, 0), "right": (1, 0), "up": (0, -1), "down": (0, 1)}


def dist(q, p):
    return abs(q[0] - p[0]) + abs(q[1] - p[1])


def clear(p, q, opened):
    x, y = p
    dx, dy = q[0] - x, q[1] - y
    nx, ny = abs(dx), abs(dy)
    sx, sy = (dx > 0) - (dx < 0), (dy > 0) - (dy < 0)
    ix = iy = 0
    while [x, y] != q:
        lhs, rhs = (2 * ix + 1) * ny, (2 * iy + 1) * nx
        if (
            lhs == rhs
            and [x + sx, y + sy] != q
            and (x + sx, y) not in opened
            and (x, y + sy) not in opened
        ):
            return False
        if lhs <= rhs:
            x += sx
            ix += 1
        if rhs <= lhs:
            y += sy
            iy += 1
        if [x, y] != q and (x, y) not in opened:
            return False
    return True


def load():
    turns = {}
    for line in LOG.open(encoding="utf8"):
        if not line.endswith("\n"):
            break
        d = json.loads(line)
        if d.get("event") in ("match_started", "resumed"):
            policy = d["policy"]
        if d.get("event") != "turn" or d.get("round_id") not in LIMIT:
            continue
        a = d["observation"]
        r, t = a["roundId"], a["turnNo"]
        if t > LIMIT[r]:
            continue
        assert r == d["round_id"] and t == d["tick"]
        key = (r, t)
        cmd = json.loads(d["action"]) if d["submission"] == "accepted" else {}
        turns[key] = (policy, a, cmd) if key not in turns else None
    return turns


def analysis():
    stats = collections.defaultdict(collections.Counter)
    turns = load()
    before = {}
    for (r, t), f in sorted(turns.items()):
        nxt = turns.get((r, t + 1))
        if not f or not nxt or nxt[0] != f[0]:
            continue
        p, a, c = f
        if not c:
            continue
        b = nxt[1]
        results = {x["mouseId"]: x for x in b.get("moves", [])}
        if len(results) != len(b.get("moves", [])):
            continue
        orders = {x["id"]: x for x in c["mice"]}
        allies = {x["id"]: x for x in b.get("mice", [])}
        if len(orders) != len(c["mice"]) or len(allies) != len(b.get("mice", [])):
            continue
        floor = set(map(tuple, a["cells"]))
        for m in a.get("mice", []):
            i = m["id"]
            o = orders.get(i, {})
            z = results.get(i)
            act = (
                "recall"
                if c.get("recall")
                else "dash" if o.get("target") else "move" if o.get("path") else "turn"
            )
            if not z or z["action"] != act or (not o and act != "recall"):
                continue
            if len(o.get("path", [])) - int(act == "dash") != z.get("requested", 0):
                continue
            dead = z.get("alive") is False and z.get("reason") != "recalled"
            cd = m["dashCooldown"]
            hp = m["hp"]
            q = m["position"]
            face = DIR[m["facing"]]
            imm = m["immunityTurns"]
            peers = [x for x in a["mice"] if x["id"] != i and dist(x["position"], q) <= 9]
            support = (
                "ready" if any(not x["dashCooldown"] for x in peers) else "cd" if peers else "alone"
            )
            bins = "low" if hp <= 20 else "mid" if hp <= 50 else "high" if hp < 100 else "full"
            loss = hp - allies[i]["hp"] if i in allies else hp if dead else 0

            def add(metric, level):
                ctr = stats[r, p, metric, str(level)]
                ctr["n"] += 1
                ctr["dead"] += dead
                ctr["harm"] += loss
                ctr["dash"] += act == "dash"
                ctr["recalled"] += z.get("reason") == "recalled"

            for name, key in [
                ("all", 0),
                ("speed", m["speed"]),
                ("cd", cd),
                ("hp", bins),
                ("support", support),
                ("immune", imm),
                ("action", act),
            ]:
                add(name, key)
            if act == "recall":
                continue
            old = before.get((r, t - 1, i))
            if old:
                if old["imm"] == 0 and imm == 7:
                    add("exit", "first")
                if old["imm"] == 1 and not imm:
                    add("exit", "expired")
                if old["act"] == "dash":
                    add("post_dash", "previous_attack")
            if imm == 0:
                visible = set()
                behind = 0
                strict = set()
                opened = floor - {tuple(x["position"]) for x in a["mice"] + a.get("enemy", [])}
                for early in c["mice"]:
                    if early["id"] == i:
                        break
                    path = early.get("path", [])
                    if len(path) > int(bool(early.get("target"))):
                        opened.discard(tuple(path[-1 - int(bool(early.get("target")))]))
                for e in a.get("enemy", []):
                    if e["dashCooldown"] > 0:
                        continue
                    x, y = DIR[e["facing"]]
                    u, v = q[0] - e["position"][0], q[1] - e["position"][1]
                    if u * x + v * y < 0 or abs(u - x) + abs(v - y) > 8 + 2 * bool(
                        e["equipment"]["boots"]
                    ) + 3 * bool(e["pocket"]["cheese"]):
                        continue
                    if (q[0] - x, q[1] - y) not in floor:
                        continue
                    visible.add((x, y))
                    behind += i not in e["seenBy"]
                    stop = (q[0] - x, q[1] - y)
                    if (stop == tuple(e["position"]) or stop in opened) and clear(
                        e["position"], q, opened
                    ):
                        strict.add((x, y))
                add("visible_threats", len(visible))
                add("blind_threat", behind > 0)
                add("backstab", face in visible)
                if act == "move":
                    add("back_move", face in visible)
                if act == "move" and not m["equipment"]["armor"]:

                    def danger(f, dirs=visible):
                        return sum(
                            50 if x == f else 20 if x == (-f[0], -f[1]) else 30 for x in dirs
                        )

                    if cd >= 1 and hp > 50:
                        would_pivot = (
                            danger(face, strict) - min(danger(f, strict) for f in DIR.values())
                            >= 20
                        )
                        add("strict_pivot", would_pivot)
                        if would_pivot:
                            add("strict_cd", cd)
                            add("strict_harm", loss)
                            add("strict_dirs", len(strict))
                        add("rear_hp", danger(face) - min(danger(f) for f in DIR.values()) >= 20)
            if dead or i not in allies:
                continue
            before[r, t, i] = dict(imm=imm, act=act)
    with (HERE / "summary.csv").open("w", newline="", encoding="utf8") as out:
        w = csv.writer(out, lineterminator="\n")
        w.writerow(["round", "policy", "metric", "level", "n", "dead", "harm", "dash", "recalled"])
        for key, c in sorted(stats.items()):
            w.writerow([*key, *[c[k] for k in ("n", "dead", "harm", "dash", "recalled")]])
    for metric in sorted(set(k[2] for k in stats)):
        print(metric)
        for r in LIMIT:
            print(
                r[:5],
                " ".join(
                    f"{k[3]}={c['dead']}/{c['n']}({c['harm']/c['n']:.1f})"
                    for k, c in sorted(stats.items())
                    if k[0] == r and k[2] == metric
                ),
            )


if __name__ == "__main__":
    analysis()

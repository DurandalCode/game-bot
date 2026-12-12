"""Review recorded Customs2 moves offline. No requests to the arena."""
import sys
from pathlib import Path
from collections import Counter

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "ring-live"))
import audit

DIR = {"up": (0, -1), "down": (0, 1), "left": (-1, 0), "right": (1, 0)}


def threats(a, m):
    # A geometric screen only. The enemy might not actually see or reach us.
    for e in a.get("enemy", []):
        if e["dashCooldown"]:
            continue
        x, y = m["position"]
        dx, dy = DIR[e["facing"]]
        rx, ry = x - e["position"][0], y - e["position"][1]
        if abs(rx) + abs(ry) <= 9 and rx * dx + ry * dy >= 0:
            yield e


def inspect(f, counts, examples):
    for t in range(1, max(f)):
        a, b = f[t], f[t + 1]
        own = {m["id"]: m for m in a.get("mice", [])}
        reported = {r["mouseId"]: r for r in b.get("moves", [])}
        targets = {e["id"]: e for e in a.get("enemy", [])}
        for key, m in own.items():
            r = reported.get(key)
            if not r or r["action"] == "recall":
                continue
            died = not r["alive"]
            low = m["hp"] <= 50
            cd = m["dashCooldown"]
            ready = list(threats(a, m))
            counts["observed"] += 1
            counts["lost"] += died
            counts["cd_lost"] += bool(cd) and died
            counts["low_cd"] += low and bool(cd)
            counts["low_cd_lost"] += low and bool(cd) and died
            counts["seen_threat_lost"] += low and bool(cd) and died and bool(ready)
            counts["low_cd_seen"] += low and bool(cd) and bool(ready)
            counts["low_cd_lost_after_move"] += low and bool(cd) and died and cd < 3
            counts["lost_cd_" + str(cd)] += died
            counts["cheese"] += m["pocket"]["cheese"] > 0
            counts["ready_wounded"] += low and not cd
            if died and low and cd and cd < 3:
                prev = next((p for p in f[t-1].get("mice", []) if p["id"] == key), None)
                if prev and prev["hp"] <= 50 and prev["dashCooldown"]:
                    counts["prior_low_cd"] += 1
                    if list(threats(f[t-1], prev)):
                        counts["prior_threat"] += 1
                        examples.append(("danger", t-1, prev["position"], prev["hp"], m["position"], m["hp"]))
        hits = audit.attack_map(f, t)
        for k, tid in hits.items():
            m, e = own[k], targets[tid]
            d = DIR[m["facing"]]
            attack = "rear" if d == DIR[e["facing"]] else "front" if (-d[0], -d[1]) == DIR[e["facing"]] else "side"
            counts[attack] += 1
            counts["dash"] += 1
        if t+5 > max(f):
            continue
        for tid in set(hits.values()):
            e = next((v for v in b.get("enemy", []) if v["id"] == tid), None)
            if not e or e["hp"] > 50:
                continue
            original = {k for k in hits if hits[k] == tid}
            allies = [m for m in b.get("mice", []) if m["id"] not in original]
            near = [m for m in allies if audit.distance(m["position"], e["position"]) <= 9]
            ready = [m for m in near if not m["dashCooldown"]]
            sight = [m for m in ready if m["id"] in e["seenBy"]]
            group = "sight" if sight else "ready" if ready else "near" if near else "none"
            follow = [(j, k) for j in range(t+1, t+5) for k, v in audit.attack_map(f, j).items() if v == tid]
            counts["cases"] += 1
            counts[group] += 1
            counts["repeat"] += bool(follow)
            counts["immediate"] += any(j == t+1 for j, k in follow)
            counts["handoff"] += any(k not in original for j, k in follow)
            counts[group + "_miss"] += not follow
            if not follow:
                counts["gone"] += not any(v["id"] == tid for v in f[t+2].get("enemy", []))
                counts["recall"] += bool(b["issued"].get("recall"))
                counts["low"] += e["hp"] <= 30
                if ready and not sight and e["hp"] <= 30:
                    examples.append(("blind", t+1, e["position"], e["hp"], [m["position"] for m in ready]))
                if sight:
                    next_orders = {v["id"]: v for v in audit.commands(b)}
                    counts["sight_other"] += all(next_orders.get(m["id"], {}).get("target") not in (tid, None) for m in sight)


if __name__ == "__main__":
    audit.ROUNDS.clear()
    audit.ROUNDS.update({"18529-a773f4": 20, "18530-9d16a8": 21})
    data = audit.read()
    total = Counter()
    for n in (20, 21):
        f = data[n]
        check = audit.audit(f, 1, max(f)-1, "customs2")
        c = Counter()
        examples = []
        inspect(f, c, examples)
        assert c["cases"] == check["wounded"] and c["repeat"] == check["repeat_4"]
        assert c["dash"] == check["complete"]
        print(n, dict(c))
        for kind in ("danger", "blind"):
            print([x for x in examples if x[0] == kind][:3])
        total.update(c)
    print("Both", dict(total))

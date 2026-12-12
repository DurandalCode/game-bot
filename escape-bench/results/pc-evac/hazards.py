"""What previous evidence was available when a mouse crossed a trap?"""

from collections import Counter
import csv
from pathlib import Path
import sys
from navigation import load, orders


def analyze(rows, out):
    history = {}
    seen = set()
    prior = {}
    counts = Counter()
    events = []
    for t, row in rows.items():
        a = row["observation"]
        seen.update(map(tuple, a.get("cells", [])))
        if t + 1 not in rows:
            continue
        b = rows[t + 1]["observation"]
        before = {m["id"]: m for m in a.get("mice", [])}
        after = {m["id"]: m for m in b.get("mice", [])}
        cmds = orders(row)
        fresh, hits = set(), {}
        for r in b.get("moves", []):
            mid = r["mouseId"]
            if mid not in before or r.get("action") != "move":
                continue
            n = r.get("steps", 0)
            path = list(map(tuple, cmds.get(mid, {}).get("path", [])))
            if not (0 <= n <= len(path) == r.get("requested")):
                continue
            m = before[mid]
            # A rearmed trap can stop a mouse before step one. This is
            # exposure at the initial position, not a traversed path cell.
            if not n and (r.get("reason") != "trap" or m["position"] != r["position"]):
                continue
            visited = path[:n] if n else [tuple(m["position"])]
            for i, p in enumerate(visited, int(n > 0)):
                hit = i == n and r.get("reason") == "trap" and p == tuple(r["position"])
                age = t - history[p][0] if p in history else None
                label = (
                    ("recent" if age < 5 else "old")
                    if age
                    else ("tracked" if p in prior else "new")
                )
                counts[label if n else "start"] += 1
                if hit:
                    drop = m["hp"] - after[mid]["hp"] if mid in after else None
                    kind = "fatal" if drop is None else str(drop)
                    counts["trap_" + (label if n else "start")] += 1
                    prev = history.get(p)
                    events.append(
                        dict(
                            t=t,
                            slot=list(before).index(mid) + 1,
                            position=p,
                            step=i,
                            requested=len(path),
                            hp=m["hp"],
                            load=m["pocket"]["coins"],
                            kind=kind,
                            known=int(p in seen),
                            history=label,
                            last_hit=age,
                            prior_hit=prev[1] if prev else None,
                            last_clean=t - prior[p] if p in prior else None,
                        )
                    )
                    hits[p] = t, kind
                elif i < n or r.get("completed"):
                    fresh.add(p)
        history.update(hits)
        prior.update(dict.fromkeys(fresh, t))
    with out.open("w", newline="", encoding="utf-8") as f:
        if events:
            writer = csv.DictWriter(f, fieldnames=events[0])
            writer.writeheader()
            writer.writerows(events)
    print("steps", dict(counts))
    print(
        "trap",
        len(events),
        Counter(e["kind"] for e in events),
        "cargo",
        sum(e["load"] for e in events if e["kind"] == "fatal"),
    )
    print(
        "previous",
        Counter((e["prior_hit"], e["kind"]) for e in events if e["last_hit"]),
    )
    print(
        "earliest",
        sorted(
            e["last_hit"] for e in events if e["last_hit"] and e["prior_hit"] == "50"
        )[:10],
    )


if __name__ == "__main__":
    analyze(load(Path(sys.argv[1]), sys.argv[2])[0], Path(sys.argv[3]))

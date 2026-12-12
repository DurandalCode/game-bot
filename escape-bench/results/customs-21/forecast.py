"""One-turn forecast check for visible wounded opponents in rounds 20 and 21."""
from pathlib import Path
import sys
from collections import Counter

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ring-live"))
import audit

DIR = {"up": (0, -1), "down": (0, 1), "left": (-1, 0), "right": (1, 0)}


def predict(enemy, cells):
    path = enemy.get("walked") or []
    start = enemy["position"]
    if len(path) < 3 or path[-1] != start or enemy["dashCooldown"] == 3:
        return start
    dx, dy = DIR[enemy["facing"]]
    for i in (-3, -2):
        x,y = path[i]
        if path[i+1] != [x+dx,y+dy]:
            return start
    x,y = start
    for _ in range(min(2, enemy["speed"])):
        if [x+dx,y+dy] not in cells:
            break
        x,y = x+dx,y+dy
    return [x,y]


def measure(frames):
    counts = Counter()
    for tick, frame in frames.items():
        if tick+1 not in frames:
            continue
        seen = {e["id"]:e["position"] for e in frames[tick+1].get("enemy", [])}
        for e in frame.get("enemy", []):
            if e["hp"]>50 or e["immunityTurns"] or e["equipment"]["armor"]:
                continue
            start = e["position"]
            lead = predict(e, frame["cells"])
            if lead == start:
                continue
            counts["projected"] += 1
            if e["id"] not in seen:
                continue
            actual = seen[e["id"]]
            current = audit.distance(start, actual)
            projected = audit.distance(lead, actual)
            counts["visible"] += 1
            counts["current_error"] += current
            counts["lead_error"] += projected
            counts["better" if projected<current else "equal" if projected==current else "worse"] += 1
    return counts


if __name__ == "__main__":
    audit.ROUNDS.clear()
    audit.ROUNDS.update({"18529-a773f4": 20, "18530-9d16a8": 21})
    total = Counter()
    for n, frames in audit.read().items():
        result = measure(frames)
        print(n, dict(result))
        total.update(result)
    print("both",dict(total))
    print("mean errors", *(round(total[k]/total["visible"],3) for k in ("current_error","lead_error")))

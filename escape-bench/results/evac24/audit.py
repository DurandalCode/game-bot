"""Check the lattice rule against later, newly observed cells of recorded rounds."""
import argparse
import csv
import json
from math import hypot
from pathlib import Path
from statistics import median


def check(frames, floor_only=False):
    seen = set()
    samples = [{}, {}]
    enabled = None
    tested = [0,0]
    wrong = [0,0]
    near = 10000
    for a in frames:
        for actual, field in enumerate(("cells", "walls")):
            for x, y in a.get(field, []):
                if (x,y) in seen or not (0 <= x < 823 and 0 <= y < 823):
                    continue
                seen.add((x,y))
                dx,dy = x-411,y-411
                r = round(hypot(dx,dy))
                if r <= 7 or r >= 385 or abs(r-196) <= 7 or (dx%4<2) != (dy%4<2):
                    continue
                if floor_only and dx%4>=2:
                    continue
                guess = int(dx%4>=2)
                if enabled is None and len(samples[guess]) < 24:
                    samples[guess][x,y] = int(guess!=actual)
                elif enabled is not None and enabled >= 0:
                    near = min(near,r)
                    tested[guess] += 1
                    wrong[guess] += int(guess!=actual)
        if enabled is None and floor_only and len(samples[0]) == 24:
            enabled = a['turnNo'] if not sum(samples[0].values()) else -1
        elif enabled is None and min(map(len,samples)) == 24:
            enabled = a['turnNo'] if max(map(lambda s: sum(s.values()),samples)) <= 2 else -1
    if floor_only:
        return dict(open_enabled=enabled, open_floors=tested[0], open_errors=wrong[0], min_radius=near if near<10000 else None)
    return dict(frames=len(frames), enabled=enabled, floors=tested[0], floor_errors=wrong[0],
                walls=tested[1], wall_errors=wrong[1], **check(frames,True))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("journal", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    rows,frames = [],[]
    with args.journal.open() as stream:
        for line in stream:
            if not line.endswith("\n"):
                break
            rec = json.loads(line)
            if rec.get("event") != "turn":
                continue
            a = rec["observation"]
            if a.get("size") != [823,823]:
                continue
            if frames and frames[-1]["roundId"] != a["roundId"]:
                rows.append(check(frames))
                frames = []
            frames.append(a)
    if frames:
        rows.append(check(frames))
    with args.output.open("x", newline="") as stream:
        writer = csv.DictWriter(stream, list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    starts = [r["enabled"] for r in rows if r["enabled"] is not None and r["enabled"] >= 0]
    print("qualified",len(starts),"/",len(rows),"median turn",median(starts) if starts else "-")
    for key in ("frames","floors","floor_errors","walls","wall_errors","open_floors","open_errors"):
        print(key,sum(r[key] for r in rows))

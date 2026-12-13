"""Смешанная тренировка 55. Участие в разных политиках сверяется с журналом."""
from pathlib import Path
from collections import Counter
import csv
import json
from live28 import standings
HERE = Path(__file__).resolve().parent


def main():
    live = standings.live
    data = live.site["fetch"]()
    field, pvp = live.site["table"](data,55)
    ours = field[live.US]
    seen = set()
    counts = Counter()
    rid = "18564-53787c"
    for line in live.JOURNAL.open(encoding="utf8"):
        if not line.endswith("\n"):
            break
        r = json.loads(line)
        if r.get("event") in ("match_started","resumed"):
            mode = r["policy"]
            policy = mode
        if r.get("event")=="round_policy" and r["round_id"]==rid:
            assert r["mode"]==mode
            policy = r["policy"]
        if r.get("event")=="turn" and r["round_id"]==rid:
            assert r["tick"] not in seen
            seen.add(r["tick"])
            counts[policy]+=1
    assert len(counts)>1
    top = list(field.values())
    row = dict(**ours,teams=len(field),first=min(seen),last=max(seen),frames=len(seen),
               **{name+"_frames":n for name,n in counts.items()},pvp_best=field[pvp[0]]["rank"],
               top3_delivered=sum(r["coins"]>0 for r in top[:3]),top10_pvp=sum(r["team"] in pvp for r in top[:10]),
               pvp10=field[pvp[9]]["points"],pvp20=field[pvp[19]]["points"])
    with (HERE/"mixed55.csv").open("w",encoding="utf8",newline="") as out:
        w=csv.DictWriter(out,fieldnames=row,lineterminator="\n")
        w.writeheader()
        w.writerow(row)
    print(row)


if __name__=="__main__":
    main()

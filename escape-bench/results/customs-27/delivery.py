"""Какие атаки видны в результатах следующего хода при разных ответах на отправку."""
from collections import Counter, defaultdict
from pathlib import Path
import csv
import json
import sys
from statistics import median

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "customs-22"))
import audit

JOURNAL = HERE.parents[2] / ".game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl"
RID = "18562-d36d9e"


def main():
    seen, sent, turns = {}, {}, {}
    gets, posts = {}, {}
    for d in audit.rows(JOURNAL.with_suffix(".raw.jsonl")):
        if d.get("path") == "/api/arena" and d.get("status") == 200 and RID in (d.get("response") or ""):
            a = json.loads(d["response"])
            if a.get("roundId") == RID and "turnNo" in a:
                audit.unique(seen, a["turnNo"], a)
                audit.unique(gets, a["turnNo"], (float(d["ts"]) * 1000, d["elapsed_ms"]))
        elif d.get("path") == "/api/move" and RID in (d.get("request") or ""):
            cmd = json.loads(d["request"])
            assert cmd.pop("roundId") == RID
            reply = json.loads(d["response"]) if d["status"] == 200 else {}
            if not reply:
                state = "unknown"
            elif reply.get("code") == 0 and not reply.get("errors"):
                state = "accepted"
            elif all(w in str(reply.get("errors")).lower() for w in ("turn", "current")):
                state = "late"
            else:
                state = "other"
            audit.unique(posts, cmd["turnNo"], (float(d["ts"]) * 1000, d["elapsed_ms"]))
            audit.unique(sent, cmd.pop("turnNo"), (cmd, state))
    for d in audit.rows(JOURNAL):
        if d.get("event") == "round_policy" and d["round_id"] == RID:
            assert d["policy"] == "customs26"
        if d.get("event") == "turn" and d["round_id"] == RID:
            assert d["tick"] == d["observation"]["turnNo"]
            audit.unique(turns, d["tick"], d)
    timings = defaultdict(list)
    groups = defaultdict(Counter)
    dropped = []
    for t, pair in sorted(sent.items()):
        cur, nxt = turns.get(t), turns.get(t+1)
        if not pair or not cur or seen.get(t) != cur["observation"]:
            continue
        cmd, state = pair
        assert cmd == json.loads(cur["action"])
        ok = (nxt and seen.get(t+1) == nxt["observation"]
              and nxt["strategy_revision"] == cur["strategy_revision"])
        results = {}
        if ok:
            for z in seen[t+1].get("moves", []):
                audit.unique(results, z["mouseId"], z)
        if state == "late" or (state == "unknown" and ok and not results):
            dropped.append(t)
        if gets.get(t) and posts.get(t):
            begin, get_ms = gets[t]
            send, post_ms = posts[t]
            timings[state].append((get_ms,send-begin-get_ms,post_ms,send+post_ms-begin))
        counts = Counter(requests=1, recalls=int(bool(cmd.get("recall"))))
        ids = set()
        for o in cmd.get("mice", []):
            i = o["id"]
            assert i not in ids
            ids.add(i)
            if not o.get("target"):
                continue
            counts["dash"] += 1
            r = results.get(i)
            if not ok or (i in results and r is None):
                counts["gap"] += 1
            elif not r:
                counts["absent"] += 1
            elif r["action"] == "dash" and r.get("requested",0) == len(o["path"])-1:
                counts["consistent"] += 1
            else:
                counts["other"] += 1
        ms = cur["remaining_ms_at_send"]
        band = "<700" if ms < 700 else "700-849" if ms < 850 else ">=850"
        for key in ["all", band, "turns1-450" if t<=450 else "turns451-900"]:
            groups[key,state].update(counts)
    with (HERE/"network.csv").open("w",encoding="utf8",newline="") as out:
        w = csv.writer(out,lineterminator="\n")
        w.writerow(["state","n","quantile","arena_ms","between_ms","move_ms","cycle_ms"])
        for state,rows in sorted(timings.items()):
            for name,q in [("median",median),("p95",lambda xs:sorted(xs)[int(.95*(len(xs)-1))])]:
                w.writerow([state,len(rows),name,*(round(q(xs),2) for xs in zip(*rows))])
    (HERE/"drop-turns.txt").write_text(",".join(map(str,dropped))+"\n", encoding="ascii")
    print("Dropped turns in sensitivity scenario", len(dropped))
    with (HERE/"delivery.csv").open("w",encoding="utf8",newline="") as out:
        fields = "requests recalls dash consistent absent other gap".split()
        w = csv.writer(out,lineterminator="\n")
        w.writerow(["slice","state",*fields])
        for (key,state), c in groups.items():
            w.writerow([key,state,*(c[k] for k in fields)])


if __name__ == "__main__":
    main()

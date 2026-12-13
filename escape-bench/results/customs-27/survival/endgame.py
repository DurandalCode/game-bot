"""Сводка концовок по журналу ходов. Только локальные агрегаты."""
import csv
import json
import statistics
from pathlib import Path

HERE = Path(__file__).resolve().parent
LOG = HERE.parents[3] / ".game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl"


def collect():
    turns, revisions = {}, {}
    session = 0
    for line in LOG.open(encoding="utf-8"):
        if not line.endswith("\n"):
            break
        d = json.loads(line)
        if d.get("event") in ("match_started", "resumed"):
            session += 1
            mode = d["policy"]
        if d.get("event") == "round_policy":
            revisions[(mode, d["round_id"])] = d["policy"]
        if d.get("event") != "turn":
            continue
        rid = d["round_id"]
        if rid.split("-")[0] not in {"18558", "18559", "18560", "18561"}:
            continue
        r = int(rid.split("-")[0]) - 18509
        a = d["observation"]
        t = a["turnNo"]
        assert rid == a["roundId"] and t == d["tick"]
        policy = revisions.get((mode, rid), mode)
        rows = turns.setdefault((r, policy, rid, session), {})
        ids = {m["id"] for m in a.get("mice", [])}
        moves = {z["mouseId"]: z for z in a.get("moves", [])}
        if t in rows or len(ids) != len(a.get("mice", [])) or len(moves) != len(a.get("moves", [])):
            rows[t] = None
            continue
        cmd = json.loads(d["action"]) if d["submission"] == "accepted" else {}
        rows[t] = (ids, moves, bool(cmd.get("recall")), sum(bool(o.get("target")) for o in cmd.get("mice", [])),
                   d["submission"] == "unconfirmed")
    return turns


def summarize(r, policy, rows):
    observed = {t: z for t, z in rows.items() if z}
    confirmed, gaps, accepted = {}, [], {}
    for t, (ids, _, recall, _, _) in observed.items():
        if recall:
            accepted[t] = len(ids)
        if not recall or t + 1 not in observed:
            continue
        after, results = observed[t + 1][:2]
        if after or not ids or not ids.issubset(results):
            continue
        n = sum(results[i].get("reason") == "recalled" for i in ids)
        if not n:
            continue
        confirmed[t] = n
        gap = 1
        while t + gap in observed and not observed[t + gap][0]:
            gap += 1
        if t + gap not in observed or gap != 6 or len(observed[t + gap][0]) != 7:
            continue
        while t + gap in observed and observed[t + gap][0] and not observed[t + gap][4]:
            if observed[t + gap][3]:
                gaps.append(gap)
                break
            gap += 1
    end = max(observed)
    return dict(round=r, policy=policy, first=min(observed), last=end, frames=len(observed),
                active_last=len(observed[end][0]), confirmed=len(confirmed), recalled=sum(confirmed.values()),
                matched_to_first_attack=len(gaps), min_delta=min(gaps, default=""),
                median_delta=statistics.median(gaps) if gaps else "",
                **{f"attacked_by_delta_{i}": sum(x <= i for x in gaps) for i in [6, 7, 8, 9, 10, 12, 14]},
                last_recall=max(confirmed, default=""),
                accepted_last=max(accepted,default=""),
                accepted_last_6=sum(n for t,n in accepted.items() if t>894),
                explicit_last_6=sum(sum(i in observed[t][0] and z.get("reason")=="recalled"
                                        for i,z in observed[t+1][1].items())
                                    for t in accepted if t>894 and t+1 in observed),
                **{f"recalled_last_{i}": sum(n for t,n in confirmed.items() if t > 900-i) for i in [6,10,12,16,30]},
                attacks_last_12=sum(z[3] for t,z in observed.items() if t>888),
                frames_last_12=sum(t>888 for t in observed))


def ceiling(phase):
    with (HERE.parents[1] / "customs-26" / (phase+"-starts.csv")).open(encoding="utf-8") as f:
        rows = [r for r in csv.DictReader(f) if r["strategy"]=="customs26"]
    closed = sum(int(r["lost"]) == int(r["expeditions"])*7 for r in rows)
    def price(s, n):
        return (s*n + 199)//200
    result = dict(phase=phase, n=len(rows), closed=closed)
    for saved in (1, 2):
        net, feasible = 0, 0
        for r in rows:
            assert int(r["evacuated"])==0 and int(r["coins_delivered"])==0
            if int(r["lost"]) != int(r["expeditions"])*7:
                continue
            # Recover possible pre-charge scores given the final net score.
            score = int(r["score"])
            options = [s for s in range(score, int(r["kills"])+1) if s-price(s,7)==score]
            assert options
            gain = max(price(s,7)-price(s,7-saved) for s in options)
            net += gain
            feasible += gain>0
        result[f"nonzero_{saved}"] = feasible
        result[f"mean_bound_{saved}"] = round(net/len(rows),3)
    return result


if __name__ == "__main__":
    data = [summarize(r, p, rows) for (r, p, _, _), rows in collect().items()]
    with (HERE / "endgame.csv").open("w", encoding="utf-8", newline="") as out:
        writer = csv.DictWriter(out, fieldnames=data[0].keys())
        writer.writeheader()
        writer.writerows(data)
    data = [ceiling(p) for p in ("control","stress")]
    with (HERE / "bound.csv").open("w", encoding="utf-8", newline="") as out:
        writer = csv.DictWriter(out, fieldnames=data[0].keys())
        writer.writeheader()
        writer.writerows(data)

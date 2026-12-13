"""Наблюдаемые последствия рывков до следующей готовности, только агрегаты."""
from collections import Counter, defaultdict
from pathlib import Path
import csv
import json

HERE = Path(__file__).resolve().parent
LOG = HERE.parents[3]/".game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl"
RID, LAST = "18562-d36d9e", 550
DIR = {"up": (0,-1), "down": (0,1), "left": (-1,0), "right": (1,0)}


def load():
    selected, rows = {}, {}
    session = 0
    with LOG.open(encoding="utf-8") as journal:
        for line in journal:
            if not line.endswith("\n"):
                break
            d = json.loads(line)
            if d.get("event") in ("match_started","resumed"):
                mode = d["policy"]
                session += 1
            if d.get("event") == "round_policy":
                selected[(mode,d["round_id"])] = d["policy"]
            if d.get("event") != "turn" or d["round_id"] != RID:
                continue
            a, t = d["observation"], d["tick"]
            if t > LAST:
                break
            assert a["turnNo"] == t and a["roundId"] == RID
            assert selected.get((mode, RID),mode) == "customs26"
            c = json.loads(d["action"]) if d["submission"] == "accepted" else {}
            values = [a.get("mice",[]), a.get("enemy",[]), a.get("moves",[]), c.get("mice",[])]
            maps = [{x[key]:x for x in v} for v,key in zip(values, ["id","id","mouseId","id"])]
            bad = t in rows or any(len(m)!=len(v) for m,v in zip(maps,values))
            rows[t] = None if bad else (session,*maps)
    return rows


def d(a,b):
    return abs(a[0]-b[0])+abs(a[1]-b[1])


def category(own, mouse, end, used, cd):
    nearby = [m for i,m in own.items() if i!=mouse and d(m["position"],end)<=9]
    return "ready" if any(m["id"] not in used and m["dashCooldown"]<=cd for m in nearby) else "cooling" if nearby else "alone"


def outcome(rows,t,i,s):
    for k in range(2,5):
        frame = rows.get(t+k)
        if not frame or frame[0]!=s:
            return "gap"
        z = frame[3].get(i)
        if z and z.get("reason")=="recalled":
            return "recall"
        if z and z.get("alive") is False and i not in frame[1]:
            return "dead"+str(k)
        if i not in frame[1]:
            return "gap"
    return "ready" if frame[1][i]["dashCooldown"]==0 else "gap"


def analyze():
    rows = load()
    stats = defaultdict(Counter)
    audit = Counter()
    for t,frame in rows.items():
        if not frame:
            continue
        s, own, enemies, _, orders = frame
        after = rows.get(t+1)
        used = {i:o["target"] for i,o in orders.items() if o.get("target")}
        for i,j in used.items():
            audit["accepted"] += 1
            if not after or after[0]!=s:
                continue
            z = after[3].get(i)
            path = orders[i]["path"]
            if not z or z["action"]!="dash" or z["requested"]!=len(path)-1:
                continue
            audit["matched"] += 1
            audit["dead_on_dash"] += z["alive"] is False
            m,e = own[i],enemies[j]
            end = path[-2] if len(path)>1 else m["position"]
            if not z.get("completed") or i not in after[1] or after[1][i]["position"]!=end:
                continue
            audit["landed"] += 1
            if list(used.values()).count(j)>1:
                continue
            audit["solo"] += 1
            result = outcome(rows,t,i,s)
            pre = category(own,i,end,{},1)
            spent = category(own,i,end,used,1)
            post = category(after[1],i,end,{},0)
            close = [v for k,v in enemies.items() if k!=j and d(v["position"],end)<=9]
            danger = sum(v["dashCooldown"]<=1 for v in close)
            hp = "low" if m["hp"]<=50 else "high"
            face, enemy_face = DIR[m["facing"]],DIR[e["facing"]]
            dmg = 0 if e["equipment"]["armor"] else 50 if face==enemy_face else 20 if face==tuple(-v for v in enemy_face) else 30
            lethal = dmg>=e["hp"]
            flag = "fin" if lethal else "chip"
            nearby = min(danger,2)
            start = category(own,i,m["position"],{},1)
            isolated = pre=="alone"
            loose = hp=="low" and not lethal
            long = len(path)-1>=4
            bucket = "1-20" if m["hp"]<=20 else "21-50" if m["hp"]<=50 else ">50"
            def projected(v):
                dx,dy = DIR[v["facing"]]
                x,y = end[0]-v["position"][0], end[1]-v["position"][1]
                reach = 8+3*int(v["pocket"]["cheese"]>0)+2*int(v["equipment"]["boots"]>0)
                if v["dashCooldown"]>1 or x*dx+y*dy<0 or abs(x-dx)+abs(y-dy)>reach:
                    return 0
                return 50 if (dx,dy)==face else 20 if (dx,dy)==(-face[0],-face[1]) else 30
            risk = sum(projected(v) for k,v in enemies.items() if not lethal or k!=j)
            vulnerable = risk>=m["hp"]
            fragile = m["hp"]<=20 or (m["hp"]<=50 and isolated)
            group = "fragile" if fragile else "covered"
            remaining = "over50" if e["hp"]-dmg>50 else "up_to50"
            metrics = {"all":"all","single_order":len(used)==1,"pre":pre,"spent":spent,"post":post,
                       "hp":hp,"target":flag,"danger":nearby,"pre_hp":(pre,hp),"post_hp":(post,hp),
                       "coverage":(pre,post),"wounded":(bucket,flag,isolated)}
            if loose:
                metrics.update({"chip_pre":pre,"chip_spent":spent,"chip_post":post,
                                "exposure":(isolated,danger>0),"separation":(isolated,start=="alone"),
                                "distance":(isolated,long),"chip_squad":(group,len(own)>2),
                                "chip_risk":(group,vulnerable),"chip_threat":(group,danger>0),
                                "pressure":(group,remaining),"pressure_hp":(bucket,remaining,isolated)})
                if remaining=="over50":
                    metrics.update({"flagged":(group,len(own)>2),"flagged_risk":(group,vulnerable),
                                    "flagged_ready":(group,pre),"flagged_threat":(group,danger>0),
                                    "flagged_period":(group,"early" if t<=275 else "late")})
            for name,key in metrics.items():
                label = "_".join(map(str,key)) if isinstance(key,tuple) else str(key)
                ctr = stats[name,label]
                ctr["n"] += 1
                ctr[result] += 1
                ctr["deaths"] += int(result.startswith("dead"))
                ctr["projected_finish"] += int(lethal)
                ctr["immunity"] += m["immunityTurns"]>0
    print("first",min(rows),"last",max(rows),"frames",sum(bool(v) for v in rows.values()),dict(audit))
    with (HERE/"landing.csv").open("w",encoding="utf-8",newline="") as out:
        fields = ["n","gap","ready","recall","deaths","dead2","dead3","dead4","projected_finish","immunity"]
        w = csv.writer(out)
        w.writerow(["group","level",*fields])
        for (group,key),counts in sorted(stats.items()):
            w.writerow([group,key,*[counts[k] for k in fields]])


if __name__=="__main__":
    analyze()

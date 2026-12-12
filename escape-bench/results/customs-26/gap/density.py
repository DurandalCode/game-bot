"""Соседние принятые игровые команды ПК. Печатает только агрегаты."""
from collections import Counter, defaultdict
import json
import math
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
LIMITS = {"18558-993201":898, "18559-03e935":899, "18560-230905":600}
HEAD = {"right":(1,0),"left":(-1,0),"up":(0,-1),"down":(0,1)}
LOG = HERE.parents[3]/".game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl"


def read(path):
    frames = {}
    with path.open(encoding="utf8") as stream:
        for line in stream:
            if not line.endswith("\n"):
                break
            rec = json.loads(line)
            if rec.get("event") in ("match_started","resumed"):
                run = rec["policy"],rec["pid"]
            if rec.get("event")!="turn":
                continue
            a = rec["observation"]
            r,t = a["roundId"],a["turnNo"]
            if r not in LIMITS or t>LIMITS[r]:
                continue
            key = r,t
            label = run,rec["strategy_revision"]
            if key in frames or rec["submission"]!="accepted":
                frames[key] = None
                continue
            cmd = json.loads(rec["action"])
            orders = {o["id"]:o for o in cmd.get("mice",[])}
            frames[key] = (label,a,orders) if orders and len(orders)==len(cmd["mice"]) else None
    return frames


def distance(p,q):
    return sum(abs(x-y) for x,y in zip(p,q))


def group(frames):
    groups = defaultdict(Counter)
    for (r,t),f in frames.items():
        g = frames.get((r,t+1))
        if not f or not g or f[0]!=g[0]:
            continue
        ((policy,_),rev),a,cmd = f
        _,b,after = g
        c = groups[(r,policy,rev)]
        for m in a.get("mice",[]):
            i = m["id"]
            o = cmd.get(i)
            if not o or o.get("target") or not o.get("path"):
                continue
            if m["dashCooldown"]>1 or m["immunityTurns"]>1:
                continue
            next_m = [x for x in b.get("mice",[]) if x["id"]==i]
            results = [x for x in b.get("moves",[]) if x["mouseId"]==i]
            if len(next_m)!=1 or len(results)!=1 or i not in after:
                continue
            if results[0]["action"]!="move" or results[0].get("requested",0)!=len(o["path"]):
                continue
            p,q = m["position"],next_m[0]["position"]
            reach = m["speed"]+9
            contact = any(e["immunityTurns"]<=1 and distance(p,e["position"])<=reach
                          for e in a.get("enemy",[]))
            tags = ["contact" if contact else "no_contact"]
            if not contact:
                tags.append("short" if distance(p,q)<=3 else "long" if distance(p,q)>=7 else "medium")
                dx,dy = p[0]-411,p[1]-411
                fx,fy = HEAD[m["facing"]]
                sign = -1 if dx*fy-dy*fx<0 else 1
                arc = sign*(dx*(q[1]-p[1])-dy*(q[0]-p[0]))/max(1,math.hypot(dx,dy))
                tags.append("progress" if arc>=3 else "stalled")
            for tag in tags:
                c[tag]+=1
                c[tag+"_attack"]+=int(bool(after[i].get("target")))
    return groups


if __name__=="__main__":
    groups = group(read(Path(sys.argv[1]) if len(sys.argv)>1 else LOG))
    totals = defaultdict(Counter)
    for (r,p,v),c in sorted(groups.items()):
        print(r,p,v,dict(c))
        totals[p,v].update(c)
    for k,c in totals.items():
        print(k,dict(c))

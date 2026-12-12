"""Read-only comparison of real server observations. No requests to the arena."""
import json
from pathlib import Path
from collections import Counter, defaultdict
from math import hypot
from statistics import median

JOURNAL = Path(__file__).resolve().parents[3] / ".game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl"
ROUNDS = {"18526-9fab89":17, "18527-d7235c":18, "18528-fa04ec":19}


def read():
    frames=defaultdict(dict)
    policy=None
    with JOURNAL.open() as stream:
        for line in stream:
            if not line.endswith("\n"):
                break
            row=json.loads(line)
            if row["event"] in ("resumed","match_started"):
                policy=row.get("policy")
            if row["event"]=="turn" and row["round_id"] in ROUNDS:
                a=row["observation"]
                assert row["tick"]==a["turnNo"]
                a["issued"]=json.loads(row["action"]) if row["action"].startswith("{") else {}
                a["policy"]=policy
                a["submission"]=row["submission"]
                frames[ROUNDS[row["round_id"]]][row["tick"]]=a
    return frames


def distance(p,q):
    return abs(p[0]-q[0])+abs(p[1]-q[1])


def results(frames,t):
    return frames.get(t+1,{}).get("moves",[])


def dashes(frames,t):
    # Link only moves reported by the server to the actual dash order.
    return {m['mouseId']:m for m in results(frames,t) if m['action']=='dash'}


def commands(a):
    if not a.get("mice"):
        return []
    raw=a["issued"]
    return raw.get('mice',[])


def attack_map(frames,t):
    completed=dashes(frames,t)
    return {m['id']:m['target'] for m in commands(frames.get(t,{}))
            if m.get('target') and m['id'] in completed and completed[m['id']].get('completed')}


def audit(frames,lo,hi,policy):
    c=Counter()
    gaps=[]
    for t in range(lo,hi+1):
        a=frames[t]
        assert a['policy']==policy
        mice=a.get('mice',[])
        enemies=a.get('enemy',[])
        c['turns']+=1
        c['active']+=bool(mice)
        c['contact']+=bool(enemies)
        c['unconfirmed']+=a['submission']=='unconfirmed'
        c['accepted']+=a['submission']=='accepted'
        for m in mice:
            x,y=m['position']
            c['mice']+=1
            c['on_ring']+=abs(hypot(x-411,y-411)-393)<2.5
            if len(mice)>1:
                gap=min(distance(m['position'],ally['position']) for ally in mice if m!=ally)
                gaps.append(gap)
                c['isolated']+=gap>9
        if t+1 not in frames:
            c['no_next_frame']+=1
            continue
        b=frames[t+1]
        c['end_trip']+=bool(mice) and not b.get('mice')
        for move in results(frames,t):
            c['steps']+=move['steps']
            c['trap']+=move.get('reason') in ('trap','teleport')
            c['spawn']+=move.get('reason')=='spawn'
            c['collision']+=move.get('reason')=='collision'
            c['dash']+=move['action']=='dash'
        c['issued']+=sum('target' in m for m in commands(a))
        next_enemies={e['id']:e for e in b.get('enemy',[])}
        next_allies={m['id']:m for m in b.get('mice',[])}
        attacks=attack_map(frames,t)
        c['complete']+=len(attacks)
        for tid in set(attacks.values()):
            e=next_enemies.get(tid)
            c['targets']+=1
            if not e or e['hp']>50 or t+4>hi or t+5 not in frames:
                continue
            c['wounded']+=1
            attackers={k for k,v in attacks.items() if v==tid}
            helpers=[m for k,m in next_allies.items() if k not in attackers]
            c['helper_near']+=any(distance(m['position'],e['position'])<=9 for m in helpers)
            c['helper_ready']+=any(m['dashCooldown']==0 and m['id'] in e['seenBy'] and distance(m['position'],e['position'])<=9 for m in helpers)
            c['repeat_next']+=tid in attack_map(frames,t+1).values()
            follow=[k for j in range(t+1,t+5) for k,v in attack_map(frames,j).items() if v==tid]
            c['repeat_4']+=bool(follow)
            c['other_4']+=any(k not in attackers for k in follow)
            if not follow:
                c['lost_next']+=not any(x['id']==tid for x in frames[t+2].get('enemy',[]))
            if tid in attack_map(frames,t+1).values():continue
            for order in commands(b):
                if order['id'] not in attackers or 'target' in order or not order.get('path'):continue
                origin=next_allies[order['id']]['position']
                c['walk']+=1
                away=distance(order['path'][-1],e['position'])>distance(origin,e['position'])
                c['away']+=away
                c['away_far']+=distance(order['path'][-1],e['position'])>=distance(origin,e['position'])+4
    c['gap_median']=median(gaps)
    c['gap_n']=len(gaps)
    return c


def show(label,c):
    print(label,dict(c))
    for k,n in [('contact','active'),('on_ring','mice'),('dash','active'),('complete','dash'),('isolated','gap_n'),('repeat_4','wounded'),('helper_near','wounded'),('away','walk')]:
        print(k,round(100*c[k]/max(c[n],1),1),end="  ")
    print()


if __name__=="__main__":
    data=read()
    assert sum(m['steps'] for t in range(1,483) for m in results(data[18],t))==8300
    for n,start,end,p in [(17,1,897,'pack'),(18,1,447,'pack'),(18,448,898,'ring'),(18,483,898,'ring'),(19,1,572,'ring')]:
        show((n,start,end,p),audit(data[n],start,end,p))
    print("Ring combined")
    both=audit(data[18],448,898,'ring')+audit(data[19],1,572,'ring')
    del both['gap_median']
    show('both',both)
    n=100  # Fixed windows for reproducible comparison.
    if max(data[19])>=575+n:
        show(('ring',n),audit(data[19],573-n,572,'ring'))
        show(('customs2',n),audit(data[19],575,574+n,'customs2'))

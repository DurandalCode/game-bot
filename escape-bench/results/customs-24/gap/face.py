"""Агрегаты угроз по локальным принятым командам, без сетевого доступа."""
import collections
import json
from pathlib import Path
import sys

D = dict(right=(1,0),left=(-1,0),up=(0,-1),down=(0,1))
ROUNDS = {'18553-cf4bde':899, '18554-06f96a':898, '18555-f8f418':899, '18556-b24bc5':470}
if len(sys.argv)>2:
    ROUNDS['18556-b24bc5'] = int(sys.argv[2])
f = Path(sys.argv[1]) if len(sys.argv)>1 else (
    Path(__file__).resolve().parents[4] /
    '.game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl')
raw_obs, raw_cmd, frames = {}, {}, {}


def keep_unique(index, key, value):
    index[key] = value if key not in index else None


with f.with_suffix('.raw.jsonl').open(encoding='utf8') as fp:
    for line in fp:
        if not line.endswith('\n'):
            break
        d = json.loads(line)
        if d.get('path')=='/api/arena' and d['status']==200:
            a = json.loads(d['response'])
            if a.get('roundId') in ROUNDS and a['turnNo']<=ROUNDS[a['roundId']]:
                keep_unique(raw_obs,(a['roundId'],a['turnNo']),a)
        elif d.get('path')=='/api/move' and d.get('request'):
            cmd = json.loads(d['request'])
            r,t = cmd.pop('roundId'),cmd.pop('turnNo')
            if r not in ROUNDS or t>ROUNDS[r]:
                continue
            resp = json.loads(d['response']) if d['status']==200 else {}
            keep_unique(raw_cmd,(r,t),cmd if resp.get('code')==0 and not resp.get('errors') else None)


with f.open(encoding='utf8') as fp:
    for line in fp:
        if not line.endswith('\n'):
            break
        d = json.loads(line)
        if d.get('event') in ('match_started','resumed'):
            policy = d['policy']
            pid = d['pid']
        if d.get('event')!='turn':
            continue
        a = d['observation']
        r,t = a['roundId'],a['turnNo']
        if r not in ROUNDS or t>ROUNDS[r]:
            continue
        if r=='18556-b24bc5' and policy!='customs22':
            continue
        cmd = json.loads(d['action']) if d['submission']=='accepted' else None
        label = (policy, d['strategy_revision'], pid)
        if raw_cmd.get((r,t))!=cmd:
            cmd = None
        keep_unique(frames,(r,t),(label,a,cmd) if raw_obs.get((r,t))==a else None)


def threats(a,m):
    x,y = m['position']
    for e in a.get('enemy',[]):
        if e['dashCooldown'] or e['hp']<=0:
            continue
        dx,dy = D[e['facing']]
        u,v = e['position']
        if (x-u)*dx+(y-v)*dy < 0:
            continue
        bound = 8+3*bool(e['pocket']['cheese'])+2*bool(e['equipment']['boots'])
        if abs(x-dx-u)+abs(y-dy-v)>bound:
            continue
        if [x-dx,y-dy] in a.get('walls',[]):
            continue
        yield e


def damage(e, face):
    x,y = D[e['facing']]
    u,v = D[face]
    return {1:50,0:30,-1:20}[x*u+y*v]


def once(xs, key):
    out = {}
    for x in xs:
        out[x[key]] = x if x[key] not in out else None
    return out


groups = collections.defaultdict(collections.Counter)
for (r,t), frame in sorted(frames.items()):
    nxt = frames.get((r,t+1))
    if not frame or not nxt or nxt[0]!=frame[0]:
        continue
    (policy,rev,pid),a,cmd = frame
    if cmd is None or cmd.get('recall'):
        continue
    b = nxt[1]
    result = once(b.get('moves',[]),'mouseId')
    orders = once(cmd.get('mice',[]),'id')
    for m in a.get('mice',[]):
        move = result.get(m['id'])
        order = orders.get(m['id'])
        if not move or not order:
            continue
        kind = 'dash' if order.get('target') else ('move' if order.get('path') else 'turn')
        if move['action']!=kind or (kind!='turn' and
            len(order['path'])!=move.get('requested',0)+(kind=='dash')):
            continue
        dead = move.get('alive') is False and move.get('reason')=='dead'
        h = m['hp']
        c = groups[(r,policy,rev)]
        c['all']+=1
        c['all_dead']+=dead
        if not m['dashCooldown'] or kind!='move' or m['immunityTurns'] or m['equipment']['armor']:
            continue
        es = list(threats(a,m))
        risk = {d:sum(damage(e,d) for e in es) for d in D}
        now = risk[m['facing']]
        best = min(risk.values())
        tags = ['cooling']
        if not es:
            tags.append('unseen')
        if 21<=h<=50:
            tags.append('hurt')
        if h<=20:
            tags.append('critical')
        if now>=h:
            tags.append('danger')
            if best<h:
                tags.append('face')
                tags.append('one' if len(es)==1 else 'many')
        if best<now:
            tags.append('less')
        for tag in tags:
            c[tag]+=1
            c[tag+'_dead']+=dead

totals = collections.defaultdict(collections.Counter)
for (r,p,v),c in groups.items():
    totals[(p,v)].update(c)
    print(r,p,v,dict(c))
for k,v in totals.items():
    print(k,dict(v))

"""Rebuild two allowlisted game-only streams from local training journals."""
from pathlib import Path
import gzip
import hashlib
import json
import math
import sys

HERE = Path(__file__).resolve().parent
LIMITS = {'18557-a11840':899, '18558-993201':899, '18559-03e935':200}
FIELDS = set('''roundId turnNo nextTurnIn size cells walls cheese coins bags equipment pocket
    boots belts armors caps belt armor cap position facing type active mouseId id teamId seenBy
    walked traps trapEvents mice enemy moves action alive completed reason requested steps hp speed
    dashCooldown immunityTurns recall boost heal target path amount count'''.split())
WORDS = set('''up down right left dash turn move recall heal wait trap ball spike spikes
    collision spawn dead recalled invalid blocked success wall evacuated teleport'''.split())
IDS = {'id':'m','mouseId':'m','seenBy':'m','target':'m','teamId':'t'}


def lines(path):
    with path.open(encoding='utf8') as f:
        for line in f:
            if not line.endswith('\n'):
                break
            yield json.loads(line)


def include(r,t):
    return r in LIMITS and isinstance(t,int) and 0<=t<=LIMITS[r]


def encode(x):
    return json.dumps(x,separators=(',',':'),sort_keys=True,allow_nan=False)


def game(x, ids, key=''):
    if isinstance(x,list):
        return [game(v,ids,key) for v in x]
    if isinstance(x,dict):
        if not set(x).issubset(FIELDS):
            raise ValueError('unknown game field')
        return {k:game(v,ids,k) for k,v in x.items()}
    if key in IDS and x is not None:
        prefix = IDS[key]
        if (prefix,x) not in ids:
            ids[prefix,x] = prefix+str(len(ids)+1).zfill(6)
        return ids[prefix,x]
    if isinstance(x,str):
        if (key=='roundId' and x in LIMITS) or (key in {'action','facing','type','reason'} and x in WORDS):
            return x
        raise ValueError('unexpected string in game field '+key)
    if x is None or isinstance(x,(int,float)) and math.isfinite(x):
        return x
    raise ValueError('unsupported value')


def filtered(path,ids):
    process = 0
    pending = False
    for d in lines(path):
        event = d.get('event')
        if event in ('resumed','match_started'):
            pending = True
            policy = d.get('policy')
            continue
        r,t = d.get('round_id'),d.get('tick')
        if not include(r,t) or event not in ('turn','send','reconciled'):
            continue
        if pending:
            if policy not in ('customs22','customs24'):
                raise ValueError('unknown policy')
            process += 1
            yield dict(event='resumed',policy=policy,pid=process)
            pending = False
        row = dict(event=event,round_id=r,tick=t)
        if event=='turn':
            a = d['observation']
            if (a['roundId'],a['turnNo'])!=(r,t):
                raise ValueError('frame mismatch')
            row['observation'] = game(a,ids)
            sub = d['submission']
            if sub not in ('accepted','unconfirmed','not_sent','skipped_wait'):
                raise ValueError('unknown outcome')
            row['submission'] = sub
            row['strategy_revision'] = int(d['strategy_revision'])
            for k in ('planning_ms','remaining_ms_at_send','send_ms'):
                if isinstance(d.get(k),(float,int)):
                    row[k] = round(d[k],3)
            row['action'] = encode(game(json.loads(d['action']),ids)) if sub!='skipped_wait' else ''
        elif event=='reconciled':
            if d['result'] not in ('accepted','not_accepted','uncertain_advanced','uncertain_open'):
                raise ValueError('unknown reconciliation result')
            row['result'] = d['result']
        yield row


def wire(path,ids):
    for d in lines(path.with_suffix('.raw.jsonl')):
        endpoint = d.get('path')
        if endpoint=='/api/arena' and d['status']==200:
            a = json.loads(d['response'])
            if include(a.get('roundId'),a.get('turnNo')):
                yield dict(path='/api/arena',status=200,response=encode(game(a,ids)))
        elif endpoint=='/api/move' and d.get('request'):
            cmd = json.loads(d['request'])
            if not include(cmd.get('roundId'),cmd.get('turnNo')):
                continue
            row = dict(path='/api/move',request=encode(game(cmd,ids)),
                       status=int(d['status']) if d['status'] is not None else None,response=None)
            if row['status']==200:
                body = json.loads(d['response'])
                reply = dict(code=int(body['code']))
                if body.get('errors'):
                    reply['errors'] = ['current turn mismatch' if 'turn' in str(body['errors']).lower()
                                       and 'current' in str(body['errors']).lower() else 'rejected']
                row['response'] = encode(reply)
            yield row


if __name__=='__main__':
    source = Path(sys.argv[1])
    ids = {}
    for name,reader in [('turns',filtered),('wire',wire)]:
        dest = HERE/(name+'.jsonl.gz')
        data = b''.join((encode(row)+'\n').encode() for row in reader(source,ids))
        dest.write_bytes(gzip.compress(data,compresslevel=6,mtime=0))
        print(name,data.count(b'\n'),len(data),hashlib.sha256(data).hexdigest())

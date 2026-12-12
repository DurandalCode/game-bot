"""Count necessary (not sufficient) conditions for a Customs interception."""
from pathlib import Path
from collections import Counter
import json
import math

journal = Path(__file__).resolve().parents[3] / '.game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl'
dirs = {'up':(0,-1), 'down':(0,1), 'right':(1,0), 'left':(-1,0)}


def distance(a,b):
    return sum(abs(x-y) for x,y in zip(a,b))


def guard(m,e):
    if m['dashCooldown'] or m['id'] not in e.get('seenBy',[]):
        return False
    dx,dy = dirs[m['facing']]
    ex,ey = dirs[e['facing']]
    damage = {1:50, 0:30, -1:20}[dx*ex+dy*ey]
    x,y = e['position']
    return e['hp'] <= damage and distance(m['position'],(x-dx,y-dy)) <= 8+2*bool(m['equipment']['boots'])


def report(rows):
    seen,cargo,soft,can_hit,pair = [set() for _ in range(5)]
    wounded = set()
    ticks = Counter()
    closest = 9999
    for r in rows:
        a = r['observation']
        ms = a.get('mice',[])
        for m in ms:
            closest = min(closest,math.dist(m['position'],[411,411]))
        free = [m for m in ms if m['hp']>50 and not m['pocket']['coins']]
        for e in a.get('enemy',[]):
            key = (a['roundId'],e['id'])
            seen.add(key)
            if e["hp"]<=50 and not e["immunityTurns"]:
                wounded.add(key)
            if e['pocket']['coins']<2 or e['immunityTurns']:
                continue
            cargo.add(key)
            if e['hp']>50 or e['equipment']['armor'] or e['pocket']['cheese']:
                continue
            soft.add(key)
            for m in free:
                if not guard(m,e):
                    continue
                can_hit.add(key)
                if any(c['id']!=m['id'] and distance(c['position'],e['position'])<=c['speed'] for c in free):
                    pair.add(key)
        ticks['active'] += bool(ms)
        ticks['contact'] += bool(a.get('enemy'))
        ticks['dash'] += sum(m['action']=='dash' for m in a.get('moves',[]))
        ticks['trap_or_teleport'] += sum(m.get('reason') in ('trap','teleport') for m in a.get('moves',[]))
        ticks['steps'] += sum(m.get('steps',0) for m in a.get('moves',[]))
    print(len(rows), 'frames, closest', round(closest), 'seen/cargo/soft/hit/pair',
          [len(s) for s in (seen,cargo,soft,can_hit,pair)], "wounded", len(wounded), dict(ticks))


if __name__ == '__main__':
    rows=[]
    with journal.open() as stream:
        for line in stream:
            if not line.endswith('\n'):
                continue
            row=json.loads(line)
            if row.get('event')=='turn' and row['observation'].get('size')==[823,823]:
                rows.append(row)
    report([r for r in rows if r['round_id']<'18527' or (r['round_id']=='18527-d7235c' and r['tick']<=547)])
    report([r for r in rows if r['round_id']=='18526-9fab89'])
    for start in [348,448]:
        report([r for r in rows if r['round_id']=='18527-d7235c' and start<r['tick']<=start+100])

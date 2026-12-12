"""Агрегаты для полных раундов со скоростью 8. Без сетевых запросов."""
from collections import Counter, defaultdict
from pathlib import Path
import argparse
import csv
import json
import statistics
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/'customs-25'))
import live

ROUNDS = {49: ('18558-993201','customs24'),50: ('18559-03e935','customs24'),51: ('18560-230905','customs25')}


def audit_round(n, path):
    audit = live.load('audit')
    raw_rows = audit.rows
    round_id, policy = ROUNDS[n]
    frames, sends, seen = {}, {}, {}
    duplicates = Counter()
    idle = Counter()
    def subset(f):
        mode = active = None
        for d in raw_rows(f):
            if d.get('event') in ('match_started','resumed'):
                mode = active = d['policy']
                yield d
            elif d.get('event')=='round_policy' and d['mode']==mode:
                active = d['policy']
                # The shared audit uses this event to label the active policy.
                yield dict(event='resumed',policy=active)
            elif d.get('event')=='turn' and d['round_id']==round_id:
                assert active == policy
                tick = d['tick']
                assert tick == d['observation']['turnNo']
                duplicates[tick] += 1
                frames[tick] = d
                yield d
            elif d.get('path')=='/api/arena' and round_id in (d.get('response') or ''):
                if d.get('status')==200:
                    a = json.loads(d['response'])
                    if 'turnNo' in a:
                        audit.unique(seen,a['turnNo'],a)
                yield d
            elif d.get('path')=='/api/move' and round_id in (d.get('request') or ''):
                key = json.loads(d['request'])['turnNo']
                response = json.loads(d['response']) if d['status']==200 else {}
                audit.unique(sends,key,'unknown' if not response else
                             'accepted' if response.get('code')==0 and not response.get('errors') else
                             'late' if all(x in str(response.get('errors')).lower() for x in ('current','turn')) else 'other')
                yield d
    audit.rows = subset
    unused = audit.unused_opportunity
    def diagnose(a,m,cmd):
        live.classify(a,m,cmd,audit.D,idle)
        return unused(a,m,cmd)
    audit.unused_opportunity = diagnose
    with tempfile.TemporaryDirectory() as tmp:
        audit.OUT = Path(tmp)
        audit.audit(path,None)
        assert frames
        (HERE/f'round{n}.csv').write_bytes((audit.OUT/'audit.csv').read_bytes())
    grouped = defaultdict(list)
    for t,state in sends.items():
        if not state or t not in frames or duplicates[t]!=1:
            continue
        row = frames[t]
        grouped[state].append(row)
    result = []
    for state, group in sorted(grouped.items()):
        r = dict(round=n,policy=policy,through=max(frames),state=state,count=len(group))
        r['dash_orders'] = sum(bool(o.get('target')) for row in group for o in json.loads(row['action']).get('mice',[]))
        for k in ('planning_ms','remaining_ms_at_send','send_ms'):
            xs = sorted(row[k] for row in group if row[k]!=None)
            if xs:
                r[k+'_median'] = round(statistics.median(xs),2)
                r[k+'_p95'] = round(xs[int(.95*(len(xs)-1))],2)
        result.append(r)
    # Verify the key assumption about final-step heading on the actual server.
    heading = Counter()
    for t, frame in frames.items():
        if duplicates[t]!=1 or duplicates[t+1]!=1 or sends.get(t)!='accepted':
            continue
        a,b = frame['observation'],frames[t+1]['observation']
        if seen.get(t)!=a or seen.get(t+1)!=b:
            continue
        results, later = {}, {}
        for x in b.get('moves',[]):
            audit.unique(results,x['mouseId'],x)
        for x in b.get('mice',[]):
            audit.unique(later,x['id'],x)
        orders = {}
        for x in json.loads(frame['action']).get('mice',[]):
            audit.unique(orders,x['id'],x)
        for m in a.get('mice',[]):
            i = m['id']
            cmd, z, end = orders.get(i), results.get(i), later.get(i)
            if not cmd or cmd.get('target') or not cmd.get('path') or not z:
                continue
            path = cmd['path']
            if z['action']!='move' or z['requested']!=len(path):
                continue
            heading['orders']+=1
            if not end:
                heading['missing_after']+=1
            elif z['steps']==len(path) and end['position']==path[-1]:
                prev = path[-2] if len(path)>1 else m['position']
                delta = tuple(u-v for u,v in zip(path[-1],prev))
                heading['complete']+=1
                heading['aligned']+=int(delta==audit.D[end['facing']])
            else:
                heading['interrupted']+=1
                heading['collision']+=int(z.get('reason')=='collision')
                heading['spawn']+=int(z.get('reason')=='spawn')
    return result, dict(round=n,policy=policy,**idle),dict(round=n,policy=policy,**heading)


def save(name,rows):
    with (HERE/name).open('w',encoding='utf8',newline='') as stream:
        writer=csv.DictWriter(stream,fieldnames=list(dict.fromkeys(k for r in rows for k in r)),lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)


if __name__=='__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('journal',type=Path)
    args = parser.parse_args()
    reports = [audit_round(n,args.journal) for n in ROUNDS]
    save('timing.csv',[r for rows,_,_ in reports for r in rows])
    save('opportunities.csv',[r for _,r,_ in reports])
    save('heading.csv',[r for _,_,r in reports])

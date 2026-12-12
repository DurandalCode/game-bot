"""Aggregate only confirmed sends and adjacent observations in one round."""
import collections
import csv
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import urllib.request

HERE = Path(__file__).resolve().parent


def load(name):
    spec = importlib.util.spec_from_file_location(name, HERE.parent/'customs-22'/(name+'.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def journal(round_id, path):
    audit = load('audit')
    stream = audit.rows
    counts = collections.defaultdict(collections.Counter)
    idle = collections.Counter()
    unused = audit.unused_opportunity
    active24 = set()
    def selected(f):
        for d in stream(f):
            if d.get('event') in ('match_started','resumed'):
                policy = d['policy']
                yield d
            elif d.get('round_id') == round_id:
                if d.get('event')=='turn':
                    counts[policy][d['submission']] += 1
                    if policy=='customs24' and d['submission']=='accepted':
                        active24.add(d['tick'])
                yield d
            elif d.get('path')=='/api/arena' and round_id in (d.get('response') or ''):
                yield d
            elif d.get('path')=='/api/move' and round_id in (d.get('request') or ''):
                yield d
    audit.rows = selected
    def diagnose(a,m,cmd):
        clear = unused(a,m,cmd)
        if a['turnNo'] in active24:
            classify(a,m,cmd,audit.D,idle)
        return clear
    audit.unused_opportunity = diagnose
    if not round_id.replace('-','').isalnum():
        raise ValueError('invalid round id')
    with tempfile.TemporaryDirectory(dir=HERE) as tmp:
        audit.OUT = Path(tmp)
        audit.audit(path, None)
        assert counts, 'no turns'
        data = (audit.OUT/'audit.csv').read_text(encoding='utf8')
        (HERE/f'audit-{round_id}.csv').write_text(data,encoding='utf8',newline='\n')
    print({k:dict(v) for k,v in counts.items()})
    print('customs24',dict(idle))


def classify(a,m,cmd,dirs,out):
    seen = [e for e in a.get('enemy',[]) if not e['immunityTurns'] and m['id'] in e['seenBy']]
    if not seen:
        return
    out['seen'] += 1
    claimed = {o.get('target') for o in cmd['mice']}
    targets = [e for e in seen if e['id'] not in claimed]
    if not targets:
        out['all_claimed'] += 1
        return
    occupied = {tuple(o['position']) for o in a['mice']+a['enemy']}
    for o in cmd['mice']:
        if o.get('target') and len(o['path'])>1:
            occupied.add(tuple(o['path'][-2]))
    start = tuple(m['position'])
    floor = set(map(tuple,a['cells']))
    reach = (11 if m['pocket']['cheese'] else 8) + 2*bool(m['equipment']['boots'])

    def possible(e,face):
        dx,dy = dirs[face]
        x,y = e['position']
        end = x-dx,y-dy
        if end!=start and end in occupied:
            return 'occupied'
        if end!=start and end not in floor:
            return 'unknown_or_wall'
        if abs(start[0]-end[0])+abs(start[1]-end[1])>reach:
            return 'far'
        visited = {(x,y),start}
        layer = {start}
        for _ in range(reach+1):
            if end in layer:
                return 'open'
            layer = {(u+i,v+j) for u,v in layer for i,j in dirs.values()
                     if (u+i,v+j) in floor and (u+i,v+j) not in visited}
            visited.update(layer)
        return 'detour'

    states = {possible(e,m['facing']) for e in targets}
    if 'open' in states:
        out['route'] += 1
        out['route_immune'] += int(m['immunityTurns']>0)
    elif any(possible(e,f)=='open' for e in targets for f in dirs if f!=m['facing']):
        out['other_angle'] += 1
        if states=={'occupied'}:
            out['only_occupied'] += 1
        elif states=={'unknown_or_wall'}:
            out['only_wall'] += 1
        out['other_angle_hurt'] += int(any(e['hp']<=50 and any(
            possible(e,f)=='open' for f in dirs) for e in targets))
    else:
        out['no_angle'] += 1
        out['beyond'] += int(all(sum(abs(x-y) for x,y in zip(start,e['position']))>reach+1
                                 for e in targets))


def scoreboard(n, cache):
    site = load('site')
    source = Path(cache).read_bytes() if cache else urllib.request.urlopen(site.URL,timeout=60).read()
    t = site.scores(json.loads(source),n)
    field = list(t.values())
    pvp = [p for p in field if p['kills'] and not p['coins']]
    print(n,len(field),field[9]['points'],field[19]['points'],pvp[9]['points'],pvp[19]['points'])
    rows = [dict(pvp_rank=i,**p) for i,p in enumerate(pvp,1)
            if p['team'] in (site.US,'SoloPlayer','Bilig','Среда.','RapiraCloud') or i in (1,10,20)]
    with (HERE/f'site{n}.csv').open('w',encoding='utf8',newline='') as f:
        writer = csv.DictWriter(f, fieldnames=rows[0],lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)


if __name__ == '__main__':
    if sys.argv[1]=='site':
        scoreboard(int(sys.argv[2]),sys.argv[3] if len(sys.argv)>3 else None)
    elif sys.argv[1]=='audit':
        journal(sys.argv[2], Path(sys.argv[3]))

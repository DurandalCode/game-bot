"""Reconstruct separate maps from observed cells only. No API calls."""
import itertools
import json
import math
from pathlib import Path
import sys

root = Path(__file__).parent
journal = root.parents[2] / '.game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl'
maps = {}
conflicts = 0
with journal.open() as stream:
    for line in stream:
        if not line.endswith('\n'):
            continue
        row = json.loads(line)
        if row.get('event') != 'turn':
            continue
        a = row['observation']
        if a.get('size') != [823,823]:
            continue
        rid = a['roundId']
        m = maps.setdefault(rid, {'tiles':{},'units':set(),'enemy':set(),'turns':0})
        m['turns'] += 1
        for k, kind in [('cells',1),('walls',2)]:
            for x,y in a.get(k,[]):
                idx = y*823+x
                conflicts += m['tiles'].setdefault(idx,kind) != kind
        for k, layer in [('mice','units'),('enemy','enemy')]:
            for mouse in a.get(k,[]):
                x,y = mouse['position']
                m[layer].add(y*823+x)


def radius(idx):
    return math.hypot(idx%823-411,idx//823-411)


def compare():
    stats = [[0,0] for _ in range(4)]
    for left,right in itertools.combinations(maps.values(),2):
        a,b = left['tiles'],right['tiles']
        for q in a.keys() & b.keys():
            d=radius(q)
            band=0 if d<380 else 1 if d<390 else 2 if d<396 else 3
            stats[band][0]+=1
            stats[band][1]+=a[q]!=b[q]
    return stats


print('rounds',len(maps),'conflicts within',conflicts,'pairwise overlap/conflicts',compare())
# The default export is the first full Pack round. Explicit IDs select another.
selected = sys.argv[1:] or ['18526-9fab89']
out = {}
for rid in selected:
    m=maps[rid]
    out[rid] = {'floor':[q for q,k in m['tiles'].items() if k==1],
                'walls':[q for q,k in m['tiles'].items() if k==2],
                'units':sorted(m['units']), 'enemy':sorted(m['enemy']),
                'inner':sum(radius(q)<380 for q in m['tiles']), 'turns':m['turns']}
    print(rid,len(m['tiles']),out[rid]['inner'])
data=json.dumps(out,separators=(',',':')).replace('<','\\u003c')
(root/'atlas.html').write_text((root/'atlas.template').read_text().replace('DATA_JSON',data))

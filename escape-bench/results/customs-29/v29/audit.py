"""Additional independent checks using only synthetic end-of-match counters."""
from pathlib import Path
import csv, collections, hashlib, json, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
HERE=Path(__file__).resolve().parent
def audit(block):
    vals=collections.defaultdict(dict)
    ranks=[150,114,89,69,58,50]+list(range(44,0,-1))+[0]*300
    for p in (HERE/block).glob('*.csv'):
        for r in csv.DictReader(p.open()):
            key=(int(r['seed']),int(r['seat']))
            v=ranks[int(r['rank'])-1]
            assert v==int(r['tournament_points'])
            assert r['strategy'] not in vals[key]
            vals[key][r['strategy']]=v
    diffs=collections.Counter()
    zero=collections.Counter()
    for (s,j),v in vals.items():
        a,b=v['customs28'],v['customs29']
        diffs[s]+=b-a
        zero['both' if not (a or b) else 'base_only' if not a else 'candidate_only' if not b else 'neither']+=1
    distribution={0:1}
    for v in diffs.values():
        d=collections.Counter()
        for x,t in distribution.items():
            d[x+v]+=t
            d[x-v]+=t
        distribution=d
    total=sum(diffs.values())
    prob=sum(t for v,t in distribution.items() if abs(v)>=abs(total))/sum(distribution.values())
    row=next(r for r in csv.DictReader((HERE/(block+'-summary.csv')).open()) if r['strategy']=='customs29')
    assert abs(float(row['mean'])-total/len(vals))<1e-10
    assert float(row['p'])==prob
    print(block,len(vals),total,prob,dict(zero))
for block in sys.argv[1:]: audit(block)

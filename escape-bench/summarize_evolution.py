"""Summarize exactly the completed league games; reads no hidden map."""
import csv,json,statistics,math,pathlib,gzip
from collections import defaultdict
root=pathlib.Path(__file__).resolve().parent/'results/evolution'
def pct(vals,q):return sorted(vals)[max(0,math.ceil(q*len(vals))-1)]
def describe(vals):return {'mean':round(statistics.mean(vals),3),'p50':round(pct(vals,.5),3),'p95':round(pct(vals,.95),3),'p99':round(pct(vals,.99),3),'max':round(max(vals),3)}
wall_s=round((root/'series.log').stat().st_mtime-(root/'series.log').stat().st_birthtime,2) if (root/'round-10.csv').exists() else None
alltimes={}
for p in (root/'timing').glob('*.json*'):
    d=json.loads(gzip.open(p,'rt').read() if p.suffix=='.gz' else p.read_text());alltimes[(d['seed'],int(d['swap']))]=d
series=[]
for p in sorted(root.glob('round-*.csv')):
    rows=list(csv.DictReader(p.open()))
    # Profiling records carry actual arena seat profiles for the final dispatch.
    if p.stem=='round-10':
        for r in rows:
            sw=int(r['swap'])
            d=alltimes[int(r['seed']),sw]
            r['profile']=d['profiles'][int((r['role']=='challenger') ^ bool(sw))]
        with p.open('w') as f:
            w=csv.DictWriter(f,fieldnames=rows[0]);w.writeheader();w.writerows(rows)
    def agg(role):
        sel=[r for r in rows if r['role']==role]; scores=[int(r['score']) for r in sel]
        return dict(profile=sel[0]['profile'],score=sum(scores),median=statistics.median(scores),max=max(scores),delivered=sum(int(r['coins']) for r in sel),evacuations=sum(int(r['evac']) for r in sel),successful=sum(int(r['evac'])>0 for r in sel),invalid=sum(int(r['invalid']) for r in sel),rank=statistics.mean(int(r['rank']) for r in sel))
    diffs=[sum(int(r["score"])*(1 if r["role"]=="challenger" else -1) for r in rows if r["seed"]==seed) for seed in sorted(set(r['seed'] for r in rows))]
    series.append(dict(round=int(p.stem[-2:]),incumbent=agg('incumbent'),challenger=agg('challenger'),map_diffs=diffs))
tim=defaultdict(list)
for d in alltimes.values():
    tim['match_s'].append(d['elapsed_ms']/1000)
    for t in d['turn_us']:
        for i,k in enumerate(['turn_ms','observe_ms','engine_ms']):tim[k].append(t[i]/1000)
        for i,k in enumerate(d['profiles']):tim['pairs_ms' if k=='pairs' else 'expedition_ms'].append(t[3+i]/1000)
o={'series':series,'timed_matches':len(alltimes),'timing':{k:describe(v) for k,v in tim.items()},'wall_s':wall_s}
(root/'summary.json').write_text(json.dumps(o,indent=2));print(json.dumps(o['timing']));print([(x['round'],x['incumbent']['score'],x['challenger']['score'],x['map_diffs']) for x in series])

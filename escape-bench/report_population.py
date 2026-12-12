"""Generate compact report for the seven-team search without consuming game budget."""
import json,statistics,math,csv,pathlib
from collections import defaultdict
root=pathlib.Path(__file__).resolve().parent/'results/population-100'
def p(xs,q):return sorted(xs)[math.ceil(len(xs)*q)-1]
def main():
 s=json.loads((root/'summary.json').read_text());nom=(root/'nominee.txt').read_text().strip()
 games=[(r,json.loads(f.read_text())) for r in range(1,5) for f in sorted(root.glob(f'game-{r}-*.json'))];assert len(games)==100
 rows=[dict(series=r,seed=g['seed'],rotation=g['rotation'],**t) for r,g in games for t in g['teams']]
 with (root/'teams.csv').open('w') as f:
  w=csv.DictWriter(f,fieldnames=rows[0]);w.writeheader();w.writerows(rows)
 final=[r for r in rows if r['series']==4]
 def score(r):return r['score']
 for n in (nom,'free-scout','pairs'):
  group=[r for r in final if r['profile']==n]
  print(n, 'total',sum(map(score,group)),'evac games',sum(t['evac']>0 for t in group),'seen',sum(t['first_seen'] is not None for t in group),'close',sum(t['first_close'] is not None for t in group),'coins',sum(t['coins'] for t in group),'first evac', [t['first_evac'] for t in group if t['first_evac'] is not None])
 diffs=[sum(t['score']*(1 if t['profile']==nom else -1) for t in final if t['seed']==seed and t['profile'] in (nom,'free-scout')) for seed in sorted(set(t['seed'] for t in final))]
 print('final per-map differences vs free-scout',diffs,'series seconds',s['seconds'])
 per=[g['elapsed_ms']/1000 for _,g in games]
 print('match median,p95 (s)',p(per,.5),p(per,.95),'ms per tick (all averages)',statistics.mean(g['turn_us'][0] for _,g in games)/1000,'ms per judge step',statistics.mean(g['engine_us'][0] for _,g in games)/1000)
 print('invalid',sum(r['invalid'] for r in rows if ',' in r['profile']))
 print('summary',[(i+1,[(k,v['total'],v['games_w_evac']) for k,v in x.items()]) for i,x in enumerate(s['series'])])
if __name__=='__main__':main()

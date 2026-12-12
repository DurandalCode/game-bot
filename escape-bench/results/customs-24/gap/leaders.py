"""Публичная таблица обучения 7×8. Нужен только GET или локальная выгрузка."""
import json
from pathlib import Path
import runpy
import statistics
import sys
import urllib.request

HERE = Path(__file__).resolve().parent
site = runpy.run_path(str(HERE.parents[1] / 'customs-22' / 'site.py'))
data = json.loads(Path(sys.argv[1]).read_bytes() if len(sys.argv)>1
                  else urllib.request.urlopen(site['URL'],timeout=60).read())
us = site['US']
tables = [site['scores'](data, i) for i in [44,45,46]]
pvp = [[n for n,p in t.items() if p['kills'] and not p['coins']] for t in tables]
leaders = set.intersection(*(set(xs[:20]) for xs in pvp))
near = {n for n in leaders if all(.9 <= t[n]['distance']/t[us]['distance'] <= 1.1 for t in tables)}
print('leaders',len(leaders),'near',sorted(near))
for t,sub in zip(tables,pvp):
    values = list(t.values())
    print(t[us]['round'], 'thresholds', values[9]['points'], values[19]['points'],
          'pvp', t[sub[9]]['points'], t[sub[19]]['points'], 'our_pvp_rank',sub.index(us)+1)
for n in [us,*sorted(near)]:
    print(n, {k: round(statistics.mean(t[n][k] for t in tables),2)
              for k in ['distance','kills','deaths','points','tournament']},
          'inferred_cost', round(statistics.mean(t[n]['kills']-t[n]['points'] for t in tables),2))
print('near mean',{k: round(statistics.mean(t[n][k] for n in near for t in tables),2)
                  for k in ['distance','kills','deaths','points','tournament']})
if any(p['score'] for r in data['realms'].values()
       if r['realm']=='dats-escape-test-47' for p in r['players']):
    t = site['scores'](data, 47)
    sub = [n for n,p in t.items() if p['kills'] and not p['coins']]
    print('47 mixed',sub.index(us)+1,'pvp top 10/20',t[sub[9]]['points'],t[sub[19]]['points'])
    for n in [us, *sorted(near), sub[0]]:
        print(t.get(n))

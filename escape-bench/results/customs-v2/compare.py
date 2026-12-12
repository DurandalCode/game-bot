"""Recompute the control comparisons from saved matches, grouped by arena seed."""
from pathlib import Path
from statistics import mean
from collections import Counter
import json
import sys

root = Path(__file__).resolve().parent
sys.path.insert(0,str(root.parent / "hybrid"))
from summary import points, cutoffs

directory = Path(sys.argv[1]) if len(sys.argv)>1 else root
modes = ("Pack","Ring","Traffic","Pursuit","Customs2")
seeds = range(9100,9106)


def load(seed, series):
    match = json.loads((directory / f"{seed}-{series}.json").read_text())
    assert (match['seed'],match['series'],match['turns'],match['teams'],match['size']) == (seed,series,900,101,823)
    assert match['aggression']==(0.3 if seed<9104 else 0.6)
    ps = match['players']
    assert Counter(p['policy'] for p in ps)=={m:4 for m in modes}
    assert sorted(p['seat'] for p in ps)==list(range(20))
    for p in ps:
        assert p['invalid']==0
        assert p['score']==p['kills']-p['penalties'] and p['coins']==p['evac']==0
        assert 0<=p['handoffs']<=p['repeat_kills']<=p['kills']<=p['dashes']
        p['award']=mean(points(p,b) for b in cutoffs)
    return {p['seat']:p for p in ps}


def report(group):
    rows = [p for seed in group for p in maps[seed]]
    print('maps',list(group))
    fields = ['score','kills','penalties','lost','dashes','repeat_kills','handoffs','distance','targets','award']
    print('strategy n',*fields,'kills/1000','kills/100dashes')
    for mode in modes:
        team = [p for p in rows if p['policy']==mode]
        total = sum(p['kills'] for p in team)
        print(mode,len(team),*[round(mean(p[f] for p in team),2) for f in fields],
              round(1000*total/sum(p['distance'] for p in team),2),
              round(100*total/sum(p['dashes'] for p in team),2))
    delta=[v for seed in group for v in pairs[seed]]
    print("paired seat differences, positive/equal/negative",sum(d>0 for d in delta),delta.count(0),sum(d<0 for d in delta))
    print("score gain %",round(100*mean(delta)/mean(p['score'] for p in rows if p['policy']=='Ring'),2))


maps,pairs={},{}
for seed in seeds:
    a,b=load(seed,'pvp'),load(seed,'pvp-swap')
    pairs[seed]=[]
    for seat,p in a.items():
        q=b[seat]
        if p['policy'] in ('Customs2','Ring'):
            assert {p['policy'],q['policy']}=={'Customs2','Ring'}
            pairs[seed].append((p['score']-q['score'])*(1 if p['policy']=='Customs2' else -1))
        else:
            assert p['policy']==q['policy']
    maps[seed]=[*a.values(),*b.values()]
    print(seed, {m:mean(p['score'] for p in maps[seed] if p['policy']==m) for m in modes},
          "gain",mean(pairs[seed]))
report(seeds[:4])
report(seeds[4:])
report(seeds)

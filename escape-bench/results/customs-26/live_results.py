"""Сверка подтверждённых назначений в журнале с завершёнными тренировками."""
from collections import Counter
import csv
from pathlib import Path
import runpy
import sys
import json

HERE = Path(__file__).resolve().parent
site = runpy.run_path(str(HERE/'gap/leaders.py'))
US = site['US']
JOURNAL = HERE.parents[2]/'.game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl'


def assigned(first):
    selected, counts, seen = {}, {}, set()
    for line in JOURNAL.open(encoding='utf8'):
        if not line.endswith('\n'):
            break
        r = json.loads(line)
        if r.get('event') in ('match_started','resumed'):
            current = r['policy']
        elif r.get('event')=='round_policy':
            assert current==r['mode']
            selected[(current,r['round_id'])] = r['policy']
        elif r.get('event')=='turn':
            key = r['round_id']
            if key!=first and not counts:
                continue
            policy = selected.get((current,key),current)
            c = counts.setdefault(key,dict(policy=policy,first=r['tick'],last=r['tick'],duplicates=0,frames=0,accepted=0,unconfirmed=0))
            if c['policy']!=policy:
                c['policy']='mixed'
            if (key,r['tick']) in seen:
                c['duplicates']+=1
                continue
            seen.add((key,r['tick']))
            c['frames']+=1
            c['last']=r['tick']
            if r['submission'] in ('accepted','unconfirmed'):
                c[r['submission']]+=1
    return counts


def main(last):
    data = site['fetch']()
    tables = {n:site['table'](data,n) for n in range(49,last+1)}
    counts = assigned('18560-230905')
    assert list(counts)[:3]==['18560-230905','18561-68a7eb','18562-d36d9e']
    regular = set.intersection(*(set(tables[n][1][:20]) for n in (49,50,51)))
    rows = []
    for n in range(51,last+1):
        field,pvp = tables[n]
        r = field[US]
        key = list(counts)[n-51]
        assert int(key.split('-')[0])==18560+n-51
        near = [field[name] for name in sorted(regular) if name in pvp and site['near'](field,name)]
        def avg(k):
            return round(sum(p[k] for p in near)/len(near),2) if near else None
        row = dict(round=n,seconds=r['seconds'],start=r['start'],end=r['end'],**counts[key],teams=len(field),rank=r['rank'],pvp_rank=r['pvp_rank'],
                   tournament=r['tournament'],points=r['points'],kills=r['kills'],deaths=r['deaths'],
                   distance=r['distance'],coins=r['coins'],evac=r['evac'],score_gap=r['cost'],
                   top10=list(field.values())[9]['points'],top20=list(field.values())[19]['points'],
                   top10pvp=field[pvp[9]]['points'],top20pvp=field[pvp[19]]['points'],
                   near=len(near),near_points=avg('points'),near_kills=avg('kills'),near_deaths=avg('deaths'))
        rows.append(row)
        print(n,row['policy'],row['rank'],row['pvp_rank'],row['tournament'],row['points'],
              row['kills'],row['deaths'],row['top10pvp'],row['top20pvp'],row['near_points'])
    with (HERE/'live.csv').open('w',encoding='utf8',newline='') as f:
        out=csv.DictWriter(f,fieldnames=rows[0],lineterminator='\n')
        out.writeheader()
        out.writerows(rows)


if __name__=='__main__':
    main(int(sys.argv[1]))

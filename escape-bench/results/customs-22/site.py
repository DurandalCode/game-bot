"""Только публичная статистика. В CSV сохраняются агрегаты и выбранные сравнения."""
import csv
import json
from pathlib import Path
import sys
import urllib.request

HERE = Path(__file__).resolve().parent
US = 'How do you do, fellow humans?'
URL = 'https://games-test.datsteam.dev/stats/ratrace'
# Фиксированный срез по завершённым раундам одной стадии и баланса.
ROUNDS = [44,45]


def tournament(rank):
    return [150,114,89,69,58,50][rank-1] if rank <= 6 else max(0,51-rank)


def save(file, rows):
    with open(HERE/file,'w',encoding='utf8',newline='') as stream:
        writer = csv.DictWriter(stream,fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)


def scores(stats, n):
    realm, = [v for v in stats['realms'].values()
              if v['realm']==f'dats-escape-test-{n}' and v['game']=='ratrace']
    ps = sorted(realm['players'],key=lambda p:(-p['score'],-p['counters']['points']))
    assert len(set(p['endedAt'] for p in ps)) == 1
    assert all(p['score']==tournament(i) for i,p in enumerate(ps,1))
    assert all(a['counters']['points']>=b['counters']['points'] for a,b in zip(ps,ps[1:]))
    out = {}
    for i,p in enumerate(ps,1):
        c = p['counters']
        out[p['player']] = dict(round=n,team=p['player'],rank=i,tournament=p['score'],
                                points=c['points'],kills=c['kills'],deaths=c['deaths'],
                                distance=c['distanceTraveled'],coins=c['coinsEvacuated'],
                                evac=c['miceEvacuated'],end=p['endedAt'])
    assert len(out)==len(ps)
    return out


def main():
    data = json.loads(Path(sys.argv[1]).read_bytes() if len(sys.argv)>1
                      else urllib.request.urlopen(URL,timeout=60).read())
    old = scores(data,39)
    for team, expected in [(US,[51,16,78,64,12462]),('RapiraCloud',[99,39,125,38,12228])]:
        assert [old[team][k] for k in ('points','tournament','kills','deaths','distance')]==expected
    tables = [scores(data,n) for n in ROUNDS]
    def pvp(p):
        return p['coins']==0 and p['kills']>0
    regular = set.intersection(*[{n for n,p in t.items() if pvp(p)} for t in tables])
    leaders = set.intersection(*[set([n for n,p in t.items() if pvp(p)][:20]) for t in tables])
    near = {n for n in regular if all(.9 <= t[n]['distance']/t[US]['distance'] <= 1.1 for t in tables)}
    thresholds, examples = [], []
    for t in tables:
        ps = list(t.values())
        for group, rows in [('field',ps),('pvp',[p for p in ps if pvp(p)]),
                            ('regular',[p for p in ps if p['team'] in regular])]:
            thresholds.append(dict(round=t[US]['round'],group=group,n=len(rows),
                                   top10=rows[9]['points'],top20=rows[19]['points'],
                                   our_rank=rows.index(t[US])+1))
        for n in sorted(leaders | {US,'RapiraCloud'}):
            examples.append(dict(**t[n],leader=int(n in leaders),near=int(n in near)))
    save('thresholds.csv',thresholds)
    save('site.csv',examples)


if __name__ == '__main__':
    main()

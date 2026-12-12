"""Попарное сравнение с базой. Единица разброса — карта."""
from pathlib import Path
import csv
import itertools
import statistics as st

OUT = Path(__file__).resolve().parent


def read(name):
    with open(OUT/name, encoding='utf8') as stream:
        return list(csv.DictReader(stream))


def compare(phase):
    rows = read(phase+'.csv')
    pairs = read(phase+'-pairs.csv')
    if phase == 'control':
        # Один и тот же набор мест у обеих версий на каждой карте.
        more = []
        for r in pairs:
            if r['strategy'] != 'customs22':
                continue
            base, = [b for b in pairs if b['strategy']=='experiment-50' and b['seed']==r['seed']]
            more.append(dict(strategy='22 vs exp50', seed=r['seed'],
                             **{k:float(r[k])-float(base[k]) for k in r if k not in ('strategy','seed')}))
        pairs.extend(more)
    for name in sorted(set(r['strategy'] for r in pairs)):
        print(phase,name)
        for key in ['tournament_points','score','deaths','penalties']:
            v = [float(r[key]) for r in pairs if r['strategy']==name]
            avg,sd = st.mean(v),st.stdev(v)
            print(key, f'mean={avg:.3f} median={st.median(v):.3f} sd={sd:.3f}',
                  f'range=[{min(v):.3f},{max(v):.3f}] positive={sum(x>0 for x in v)}/{len(v)}')
            if phase=='control':
                # Двусторонняя проверка симметрии знаков и интервал Стьюдента для 10 карт.
                assert len(v)==10
                # Девять мест на карте. Целые суммы сохраняют равенства при смене знаков.
                totals = [round(x*9) for x in v]
                count = sum(abs(sum(a*b for a,b in zip(totals,s)))>=abs(sum(totals))
                            for s in itertools.product([-1,1],repeat=len(v)))
                margin = 2.262 * sd / len(v)**.5
                print(f'p={count/2**len(v):.4f}, 95%=[{avg-margin:.3f},{avg+margin:.3f}]')
        if name=='22 vs exp50':
            continue
        for n in ('customs21',name):
            v = [r for r in rows if r['strategy']==n]
            print(n,'min tournament',min(int(r['tournament_points']) for r in v),
                  'min score',min(int(r['score']) for r in v),
                  'rank>20',sum(int(r['rank'])>20 for r in v),
                  'zero',sum(int(r['tournament_points'])==0 for r in v))


if __name__ == '__main__':
    for phase in ('select','control'):
        if (OUT/(phase+'-pairs.csv')).exists():
            compare(phase)

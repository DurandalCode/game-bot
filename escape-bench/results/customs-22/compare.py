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
    if phase in ('control', 'factorial'):
        # Разность двух парных дельт убирает общую базу customs21.
        bases = ['experiment-50']
        if phase == 'factorial':
            bases.append('support22')
        more = []
        for r in pairs:
            if r['strategy'] != 'customs22':
                continue
            for name in bases:
                base, = [b for b in pairs if b['strategy']==name and b['seed']==r['seed']]
                more.append(dict(strategy='22 vs ' + name, seed=r['seed'],
                                 **{k:float(r[k])-float(base[k]) for k in r if k not in ('strategy','seed')}))
        pairs.extend(more)
    for name in sorted(set(r['strategy'] for r in pairs)):
        print(phase,name)
        for key in ['tournament_points','score','deaths','penalties']:
            v = [float(r[key]) for r in pairs if r['strategy']==name]
            avg,sd = st.mean(v),st.stdev(v)
            print(key, f'mean={avg:.3f} median={st.median(v):.3f} sd={sd:.3f}',
                  f'range=[{min(v):.3f},{max(v):.3f}] positive={sum(x>0 for x in v)}/{len(v)}')
            if phase in ('control', 'factorial'):
                # Интервал Стьюдента по картам. Смена знака применяется к целой карте.
                maps, slots, critical = (10, 9, 2.262) if phase == 'control' else (16, 12, 2.13145)
                assert len(v) == maps
                totals = [round(x*slots) for x in v]
                count = sum(abs(sum(a*b for a,b in zip(totals,s)))>=abs(sum(totals))
                            for s in itertools.product([-1,1],repeat=len(v)))
                margin = critical * sd / len(v)**.5
                print(f'p={count/2**len(v):.6f}, 95%=[{avg-margin:.3f},{avg+margin:.3f}]')
        if name.startswith('22 vs '):
            continue
        for n in ('customs21',name):
            v = [r for r in rows if r['strategy']==n]
            print(n,'min tournament',min(int(r['tournament_points']) for r in v),
                  'min score',min(int(r['score']) for r in v),
                  'rank>20',sum(int(r['rank'])>20 for r in v),
                  'zero',sum(int(r['tournament_points'])==0 for r in v))


if __name__ == '__main__':
    for phase in ('select','control','factorial'):
        if (OUT/(phase+'-pairs.csv')).exists():
            compare(phase)

"""Использовать те же параметры arena и сводки, что для 2.2."""
from pathlib import Path
import importlib.util
import statistics as st
import csv
import sys
import itertools

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('study22', HERE.parent/'customs-22'/'study.py')
study = importlib.util.module_from_spec(spec)
spec.loader.exec_module(study)
study.HERE = HERE
study.PHASES = {
    'select': (range(24101,24104), ['customs22','finish24','cover24','pivot24','flank24','joint24'], 2),
    'control': (range(24201,24211), ['customs22','customs24'], 6),
    'repeat': (range(24301,24311), ['customs22','customs24'], 6),
}


def efficiency(phase):
    with (HERE/(phase+'.csv')).open(encoding='utf8') as stream:
        rows = list(csv.DictReader(stream))
    seeds, names, copies = study.PHASES[phase]
    metrics = []
    for name in names:
        subset = [r for r in rows if r['strategy']==name]
        assert sorted((int(r['seed']),int(r['seat'])) for r in subset)==[
            (s,i) for s in seeds for i in range(len(names)*copies)]
        for r in subset:
            assert int(r['deaths'])+int(r['recalled'])==int(r['lost'])
            assert int(r['kills'])-int(r['penalties'])==int(r['score'])
        def total(k):
            return sum(int(r[k]) for r in subset)
        metrics.append(dict(
            strategy=name, starts=len(subset),
            attacks=round(total('attacks')/len(subset),2),
            hits=round(total('successful_hits')/len(subset),2),
            hit_pct=round(100*total('successful_hits')/total('attacks'),2),
            kills_per_100_attacks=round(100*total('kills')/total('attacks'),2),
            kills_per_1000=round(1000*total('kills')/total('distance'),2),
            deaths_per_1000=round(1000*total('deaths')/total('distance'),2),
            kill_death=round(total('kills')/total('deaths'),3),
            first=sum(int(r['rank'])==1 for r in subset),
            min_tournament=min(int(r['tournament_points']) for r in subset)))
    study.write(phase+'-efficiency',metrics)


def combined():
    blocks = ['control','repeat']
    if not all((HERE/(b+'.csv')).exists() for b in blocks):
        return
    rows = []
    for b in blocks:
        with (HERE/(b+'.csv')).open(encoding='utf8') as stream:
            rows.extend({k:v if k=='strategy' else int(v) for k,v in r.items()}
                        for r in csv.DictReader(stream))
    groups = {name: [r for r in rows if r['strategy']==name]
              for name in study.PHASES['control'][1]}
    study.write('combined-summary', [dict(strategy=n,n=len(v),**study.summary(v))
                                     for n,v in groups.items()])
    seeds = sorted({r['seed'] for r in rows})
    assert len(seeds)==20
    a,b = groups.values()
    for key in ('tournament_points','score','kills','deaths','penalties'):
        def avg(group,s):
            return st.mean(r[key] for r in group if r['seed']==s)
        v = [avg(b,s)-avg(a,s) for s in seeds]
        mean,sd = st.mean(v),st.stdev(v)
        d = 2.093*sd/len(v)**.5
        print('combined',key,f'{sum(x>0 for x in v)}/{len(v)}',
              f'mean={mean:.3f} median={st.median(v):.3f} sd={sd:.3f}',
              f'range=[{min(v):.3f},{max(v):.3f}] 95%=[{mean-d:.3f},{mean+d:.3f}]')


def compare():
    for phase in study.PHASES:
        path = HERE/(phase+'-pairs.csv')
        if not path.exists():
            continue
        efficiency(phase)
        with path.open(encoding='utf8') as stream:
            rows = list(csv.DictReader(stream))
        for name in sorted({r['strategy'] for r in rows}):
            for key in ('tournament_points','score','kills','deaths','penalties'):
                v = [float(r[key]) for r in rows if r['strategy']==name]
                avg,sd = st.mean(v),st.stdev(v)
                margin = 2.262*sd/len(v)**.5
                if phase!='select':
                    # Целые суммы по местам сохраняют ничьи при перестановках.
                    n=len(study.PHASES[phase][1])*study.PHASES[phase][2]
                    totals=[round(n*x) for x in v]
                    extreme=sum(abs(sum(x*s for x,s in zip(totals,signs)))>=abs(sum(totals))
                                for signs in itertools.product([-1,1],repeat=len(v)))
                    print('p',key,extreme/(2**len(v)))
                print(phase,name,key,f'{sum(x>0 for x in v)}/{len(v)}',
                      f'mean={avg:.3f} median={st.median(v):.3f} sd={sd:.3f}',
                      f'range=[{min(v):.3f},{max(v):.3f}]',
                      f'95%=[{avg-margin:.3f},{avg+margin:.3f}]' if len(v)==10 else '')
    combined()


if __name__ == '__main__':
    if sys.argv[1:]==['compare']:
        compare()
    else:
        study.main()

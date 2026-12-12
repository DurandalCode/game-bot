"""Paired mutation trials on Rust arena with the 7x8 test server rules."""
import importlib.util
import csv
import statistics as st
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('study22', HERE.parent/'customs-22'/'study.py')
study = importlib.util.module_from_spec(spec)
spec.loader.exec_module(study)
study.HERE = HERE
study.PHASES = {
    'mutate': (range(25101,25104), ['customs24']+[f'm25-{1<<i}' for i in range(7)], 2),
}


def read(name):
    if name in ('combined','combined-pairs'):
        suffix = name[len('combined'):]
        return read('control'+suffix)+read('repeat'+suffix)
    with (HERE/(name+'.csv')).open(encoding='utf8') as stream:
        return list(csv.DictReader(stream))


def rank(phase):
    base,*children = read(phase+'-summary')
    assert base['strategy']=='customs24'
    # Prioritize the mean among error-free candidates retaining the lower tail.
    # If none clear both guardrails, test the highest scoring one as exploratory.
    def key(r):
        guard = (float(r['tournament_points_q25']) >= float(base['tournament_points_q25'])-3
                 and float(r['score']) >= float(base['score'])-1)
        return guard,float(r['tournament_points']),float(r['score']),int(r['top20'])
    valid = [r for r in children if int(r['invalid_orders'])==0]
    return [int(r['strategy'].split('-')[1]) for r in sorted(valid,key=key,reverse=True)]


def plan(phase):
    if phase in ('cross','control','repeat','single','single2'):
        a,b = rank('mutate')[:2]
        # Two mutually exclusive thresholds for immune attackers.
        joint = a | 128 | (0 if a==16 else 256)
        names = ['customs24']+[f'm25-{n}' for n in (a, a|b, 128, 256, joint)]
        assert len(set(names))==6
        study.PHASES['cross'] = range(25201,25204),names,2
    if phase in ('control','repeat','single','single2'):
        winner = rank('cross')[0]
        assert winner==128, 'selection differs from frozen customs25'
        start = {'control':25301,'repeat':25401,'single':25501,'single2':25506}[phase]
        count,copies = (5,1) if phase.startswith('single') else (10,6)
        study.PHASES[phase] = range(start,start+count),['customs24',f'm25-{winner}'],copies


def review(phase):
    seeds,names,copies = study.PHASES[phase]
    raw = read(phase)
    stats = []
    for name in names:
        rs = [r for r in raw if r['strategy']==name]
        assert sorted((int(r['seed']),int(r['seat'])) for r in rs)==[
            (s,i) for s in seeds for i in range(len(names)*copies)]
        for r in rs:
            assert int(r['kills'])-int(r['penalties'])==int(r['score'])
            assert int(r['deaths'])+int(r['recalled'])==int(r['lost'])
            assert names[(int(r['seat'])+int(r['rotation']))%len(names)]==name
        def total(k):
            return sum(int(r[k]) for r in rs)
        stats.append(dict(strategy=name, starts=len(rs),
                          attacks=round(total('attacks')/len(rs),2),
                          hits=round(total('successful_hits')/len(rs),2),
                          kills_per_100_attacks=round(100*total('kills')/total('attacks'),2),
                          kills_per_1000=round(1000*total('kills')/total('distance'),2),
                          deaths_per_1000=round(1000*total('deaths')/total('distance'),2),
                          wins=sum(int(r['rank'])==1 for r in rs)))
    study.write(phase+'-efficiency',stats)
    print(phase,'rank',rank(phase))
    for name in names[1:]:
        rs = [r for r in read(phase+'-pairs') if r['strategy']==name]
        assert sorted(int(r['seed']) for r in rs)==list(seeds)
        for key in ('tournament_points','score','kills','deaths','penalties'):
            v = [float(r[key]) for r in rs]
            avg,sd = st.mean(v),st.stdev(v)
            print(name,key,f'{sum(x>0 for x in v)}/{len(v)} mean={avg:.3f} median={st.median(v):.3f}',
                  f'sd={sd:.3f} range=[{min(v):.3f},{max(v):.3f}]',end=' ')
            if len(v) in (10,20):
                d = (2.262 if len(v)==10 else 2.093)*sd/len(v)**.5
                totals = [round(x*len(names)*copies) for x in v]
                # Count the sign flips by the integer sum, including ties.
                freq = {0:1}
                for t in totals:
                    nxt = {}
                    for x,n in freq.items():
                        for val in (x-t,x+t):
                            nxt[val] = nxt.get(val,0)+n
                    freq = nxt
                p = sum(n for x,n in freq.items() if abs(x)>=abs(sum(totals)))/(2**len(v))
                print(f'95%=[{avg-d:.3f},{avg+d:.3f}] p={p:.5f}')
            else:
                print()


def combined():
    rows = read('combined')
    names = study.PHASES['control'][1]
    study.PHASES['combined'] = [*range(25301,25311),*range(25401,25411)],names,6
    summary = []
    for name in names:
        group = [{k:v if k=='strategy' else int(v) for k,v in row.items()}
                 for row in rows if row['strategy']==name]
        summary.append(dict(strategy=name,n=len(group),**study.summary(group)))
    study.write('combined-summary',summary)
    review('combined')


if __name__ == '__main__':
    if sys.argv[1:]==['compare']:
        for phase in ('mutate','cross','control','repeat','single','single2'):
            if (HERE/(phase+'.csv')).exists():
                plan(phase)
                review(phase)
        if all((HERE/(x+'.csv')).exists() for x in ('control','repeat')):
            combined()
    else:
        phase = sys.argv[1]
        plan(phase)
        print(study.PHASES[phase],flush=True)
        study.main()
        review(phase)

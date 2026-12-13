"""Aggregate completed pairs only and test the difference at map level."""
from collections import Counter
import csv, itertools, statistics as st, sys
from run import ROOT, BASE, TRIAL, tasks, points
T='tournament_points'
def save(file,rows):
    with (ROOT/file).open('w',newline='') as f:
        out=csv.DictWriter(f, fieldnames=rows[0])
        out.writeheader()
        out.writerows(rows)
def read(phase):
    rows=[]
    for _,seed,rot,names,n,field in tasks(phase):
        path=ROOT/phase/f'{seed}-{rot}-{names[0]}.csv'
        with path.open() as f:
            group=[{k:(v if k in ['strategy','sha256'] else int(v)) for k,v in r.items()} for r in csv.DictReader(f)]
        assert len(group)==len(names)*n
        for j,r in enumerate(group):
            assert (r['seat'],r['seed'],r['rotation'])==(j,seed,rot)
            assert r['strategy']==names[(j+rot)//n%len(names)]
            assert r[T]==points(r['rank']) and 1<=r['rank']<=350
            assert r['score']==r['kills']-r['penalties']
            assert r['lost']==r['deaths']+r['recalled']
        rows.extend(group)
    assert len({r['sha256'] for r in rows})==1
    if phase!='select':
        assert rows[0]['sha256']==next(csv.DictReader((ROOT/'select-models.csv').open()))['sha256']
    return rows
def stats(rows,name):
    g=[r for r in rows if r['strategy']==name]
    v=[r[T] for r in g]
    return dict(strategy=name,n=len(g),mean=st.mean(v),median=st.median(v),
                q1=st.quantiles(v,n=4,method='inclusive')[0],worst=min(v),zeros=v.count(0),
                top10=sum(r['rank']<=10 for r in g),
                **{k:st.mean(r[k] for r in g) for k in ['score','kills','deaths','recalled','penalties','distance','attacks','encounters','cut50']},
                **{k:sum(r[k] for r in g) for k in ['submitted_orders','invalid_orders','invalid_commands']},
                sha256=g[0]['sha256'])
def eligible(ref,r):
    return r['mean']>ref['mean'] and r['score']>=ref['score'] and r['q1']>=ref['q1'] and r['zeros']<=ref['zeros']
def freeze(models):
    ref,*variants=models
    best=max((r for r in variants if not r['invalid_orders'] and not r['invalid_commands']),
             key=lambda r:(eligible(ref,r),r['mean'],r['score']))
    pick=best['strategy']
    print('pick',pick,'passed',eligible(ref,best))
    path=ROOT/'pick.txt'
    if path.exists(): assert path.read_text().strip()==pick
    else: path.write_text(pick+'\n')
def fmt(r):
    return ' '.join(f'{k}={round(v,3) if isinstance(v,float) else v}' for k,v in r.items() if k!='sha256')
def review(phase):
    rows=read(phase)
    names=TRIAL if phase=='select' else [BASE,(ROOT/'pick.txt').read_text().strip()]
    models=[stats(rows,m) for m in names]
    save(phase+'-models.csv',models)
    print(phase)
    for m in models:print(fmt(m))
    assert not models[0]['invalid_orders'] and not models[0]['invalid_commands']
    keys=sorted({(r['seed'],r['seat']) for r in rows})
    seeds=sorted({s for s,j in keys})
    ix={(r['seed'],r['seat'],r['strategy']):r for r in rows}
    assert len(ix)==len(rows)==len(keys)*len(names)
    pairs=[]
    summary=[]
    for m in names[1:]:
        jumps=[]
        for s in seeds:
            g=[(ix[s,j,BASE],ix[s,j,m]) for t,j in keys if s==t]
            diff=[y[T]-x[T] for x,y in g]
            jumps.append(sum(diff))
            pairs.append(dict(strategy=m,seed=s,n=len(g),base=st.mean(x[T] for x,y in g),candidate=st.mean(y[T] for x,y in g),
                wins=sum(d>0 for d in diff),ties=diff.count(0),losses=sum(d<0 for d in diff),
                base0=sum(x[T]==0 for x,y in g),candidate0=sum(y[T]==0 for x,y in g),
                **{k:st.mean(y[k]-x[k] for x,y in g) for k in [T,'score','kills','deaths','penalties','distance']}))
        group=[r for r in pairs if r['strategy']==m]
        totals=[r[T] for r in group]
        assert len({r['n'] for r in group})==1
        extreme=sum(abs(sum(a*b for a,b in zip(jumps,signs)))>=abs(sum(jumps)) for signs in itertools.product((-1,1),repeat=len(seeds)))
        loo=[st.mean(totals[:i]+totals[i+1:]) for i in range(len(totals))]
        summary.append(dict(strategy=m,maps=len(seeds),up=sum(d>0 for d in jumps),tie=jumps.count(0),down=sum(d<0 for d in jumps),
            **{k:sum(r[k] for r in group) for k in ['wins','ties','losses']},mean=st.mean(totals),
            median=st.median(totals),sd=st.stdev(totals),low=min(totals),high=max(totals),loo_min=min(loo),loo_max=max(loo),
            p=extreme/2**len(seeds)))
        print(fmt(summary[-1]))
    save(phase+'-pairs.csv',pairs)
    save(phase+'-summary.csv',summary)
    if phase=='select':freeze(models)
if __name__=='__main__':
    for phase in sys.argv[1:]:review(phase)

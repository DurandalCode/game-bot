"""Local standings. Each repeated policy is a different player throughout the series."""
import argparse
import concurrent.futures
import hashlib
import itertools
import json
import statistics as st
import subprocess
from study import study, read

NAMES = ['customs24','customs25']
FIELDS = ('rank','player_id','seat','player','source','strategy','tournament_points','score',
          'kills','deaths','recalled','lost','penalties','distance')


def points(i):
    return [150,114,89,69,58,50][i-1] if i<=6 else max(0,51-i)


def play(job):
    seed,rot,copies = job
    names = [name for name in NAMES for _ in range(copies)]
    args = [study.BIN,'--engine','test-server-7x8','--speed',8,'--population','server-v2',
            '--teams',250,'--size',823,'--turns',900,'--player-table','--lineup',','.join(names),
            '--map-seed',seed,'--world-seed',seed,'--rival-seed',seed+10000,'--rotation',rot]
    data = json.loads(subprocess.check_output(list(map(str,args)),
                     creationflags=getattr(subprocess,'BELOW_NORMAL_PRIORITY_CLASS',0)))
    assert [data[k] for k in ('squad_size','immunity_turns','recall_threshold','size','turns','speed')]==[7,8,2,823,900,8]
    rows = data['players']
    assert len(rows)==len(set(r['player'] for r in rows))==250
    assert sorted(r['player_id'] for r in rows)==list(range(1,251))
    assert sorted(r['seat'] for r in rows)==list(range(250))
    assert [r['score'] for r in rows]==sorted((r['score'] for r in rows),reverse=True)
    for i,r in enumerate(rows,1):
        assert r['rank']==i and r['tournament_points']==points(i)
        if r['source']=='lineup':
            assert r['player_id']==(r['seat']+rot)%len(names)+1
            assert names[r['player_id']-1]==r['strategy']
            assert all(r[k]==v for k,v in data['seats'][r['seat']].items())
    print(seed,rot,round(data['simulation_time']['total_s'],1),flush=True)
    return [dict(seed=seed,rotation=rot,**{k:r[k] for k in FIELDS}) for r in rows], [
        dict(seed=seed,rotation=rot,**r) for r in rows if r['source']=='lineup']


def summarize(prefix,seeds,copies):
    rows = [{k:v if k in ('player','strategy','source') else int(v) for k,v in r.items()}
            for r in read(prefix+'-starts')]
    players = []
    for i in range(1,2*copies+1):
        group = [r for r in rows if r['player_id']==i]
        assert len({r['player'] for r in group})==1
        assert sorted((r['seed'],r['rotation']) for r in group)==[
            (s,rot) for s in seeds for rot in (0,copies)]
        players.append(dict(player_id=i,player=group[0]['player'],n=len(group),
                            total=sum(r['tournament_points'] for r in group),**study.summary(group)))
    players.sort(key=lambda r:(-r['total'],r['player_id']))
    study.write(prefix+'-players',players)
    groups = [[r for r in rows if r['strategy']==n] for n in NAMES]
    study.write(prefix+'-models',[dict(strategy=n,n=len(g),**study.summary(g)) for n,g in zip(NAMES,groups)])
    pairs = []
    for seed in seeds:
        a,b = [sorted((r for r in g if r['seed']==seed),key=lambda r:r['seat']) for g in groups]
        for g in (a,b):
            assert [r['seat'] for r in g]==list(range(copies*2))
        assert all(y['player_id']==x['player_id']+copies for x,y in zip(a,b))
        delta = {k:st.mean(y[k]-x[k] for x,y in zip(a,b))
                 for k in ['tournament_points','score','kills','deaths','penalties','recalled','distance']}
        pairs.append(dict(seed=seed,**delta))
    study.write(prefix+'-pairs',pairs)
    for key in ('tournament_points','score','kills','deaths','penalties'):
        v = [r[key] for r in pairs]
        mean,sd = st.mean(v),st.stdev(v)
        d = 2.262*sd/len(v)**.5
        totals = [round(x*2*copies) for x in v]
        extreme = sum(abs(sum(t*s for t,s in zip(totals,signs)))>=abs(sum(totals))
                      for signs in itertools.product([-1,1],repeat=len(v)))
        print(prefix,key,f'{sum(x>0 for x in v)}/{len(v)} mean={mean:.3f} median={st.median(v):.3f}',
              f'sd={sd:.3f} range=[{min(v):.3f},{max(v):.3f}] 95%=[{mean-d:.3f},{mean+d:.3f}]',
              f'p={extreme/2**len(v):.5f}')


if __name__=='__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('series',choices=['speed8','solo8'])
    parser.add_argument('--jobs',type=int,default=5)
    parser.add_argument('--compare',action='store_true')
    opts = parser.parse_args()
    prefix = opts.series
    seeds,copies = (range(25601,25611),6) if prefix=='speed8' else (range(25701,25711),1)
    if not opts.compare:
        sha = hashlib.sha256(study.BIN.read_bytes()).hexdigest()
        print(sha,flush=True)
        with concurrent.futures.ThreadPoolExecutor(opts.jobs) as pool:
            results = list(pool.map(play,[(s,r,copies) for s in seeds for r in (0,copies)]))
        assert hashlib.sha256(study.BIN.read_bytes()).hexdigest()==sha
        study.write(prefix+'-standings',[r for table,_ in results for r in table])
        study.write(prefix+'-starts',[r for _,starts in results for r in starts])
    summarize(prefix,seeds,copies)

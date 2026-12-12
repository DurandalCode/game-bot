"""Individual 250-player tables on the 7x8 speed-8 engine. Python 3.10+."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import itertools
import statistics as st
import json
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/'customs-25'))
import players
import study as previous

base = previous.study
previous.HERE = base.HERE = HERE
FROZEN = 'm26-127'
PHASES = {
    'control': (range(26301,26311), ['customs25','customs26'], 6),
    'stress': (range(26401,26411), ['customs25','customs26'], 1),
    # Same starts for each policy, distinct players within each group.
    'cross': (range(26201,26204), ['customs25']+[f'm26-{i}' for i in (4,15,20,36,68,127,132,260,388)], 2),
    'select': (range(26101,26104), ['customs25']+[f'm26-{1<<i}' for i in range(7)], 2),
}


STRESS_FIELD = 'customs24:6,customs25:6,m26-4:6'


def game(job):
    seed, rotation, lineup = job
    args = [base.BIN,'--engine','test-server-7x8-speed8','--population','server-v2',
            '--teams',250,'--size',823,'--turns',900,'--player-table','--lineup',','.join(lineup),
            '--map-seed',seed,'--world-seed',seed,'--rival-seed',seed+10000,'--rotation',rotation]
    if len(lineup)==1:
        args += ['--field', STRESS_FIELD]
    d = json.loads(subprocess.check_output(list(map(str,args))))
    assert [d[k] for k in ('squad_size','immunity_turns','recall_threshold','size','turns','speed')]==[7,8,2,823,900,8]
    table = d['players']
    if len(lineup)==1:
        assert len(d['seats'])==1
        for model in ('customs24','customs25','m26-4'):
            assert sum(r['strategy']==model and r['source']!='lineup' for r in table)>=6
    assert len(table)==len({r['player'] for r in table})==250
    assert sorted(r['player_id'] for r in table)==list(range(1,251))
    assert sorted(r['seat'] for r in table)==list(range(250))
    assert [r['score'] for r in table]==sorted((r['score'] for r in table),reverse=True)
    for i,r in enumerate(table,1):
        assert r['rank']==i and r['tournament_points']==players.points(i)
        if r['source']=='lineup':
            assert r['player_id']==(r['seat']+rotation)%len(lineup)+1
            assert lineup[r['player_id']-1]==r['strategy']
            assert all(r[k]==v for k,v in d['seats'][r['seat']].items())
            assert r['kills']-r['penalties']==r['score']
            assert r['deaths']+r['recalled']==r['lost']
    print(seed,rotation,round(d['simulation_time']['total_s'],1),flush=True)
    identity = dict(seed=seed,rotation=rotation)
    if len(lineup)==1:
        identity['entrant'] = lineup[0]
    return [dict(**identity,**{k:r[k] for k in players.FIELDS}) for r in table], [
        dict(seed=seed,rotation=rotation,**r) for r in table if r['source']=='lineup']


def shortlist(stats):
    # Rank by the primary endpoint, retaining the lower tail and raw score.
    ref = stats[0]
    safe = [r for r in stats[1:] if not r['invalid_orders']
            and r['tournament_points_q25'] >= ref['tournament_points_q25']
            and r['score'] >= ref['score']]
    if safe:
        winner = max(safe,key=lambda r:(r['tournament_points'],r['score'],r['top10']))
        print('candidate',winner['strategy'])
        return winner['strategy']
    else:
        print('no candidate')


def stress_pairs(rows,names,seeds):
    pairs = []
    for seed in seeds:
        a,b = [next(r for r in rows if r['strategy']==name and r['seed']==seed) for name in names]
        assert a['seat']==b['seat']==a['rotation']==b['rotation']==0
        delta = {k:b[k]-a[k] for k in ['tournament_points','score','kills','deaths','recalled','penalties','distance']}
        pairs.append(dict(seed=seed,**delta))
    base.write('stress-pairs',pairs)
    for k in ('tournament_points','score','kills','deaths'):
        v = [r[k] for r in pairs]
        extreme = sum(abs(sum(x*y for x,y in zip(v,s)))>=abs(sum(v))
                      for s in itertools.product([-1,1],repeat=len(v)))
        print(k,sum(x>0 for x in v),st.mean(v),st.median(v),st.stdev(v),extreme/2**len(v))


def review(phase,seeds,names,copies):
    rows = [{k:v if k in ('player','strategy','source') else int(v) for k,v in r.items()}
            for r in previous.read(phase+'-starts')]
    stats = []
    details = []
    for name in names:
        group = [r for r in rows if r['strategy']==name]
        seats = 1 if phase=='stress' else len(names)*copies
        assert sorted((r['seed'],r['seat']) for r in group)==[
            (seed,i) for seed in seeds for i in range(seats)]
        def avg(k):
            return round(st.mean(r[k] for r in group),3)
        def ratio(k,denom,multiplier):
            return round(multiplier*sum(r[k] for r in group)/sum(r[denom] for r in group),3)
        details.append(dict(strategy=name,attacks=avg('attacks'),hits=avg('successful_hits'),
                            kills_per_1000=ratio('kills','distance',1000),
                            deaths_per_1000=ratio('deaths','distance',1000),
                            per100attacks=ratio('kills','attacks',100),
                            shifted_points=round(st.mean(players.points(r['rank']+5) for r in group),3)))
        stats.append(dict(strategy=name,n=len(group),**base.summary(group)))
        print(name,*(stats[-1][k] for k in ('tournament_points','tournament_points_q25','score','kills','deaths','invalid_orders')))
    base.write(phase+'-models',stats)
    base.write(phase+'-combat',details)
    if len(names)>2 or phase=='stress':
        # The same numerical P001 in two separate stress games belongs to
        # different entrants. Never aggregate on policy alone or ID alone.
        entrants = []
        for pid,name in sorted(set((r['player_id'],r['strategy']) for r in rows)):
            group = [r for r in rows if r['player_id']==pid and r['strategy']==name]
            assert len(group)==len(seeds)*(1 if phase=='stress' else len(names))
            assert len({r['player'] for r in group})==1
            entrants.append(dict(player_id=pid,player=group[0]['player'],n=len(group),
                              total=sum(r['tournament_points'] for r in group),**base.summary(group)))
        entrants.sort(key=lambda r:(-r['total'],r['player_id']))
        base.write(phase+'-players',entrants)
    if phase=='stress':
        return stress_pairs(rows,names,seeds)
    if len(names)>2:
        winner = shortlist(stats)
        if phase=='cross':
            assert winner==FROZEN
    if len(names)==2:
        assert len(seeds)==10
        players.NAMES = names
        players.summarize(phase,seeds,copies)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('phase',choices=PHASES)
    parser.add_argument('--jobs',type=int,default=5)
    parser.add_argument('--compare',action='store_true')
    opts = parser.parse_args()
    phase = opts.phase
    seeds,names,copies = PHASES[phase]
    if not opts.compare:
        lineup = [name for name in names for _ in range(copies)]
        jobs = [(s,r,lineup) for s in seeds for r in range(0,len(lineup),copies)]
        if phase=='stress':
            jobs = [(s,0,[name]) for s in seeds for name in names]
        sha = hashlib.sha256(base.BIN.read_bytes()).hexdigest()
        print(sha,flush=True)
        with ThreadPoolExecutor(opts.jobs) as pool:
            results = list(pool.map(game,jobs))
        assert hashlib.sha256(base.BIN.read_bytes()).hexdigest()==sha
        base.write(phase+'-standings',[r for table,_ in results for r in table])
        base.write(phase+'-starts',[r for _,starts in results for r in starts])
        base.write(phase+'-build',[dict(sha256=sha,engine='test-server-7x8-speed8',population='server-v2')])
    review(phase,seeds,names,copies)

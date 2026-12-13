"""Paired offline matches. Only local arena.exe is invoked."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import csv, hashlib, json, subprocess as sp, sys, time
ROOT = Path(__file__).resolve().parent
BIN = ROOT / 'build/release/arena.exe'
BASE = 'customs28'
TRIAL = [BASE,'wide28','early28']
def points(i):
    return [0,150,114,89,69,58,50][i] if i<=6 else max(0,51-i)
def run(task):
    phase,seed,rot,names,n,field = task
    out = ROOT / phase / f'{seed}-{rot}-{names[0]}.csv'
    lineup = [name for name in names for _ in range(n)]
    args = [BIN,'--engine','test-server-7x8-speed8','--population','server-v2',
            '--teams',350,'--size',823,'--turns',900,'--player-table','--lineup',','.join(lineup),
            '--map-seed',seed,'--world-seed',seed,'--rival-seed',seed+10000,'--rotation',rot]
    if field: args += ['--field',field]
    sha = hashlib.sha256(BIN.read_bytes()).hexdigest()
    out.parent.mkdir(exist_ok=True)
    if out.exists():
        assert next(csv.DictReader(out.open()))['sha256']==sha
        return
    d = json.loads(sp.check_output(list(map(str,args)),creationflags=sp.BELOW_NORMAL_PRIORITY_CLASS))
    assert hashlib.sha256(BIN.read_bytes()).hexdigest()==sha
    assert [d[k] for k in ('squad_size','immunity_turns','recall_threshold','size','turns','speed')]==[7,8,2,823,900,8]
    table = d['players']
    assert len(table)==350 and sorted(r['seat'] for r in table)==list(range(350))
    assert sorted(r['player_id'] for r in table)==list(range(1,351))
    assert [r['score'] for r in table]==sorted((r['score'] for r in table),reverse=True)
    for i,r in enumerate(table,1):
        assert r['rank']==i and r['tournament_points']==points(i)
    assert len(d['seats'])==len(lineup)
    for j,r in enumerate(d['seats']):
        assert r['seat']==j and r['strategy']==lineup[(j+rot)%len(lineup)]
        assert r['kills']-r['penalties']==r['score'] and r['lost']==r['deaths']+r['recalled']
        assert all(table[r['rank']-1][k]==v for k,v in r.items())
    if phase=='check':
        assert d['seats']==json.loads((ROOT/'check-base.json').read_text())
    rows=[dict(seed=seed,rotation=rot,cut50=table[49]['score'],sha256=sha,**r) for r in d['seats']]
    with out.with_suffix('.tmp').open('w',newline='') as f:
        w=csv.DictWriter(f,fieldnames=rows[0])
        w.writeheader()
        w.writerows(rows)
    out.with_suffix('.tmp').replace(out)
    print(time.strftime('%H:%M:%S'),out.name,round(d['simulation_time']['total_s'],2),flush=True)
def tasks(phase):
    if phase=='check': return [(phase,29000,0,[BASE],12,'')]
    if phase=='select':
        return [(phase,s,r,TRIAL,4,'') for s in range(29101,29104) for r in (0,4,8)]
    pick=(ROOT/'pick.txt').read_text().strip()
    assert pick in TRIAL[1:]
    if phase=='control':
        return [(phase,s,r,[BASE,pick],6,'') for s in range(29301,29311) for r in (0,6)]
    if phase=='stress':
        return [(phase,s,r,[BASE,pick],6,'customs28:48') for s in range(29401,29405) for r in (0,6)]
    if phase=='single':
        return [(phase,s,0,[name],1,'customs28:12') for s in range(29501,29507) for name in [BASE,pick]]
    raise ValueError(phase)
if __name__=='__main__':
    with ThreadPoolExecutor(2) as pool:
        list(pool.map(run,[job for phase in sys.argv[1:] for job in tasks(phase)]))

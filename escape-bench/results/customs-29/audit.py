"""Additional independent checks using only synthetic end-of-match counters."""
from pathlib import Path
import csv, collections, hashlib, json, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
HERE=Path(__file__).resolve().parent
def check_candidate():
    # Repeat 29301 at both rotations using ONLY the candidate patch.
    exe=HERE/'test-build/release/arena.exe'
    def replay(rot):
        cmd=[exe,'--engine','test-server-7x8-speed8','--population','server-v2','--teams','350',
            '--size','823','--turns','900','--map-seed','29301','--world-seed','29301',
            '--rival-seed','39301','--lineup',','.join(['customs28']*6+['wide28']*6),
            '--rotation',str(rot),'--player-table']
        result=json.loads(subprocess.check_output(cmd,creationflags=subprocess.BELOW_NORMAL_PRIORITY_CLASS))
        with (HERE/f'control/29301-{rot}-customs28.csv').open() as f:
            prev=list(csv.DictReader(f))
        assert len(result['seats'])==len(prev)==12
        for a,b in zip(result['seats'],prev):
            assert all(str(v)==b[k] for k,v in a.items())
            assert result['players'][49]['score']==int(b['cut50'])
        return dict(seed=29301,rotation=rot,matching_seats=len(prev),sha256=hashlib.sha256(exe.read_bytes()).hexdigest())
    with ThreadPoolExecutor(2) as pool:
        out=list(pool.map(replay,(0,6)))
    print(out,flush=True)
    with (HERE/'candidate-match.csv').open('w',newline='') as f:
        w=csv.DictWriter(f,fieldnames=out[0])
        w.writeheader()
        w.writerows(out)
def audit(block):
    vals=collections.defaultdict(dict)
    ranks=[150,114,89,69,58,50]+list(range(44,0,-1))+[0]*300
    for p in (HERE/block).glob('*.csv'):
        for r in csv.DictReader(p.open()):
            key=(int(r['seed']),int(r['seat']))
            v=ranks[int(r['rank'])-1]
            assert v==int(r['tournament_points'])
            assert r['strategy'] not in vals[key]
            vals[key][r['strategy']]=v
    diffs=collections.Counter()
    zero=collections.Counter()
    for (s,j),v in vals.items():
        a,b=v['customs28'],v['wide28']
        diffs[s]+=b-a
        zero['both' if not (a or b) else 'base_only' if not a else 'wide_only' if not b else 'neither']+=1
    distribution={0:1}
    for v in diffs.values():
        d=collections.Counter()
        for x,t in distribution.items():
            d[x+v]+=t
            d[x-v]+=t
        distribution=d
    total=sum(diffs.values())
    prob=sum(t for v,t in distribution.items() if abs(v)>=abs(total))/sum(distribution.values())
    row=next(r for r in csv.DictReader((HERE/(block+'-summary.csv')).open()) if r['strategy']=='wide28')
    assert abs(float(row['mean'])-total/len(vals))<1e-10
    assert float(row['p'])==prob
    print(block,len(vals),total,prob,dict(zero))
for block in sys.argv[1:]:
    if block=='candidate': check_candidate()
    else: audit(block)

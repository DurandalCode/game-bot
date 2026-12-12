"""Compare four alternative Rust policies against v2 on paired start seats."""
import concurrent.futures,csv,hashlib,json,pathlib,statistics,subprocess,time
from collections import defaultdict
D=pathlib.Path(__file__).resolve().parent
OUT=D/'results/alternatives-75';EXE=D/'target/release/population'
ROSTER=('v2','adaptive','surveyor','opportunist','relay')
def summary(p,rs):
    rows=[r for r in rs if r['profile']==p];base=[r for r in rs if r['profile']=='v2'];maps=sorted(set(r['seed'] for r in rs))
    diff=[sum(r['score'] for r in rows if r['seed']==s)-sum(r['score'] for r in base if r['seed']==s) for s in maps]
    first=[r['first_evac'] for r in rows if r['evac']>0]
    return dict(total=sum(r['score'] for r in rows),median=statistics.median(r['score'] for r in rows),success=len(first),n=len(rows),coins=sum(r['coins'] for r in rows),kills=sum(r['kills'] for r in rows),loss=sum(r['losses'] for r in rows),seen=sum(r['first_seen'] is not None for r in rows),invalid=sum(r['invalid'] for r in rows),map_diffs=diff,wins=sum(d>0 for d in diff),first_evac_median=statistics.median(first) if first else None)
def main():
    OUT.mkdir(exist_ok=True,parents=True);sha=hashlib.sha256(EXE.read_bytes()).hexdigest();start=time.monotonic();allrows=[];allgames=[];series=[];nominee=None
    def game(job):
        s,rotate=job;file=OUT/f'game-{s}-{rotate}.json'
        if file.exists():
            data=json.loads(file.read_text());assert data['binary']==sha;return data
        data=json.loads(subprocess.check_output([EXE,str(s),str(rotate),*ROSTER]));data['binary']=sha
        assert {t['profile'] for t in data['teams']}==set(ROSTER)|{'pairs','raider'}
        file.write_text(json.dumps(data));return data
    for block,base in enumerate((2101300,2102400,3027100),1):
        if block==3:
            train={p:summary(p,allrows) for p in ROSTER};base_score=train['v2']['total']
            ranked=sorted(ROSTER[1:],key=lambda p:(train[p]['total'],train[p]['wins']),reverse=True)
            nominees=[p for p in ranked if train[p]['total']>1.05*base_score and train[p]['wins']>=6]
            nominee=(nominees or ranked)[0];(OUT/'nominee.json').write_text(json.dumps(dict(profile=nominee,passed_training=bool(nominees),training=train),indent=2))
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            games=list(pool.map(game,[(s,i) for s in range(base,base+5) for i in range(5)]))
        allgames.extend(games)
        rows=[dict(block=block,seed=g['seed'],rotation=g['rotation'],**t) for g in games for t in g['teams']];allrows.extend(rows)
        sums={p:summary(p,rows) for p in ROSTER};series.append(sums)
        print(block,{p:(r['total'],r['success'],r['wins']) for p,r in sums.items()},flush=True)
        (OUT/f'block-{block}.json').write_text(json.dumps(sums,indent=2))
    trainwin=json.loads((OUT/'nominee.json').read_text())['passed_training'];test=series[-1];rec=nominee if trainwin and test[nominee]['wins']>=3 and test[nominee]['total']>1.05*test['v2']['total'] and not test[nominee]['invalid'] else 'v2'
    obj=dict(matches=len(allgames),roster=ROSTER,binary_sha=sha,seconds=time.monotonic()-start,median_game_s=statistics.median(g['elapsed_ms'] for g in allgames)/1000,nominee=nominee,recommended=rec,blocks=series,overall={p:summary(p,allrows) for p in ROSTER})
    (OUT/'summary.json').write_text(json.dumps(obj,indent=2));print('recommendation',rec)
    with (OUT/'teams.csv').open('w') as f:
        w=csv.DictWriter(f,fieldnames=allrows[0]);w.writeheader();w.writerows(allrows)
if __name__=='__main__':main()

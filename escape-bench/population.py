"""100 games total. Each block contains 5 new maps x 5 rotated seats."""
import concurrent.futures,csv,hashlib,json,pathlib,random,statistics,subprocess,time,math,sys
D=pathlib.Path(__file__).resolve().parent
OUT=D/'results/population-100'
OUT.mkdir(exist_ok=True,parents=True)
EXE=D/'target/release/population'
RANGES=[(1,10),(1,10),(0,10),(1,5),(0,10),(1,10)]
INIT=[(1,8,7,3,4,8),(4,5,8,4,2,6),(8,3,4,2,6,9),(3,9,2,5,8,3)]
def name(g):return ','.join(map(str,g))
def mutation(parent,rng,avoid):
    for _ in range(500):
        v=list(parent)
        for i in rng.sample(range(6),rng.randint(2,4)):
            l,h=RANGES[i];v[i]=max(l,min(h,v[i]+rng.choice([-1,1])*rng.randint(1,max(1,(h-l)//2))))
        if tuple(v) not in avoid:return tuple(v)
    raise RuntimeError('no new gene')
def stats(rows):
    by={}
    for seed,team in rows:by.setdefault(seed,[]).append(team)
    ev=sum(x['evac']>0 for _,x in rows);sc=sum(x['score'] for _,x in rows)
    return dict(mean=sc/len(rows),total=sc,maps_w_evac=sum(any(x['evac'] for x in xs) for xs in by.values()),games_w_evac=ev,coins=sum(x['coins'] for _,x in rows),evac=sum(x['evac'] for _,x in rows),seen=sum(x['first_seen'] is not None for _,x in rows),close=sum(x['first_close'] is not None for _,x in rows),invalid=sum(x['invalid'] for _,x in rows),median=statistics.median(x['score'] for _,x in rows))
def rank(s):
    # Score is the objective. Break ties using public-outcome diagnostics from the referee.
    return (s['mean'],s['maps_w_evac'],s['games_w_evac'],s['close'],s['seen'])
def main():
    start=time.monotonic();rng=random.Random(22261);population=INIT;tried=set(INIT)
    history=[]; times=[]; roster_hist=[]; wall=[]
    for r in range(1,5):
        rosters=list(map(name,population));roster_hist.append(rosters)
        print('series',r,'roster',rosters,flush=True)
        old=time.monotonic()
        def game(job):
            seed,seat=job;file=OUT/f'game-{r}-{seed}-{seat}.json'
            if file.exists():
                obj=json.loads(file.read_text())
                assert set(rosters)<=set(t['profile'] for t in obj['teams'])
                return obj
            obj=json.loads(subprocess.check_output([EXE,str(seed),str(seat),*rosters]))
            file.write_text(json.dumps(obj));return obj
        # Preserve equivalent seats on each map. Keep untouched final seeds in a different range.
        base=551000+r*100 if r<4 else 913000
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            games=list(pool.map(game,[(base+k,seat) for k in range(5) for seat in range(5)]))
        wall.append(time.monotonic()-old);times+=games
        sums={n:stats([(g['seed'],t) for g in games for t in g['teams'] if t['profile']==n]) for n in rosters+['free-scout','pairs','raider']}
        history.append(sums)
        elite=sorted(population,key=lambda g:rank(sums[name(g)]),reverse=True)
        print('result',r,'seconds',round(wall[-1],1),'rank',[(name(v),sums[name(v)]['total'],sums[name(v)]['games_w_evac']) for v in elite],'ctl',sums['free-scout']['total'],flush=True)
        if r<3:
            pool=[elite[0],elite[1]]
            for parent in elite[:2]:
                child=mutation(parent,rng,tried);tried.add(child);pool.append(child)
            population=pool
        elif r==3:
            # Final is confirmatory. Freeze all four and designate a winner before opening its maps.
            population=elite
            (OUT/'nominee.txt').write_text(name(elite[0])+'\n')
        (OUT/'progress.json').write_text(json.dumps(dict(rosters=roster_hist,series=history,seconds=wall),indent=2))
    (OUT/'summary.json').write_text(json.dumps(dict(rosters=roster_hist,series=history,seconds=wall,elapsed=time.monotonic()-start,exe_sha256=hashlib.sha256(EXE.read_bytes()).hexdigest()),indent=2))
if __name__=='__main__':main()

"""Three successive 25-match local league blocks. Each nonempty output directory is resumable."""
import collections,concurrent.futures,csv,hashlib,json,pathlib,statistics,subprocess,sys,time
D=pathlib.Path(__file__).resolve().parent
OUT=D/'results/three-cycles-75'
EXE=D/'target/release/population'
OLD='4,1,10,3,0,6@2'
def load(r):return json.loads((OUT/f'cycle-{r}.json').read_text())
def parts(k):
 h,v=k.split('@')
 return list(map(int,h.split(','))),int(v)
def build(par,changes):
 g,v=parts(par)
 for k,x in changes.items():g[k]=x
 return ','.join(map(str,g))+'@'+str(v)
def pick_roster(r):
 if r==1:return [OLD,'4,1,10,3,0,6@1','4,1,10,3,0,6@3','4,1,10,3,0,6@4']
 prior=load(r-1);parent=prior['next']; second=next(p for p in ([OLD] if OLD!=parent else [])+prior['ranking'] if p!=parent)
 ps=prior['teams'][parent]; g,v=parts(parent)
 if r==2:
  # More scouts if exits remain unseen in over 20% of games; otherwise try fewer.
  scouts=7 if ps['seen']<20 else 2
  a=build(parent,{0:scouts})
  # For slow expeditions bank earlier. For frequent evacuations try a fuller load.
  b=build(parent,{3:2 if ps['successful']<20 else 5})
 else:
  # Crossover with runner-up's exploration/economy if different, then extend the search.
  s,_=parts(second)
  a=build(parent,{0:(g[0]+s[0]+1)//2,1:3,2:8})
  b=build(parent,{3:4 if g[3]!=4 else 3,4:3,5:8})
 roster=[parent,second,a,b];assert len(set(roster))==4,roster
 return roster
def main(r):
 OUT.mkdir(exist_ok=True,parents=True);roster=pick_roster(r); fn=OUT/f'cycle-{r}-roster.json'
 if fn.exists():assert json.loads(fn.read_text())==roster
 else:fn.write_text(json.dumps(roster))
 stamp=time.monotonic();base=1408000+100*r
 def game(job):
  seed,rot=job;f=OUT/f'g-{r}-{seed}-{rot}.json'
  if f.exists():return json.loads(f.read_text())
  obj=json.loads(subprocess.check_output([EXE,str(seed),str(rot),*roster]));assert {t['profile'] for t in obj['teams']}==set(roster+['free-scout','raider','pairs'])
  f.write_text(json.dumps(obj));return obj
 with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
  games=list(pool.map(game,[(seed,i) for seed in range(base,base+5) for i in range(5)]))
 rows=[dict(cycle=r,seed=g['seed'],rotation=g['rotation'],**t) for g in games for t in g['teams']]
 with (OUT/f'cycle-{r}.csv').open('w') as f:
  w=csv.DictWriter(f,fieldnames=rows[0]);w.writeheader();w.writerows(rows)
 teams={}
 for n in roster+['free-scout','pairs','raider']:
  ts=[t for t in rows if t['profile']==n];assert len(ts)==25
  maps=[sum(t['score'] for t in ts if t['seed']==s) for s in range(base,base+5)]
  teams[n]=dict(total=sum(maps),maps=maps,successful=sum(t['evac']>0 for t in ts),seen=sum(t['first_seen'] is not None for t in ts),probed=sum(t['first_probe_on_exit'] is not None for t in ts),coins=sum(t['coins'] for t in ts),invalid=sum(t['invalid'] for t in ts),median=statistics.median(t['score'] for t in ts))
 par=roster[0];b=teams[par]
 for n,t in teams.items():t['wins']=sum(a>b for a,b in zip(t['maps'],b['maps']))
 rank=sorted(roster,key=lambda n:teams[n]['total'],reverse=True)
 # Penalize sole jackpot; changes must deliver at least +5% and more points on >=3/5 maps.
 nxt=next((n for n in rank if teams[n]['total']>1.05*b['total'] and teams[n]['wins']>=3),par)
 data=dict(roster=roster,ranking=rank,next=nxt,teams=teams,seconds=time.monotonic()-stamp,match_median_s=statistics.median(g['elapsed_ms'] for g in games)/1000,exe_sha=hashlib.sha256(EXE.read_bytes()).hexdigest())
 (OUT/f'cycle-{r}.json').write_text(json.dumps(data,indent=2));print(r,nxt,[(n,teams[n]['total'],teams[n]['successful'],teams[n]['wins']) for n in roster],flush=True)
if __name__=='__main__':main(int(sys.argv[1]))

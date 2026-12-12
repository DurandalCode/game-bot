"""One generation, 25 games on previously unused maps, 5 rotations per map."""
import concurrent.futures,csv,hashlib,json,pathlib,statistics,subprocess,time
D=pathlib.Path(__file__).resolve().parent
OUT=D/'results/probe-generation'
EXE=D/'target/release/population'
PARENT='4,1,10,3,0,6'
PROFILES=[PARENT,'6,5,8,2,0,6',PARENT+'@1',PARENT+'@2']
def run(job):
 seed,rot=job;file=OUT/f'{seed}-{rot}.json'
 if file.exists():return json.loads(file.read_text())
 obj=json.loads(subprocess.check_output([EXE,str(seed),str(rot),*PROFILES]))
 assert {t['profile'] for t in obj['teams']}==set(PROFILES+['pairs','raider','free-scout'])
 file.write_text(json.dumps(obj));return obj
def main():
 OUT.mkdir(exist_ok=True,parents=True);start=time.monotonic()
 with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
  gs=list(pool.map(run,[(seed,rot) for seed in range(1087100,1087105) for rot in range(5)]))
 rows=[dict(seed=g['seed'],rotation=g['rotation'],**t) for g in gs for t in g['teams']]
 with (OUT/'teams.csv').open('w') as f:
  w=csv.DictWriter(f,fieldnames=rows[0]);w.writeheader();w.writerows(rows)
 summary={};by_map={}
 for name in PROFILES+['free-scout','pairs','raider']:
  ts=[t for t in rows if t['profile']==name]; assert len(ts)==25
  sums=[sum(t['score'] for t in ts if t['seed']==s) for s in range(1087100,1087105)]
  by_map[name]=sums
  summary[name]=dict(total=sum(sums),mean=sum(sums)/25,median=statistics.median(t['score'] for t in ts),by_map=sums,seen=sum(t['first_seen'] is not None for t in ts),targeted=sum(t['first_probe_on_exit'] is not None for t in ts),banked=sum(t['evac']>0 for t in ts),coins=sum(t['coins'] for t in ts),invalid=sum(t['invalid'] for t in ts))
 d=dict(elapsed=time.monotonic()-start,exe=hashlib.sha256(EXE.read_bytes()).hexdigest(),teams=summary,match_median_s=statistics.median(g['elapsed_ms'] for g in gs)/1000)
 (OUT/'summary.json').write_text(json.dumps(d,indent=2));print(json.dumps(d))
if __name__=='__main__':main()

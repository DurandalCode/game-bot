"""100 full local matches, five paired maps per round, held-out last round."""
import concurrent.futures,csv,subprocess,pathlib,statistics,os,json,time
ROOT=pathlib.Path(__file__).resolve().parent
OUT=ROOT/'results/evolution';OUT.mkdir(parents=True,exist_ok=True)
exe=ROOT/'target/release/evolve'
def run(round_no,inc,cand):
    def game(arg):
        seed,swap=arg
        out=subprocess.check_output([exe,str(seed),str(swap),inc,cand],text=True)
        return [[round_no,seed,swap,inc if row[0]=='incumbent' else cand,*row] for row in csv.reader(out.splitlines())]
    seeds=[(70000 if round_no==10 else 13000+round_no*100)+i for i in range(5)]
    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        rows=sum(pool.map(game,[(s,i) for s in seeds for i in range(2)]),[])
    with (OUT/f'round-{round_no:02d}.csv').open('w') as f:
        writer=csv.writer(f);writer.writerow('round seed swap profile role score coins evac lost kills first_evac seen invalid rank'.split());writer.writerows(rows)
    def stats(role):
        sel=[r for r in rows if r[4]==role]
        return [sum(int(r[5]) for r in sel),sum(int(r[7])>0 for r in sel),sum(int(r[6]) for r in sel),sum(int(r[12]) for r in sel)]
    a,b=stats('incumbent'),stats('challenger')
    per_seed=[sum(int(r[5])*(1 if r[4]=='challenger' else -1) for r in rows if r[1]==s) for s in seeds]
    promote=b[0]>a[0] and sum(v>0 for v in per_seed)>=3
    print(round_no,inc,cand,a,b,per_seed,'promote',promote,flush=True)
    return cand if promote else inc
standard=[1,60,8,3,18,0]
def cfg(x):return list(map(int,x.split(','))) if x!='pairs' else standard.copy()
def encode(x):return ','.join(map(str,x))
inc='pairs'
for rnd in range(1,11):
    v=cfg(inc)
    if rnd==1:pass
    if rnd==2:v[0]=4
    if rnd==3:v[0]=10;v[1]=115
    if rnd==4:v[0]=0;v[2]=16
    if rnd==5:v[3]=1
    if rnd==6:v[3]=5
    if rnd==7:v[4]=80
    if rnd==8:v[5]=1
    if rnd==9:v[2]=3;v[0]=2;v[1]=25
    cand=encode(v)
    if rnd==10:
        cand=inc if inc!='pairs' else __import__('finalist').finalist(OUT)
        inc='pairs'
    inc=run(rnd,inc,cand)
(OUT/'winner.txt').write_text(inc+'\n')

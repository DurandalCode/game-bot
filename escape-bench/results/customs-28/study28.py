"""Факторное испытание 2.8 на базе 2.6, одиночный и групповой контроль."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
from pathlib import Path
import sys
import statistics as st

HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/"customs-26"))
import trials as t
t.base.HERE = t.previous.HERE = HERE
ENTRANTS = ["customs26"]+[f"m28-{i}" for i in range(1,8)]


def candidate():
    baseline, *variants = t.previous.read("select-models")
    assert [r["strategy"] for r in [baseline]+variants] == ENTRANTS
    eligible = [r for r in variants if int(r["invalid_orders"]) == 0
                and all(float(r[k]) >= float(baseline[k]) for k in ("tournament_points_q25","score"))
                and float(r["tournament_points"]) > float(baseline["tournament_points"])]
    if not eligible:
        raise SystemExit("No qualifying candidate")
    return max(eligible,key=lambda r:(float(r["tournament_points"]),float(r["score"]),int(r["top10"])))["strategy"]


def effects():
    rows = t.previous.read("select-starts")
    contrasts = []
    for bit,label in ((1,"scout"),(2,"fragile"),(4,"rally")):
        for seed in sorted({r["seed"] for r in rows}):
            groups = [[r for r in rows if r["seed"] == seed and
                       bool(ENTRANTS.index(r["strategy"]) & bit) == flag] for flag in (False,True)]
            assert all(len(g)==64 for g in groups)
            def delta(k):
                a,b = [st.mean(float(r[k]) for r in g) for g in groups]
                return b-a
            contrasts.append(dict(change=label,seed=seed,**{k:delta(k) for k in
                             ("tournament_points","score","kills","deaths","penalties","distance")}))
    t.base.write("effects",contrasts)


def run(phase,jobs,compare):
    if phase == "select":
        seeds, names, copies = range(28101,28104), ENTRANTS, 2
    else:
        n = candidate()
        assert (HERE/"frozen.txt").read_text(encoding="ascii").strip() == n
        names = ["customs26", n]
        seeds, copies = (range(28301,28311),6) if phase=="control" else (range(28401,28411),1)
    if not compare:
        lineup = [n for n in names for _ in range(copies)]
        tasks = [(s,r,lineup) for s in seeds for r in range(0,len(lineup),copies)]
        if phase=="stress":
            tasks = [(s,0,[n]) for s in seeds for n in names]
        h = sha256(t.base.BIN.read_bytes()).hexdigest()
        if phase != "select":
            assert h == t.previous.read("select-build")[0]["sha256"]
        print(h,flush=True)
        with ThreadPoolExecutor(jobs) as pool:
            matches = list(pool.map(t.game, tasks))
        assert sha256(t.base.BIN.read_bytes()).hexdigest()==h
        t.base.write(phase+"-standings",[r for group,_ in matches for r in group])
        t.base.write(phase+"-starts",[r for _,group in matches for r in group])
        t.base.write(phase+"-build",[dict(sha256=h,engine="test-server-7x8-speed8",population="server-v2")])
    t.review(phase,seeds,names,copies)
    if phase=="select":
        effects()
        print("selected",candidate())


if __name__=="__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("phase",choices=["select","control","stress"])
    parser.add_argument("--jobs",type=int,default=8)
    parser.add_argument("--compare",action="store_true")
    args = parser.parse_args()
    run(args.phase,args.jobs,args.compare)

"""When no challenger passed promotion, nominate on training data only."""
import csv, pathlib
def finalist(directory):
    def quality(f):
        rows=list(csv.DictReader(f.open()))
        diffs=[sum(int(r["score"])*(1 if r["role"]=="challenger" else -1) for r in rows if r["seed"]==seed) for seed in sorted(set(r['seed'] for r in rows))]
        return (sum(v>0 for v in diffs),sum(diffs),-int(f.stem.split('-')[1]))
    f=max((directory/f"round-{i:02d}.csv" for i in range(1,10)),key=quality)
    return next(r['profile'] for r in csv.DictReader(f.open()) if r['role']=='challenger')
if __name__=='__main__':print(finalist(pathlib.Path(__file__).resolve().parent/'results/evolution'))

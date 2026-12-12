"""Balanced offline study. Results are compared within a seed and spawn seat."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from statistics import mean
import argparse
import json
import subprocess

HERE = Path(__file__).resolve().parent
BENCH = HERE.parents[1]
FULL = ("Customs2", "Core21", "Lead21", "Guard21", "Customs21")
PAIR = ("Customs2", "Customs21")
MAPS = [(seed, .3 if seed % 2 == 0 else .6, FULL if seed < 9412 else PAIR)
        for seed in range(9410, 9416)]


def check(match, seed, aggression, lineup, rot):
    tag = "v21" if lineup == FULL else "pair21"
    assert (match["seed"], match["aggression"], match["series"]) == (seed, aggression, f"{tag}:{rot}")
    assert (match["teams"], match["size"], match["turns"]) == (101, 823, 900)
    assert sorted(p["seat"] for p in match["players"]) == list(range(20))
    for p in match["players"]:
        assert p["policy"] == lineup[(p["seat"] + rot) % len(lineup)]
        assert p["invalid"] == 0, (seed, rot, p)


def run(job):
    seed, aggression, lineup, rot = job
    tag = "v21" if lineup == FULL else "pair21"
    output = subprocess.check_output([BENCH/"target/release/hybrid_league", str(seed),
                                      str(aggression), f"{tag}:{rot}"])
    match = json.loads(output)
    check(match, *job)
    (args.out/f"{seed}-{rot}.json").write_bytes(output)
    print(f"{seed} rotation={rot} elapsed={match['elapsed']:.1f}s", flush=True)


def summarize(out):
    rows = {}
    for seed, aggression, lineup in MAPS:
        for rot in range(len(lineup)):
            match = json.loads((out/f"{seed}-{rot}.json").read_bytes())
            check(match, seed, aggression, lineup, rot)
            for p in match["players"]:
                rows.setdefault((seed, p["seat"]), {})[p["policy"]] = p
        assert all(len(rows[seed,i]) == len(lineup) for i in range(20))
        print(seed, aggression, {name:mean(rows[seed,i][name]["score"] for i in range(20)) for name in lineup})
    for label, keys, lineup in [
        ("study", [k for k in rows if k[0] < 9412], FULL),
        ("holdout", [k for k in rows if k[0] >= 9412], PAIR),
        ("all", list(rows), PAIR),
    ]:
        for name in lineup:
            players = [rows[k][name] for k in keys]
            delta = [rows[k][name]["score"]-rows[k]["Customs2"]["score"] for k in keys]
            print(label, name, len(keys),
                  {key:round(mean(p[key] for p in players),3) for key in
                   ("score","kills","lost","dashes","handoffs","penalties","recalls")},
                  "delta",round(mean(delta),3),"W/D/L",sum(d>0 for d in delta),delta.count(0),sum(d<0 for d in delta))
    for name, base in [("Lead21","Core21"),("Guard21","Core21"),("Customs21","Guard21"),("Customs21","Lead21")]:
        values = [r[name]["score"]-r[base]["score"] for r in rows.values() if name in r and base in r]
        print(name, "minus",base,mean(values))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=HERE)
    parser.add_argument("--run", action="store_true")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    if args.run:
        args.out.mkdir(parents=True, exist_ok=True)
        if list(args.out.glob("94??-*.json")):
            parser.error("Choose an empty --out directory for a new study")
        subprocess.run(["cargo","build","--offline","--locked","--release","--bin","hybrid_league"],
                       cwd=BENCH,check=True)
        jobs = [(s,a,l,r) for s,a,l in MAPS for r in range(len(l))]
        with ThreadPoolExecutor(args.jobs) as pool:
            list(pool.map(run, jobs))
    summarize(args.out)

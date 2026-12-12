"""Offline Customs league. The Rust executable owns the genome, breeding and gameplay."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
from pathlib import Path
from statistics import mean
import subprocess
import sys

BENCH = Path(__file__).resolve().parent
EXE = "hybrid_league.exe" if sys.platform == "win32" else "hybrid_league"
SLOTS = range(5)


def save(path, data):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    tmp.replace(path)


def require(ok, message):
    if not ok:
        raise ValueError(message)


def validate(result, seed, rot, aggression, profile, genes):
    label = f"{seed}-{rot}"
    expected = dict(seed=seed, series=f"genome:{rot}", aggression=aggression,
                    profile=profile, teams=101, turns=900, genomes=genes)
    if profile == "test-server-7x8":
        expected.update(squad_size=7, immunity_turns=8, recall_threshold=2)
    for k, v in expected.items():
        require(result[k] == v, f"{label}: wrong {k}")
    players = result["players"]
    require(sorted(p["seat"] for p in players) == list(range(20)), f"{label}: missing seat")
    for p in players:
        require(p["policy"] == f'g{(p["seat"] + rot) % 5}', f"{label}: wrong rotation")
        require(p["invalid"] == 0, f"{label}: invalid commands at seat {p['seat']}")


def summarize(matches):
    rows = {}
    for match in matches:
        for p in match["players"]:
            row = rows.setdefault((match["seed"], p["seat"]), {})
            require(p["policy"] not in row, "duplicate policy on a seat")
            row[p["policy"]] = p
    require(all(len(row) == 5 for row in rows.values()), "incomplete rotations")
    stats = []
    for i in SLOTS:
        tag = f"g{i}"
        players = [r[tag] for r in rows.values()]
        delta = [r[tag]["score"] - r["g0"]["score"] for r in rows.values()]
        scores = {str(s): mean(r[tag]["score"] for (seed, _), r in rows.items() if seed == s)
                  for s in sorted({key[0] for key in rows})}
        stats.append(dict(slot=i, maps=scores, delta=mean(delta),
                          wins=sum(d > 0 for d in delta), draws=delta.count(0),
                          losses=sum(d < 0 for d in delta),
                          **{k: mean(p[k] for p in players)
                             for k in ("score", "kills", "lost", "penalties", "dashes", "handoffs")}))
    return stats


def run(args):
    out, exe = args.out, args.binary.resolve()
    out.mkdir(parents=True, exist_ok=True)
    digest = sha256(exe.read_bytes()).hexdigest()
    config = dict(binary_sha256=digest, profile=args.profile, seed=args.seed,
                  train=args.train, holdout=args.holdout)
    manifest = out / "config.json"
    if manifest.exists():
        require(json.loads(manifest.read_text()) == config, "binary or design changed, use a fresh --out")
    else:
        require(not list(out.glob("*.json")), "untracked results, use a fresh --out")
        save(manifest, config)

    def invoke(*argv, data=None):
        require(sha256(exe.read_bytes()).hexdigest() == digest, "binary changed during series")
        return json.loads(subprocess.check_output([str(exe), *map(str, argv)], input=json.dumps(data).encode()))

    def play(job):
        s, rot = job
        aggression = 0.3 if s % 2 == 0 else 0.6
        path = out / f"{s}-{rot}.json"
        cached = path.exists()
        match = json.loads(path.read_bytes()) if cached else invoke(
            s, aggression, f"genome:{rot}", args.profile, data=genes)
        validate(match, s, rot, aggression, args.profile, genes)
        if not cached:
            save(path, match)
            print(f"{s}-{rot} {match['elapsed']:.1f}s", flush=True)
        return match

    genes = invoke("founders")
    seed = args.seed
    summary = []
    for stage, count in enumerate([*args.train, args.holdout]):
        holdout = stage == len(args.train)
        jobs = [(s, rot) for s in range(seed, seed + count) for rot in SLOTS]
        with ThreadPoolExecutor(args.jobs) as pool:
            matches = list(pool.map(play, jobs))
        require(len({m["size"] for m in matches}) == 1, "mixed map sizes")
        stats = summarize(matches)
        label = "holdout" if holdout else f"train-{stage + 1}"
        if not holdout:
            # Always keep 2.1. Select the top two challengers by score after penalties.
            ranked = sorted(range(1, 5), key=lambda i: (-stats[i]["delta"], i))
            selected = ranked[0]
        print(label, "scores", [round(x["score"], 3) for x in stats],
              f"candidate g{selected} delta {stats[selected]['delta']:+.3f}", flush=True)
        summary.append(dict(stage=label, selected=selected, genomes=genes, stats=stats))
        save(out / "summary.json", summary)
        seed += count
        if stage + 1 < len(args.train):
            genes = invoke("breed", seed, data=[genes[i] for i in ranked[:2]])
        elif not holdout:
            # Freeze before validation, even if a different slot wins on the new maps.
            save(out / "candidate.json", genes[selected])
            save(out / "strategy.json", {"genome": genes[selected]})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--binary", type=Path, default=BENCH / "target/release" / EXE)
    parser.add_argument("--seed", type=int, default=9600)
    parser.add_argument("--profile", default="test-server-7x8")
    parser.add_argument("--train", type=int, nargs="+", default=[5, 5, 5], help="maps per generation")
    parser.add_argument("--holdout", type=int, default=5, help="unseen final maps")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    if args.seed < 0 or min(*args.train, args.holdout, args.jobs) < 1:
        parser.error("seed must be nonnegative and all counts must be positive")
    run(args)

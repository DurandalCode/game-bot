"""From escape-bench run python3 results/contact/run.py target/release/contact [roam]."""
import concurrent.futures
import json
import pathlib
import subprocess
import sys

policies = ['surveyor', 'finish', 'hunt', 'cycle', 'patrol', 'pack']


def play(job):
    seed, policy, fighters = job
    raw = subprocess.check_output([sys.argv[1], str(seed), policy, str(fighters), *sys.argv[2:]])
    r = json.loads(raw)
    assert (r['seed'], r['policy'], r['fighters']) == job
    return r


if __name__ == '__main__':
    roam = sys.argv[2:] == ['roam']
    seeds = range(950, 960) if roam else range(900, 910)
    variants = ['surveyor', 'hunt', 'cycle', 'pack'] if roam else policies
    jobs = [(s, p, f) for s in seeds for f in [5, 9] for p in variants]
    path = pathlib.Path(__file__).with_name('roam.jsonl' if roam else 'matches.jsonl')
    with concurrent.futures.ThreadPoolExecutor(5) as pool, path.open('w') as stream:
        for i, row in enumerate(pool.map(play, jobs), 1):
            print(json.dumps(row), file=stream, flush=True)
            if i % len(variants) == 0:
                print(i, flush=True)

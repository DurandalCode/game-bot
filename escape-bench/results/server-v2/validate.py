"""Old model vs test-server-v2 against the server, by strategy.

old: engine `test-server`, the rim crowd of bin/server_profile (101 teams,
     aggression 0.3) - the setup of hybrid_league.
new: engine `test-server-v2`, rival population `calibration/server-v2.json`
     (or the built-in `server-v2`), 250 teams.
Each strategy plays 2 seats per match, all strategies in the same match, on
MAPS maps. Server references are whole rounds played by one strategy (site
scoreboard); which rounds were used for fitting is stated per row.

Usage: python3 validate.py [POPULATION]   -> validation/summary.json + table
"""
import json, os, subprocess, sys, statistics as st
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
ARENA = os.path.join(HERE, '..', '..', 'target', 'release', 'arena')
MAPS = [7001, 7002, 7003, 7004]
LINEUP = ['pack', 'ring', 'customs2', 'customs21', 'surveyor']
KEYS = ['score', 'kills', 'deaths', 'recalled', 'distance', 'evacuated', 'trap_hits', 'ball_deaths', 'rank', 'tournament_points']
# site scoreboard; split = calibration (used in fitting) or holdout
REAL = {
    'pack': {'rounds': '17', 'split': 'holdout', 'score': 27, 'kills': 37, 'deaths': 34, 'distance': 14684},
    'customs2': {'rounds': '20, 21', 'split': 'calibration', 'score': 51, 'kills': 78.5, 'deaths': 63, 'distance': 12681},
    'customs21': {'rounds': '39 (customs2 348 turns, then customs21)', 'split': 'holdout', 'score': 51, 'kills': 78, 'deaths': 64, 'distance': 12462},
    'surveyor': {'rounds': '6-14 (coin-fix)', 'split': 'holdout', 'score': 0, 'kills': 0, 'deaths': 63.6, 'distance': 4710},
}


def run(args):
    r = subprocess.run([ARENA] + args, capture_output=True, text=True, check=True)
    return json.loads(r.stdout)


def main():
    pop = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, 'calibration', 'server-v2.json')
    lineup = ','.join(LINEUP)
    jobs = {}
    for m in MAPS:
        for rot in (0,):
            jobs[('old', m)] = ['--engine', 'test-server', '--population', 'crowd', '--teams', '101', '--lineup', lineup,
                                '--copies', '2', '--map-seed', str(m)]
            jobs[('new', m)] = ['--engine', 'test-server-v2', '--population', pop, '--teams', '250', '--lineup', lineup,
                                '--copies', '2', '--map-seed', str(m)]
    with ThreadPoolExecutor(8) as ex:
        res = dict(zip(jobs, ex.map(run, jobs.values())))
    table = {}
    for model in ('old', 'new'):
        for name in LINEUP:
            rows = [s for (mdl, _), r in res.items() if mdl == model for s in r['seats'] if s['strategy'] == name]
            table[(model, name)] = {k: st.mean(s[k] for s in rows) for k in KEYS}
            table[(model, name)]['n'] = len(rows)
            table[(model, name)]['score_sd'] = st.pstdev(s['score'] for s in rows)
    os.makedirs(os.path.join(HERE, 'validation'), exist_ok=True)
    out = {f'{m}/{n}': v for (m, n), v in table.items()}
    out['real'] = REAL
    out['population'] = pop
    out['maps'] = MAPS
    json.dump(out, open(os.path.join(HERE, 'validation', 'summary.json'), 'w'), indent=1)
    print('| strategy | metric | server | old model | test-server-v2 | old err | v2 err |')
    print('|---|---|---|---|---|---|---|')
    for name in LINEUP:
        for k in ('score', 'kills', 'deaths', 'distance'):
            o, n = table[('old', name)][k], table[('new', name)][k]
            rv = REAL.get(name, {}).get(k)
            err = lambda x: '' if rv is None or rv == 0 else f'{(x - rv) / rv * 100:+.0f}%'
            print(f"| {name} | {k} | {'' if rv is None else rv} | {o:.1f} | {n:.1f} | {err(o)} | {err(n)} |")
    print()
    print('ranking by mean score: old', sorted(LINEUP, key=lambda s: -table[('old', s)]['score']),
          ' new', sorted(LINEUP, key=lambda s: -table[('new', s)]['score']))


if __name__ == '__main__':
    main()

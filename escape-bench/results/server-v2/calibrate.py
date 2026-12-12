"""Calibrate the rival population of test-server-v2 against the server.

Targets (calibration split, whole rounds):
  * scoreboard rounds 20 and 21 (site/stats-*.json): per-team distributions of
    kills, deaths, distance, trap hits, ball deaths and game score of all
    active teams (distance > 0);
  * our journal of the PvP rounds (journal-stats/opponents.json, rounds
    18526-18530): what our squads saw of their enemies.
Our own team's result is NOT in the loss: it is the check (validate.py).
Held out: round 39 and rounds 30-38 (scoreboard), round 39 journal.

Usage:
  python3 calibrate.py targets                  # print the targets
  python3 calibrate.py run CAND.json [...]      # evaluate candidate profiles
Each candidate is a rivals::Profile JSON. Results go to calibration/<name>.json.
"""
import json, glob, os, subprocess, sys, statistics as st
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
BENCH = os.path.abspath(os.path.join(HERE, '..', '..'))
ARENA = os.path.join(BENCH, 'target', 'release', 'arena')
CAL_ROUNDS = [20, 21]
HOLD_ROUNDS = [39] + list(range(30, 39))
MAPS = [9410, 9411, 9412]
KEYS = ['kills', 'deaths', 'distance', 'trap_hits', 'ball_deaths', 'score']
SITE_KEY = {'kills': 'kills', 'deaths': 'deaths', 'distance': 'distanceTraveled', 'trap_hits': 'trapHits',
            'ball_deaths': 'ballDeaths', 'score': 'points'}
QS = [0.1, 0.25, 0.5, 0.75, 0.9]
# journal targets, PvP rounds 18526-18530 (journal-stats/summary.md)
VIEW = {'enemies_per_frame': 4.49, 'hp100_share': 0.59, 'hp_le50_share': 0.23, 'cooldown_share': 0.249,
        'immune_share': 0.139, 'still_share': 0.23}


def quant(xs, q):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(round(q * (len(xs) - 1))))]


def site_rounds():
    f = sorted(glob.glob(os.path.join(HERE, 'site', 'stats-*.json')))[-1]
    j = json.load(open(f))
    return sorted(j['realms'].values(), key=lambda v: v['startedAt'])


def site_dist(rounds):
    R = site_rounds()
    out = {}
    for k in KEYS:
        xs = []
        for rn in rounds:
            for p in R[rn - 1]['players']:
                c = p['counters']
                if c.get('distanceTraveled', 0) > 0:
                    xs.append(c.get(SITE_KEY[k], 0))
        out[k] = {'mean': st.mean(xs), **{f'q{int(q*100)}': quant(xs, q) for q in QS}}
    return out


def run_arena(args):
    r = subprocess.run([ARENA] + args, capture_output=True, text=True, check=True)
    return json.loads(r.stdout)


def evaluate(cand_path, maps=MAPS, lineup='customs2,customs21', copies=1, teams=250):
    jobs = [['--population', cand_path, '--map-seed', str(m), '--rival-seed', str(m + 1), '--lineup', lineup,
             '--copies', str(copies), '--teams', str(teams), '--dump-field'] for m in maps]
    with ThreadPoolExecutor(max_workers=len(jobs)) as ex:
        res = list(ex.map(run_arena, jobs))
    rivals = {k: [] for k in KEYS}
    for r in res:
        k_seats = len(r['seats']) + len(r['field'])
        for t in r['all_teams'][k_seats:]:
            for k in KEYS:
                rivals[k].append(t[k])
    sim = {k: {'mean': st.mean(v), **{f'q{int(q*100)}': quant(v, q) for q in QS}} for k, v in rivals.items()}
    view = {k: st.mean(r['view'][k] for r in res if r['view'][k] is not None) for k in VIEW}
    view['enemy_hp_lost_per_100_mouse_turns'] = st.mean(r['view']['enemy_hp_lost_per_100_mouse_turns'] for r in res)
    seats = [s for r in res for s in r['seats']]
    ours = {k: st.mean(s[k] for s in seats) for k in ['score', 'kills', 'deaths', 'recalled', 'penalties', 'distance', 'attacks', 'successful_hits']}
    return sim, view, ours, res


def loss(sim, view, target):
    import math
    parts = {}
    for k in KEYS:
        scale = {'distance': 500, 'kills': 3, 'deaths': 3, 'trap_hits': 5, 'ball_deaths': 1, 'score': 3}[k]
        e = 0
        for q in ['q25', 'q50', 'q75', 'q90', 'mean']:
            e += abs(math.log((sim[k][q] + scale) / (target[k][q] + scale)))
        parts[k] = e / 5
    for k, v in VIEW.items():
        parts['view.' + k] = abs(math.log((view[k] + 0.02) / (v + 0.02)))
    return sum(parts.values()), parts


def main():
    cmd = sys.argv[1]
    target = site_dist(CAL_ROUNDS)
    if cmd == 'targets':
        print(json.dumps({'calibration': target, 'holdout': site_dist(HOLD_ROUNDS), 'view': VIEW}, indent=1))
        return
    os.makedirs(os.path.join(HERE, 'calibration'), exist_ok=True)
    for cand in sys.argv[2:]:
        sim, view, ours, _ = evaluate(cand)
        L, parts = loss(sim, view, target)
        name = os.path.splitext(os.path.basename(cand))[0]
        out = {'candidate': cand, 'loss': L, 'parts': parts, 'sim': sim, 'target': target, 'view': view, 'ours': ours}
        json.dump(out, open(os.path.join(HERE, 'calibration', name + '.json'), 'w'), indent=1)
        print(f'{name}: loss {L:.3f}')
        for k in KEYS:
            print(f"  {k:12} sim q25/50/75/90 mean {[sim[k][q] for q in ['q25','q50','q75','q90']]} {sim[k]['mean']:.1f}   "
                  f"site {[target[k][q] for q in ['q25','q50','q75','q90']]} {target[k]['mean']:.1f}")
        print('  view', {k: round(v, 3) for k, v in view.items()})
        print('  ours (check, not fitted)', {k: round(v, 1) for k, v in ours.items()})


if __name__ == '__main__':
    main()

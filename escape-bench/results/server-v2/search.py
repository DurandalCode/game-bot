"""Random local search over rival-population knobs (calibration rounds only).

Loss = calibrate.loss (scoreboard distributions of rounds 20-21 + journal view
of the PvP rounds 18526-18530) + 2 x |log| error of enemies seen per frame
+ OUR result in rounds 20-21 (Customs 2: kills 78.5, deaths 63, recalls 35.5
from the journal) with weight W_OURS (env, default 2).
Our own rounds 20-21 belong to the calibration split; round 39 and 30-38 are
held out (validate.py). Usage: python3 search.py START.json N_ITER OUT_PREFIX
"""
import json, math, os, random, sys, copy
from concurrent.futures import ThreadPoolExecutor
import calibrate as C
W_OURS = float(os.environ.get('W_OURS', '2'))

OURS = {'kills': 78.5, 'deaths': 63.0, 'recalled': 35.5}
KNOBS = {  # name: (lo, hi, step)
    'eagerness': (0.3, 4.0, 0.25), 'retreat': (0.0, 3.0, 0.3), 'chase': (0.2, 3.0, 0.2),
    'band_depth': (15, 80, 8), 'deep_share': (0.0, 0.9, 0.12), 'deep_depth': (60, 250, 30),
    'front': (0.0, 1.0, 0.15), 'opportunist': (0.0, 0.8, 0.1), 'late_join': (0.0, 0.5, 0.06),
    'late_until': (200, 850, 120),
}
GROUPS = {'passive': ['afk', 'partial', 'wanderer'], 'roam': ['scout', 'collector', 'evacuator'],
          'fight': ['hunter', 'ring-patrol', 'wounded-chaser', 'finisher', 'pvp-group', 'hybrid']}


def total(cand_path):
    sim, view, ours, _ = C.evaluate(cand_path, lineup='customs2', copies=2)
    L, parts = C.loss(sim, view, TARGET)
    parts['density2'] = 2 * abs(math.log(view['enemies_per_frame'] / C.VIEW['enemies_per_frame']))
    # hp our mice lose to enemy hits per 100 mouse-turns, rounds 20-21 journal
    # (205 and 215 for all losses; traps and balls do not touch Customs 2)
    parts['ours.damage'] = W_OURS * abs(math.log(view['enemy_hp_lost_per_100_mouse_turns'] / 210.0))
    for k in OURS:
        parts['ours.' + k] = W_OURS * abs(math.log(max(ours[k], 1) / OURS[k]))
    return sum(parts.values()), parts, sim, view, ours


def mutate(p, rng):
    q = copy.deepcopy(p)
    for _ in range(rng.choice([1, 2, 3])):
        if rng.random() < 0.3:
            g = rng.choice(list(GROUPS))
            f = math.exp(rng.gauss(0, 0.3))
            for s in q['mix']:
                if s['kind'] in GROUPS[g]:
                    s['weight'] *= f
        elif rng.random() < 0.15:
            s = rng.choice(q['mix'])
            lo, hi = s['skill']
            d = rng.gauss(0, 0.1)
            s['skill'] = [min(1, max(0, lo + d)), min(1, max(0, hi + d))]
        else:
            k = rng.choice(list(KNOBS))
            lo, hi, st = KNOBS[k]
            v = q['tuning'][k] + rng.gauss(0, st)
            v = min(hi, max(lo, v))
            q['tuning'][k] = int(round(v)) if isinstance(KNOBS[k][0], int) else round(v, 3)
    return q


def main():
    global TARGET
    TARGET = C.site_dist(C.CAL_ROUNDS)
    start, n, prefix = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    d = os.path.join(C.HERE, 'calibration', 'search')
    os.makedirs(d, exist_ok=True)
    rng = random.Random(7)
    best = json.load(open(start))
    bp = os.path.join(d, f'{prefix}-best.json')
    json.dump(best, open(bp, 'w'), indent=1)
    bl, bparts, *_ = total(bp)
    log = open(os.path.join(d, f'{prefix}-log.jsonl'), 'a')
    print('start', round(bl, 3), flush=True)
    it = 0
    while it < n:
        cands = [mutate(best, rng) for _ in range(4)]
        paths = []
        for j, c in enumerate(cands):
            c['name'] = f'{prefix}-{it + j}'
            pth = os.path.join(d, f'{prefix}-cand{j}.json')
            json.dump(c, open(pth, 'w'), indent=1)
            paths.append(pth)
        with ThreadPoolExecutor(4) as ex:
            res = list(ex.map(total, paths))
        for c, (L, parts, sim, view, ours) in zip(cands, res):
            log.write(json.dumps({'it': it, 'loss': L, 'parts': parts, 'tuning': c['tuning'], 'ours': ours,
                                  'view': view}) + '\n')
            if L < bl:
                bl, best, bparts = L, c, parts
                json.dump(best, open(bp, 'w'), indent=1)
        log.flush()
        it += 4
        print(it, 'best', round(bl, 3), {k: round(v, 2) for k, v in bparts.items() if v > 0.15}, flush=True)


if __name__ == '__main__':
    main()

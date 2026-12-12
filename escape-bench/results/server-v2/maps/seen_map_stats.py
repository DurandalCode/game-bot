"""Map statistics of what our seat saw in a simulated match (arena --seen-dump),
in the definitions of journal-stats/journal_stats.py, set beside the server's.
Usage: python3 seen_map_stats.py SEEN.json [...]
"""
import json, math, sys, collections

REAL = {  # journal-stats/summary.md, all rounds pooled
    'rim': dict(wall=0.20347, dead=2e-05, corr=0.08794, junc=0.91204, open2=0.69943, coins=2.405, cheese=7.884, traps=0.535, bags=7.617),
    'mid': dict(wall=0.31013, dead=0.0, corr=0.06618, junc=0.93382, open2=0.51694, coins=10.795, cheese=21.263, traps=91.593, bags=17.664),
    'inner': dict(wall=0.33663, dead=0.0, corr=0.07326, junc=0.92674, open2=0.49227, coins=5.727, cheese=17.182, traps=148.912, bags=22.91),
}


def band(p, w):
    c = (w - 1) / 2.0
    r = math.hypot(p[0] - c, p[1] - c)
    half = w / 2.0
    return 'rim' if r >= 0.935 * half else 'mid' if r >= 0.85 * half else 'inner'


def stats(paths):
    acc = collections.defaultdict(collections.Counter)
    for path in paths:
        d = json.load(open(path))
        w = d['size']
        wall = set(map(tuple, d['walls']))
        walk = set(map(tuple, d['cells'])) - wall
        known = walk | wall
        for p in walk:
            b = band(p, w)
            acc[b]['walk'] += 1
            nb = [(p[0] + 1, p[1]), (p[0] - 1, p[1]), (p[0], p[1] + 1), (p[0], p[1] - 1)]
            if all(q in known for q in nb):
                acc[b]['deg%d' % sum(q in walk for q in nb)] += 1
            blk = [p, (p[0] + 1, p[1]), (p[0], p[1] + 1), (p[0] + 1, p[1] + 1)]
            if all(q in known for q in blk):
                acc[b]['b2_ok' if all(q in walk for q in blk) else 'b2_no'] += 1
        for p in wall:
            b = band(p, w)
            acc[b]['wall'] += 1
            blk = [p, (p[0] + 1, p[1]), (p[0], p[1] + 1), (p[0] + 1, p[1] + 1)]
            if all(q in known for q in blk):
                acc[b]['b2_no'] += 1
        for name in ('coins', 'cheese', 'traps', 'bags'):
            for p in d[name]:
                acc[band(p, w)]['res_' + name] += 1
    out = {}
    for b, c in acc.items():
        degs = sum(c['deg%d' % k] for k in range(5)) or 1
        out[b] = dict(
            walk=c['walk'], wall=c['wall'] / max(1, c['wall'] + c['walk']),
            dead=c['deg1'] / degs, corr=c['deg2'] / degs, junc=(c['deg3'] + c['deg4']) / degs,
            open2=c['b2_ok'] / max(1, c['b2_ok'] + c['b2_no']),
            **{n: 1e4 * c['res_' + n] / max(1, c['walk']) for n in ('coins', 'cheese', 'traps', 'bags')})
    return out


if __name__ == '__main__':
    s = stats(sys.argv[1:])
    rows = []
    for b in ('rim', 'mid', 'inner'):
        if b not in s:
            continue
        print(f"{b}: seen walkable {s[b]['walk']}")
        for k, v in REAL[b].items():
            print(f"  {k:6} sim {s[b][k]:9.4f}   server {v:9.4f}")
    json.dump(s, open(sys.argv[1].replace('.json', '.stats.json'), 'w'), indent=1)

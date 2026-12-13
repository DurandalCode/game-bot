"""Анализируются только интервалы и категории ответа. Запуск из корня проекта."""
from pathlib import Path
import collections as co
import csv
import json
import statistics as st

DIR = Path(__file__).resolve().parent
JOURNAL = Path('.game-bot/surveyor-test/matches/datsescape-surveyor-test.raw.jsonl')
ROUNDS = {'18560-230905': (51, 898), '18561-68a7eb': (52, 899), '18562-d36d9e': (53, 898)}
SPACING = 350
TICK = 1500


def read():
    gets, posts = co.defaultdict(dict), co.defaultdict(dict)
    for line in JOURNAL.open(encoding='utf8'):
        if not line.endswith('\n') or not any(r in line for r in ROUNDS):
            continue
        d = json.loads(line)
        path = d.get('path')
        if path == '/api/arena' and d['status'] == 200:
            a = json.loads(d['response'])
            if a.get('roundId') not in ROUNDS or 'turnNo' not in a:
                continue
            r, end = ROUNDS[a['roundId']]
            t = a['turnNo']
            if 1 <= t <= end:
                gets[r][t] = None if t in gets[r] else (
                    float(d['ts'])*1000, d['elapsed_ms'], a['nextTurnIn']*1000)
        elif path == '/api/move' and d['request']:
            a = json.loads(d['request'])
            if a.get('roundId') not in ROUNDS:
                continue
            r, end = ROUNDS[a['roundId']]
            t = a['turnNo']
            if not 1 <= t <= end:
                continue
            reply = json.loads(d['response']) if d['status'] == 200 else {}
            if not reply:
                state = 'unknown'
            elif reply.get('code') == 0 and not reply.get('errors'):
                state = 'accepted'
            elif all(w in str(reply.get('errors')).lower() for w in ('turn', 'current')):
                state = 'late'
            else:
                state = 'other'
            posts[r][t] = None if t in posts[r] else (
                float(d['ts'])*1000, d['elapsed_ms'], state)
    return gets, posts


def pairs(g, p):
    for t, cur in sorted(g.items()):
        if not cur or not g.get(t-1) or (t in p and not p[t]) or (t-1 in p and not p[t-1]):
            continue
        x, y, z = cur
        a, b, c = g[t-1]
        prev = p.get(t-1)
        # За прошлый цикл уже заплачено. Не меняем ни его результат,
        # ни длительность. Оставляем ещё 3 мс после окончания обмена.
        ready = max(a+b, prev[0]+max(prev[1], SPACING) if prev else a+SPACING)
        slack = max(0, min(c, a+b+c-ready-3))
        row = dict(delta=x-a, gap=x-a-c, excess=x-a-c-b, prev_get=b, get=y,
                   next_turn=z, slack=slack, status='no_post')
        if p.get(t):
            s, n, k = p[t]
            row.update(status=k, process=s-x-y, post=n, cycle=s+n-x, margin=z-(s-x-y)-n)
        yield row


def summary(r, p, data):
    for status in ('accepted', 'late', 'unknown', 'no_post', 'other'):
        rows = [h for h in data if h['status'] == status]
        if not rows:
            continue
        total = sum(v[2] == status for v in p.values() if v) if status != 'no_post' else ''
        for key in ('delta', 'gap', 'excess', 'prev_get', 'get', 'next_turn', 'process', 'post',
                    'cycle', 'margin'):
            v = sorted(row[key] for row in rows if key in row)
            if v:
                q = st.quantiles(v, n=100, method='inclusive') if len(v)>1 else v*99
                yield [r, status, total, len(v), key, *(round(q[i-1], 2) for i in (5,25,50,75,95))]


def bands(r, data):
    for metric, cuts in [('gap', [550,650,750]), ('excess', [1,5,20]),
                         ('delta', [1450,1550]), ('get', [550,650,750])]:
        for low, high in zip([-float('inf'), *cuts], [*cuts, float('inf')]):
            counts = co.Counter(h['status'] for h in data if h['status'] != 'no_post'
                                and low <= h[metric] < high)
            n = sum(counts.values())
            if n:
                yield [r, metric, low, high, n, counts['accepted'], counts['late'], counts['unknown'],
                       round(100*counts['late']/n, 2)]


def sensitivity(r, data):
    for cap in (100, 150, 200, 250):
        for status in ('all_gets', 'accepted', 'late', 'unknown'):
            rows = [h for h in data if status == 'all_gets' or h['status'] == status]
            if not rows:
                continue
            lead = [min(cap, h['prev_get']/2, h['slack']) for h in rows]
            early = sum(h['next_turn'] <= TICK < h['next_turn']+l for h,l in zip(rows,lead))
            outlier = sum(h['next_turn'] > TICK for h in rows)
            cols = []
            for limit in (0,100,150,200):
                no_slack = [h['margin']+l for h,l in zip(rows,lead)
                            if 'margin' in h and h['margin'] <= limit]
                cols.extend([len(no_slack), sum(v > limit for v in no_slack)])
            yield [r, status, cap, len(rows), round(st.mean(lead), 2), round(st.median(lead), 2),
                   sum(v == cap for v in lead), outlier, early, *cols]


def save(name, header, rows):
    with (DIR / name).open('w', encoding='utf8', newline='') as stream:
        writer = csv.writer(stream, lineterminator='\n')
        writer.writerow(header.split())
        writer.writerows(rows)


if __name__ == '__main__':
    gets, posts = read()
    data = {r: list(pairs(gets[r], posts[r])) for r, _ in ROUNDS.values()}
    save('durations.csv', 'round status posts pairs metric p05 p25 p50 p75 p95',
         (v for r, rows in data.items() for v in summary(r, posts[r], rows)))
    save('bands.csv', 'round metric from_incl to_excl posts accepted late unknown late_pct',
         (v for r, rows in data.items() for v in bands(r, rows)))
    save('lead.csv', 'round status cap_ms pairs mean_ms median_ms full_shift already_gt1500 '
         'cross_1500 le0 above0 le100 above100 le150 above150 le200 above200',
         (v for r, rows in data.items() for v in sensitivity(r, rows)))

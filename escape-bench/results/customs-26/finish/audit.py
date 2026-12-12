"""Воспроизведение из корня проекта. Только агрегаты, без вывода идентификаторов мышей."""
import collections as co
import csv
import json
from pathlib import Path

DIR = Path(__file__).resolve().parent
SOURCE = Path('.game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl')
ROUNDS = {
    '18558-993201': (49, 'customs24', 898),
    '18559-03e935': (50, 'customs24', 899),
    '18560-230905': (51, 'customs25', 520),
}
D = {'right': (1, 0), 'left': (-1, 0), 'up': (0, -1), 'down': (0, 1)}


def read_frames():
    out = co.defaultdict(dict)
    policy = None
    with SOURCE.open(encoding='utf8') as stream:
        for line in stream:
            if not line.endswith('\n'):
                continue
            d = json.loads(line)
            if d.get('event') in ('match_started', 'resumed'):
                policy = d['policy']
            if d.get('event') != 'turn':
                continue
            a = d['observation']
            if a['roundId'] not in ROUNDS:
                continue
            r, p, end = ROUNDS[a['roundId']]
            t = a['turnNo']
            if policy != p or t > end:
                continue
            action = None
            if d['submission'] == 'accepted':
                action = json.loads(d['action'])
            if d['submission'] == 'skipped_wait':
                action = {}
            out[r][t] = None if t in out[r] else (a, action)
    return out


def indexed(a, k):
    return {m['id']: m for m in a.get(k, [])}


def dist(a, b):
    return sum(abs(x-y) for x, y in zip(a, b))


def damage(face, enemy):
    dot = sum(x*y for x, y in zip(D[face], D[enemy['facing']]))
    return {1: 50, -1: 20, 0: 30}[dot]


def hp_left(a, e, orders):
    own = indexed(a, 'mice')
    hits = [o for o in orders if o.get('target') == e['id']]
    return e['hp'] - sum(damage(own[o['id']]['facing'], e) for o in hits[int(bool(e['equipment']['armor'])):])


def plans(a, cmd, e):
    """Базовая дальность без усилений. Геометрия на старом месте цели."""
    own = indexed(a, 'mice')
    orders = {o['id']: o for o in cmd['mice']}
    busy = {tuple(x['position']) for x in a['mice'] + a['enemy']}
    busy.update(tuple(o['path'][-2]) for o in orders.values() if o.get('target') and len(o['path'])>1)
    near = False
    best = 0
    x, y = e['position']
    for i, m in own.items():
        o = orders.get(i, {})
        if o.get('target') or m['dashCooldown'] > 1 or dist(e['position'], m['position']) > 16:
            continue
        near = True
        path = o.get('path')
        if not path:
            continue
        q = path[-1]
        prev = path[-2] if len(path)>1 else m['position']
        step = q[0]-prev[0], q[1]-prev[1]
        end = x-step[0], y-step[1]
        if (x-q[0])*step[0]+(y-q[1])*step[1] < 0 or dist(q, end)>8 or end in busy:
            continue
        face = next(k for k, s in D.items() if s == step)
        best = max(best, damage(face, e))
    return near, best


def audit(frames):
    count = co.Counter()
    for t, frame in frames.items():
        if not frame or not frames.get(t+1):
            continue
        a, cmd = frame
        b, next_cmd = frames[t+1]
        if not cmd:
            continue
        res = {v['mouseId']: v for v in b.get('moves', [])}
        if len(res) != len(b.get('moves', [])):
            continue
        targets = co.defaultdict(list)
        for o in cmd.get('mice', []):
            if o.get('target'):
                targets[o['target']].append(o)
        for i, orders in targets.items():
            if not all(res.get(o['id'], {}).get('action')=='dash'
                       and res[o['id']].get('requested', 0)==len(o['path'])-1 for o in orders):
                continue
            e = indexed(a, 'enemy')[i]
            z = indexed(b, 'enemy').get(i)
            hp = hp_left(a, e, orders)
            count['episodes'] += 1
            near, best = plans(a, cmd, e)
            if hp<=0:
                count['pred_dead'] += 1
                count['dead_still_visible'] += int(z is not None)
                count['dead_helper_near'] += int(near)
                continue
            if hp>50:
                continue
            count['pred_weak'] += 1
            count['cross50'] += int(e['hp']>50)
            count['pred_weak_seen'] += int(z is not None)
            count['pred_weak_seen_weak'] += int(z is not None and 1<=z['hp']<=50)
            count['new_lethal_angle'] += int(hp<=best<e['hp'])
            if not z or not 1<=z['hp']<=50 or next_cmd is None:
                continue
            repeat = any(k.get('target')==i for k in next_cmd.get('mice', []))
            lethal = hp_left(b, z, next_cmd.get('mice', []))<=0
            kind = 'plan' if best else 'near' if near else 'far'
            count[kind] += 1
            count[kind+'_repeat'] += int(repeat)
            count[kind+'_lethal'] += int(lethal)
    return count


if __name__ == '__main__':
    data = {n: audit(fs) for n, fs in read_frames().items()}
    keys = sorted(set().union(*data.values()))
    with (DIR/'episodes.csv').open('w', encoding='utf8', newline='') as stream:
        w = csv.writer(stream)
        w.writerow(['round', 'policy', 'cut', *keys])
        for r, p, end in ROUNDS.values():
            w.writerow([r, p, end, *(data[r][k] for k in keys)])

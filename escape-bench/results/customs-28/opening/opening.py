"""Пересчёт из корня проекта только по игровым кадрам 53-го раунда."""
import collections as co
import csv
from pathlib import Path
import sys

DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(DIR.parents[1] / 'customs-27' / 'finish'))
import audit as source
from audit import attacks, damage, distance, index, possible, valid

source.ROUNDS = {'18562-d36d9e': (53, 'customs26', 2, 550)}
DELTAS = {f: source.D[f] for f in ('up', 'right', 'down', 'left')}


def clear(a, b, floor):
    # customs_survival24::clear
    x, y = a
    u, v = b
    nx, ny = abs(u-x), abs(v-y)
    sx, sy = (u>x)-(u<x), (v>y)-(v<y)
    ix = iy = 0
    while (x, y) != (u, v):
        i, j = (2*ix+1)*ny, (2*iy+1)*nx
        if (i == j and (x+sx,y+sy) != (u,v)
                and (x+sx,y) not in floor and (x,y+sy) not in floor):
            return False
        if i <= j:
            x += sx
            ix += 1
        if j <= i:
            y += sy
            iy += 1
        if (x,y) != (u,v) and (x,y) not in floor:
            return False
    return True


def backup(a, cmd, e, attacker, m):
    # Не менять другие команды, резервировать позиции и все завершения.
    busy = {tuple(x['position']) for x in a['mice'] + a['enemy']}
    floor = set(map(tuple, a['cells']))
    start = tuple(m['position'])
    for o in cmd['mice']:
        if o['id'] != m['id'] and o.get('path'):
            if not o.get('target'):
                busy.add(tuple(o['path'][-1]))
            elif len(o['path']) > 1:
                busy.add(tuple(o['path'][-2]))
    busy.discard(start)
    free = floor - busy
    free.add(start)
    parent = {start: start}
    todo = co.deque([(start, 0)])
    # Заранее неизвестно, повернётся ли цель. Требуем достаточного
    # суммарного урона при каждой возможной ориентации цели.
    out = []
    original = next(o['path'][-1] for o in cmd['mice'] if o['id'] == m['id'])
    while todo:
        p, d = todo.popleft()
        if d >= m['speed']:
            continue
        for facing, (dx, dy) in DELTAS.items():
            n = p[0]+dx, p[1]+dy
            if n not in floor:
                continue
            if n not in parent:
                parent[n] = p
                todo.append((n, d+1))
            if n == parent[p] or n in busy or n == start or facing == attacker['facing']:
                continue
            probe = dict(m, position=n, facing=facing)
            if not clear(n, tuple(e['position']), free) or not possible(probe, e, floor, busy):
                continue
            worst = min(damage(attacker, dict(e, facing=f)) + damage(probe, dict(e, facing=f))
                        for f in DELTAS)
            if worst >= e['hp']:
                out.append((worst, probe))
    out.sort(key=lambda pair: (-pair[0],distance(pair[1]['position'],original)))
    return [probe for _,probe in out]


def evaluate(frames):
    count = co.Counter()
    for t, frame in sorted(frames.items()):
        if not frame or not frames.get(t+1):
            continue
        a, cmd = frame
        b, c2 = frames[t+1]
        if not cmd or cmd.get('recall') or not valid(cmd, b):
            continue
        own, en = index(a, 'mice'), index(a, 'enemy')
        live, after = index(b, 'mice'), index(b, 'enemy')
        orders = {o['id']: o['target'] for o in attacks(cmd)}
        moves = {o['id'] for o in cmd['mice'] if o.get('path') and not o.get('target')}
        for i, x in orders.items():
            if list(orders.values()).count(x) != 1:
                continue
            m, e = own[i], en[x]
            if not (20 < e['hp'] <= damage(m, e)) or e['equipment']['armor']:
                continue
            z = after.get(x)
            fixed = z and z['position'] == e['position'] and z['facing'] != e['facing']
            repeat = bool(c2 and any(o['target'] == x for o in attacks(c2)))
            helpers = [u for j,u in own.items() if j in moves and u['dashCooldown'] <= 1
                       and distance(u['position'], e['position']) <= u['speed'] + 9
                            + 2*bool(u['equipment']['boots']) + 3*bool(u['pocket']['cheese'])]
            plans = [(u, backup(a, cmd, e, m, u)) for u in helpers]
            plans = [(u, paths) for u, paths in plans if paths]
            plans.sort(key=lambda pair: distance(pair[0]['position'], e['position']))
            for group in ('all', 'cd' if e['dashCooldown'] else 'ready'):
                def add(key, flag=True):
                    count[group+'_'+key] += int(bool(flag))
                add('orders')
                add('seen', z)
                add('changed_facing', fixed)
                add('near', helpers)
                add('prepared', plans)
                if not fixed:
                    continue
                add('hp_down', z['hp'] < e['hp'])
                add('changed_near', helpers)
                add('repeat', repeat)
                if not plans:
                    continue
                add('changed_prepared')
                add('repeat_prepared', repeat)
                add('next_none', c2 is None)
                if repeat or c2 is None:
                    continue
                u, paths = plans[0]
                add('lost', u['id'] not in live)
                if u['id'] not in live or live[u['id']]['dashCooldown']:
                    continue
                add('live_ready')
                floor = set(map(tuple, b.get('cells', [])))
                busy = {tuple(h['position']) for h in list(live.values())+list(after.values())}
                busy.discard(tuple(live[u['id']]['position']))
                now = live[u['id']]
                add('actual_possible', u['id'] in z['seenBy'] and possible(now, z, floor, busy))
                # Проверка после выбора — только диагностика, не входит в правило.
                def plausible(p):
                    return (p['position'] in floor-busy
                            and clear(p['position'], tuple(z['position']), floor-busy)
                            and possible(p, z, floor, busy) and damage(p, z) >= z['hp'])

                add('possible_any', any(map(plausible, paths)))
                feasible = plausible(paths[0])
                add('missed', feasible)
                add('competing', feasible and any(o['id'] == u['id'] for o in attacks(c2)))
    return count


if __name__ == '__main__':
    frames = source.read()[53]
    old = source.audit(frames)
    stats = evaluate(frames)
    stats['accepted'] = sum(bool(frame and frame[1]) for frame in frames.values())
    stats['recalls'] = sum(bool(frame and frame[1] and frame[1].get('recall')) for frame in frames.values())
    for k in ('frames', 'adjacent', 'accepted_pairs', 'dashes', 'free', 'free_immune_only',
              'extra', 'extra_weak', 'extra_lethal', 'nominal', 'future_known', 'later_damage',
              'later_hit_order', 'later_stronger', 'later_solo_lethal'):
        stats[k] = old[k]
    with (DIR / 'opening.csv').open('w', encoding='utf8', newline='') as stream:
        writer = csv.writer(stream)
        writer.writerow(['round', 'policy', 'first', 'last', 'metric', 'count'])
        for key in sorted(stats):
            writer.writerow([53, 'customs26', 2, 550, key, stats[key]])

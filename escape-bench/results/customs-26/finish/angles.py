"""Срез для проверки последнего шага A→B→A. Нужен локальный журнал ПК."""
import collections as co
import csv
import json

from audit import D, DIR, SOURCE, dist, indexed

ROUNDS = {
    '18558-993201': (49, 'customs24', 898),
    '18559-03e935': (50, 'customs24', 899),
    '18560-230905': (51, 'customs25', 700),
}
DIRECTIONS = [D[k] for k in ('up', 'right', 'down', 'left')]


def read():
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
            if policy != p or not 1 <= t <= end:
                continue
            action = json.loads(d['action']) if d['submission'] == 'accepted' else None
            out[r][t] = None if t in out[r] else (a, action)
    return out


def clear(a, b, floor):
    # Та же проверка отрезка между центрами, что в customs_survival24::clear.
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


def direction(a, b):
    return b[0]-a[0], b[1]-a[1]


def recorded(c, a, cmd, nxt, free):
    own = indexed(a, 'mice')
    if cmd and nxt:
        results = {x['mouseId']: x for x in nxt[0].get('moves', [])}
        for o in cmd.get('mice', []):
            z = results.get(o['id'])
            if not z or o.get('target'):
                continue
            if o.get('facing') and z.get('action') == 'turn':
                c['turn'] += 1
                c['turn_ok'] += int(z.get('facing') == o['facing'] and z.get('completed', False))
            if o.get('path') and z.get('action') == 'move' and z.get('completed') and z.get('alive'):
                path = [own[o['id']]['position']] + o['path']
                c['moves'] += 1
                c['facing_match'] += direction(path[-2], path[-1]) == D[z['facing']]
                c['our_retrace'] += any(x == y for x,y in zip(path, path[2:]))
    for e in a.get('enemy', []):
        steps = e.get('walked') or []
        if len(steps) >= 3:
            c['walked'] += 1
            if steps[-1] == steps[-3] and dist(steps[-1],steps[-2]) == 1:
                c['retrace_final'] += 1
                c['retrace_facing'] += D[e['facing']] == direction(steps[-2], steps[-1])
                c['retrace_not_cd3'] += e['dashCooldown'] != 3
        for i,m in own.items():
            seen = i in e['seenBy']
            p, q = m['position'], e['position']
            distance = dist(p,q)
            dot = sum(x*y for x,y in zip(direction(p,q), D[m['facing']]))
            if seen:
                c['seen'] += 1
                c['beyond9'] += distance > 9
                c['beyond16'] += distance > 16
                c['max_distance'] = max(c['max_distance'], distance)
                c['side'] += dot == 0
                c['behind'] += dot < 0
            if dot >= 0 and distance <= 9:
                line = clear(p,q,free)
                c['clear9'] += line
                c['clear9_seen'] += line and seen
                c['seen9'] += seen
                c['not_clear_seen9'] += seen and not line


def options(m, floor, busy, enemies, traps):
    p = tuple(m['position'])
    speed = m['speed']
    reach = 8 + 2*bool(m['equipment']['boots']) + 3*bool(m['pocket']['cheese'])
    prey = [e for e in enemies if e['immunityTurns'] <= 1 and not e['equipment']['armor']
            and dist(e['position'],p) <= speed+reach+1]
    if not prey:
        return None
    free = (floor-busy) | {p}
    best = [0,0,0]
    parent = {p:p}
    todo = co.deque([(p,0)])
    while todo:
        q, d = todo.popleft()
        if d >= speed:
            continue
        for step in DIRECTIONS:
            n = q[0]+step[0], q[1]+step[1]
            if n not in floor:
                continue
            if n not in parent:
                parent[n] = q
                todo.append((n,d+1))
            if n in busy and n != p:
                continue
            # 0 — обычный m26-4, 1 — финальный возврат, 2 — возврат на старт.
            kind = 2 if n == p else 1 if n == parent[q] else 0
            if kind == 1 and (q not in free or q in traps or n in traps):
                continue
            for e in prey:
                x,y = e['position']
                dx,dy = x-n[0], y-n[1]
                if (dx*step[0]+dy*step[1] < 0
                        or abs(dx-step[0])+abs(dy-step[1]) > reach
                        or (x-step[0],y-step[1]) not in free
                        or not clear(n,(x,y),free)):
                    continue
                dot = sum(u*v for u,v in zip(step,D[e['facing']]))
                damage = {1:50, 0:30, -1:20}[dot]
                best[kind] = max(best[kind], damage+100*int(e['hp'] <= damage))
    return best


def audit(frames):
    c = co.Counter()
    for t, frame in frames.items():
        if not frame:
            continue
        a,cmd = frame
        c['frames'] += 1
        enemies = a.get('enemy', [])
        own = indexed(a,'mice')
        busy = {tuple(x['position']) for x in list(own.values())+enemies}
        floor = set(map(tuple,a.get('cells', [])))
        recorded(c, a, cmd, frames.get(t+1), floor-busy)
        if not cmd or not enemies:
            continue
        orders = {o['id']:o for o in cmd['mice']}
        traps = {tuple(t['position']) for t in a.get('traps', [])}
        busy.update(tuple(o['path'][-2]) for o in orders.values()
                    if o.get('target') and len(o['path'])>1)
        for mid, m in own.items():
            o = orders.get(mid,{})
            if o.get('target') or m['dashCooldown'] > 1 or not o.get('path'):
                continue
            best = options(m, floor, busy, enemies, traps)
            if not best:
                continue
            base, reverse, start = best
            c['eligible'] += 1
            c['base_possible'] += base > 0
            c['base_lethal'] += base > 100
            c['reverse_better'] += reverse > base
            c['reverse_new'] += reverse > 0 and not base
            c['reverse_new_lethal'] += reverse > 100 and base < 100
            c['start_better'] += start > base
            c['start_new_lethal'] += start > 100 and base < 100
    return c


if __name__ == '__main__':
    data = {n:audit(fs) for n,fs in read().items()}
    keys = sorted(set().union(*data.values()))
    with (DIR/'angles.csv').open('w', encoding='utf8', newline='') as stream:
        writer = csv.writer(stream)
        writer.writerow(['round','policy','cut',*keys])
        for r,p,end in ROUNDS.values():
            writer.writerow([r,p,end,*(data[r][k] for k in keys)])

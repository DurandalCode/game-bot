"""Пересчёт из корня проекта по локальному журналу. Вывод — только счётчики."""
import collections as co
import csv
import json
from pathlib import Path

SOURCE = Path('.game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl')
ROUNDS = {
    '18560-230905': (51, 'customs25', 1, 898),
    '18561-68a7eb': (52, 'customs25', 1, 899),
    '18562-d36d9e': (53, 'customs26', 2, 80),
}
D = {'up': (0, -1), 'down': (0, 1), 'left': (-1, 0), 'right': (1, 0)}


def read():
    out = co.defaultdict(dict)
    policy = None
    rotation = {}
    with SOURCE.open(encoding='utf8') as stream:
        for line in stream:
            if not line.endswith('\n'):
                continue
            j = json.loads(line)
            if j.get('event') in ('match_started', 'resumed'):
                policy = j['policy']
            if j.get('event') == 'round_policy' and j['round_id'] in ROUNDS:
                rotation[j['round_id']] = j['policy']
            if j.get('event') != 'turn':
                continue
            a = j['observation']
            rid, t = a['roundId'], a['turnNo']
            if rid not in ROUNDS:
                continue
            r, p, start, end = ROUNDS[rid]
            actual = rotation.get(rid) if policy == 'rotate26' else policy
            if actual != p or not start <= t <= end:
                continue
            cmd = json.loads(j['action']) if j['submission'] == 'accepted' else None
            if j['submission'] == 'skipped_wait':
                cmd = {}
            out[r][t] = None if t in out[r] else (a, cmd)
    return out


def index(a, field):
    return {x['id']: x for x in a.get(field, [])}


def distance(a, b):
    return abs(a[0]-b[0]) + abs(a[1]-b[1])


def damage(m, e):
    dot = sum(a*b for a, b in zip(D[m['facing']], D[e['facing']]))
    return {1: 50, -1: 20, 0: 30}[dot]


def landing(m, e):
    return tuple(x-y for x, y in zip(e['position'], D[m['facing']]))


def possible(m, e, floor, busy):
    """Геометрия hunt::route. Для реальной атаки отдельно нужен seenBy."""
    p = tuple(m['position'])
    q = tuple(e['position'])
    end = landing(m, e)
    u, v = D[m['facing']]
    reach = 8 + 2*bool(m['equipment']['boots']) + 3*bool(m['pocket']['cheese'])
    if (p != end and end in busy) or distance(p, end) > reach:
        return False
    if (q[0]-p[0])*u + (q[1]-p[1])*v < 0:
        return False
    todo = co.deque([(p, 0)])
    seen = {q, p}
    while todo:
        w, j = todo.popleft()
        if w == end:
            return True
        for a, b in D.values():
            s = (w[0]+a, w[1]+b)
            if s in floor and s not in seen and j+1+distance(s, end) <= reach:
                todo.append((s, j+1))
                seen.add(s)
    return False


def attacks(cmd):
    return [o for o in cmd.get('mice', []) if o.get('target')]


def valid(cmd, b):
    res = {v['mouseId']: v for v in b.get('moves', [])}
    if len(res) != len(b.get('moves', [])):
        return False
    return all(res.get(o['id'], {}).get('action') == 'dash'
               and res[o['id']].get('requested', 0) == len(o['path'])-1
               for o in attacks(cmd))


def future(fs, t, i):
    """Реальная заявка той же мыши за три следующих хода и её исходная цель."""
    for h in range(t+1, t+4):
        if not fs.get(h) or not fs.get(h+1):
            return None
        a, c = fs[h]
        if c is None or not valid(c, fs[h+1][0]):
            return None
        own = index(a, 'mice')
        if i not in own:
            return (0, False)
        for o in attacks(c):
            if o['id'] == i:
                e = index(a, 'enemy')[o['target']]
                dmg = 0 if e['equipment']['armor'] else damage(own[i], e)
                return dmg, dmg >= e['hp']
    return (0, False)


def retarget(c, own, en, orders, after, floor, busy, used):
    """Отдельная оценка замены цели. Исходные чужие окончания остаются заняты."""
    taken = set(orders.values())
    used = used.copy()
    for i, x in orders.items():
        m, e = own[i], en[x]
        dmg = damage(m, e)
        hp = e['hp']-dmg
        if hp <= 0 or e['dashCooldown'] or list(orders.values()).count(x) > 1:
            continue
        if not any(not w['immunityTurns'] and possible(e, w, floor, busy) for w in own.values()):
            continue
        options = []
        for y, h in en.items():
            if y in taken or h['immunityTurns'] or h['equipment']['armor']:
                continue
            if i not in h['seenBy'] or landing(m, h) in used:
                continue
            if not possible(m, h, floor, busy):
                continue
            if not h['dashCooldown'] and any(not w['immunityTurns'] and possible(h, w, floor, busy)
                                             for w in own.values()):
                continue
            alt = damage(m, h)
            if m['immunityTurns'] and alt < 50 and alt < h['hp']:
                continue
            if alt < dmg-10 or h['hp']-alt > hp+30:
                continue
            options.append((alt, alt-h['hp'], y))
        if not options:
            continue
        alt, neg, y = max(options, key=lambda row: row[:2])
        used.add(landing(m, en[y]))
        taken.add(y)
        c['switch'] += 1
        c['switch_drop'] += hp <= 50 < -neg
        c['switch_rise'] += hp > 50 >= -neg
        c['switch_orig'] += dmg
        c['switch_alt'] += alt
        c['switch_cooling'] += en[y]['dashCooldown'] > 0
        c['switch_orig_seen'] += x in after
        c['switch_orig_cd3'] += x in after and after[x]['dashCooldown'] == 3
        c['switch_alt_seen'] += y in after
        c['switch_alt_cd3'] += y in after and after[y]['dashCooldown'] == 3
        c['switch_orig_hp_drop'] += x in after and after[x]['hp'] < e['hp']
        c['switch_hp_cost'] += -neg-hp


def audit(fs):
    c = co.Counter()
    until = co.Counter()
    for t, frame in sorted(fs.items()):
        if not frame:
            continue
        c['frames'] += 1
        if not fs.get(t+1):
            continue
        c['adjacent'] += 1
        a, cmd = frame
        b, _ = fs[t+1]
        if not cmd or cmd.get('recall') or not valid(cmd, b):
            continue
        c['accepted_pairs'] += 1
        own, en, after = index(a, 'mice'), index(a, 'enemy'), index(b, 'enemy')
        orders = {o['id']: o['target'] for o in attacks(cmd)}
        c['dashes'] += len(orders)
        busy = {tuple(x['position']) for x in list(own.values())+list(en.values())}
        floor = set(map(tuple, a.get('cells', [])))
        used = {landing(own[i], en[x]) for i, x in orders.items()}
        retarget(c, own, en, orders, after, floor, busy, used)
        candidates = []
        for x, e in en.items():
            atk = [own[i] for i, h in orders.items() if h == x]
            hp = e['hp']-sum(damage(m, e) for m in atk[int(bool(e['equipment']['armor'])):])
            cool = e['dashCooldown'] > 0
            reply = not cool and any(possible(e, m, floor, busy) for m in own.values()
                                     if not m['immunityTurns'])
            group = 'cd' if cool else 'reply' if reply else 'open'
            seen = x in after
            cd3 = seen and after[x]['dashCooldown'] == 3
            if atk:
                groups = [group, 'multi' if len(atk) > 1 else 'solo']
                if len(atk) > 1 and reply:
                    groups.append('multi_reply')
                if hp <= 0:
                    groups.append('finish_'+group)
                for key in groups:
                    c[key] += 1
                    c[key+'_seen'] += seen
                    c[key+'_cd3'] += cd3
                    c[key+'_hp_drop'] += seen and after[x]['hp'] < e['hp']
            if e['immunityTurns']:
                continue
            extra = []
            for i, m in own.items():
                if i in orders or m['dashCooldown'] or i not in e['seenBy']:
                    continue
                end = landing(m, e)
                if end in used or not possible(m, e, floor, busy):
                    continue
                extra.append(m)
                if (not reply and hp > 0 and not e['equipment']['armor']
                        and 1 <= m['immunityTurns'] <= 3 and damage(m, e) < 50):
                    candidates.append((damage(m, e), hp, cool, i, x, end, bool(atk)))
            if extra:
                key = 'free' if not atk else 'over' if hp <= 0 else 'helper'
                c[key] += 1
                c[key+'_immune_only'] += all(m['immunityTurns'] for m in extra)
                c[key+'_seen'] += seen
                c[key+'_reply'] += reply
                c[key+'_cd3'] += cd3
        # Один лишний атакующий на цель, приоритет добивания, затем отката и урона.
        targets = set()
        taken = set()
        candidates.sort(key=lambda v: (v[0] >= v[1], v[2], v[0], -v[1]), reverse=True)
        for dmg, hp, cool, i, x, end, helper in candidates:
            if i in taken or x in targets or end in used or t < until[i]:
                continue
            targets.add(x)
            taken.add(i)
            used.add(end)
            until[i] = t+4
            c['extra'] += 1
            c['nominal'] += dmg
            c['extra_helper'] += helper
            c['extra_cd'] += cool
            c['extra_weak'] += hp > 50 and hp-dmg <= 50
            c['extra_lethal'] += hp <= dmg
            c['extra_seen'] += x in after
            c['extra_cd3'] += x in after and after[x]['dashCooldown'] == 3
            strict = cool or not any(possible(en[x], m, floor, busy) for m in own.values())
            c['extra_strict'] += strict
            f = future(fs, t, i)
            if f is not None:
                later, lethal = f
                c['future_known'] += 1
                c['now_damage_known'] += dmg
                c['later_damage'] += later
                c['later_hit_order'] += later > 0
                c['later_stronger'] += later > dmg
                c['later_solo_lethal'] += lethal
    return c


if __name__ == '__main__':
    data = {n: audit(fs) for n, fs in read().items()}
    keys = sorted(set().union(*data.values()))
    with Path(__file__).with_name('audit.csv').open('w', encoding='utf8', newline='') as stream:
        writer = csv.writer(stream)
        writer.writerow(['round', 'policy', 'first', 'last', *keys])
        for r, p, first, last in ROUNDS.values():
            writer.writerow([r, p, first, last, *(data[r][k] for k in keys)])

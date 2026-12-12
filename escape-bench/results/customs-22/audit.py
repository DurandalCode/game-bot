"""Аудит локальных журналов. В выходных файлах только агрегаты."""
import collections as co
import csv
import json
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent
D = {'right': (1, 0), 'left': (-1, 0), 'up': (0, -1), 'down': (0, 1)}


def rows(f):
    with open(f, encoding='utf8') as stream:
        for line in stream:
            if not line.endswith('\n'):
                return
            yield json.loads(line)


def unique(index, key, value):
    index[key] = value if key not in index else None


def unused_opportunity(a, m, cmd):
    """Консервативная геометрическая проверка для цели без приказов на неё."""
    dx, dy = D[m['facing']]
    bound = (11 if m['pocket']['cheese'] else 8) + 2*bool(m['equipment']['boots'])
    start = tuple(m['position'])
    for e in a.get('enemy', []):
        if e['immunityTurns'] or m['id'] not in e['seenBy']:
            continue
        if any(o.get('target') == e['id'] for o in cmd['mice']):
            continue
        x,y = e['position']
        end = x-dx,y-dy
        if abs(end[0]-start[0])+abs(end[1]-start[1]) > bound:
            continue
        floor = set(map(tuple,a['cells']))
        floor.difference_update(tuple(v['position']) for v in a['mice']+a['enemy'])
        for o in cmd['mice']:
            path = o.get('path',[])
            if o['id'] != m['id'] and len(path)>int('target' in o):
                floor.discard(tuple(path[-1-int('target' in o)]))
        front = {start}
        for _ in range(bound+1):
            if end in front:
                return True
            floor -= front
            front = {(x+u,y+v) for x,y in front for u,v in D.values() if (x+u,y+v) in floor}
    return False


def audit(f, stop):
    raw, seen, frames = {}, {}, {}
    counts = co.defaultdict(co.Counter)
    for d in rows(f.with_suffix('.raw.jsonl')):
        if d.get('path') == '/api/arena' and d['status'] == 200:
            a = json.loads(d['response'])
            if a.get('roundId') == stop:
                break
            if 'turnNo' in a:
                unique(seen, (a['roundId'], a['turnNo']), a)
        elif d.get('path') == '/api/move' and d.get('request'):
            cmd = json.loads(d['request'])
            resp = json.loads(d['response']) if d['status'] == 200 else {}
            key = (cmd.pop('roundId'), cmd.pop('turnNo'))
            unique(raw, key, (cmd, resp))
    for d in rows(f):
        if d.get('event') in ('match_started', 'resumed'):
            policy = d['policy']
        if d.get('event') != 'turn':
            continue
        a = d['observation']
        r, t = a['roundId'], a['turnNo']
        if r == stop:
            break
        label = (r, policy, d['strategy_revision'])
        c = counts[label]
        c['frames'] += 1
        c['duplicates'] += 0
        c['first'] = min(c.get('first', t), t)
        c['last'] = max(c['last'], t)
        c['squad'] = max(c['squad'], len(a.get('mice', [])))
        c['max_immune'] = max([c['max_immune']] + [m['immunityTurns'] for m in a.get('mice', [])])
        if (r, t) in frames:
            c['duplicates'] += 1
        unique(frames, (r, t), (label, a, d['action']))
    valid = {}
    last_exit = {}
    last_dash = {}
    for key, frame in frames.items():
        if not frame:
            continue
        label, a, act = frame
        c = counts[label]
        if seen.get(key) != a:
            c['raw_mismatch'] += 1
            continue
        if not a.get('mice', []):
            valid[key] = (label, a, {})
            continue
        c['active'] += 1
        if not raw.get(key) or json.loads(act) != raw[key][0]:
            c['cmd_mismatch'] += 1
            continue
        cmd, resp = raw[key]
        c['requests'] += 1
        if resp.get('errors') or resp.get('code') != 0:
            c['errors' if resp else 'unknown'] += 1
            if 'current' in str(resp.get('errors')).lower() and 'turn' in str(resp.get('errors')).lower():
                c['turn_errors'] += 1
            continue
        valid[key] = (label, a, cmd)

    def indexed(xs, key='id'):
        out = {}
        for x in xs:
            unique(out, x[key], x)
        return out

    # При разрыве цепочки не переносим признаки прошлых ходов.
    previous = {}
    for (r, t), (label, a, cmd) in sorted(valid.items()):
        if previous.get(label) != t-1 or not a.get('mice'):
            last_exit.clear()
            last_dash.clear()
        previous[label] = t
        c = counts[label]
        if not a.get('mice', []):
            continue
        nxt = frames.get((r, t+1))
        if not nxt or nxt[0] != label or seen.get((r, t+1)) != nxt[1]:
            previous.pop(label,None)
            c['gap'] += 1
            continue
        b = nxt[1]
        results = indexed(b.get('moves', []), 'mouseId')
        orders = indexed(cmd['mice'])
        enemies = indexed(a.get('enemy', []))
        remaining = {i: e['hp'] for i, e in enemies.items() if e}
        armored = {i for i, e in enemies.items() if e and e['equipment']['armor']}
        if cmd.get('recall'):
            c['recall'] += 1
            c['illegal_recall'] += int(len(a.get('mice', [])) > 2 or bool(orders))
        for o in cmd['mice']:
            if not o.get('target'):
                continue
            i = o['target']
            e = enemies[i]
            m = next(x for x in a.get('mice', []) if x['id'] == o['id'])
            c['overkill'] += int(remaining[i] <= 0)
            if i in armored:
                armored.remove(i)
            else:
                dot = sum(x*y for x,y in zip(D[e['facing']], D[m['facing']]))
                remaining[i] -= {1:50, -1:20, 0:30}[dot]
        for m in a.get('mice', []):
            i = m['id']
            res = results.get(i)
            o = orders.get(i, {})
            action = ('recall' if cmd.get('recall') else 'dash' if o.get('target')
                      else 'move' if o.get('path') else 'turn')
            if (not res or res['action'] != action or (not o and not cmd.get('recall'))
                    or (action in ('move','dash') and
                        res.get('requested',0) != len(o['path'])-int(action=='dash'))):
                last_exit.pop((label,i),None)
                last_dash.pop((label,i),None)
                c['unmatched'] += 1
                continue
            dead = res.get('alive') is False and res.get('reason') != 'recalled'
            cd = m['dashCooldown']
            key = (label,i)
            if m['immunityTurns'] == c['max_immune'] and c['max_immune']:
                last_exit[key] = t
            if 0 <= t-last_exit.get(key,-100) <= 7:
                c['exit_window'] += 1
                c['exit_dead'] += int(dead)
            if cd and t-last_dash.get(key,-100) == 4-cd:
                c['after_dash'] += 1
                c['after_dead'] += int(dead)
            if action == 'dash':
                last_dash[key] = t
            if res.get('reason') == 'spawn':
                c['blocked_dead'] += int(dead)
            c['matched'] += 1
            c['dead'] += int(dead)
            c['recalled'] += int(res.get('reason') == 'recalled')
            c['invalid'] += int(res.get('reason') == 'invalid')
            c[f'cd{cd}'] += 1
            c[f'death_cd{cd}'] += int(dead)
            c['blocked_spawn'] += int(res.get('reason') == 'spawn')
            c['collision'] += int(res.get('reason') == 'collision')
            c['immune'] += int(m['immunityTurns'] > 0)
            c['death_immune'] += int(dead and m['immunityTurns'] > 0)
            if action == 'dash':
                c['dash'] += 1
                if m['immunityTurns'] > 0 and dead:
                    c['protected_dash_dead'] += 1
                c['done'] += int(bool(res.get('completed')))
                c['protected_dash'] += int(m['immunityTurns'] > 0)
                c['dash_dead'] += int(dead)
            elif cd == 0 and action != 'recall':
                c['ready_no_dash'] += 1
                c['unused_clear'] += int(unused_opportunity(a,m,cmd))
                c['ready_stationary'] += int(not res.get('steps') and not dead)
                c['ready_seen'] += int(any(e['immunityTurns']==0 and i in e['seenBy']
                                          for e in enemies.values() if e))
            # Следим по идентификатору, только пока цепочка кадров непрерывна.
            if action != 'dash':
                continue
            target = o['target']
            e = indexed(b.get('enemy', [])).get(target)
            if not e:
                c['unseen'] += 1
                continue
            if not 1 <= e['hp'] <= 50:
                continue
            if any(x.get('target') == target and x['id'] < i for x in cmd['mice']):
                continue
            window = [valid.get((r, t+j)) for j in range(1,5)]
            if not all(x and x[0] == label for x in window):
                c['censored'] += 1
                continue
            helpers = [x for x in b.get('mice', []) if x['id'] != i and
                       sum(abs(u-v) for u,v in zip(x['position'],e['position'])) <= 9]
            ready = [x for x in helpers if not x['dashCooldown']]
            group = ('visible' if any(x['id'] in e['seenBy'] for x in ready)
                     else 'blind' if ready else 'cooling' if helpers else 'alone')
            c[group] += 1
            for j, (_, _, future) in enumerate(window,1):
                if any(x.get('target') == target for x in future.get('mice',[])):
                    c[group+'_repeat'] += 1
                    c[f'again{j}'] += 1
                    break
    fields = sorted(set().union(*counts.values()))
    with open(OUT/'audit.csv','w',encoding='utf8',newline='') as out:
        w = csv.writer(out)
        w.writerow(['round','policy','revision',*fields])
        for k,c in counts.items():
            w.writerow([*k,*(c[x] for x in fields)])
            print(k,dict(c) if c['squad']==7 else c['matched'])


if __name__ == '__main__':
    audit(Path(sys.argv[1]), sys.argv[2] if len(sys.argv)>2 else None)

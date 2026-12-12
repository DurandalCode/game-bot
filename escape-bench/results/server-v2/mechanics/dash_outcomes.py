"""What our dashes did to their targets on the server (raw journals).

For every accepted dash order (a mouse with `target`) at turn t, look at the
target in frame t (hp, cell, facing) and in frame t+1: hp drop, still there,
gone. Expected damage by the relative facing (back 50 / side 30 / front 20).
Usage: python3 dash_outcomes.py ROUND.raw.jsonl [...]
"""
import json, sys, collections

DIRS = {'up': (0, -1), 'down': (0, 1), 'left': (-1, 0), 'right': (1, 0)}


def frames(path):
    out = []
    for line in open(path):
        v = json.loads(line)
        if v.get('method') == 'GET' and v['path'].startswith('/api/arena') and v['status'] == 200:
            out.append({'a': json.loads(v['response']), 'cmd': None})
        elif v.get('method') == 'POST' and v['path'].startswith('/api/move') and out:
            req = v['request'] if isinstance(v['request'], dict) else json.loads(v['request'])
            ok = v['status'] == 200 and '"errors":[]' in str(v['response']).replace(' ', '')
            if ok:
                out[-1]['cmd'] = req
    return out


def dmg(att_facing, tgt_facing):
    if att_facing == tgt_facing:
        return 50
    if DIRS[att_facing] == tuple(-x for x in DIRS[tgt_facing]):
        return 20
    return 30


def main():
    tot = collections.Counter()
    drops = collections.Counter()
    multi = collections.Counter()
    for path in sys.argv[1:]:
        fs = frames(path)
        by_turn = {f['a']['turnNo']: f for f in fs}
        for f in fs:
            a, cmd = f['a'], f['cmd']
            nxt = by_turn.get(a['turnNo'] + 1)
            if not cmd or not nxt:
                continue
            enemies = {e['id']: e for e in a.get('enemy') or []}
            enemies2 = {e['id']: e for e in nxt['a'].get('enemy') or []}
            res = {m['mouseId']: m for m in nxt['a'].get('moves') or []}
            targets = collections.Counter(m['target'] for m in cmd['mice'] if m.get('target'))
            for m in cmd['mice']:
                t = m.get('target')
                if not t:
                    continue
                r = res.get(m['id'])
                e = enemies.get(t)
                if e is None:
                    tot['target_not_in_frame'] += 1
                    continue
                if r is None or r.get('action') != 'dash':
                    tot['no_dash_result'] += 1
                    continue
                if not r.get('completed'):
                    tot['dash_not_completed:' + str(r.get('reason'))] += 1
                    continue
                path_ = m['path']
                last = path_[-1]
                prev = path_[-2] if len(path_) > 1 else None
                tot['dash_completed'] += 1
                e2 = enemies2.get(t)
                exp = dmg(r['facing'], e['facing'])
                if targets[t] > 1:
                    multi['targets_shared'] += 1
                if e2 is None:
                    key = 'gone_lethal' if e['hp'] <= exp * targets[t] else 'gone_nonlethal'
                    tot[key] += 1
                else:
                    d = e['hp'] - e2['hp']
                    if d <= 0:
                        moved = e2['position'] != e['position']
                        tot['no_damage_moved' if moved else 'no_damage_still'] += 1
                        if e.get('immunityTurns', 0) > 0:
                            tot['no_damage_target_immune'] += 1
                    else:
                        tot['damaged'] += 1
                        drops[(exp, d) if targets[t] == 1 else ('shared', d)] += 1
    print(json.dumps({'outcomes': dict(tot), 'multi': dict(multi),
                      'drops (expected, seen)': {str(k): v for k, v in drops.most_common(20)}}, indent=1))


if __name__ == '__main__':
    main()

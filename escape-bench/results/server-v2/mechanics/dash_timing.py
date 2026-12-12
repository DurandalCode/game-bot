"""Does a dash hit a target that moves in the same turn? Test timing rules.

For accepted single-target dashes whose target moved and whose `walked`
covers the whole move (it starts on the target's previous cell), compare
hit/miss with the predictions of:
  pre     - the hit lands on the cell the target stood on (engine local-123)
  final   - the hit lands only if the target ends right in front of the attacker
  tick(k) - mice step one cell per tick together; the hit lands if, after the
            attacker's last step (tick L, L = dash steps) + k, the target
            stands right in front of it
Usage: python3 dash_timing.py ROUND.raw.jsonl [...]
"""
import json, sys, collections
from dash_outcomes import frames, DIRS

res = collections.Counter()
cases = []
for path in sys.argv[1:]:
    fs = frames(path)
    bt = {f['a']['turnNo']: f for f in fs}
    for f in fs:
        a, cmd = f['a'], f['cmd']
        n = bt.get(a['turnNo'] + 1)
        if not cmd or not n:
            continue
        E = {e['id']: e for e in a.get('enemy') or []}
        E2 = {e['id']: e for e in n['a'].get('enemy') or []}
        R = {m['mouseId']: m for m in n['a'].get('moves') or []}
        tc = collections.Counter(m['target'] for m in cmd['mice'] if m.get('target'))
        for m in cmd['mice']:
            t = m.get('target')
            r = R.get(m['id'])
            if not t or t not in E or t not in E2 or not r or r.get('action') != 'dash' or not r.get('completed') or tc[t] > 1:
                continue
            e, e2 = E[t], E2[t]
            hit = e['hp'] - e2['hp'] > 0
            w = e2.get('walked')
            if e2['position'] == e['position']:
                res['still_hit' if hit else 'still_miss'] += 1
                continue
            # `walked` lists the cells entered on the turn (not the start), at
            # most the last 4; the route is whole when its first cell touches
            # the start cell
            if not w or abs(w[0][0] - e['position'][0]) + abs(w[0][1] - e['position'][1]) != 1:
                res['moved_route_unknown_' + ('hit' if hit else 'miss')] += 1
                continue
            w = [e['position']] + w
            stop = r['position']
            fd = DIRS[r['facing']]
            front = [stop[0] + fd[0], stop[1] + fd[1]]
            L = r.get('steps', len(m['path']) - 1)
            route = w
            pred = {'pre': True, 'final': route[-1] == front}
            for k in (-2, -1, 0, 1):
                i = max(0, min(len(route) - 1, L + k))
                pred[f'tick{k:+d}'] = route[i] == front
            # first contact: the target is in front of the attacker's stop cell at any tick >= L
            pred['any_after_L'] = any(route[min(len(route) - 1, i)] == front for i in range(max(0, L), len(route)))
            pred['any'] = any(c == front for c in route)
            for k, v in pred.items():
                res[f'{k}:{"ok" if v == hit else "wrong"}'] += 1
            res['moved_' + ('hit' if hit else 'miss')] += 1
            if len(cases) < 400:
                cases.append({'L': L, 'route': route, 'front': front, 'hit': hit, 'turn': a['turnNo']})
print(json.dumps(dict(sorted(res.items())), indent=1))
json.dump(cases, open('/private/tmp/claude-501/s/172641563477/scratchpad/dash_cases.json', 'w'))

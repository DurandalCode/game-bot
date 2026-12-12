"""Are dodges a property of the target's team (fixed processing order)?

For single-target dashes at targets that moved, group hit/miss by the target's
teamId within a round. With a fixed order of processing teams, a team either
always moves before our hit (its moved mice are always missed unless they end
in front) or always after (always hit). With a random order per turn, misses
are spread over teams.
"""
import json, sys, collections
from dash_outcomes import frames, DIRS

out = {}
mixed = pure_hit = pure_miss = 0
miss_final_front = 0
for path in sys.argv[1:]:
    fs = frames(path)
    bt = {f['a']['turnNo']: f for f in fs}
    team = collections.defaultdict(lambda: [0, 0])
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
            if e2['position'] == e['position']:
                continue
            hit = e['hp'] - e2['hp'] > 0
            fd = DIRS[r['facing']]
            front = [r['position'][0] + fd[0], r['position'][1] + fd[1]]
            if not hit and e2['position'] == front:
                miss_final_front += 1
            team[e.get('teamId')][0 if hit else 1] += 1
    for k, (h, mi) in team.items():
        if h and mi:
            mixed += 1
        elif h:
            pure_hit += 1
        else:
            pure_miss += 1
    out[path] = sorted([v for v in team.values() if sum(v) >= 3], key=lambda v: -sum(v))[:15]
print(json.dumps({'teams_mixed': mixed, 'teams_only_hit': pure_hit, 'teams_only_miss': pure_miss,
                  'misses_with_target_ending_in_front': miss_final_front, 'per_round_top_teams[hit,miss]': out}, indent=1))

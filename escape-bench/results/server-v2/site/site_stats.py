"""Summarise the public training scoreboard JSON (stats-*.json) per round."""
import json, glob, statistics as st, sys
f = sorted(glob.glob('stats-*.json'))[-1]
j = json.load(open(f))
R = sorted(j['realms'].values(), key=lambda v: v['startedAt'])
US = 'How do you do, fellow humans?'
def q(xs, p):
    xs = sorted(xs); return xs[min(len(xs)-1, int(p*(len(xs)-1)+0.5))] if xs else None
out = []
for i, v in enumerate(R, 1):
    ps = v['players']
    c = lambda p, k: p['counters'].get(k, 0)
    active = [p for p in ps if c(p,'distanceTraveled') > 0]
    fighters = [p for p in ps if c(p,'kills') > 0]
    evac = [p for p in ps if c(p,'miceEvacuated') > 0]
    ranked = sorted(ps, key=lambda p: -p['score'])
    us = [ (k+1, p) for k, p in enumerate(ranked) if p['player'] == US]
    row = dict(round=i, realm=v['realm'], started=v['startedAt'], players=len(ps), active=len(active),
               with_kills=len(fighters), with_evac=len(evac),
               kills_total=sum(c(p,'kills') for p in ps), deaths_total=sum(c(p,'deaths') for p in ps),
               evac_total=sum(c(p,'miceEvacuated') for p in ps), coins_total=sum(c(p,'coinsEvacuated') for p in ps),
               score_q=[q([p['score'] for p in active], x) for x in (0.1,0.25,0.5,0.75,0.9)],
               dist_q=[q([c(p,'distanceTraveled') for p in active], x) for x in (0.1,0.25,0.5,0.75,0.9)],
               deaths_q=[q([c(p,'deaths') for p in active], x) for x in (0.1,0.5,0.9)],
               kills_q=[q([c(p,'kills') for p in active], x) for x in (0.5,0.9,0.99)],
               top=[(p['player'], p['score'], c(p,'kills'), c(p,'deaths'), c(p,'miceEvacuated'), c(p,'coinsEvacuated'), c(p,'points')) for p in ranked[:10]],
               us=[dict(place=k, score=p['score'], **p['counters']) for k, p in us])
    out.append(row)
json.dump(out, open('rounds-summary.json','w'), ensure_ascii=False, indent=1)
for r in out:
    u = r['us'][0] if r['us'] else {}
    print(f"{r['round']:>2} pl={r['players']} act={r['active']} kil+={r['with_kills']} ev+={r['with_evac']} K={r['kills_total']} D={r['deaths_total']} E={r['evac_total']} score_q={r['score_q']} dist_q={r['dist_q']} us={u.get('place')},{u.get('score')},{u.get('kills')},{u.get('deaths')},{u.get('distanceTraveled')},{u.get('points')}")

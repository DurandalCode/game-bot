"""Aggregate `escape shadow` reports (one JSON per round) into a table.
Usage: python3 summarize_shadow.py DIR  (reads DIR/*.shadow.json)"""
import json, glob, sys, os, collections
d = sys.argv[1]
POLICY = {}  # by round number prefix
for r in range(18511, 18525): POLICY[r] = 'surveyor'
for r in (18525, 18526, 18527): POLICY[r] = 'pack'
POLICY[18528] = 'ring/customs2'
for r in (18529, 18530, 18531): POLICY[r] = 'customs2'
POLICY[18547] = 'customs2'; POLICY[18548] = 'customs2+customs21'
FIELDS = ['position','facing','hp','alive','immunityTurns','dashCooldown','moves.completed','moves.reason','moves.steps','moves.action','pocket','equipment','speed']
tot = collections.Counter(); rows = []; ex = collections.defaultdict(list)
for f in sorted(glob.glob(os.path.join(d, '*.shadow.json'))):
    j = json.load(open(f)); rep = list(j.values())[0]
    rid = os.path.basename(f).split('.')[0]; n = int(rid.split('-')[0])
    row = dict(round=rid, site=n-18509, policy=POLICY.get(n,'?'), pairs=rep['pairs'], skipped=rep['skipped'],
               api=f"{rep['api_move']['matched']}/{rep['api_move']['checked']}", fog_no_cause=rep['fog_without_concrete_cause'])
    for k in FIELDS:
        fr = rep['fields'][k]
        row[k] = (fr['unexplained'], fr['explained_by_fog'], fr['fog_without_concrete_cause'], fr['checked'])
        tot[(k,'u')] += fr['unexplained']; tot[(k,'f')] += fr['explained_by_fog']; tot[(k,'n')] += fr['fog_without_concrete_cause']; tot[(k,'c')] += fr['checked']
        for e in fr.get('examples', [])[:5]:
            ex[k].append(e)
    tot['pairs'] += rep['pairs']; tot['api_c'] += rep['api_move']['checked']; tot['api_m'] += rep['api_move']['matched']
    for e in rep['api_move'].get('examples', []): ex['api_move'].append(e)
    rows.append(row)
print('| round | site | policy | pairs | api_move | ' + ' | '.join(FIELDS[:8]) + ' |')
print('|' + '---|'*(5+8))
for r in rows:
    print(f"| {r['round']} | {r['site']} | {r['policy']} | {r['pairs']} | {r['api']} | " + ' | '.join(f"{r[k][0]}/{r[k][1]}/{r[k][2]}" for k in FIELDS[:8]) + ' |')
print('\nTotals (unexplained / explained by concrete fog witness / fog without concrete cause / checked):')
print('pairs', tot['pairs'], 'api_move', tot['api_m'], '/', tot['api_c'])
for k in FIELDS:
    print(f"  {k:16} {tot[(k,'u')]:5} {tot[(k,'f')]:6} {tot[(k,'n')]:6} {tot[(k,'c')]:7}")
json.dump({'rows': rows, 'examples': ex}, open(os.path.join(d, 'unexplained-examples.json'), 'w'), indent=1)

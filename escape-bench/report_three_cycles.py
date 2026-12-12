"""Export named candidate only after all three cycles, with auditable results."""
import collections,csv,json,pathlib
D=pathlib.Path(__file__).resolve().parent
R=D/'results/three-cycles-75'
d=[json.loads((R/f'cycle-{n}.json').read_text()) for n in range(1,4)]
assert len(list(R.glob('g-*.json')))==75
assert len({x['exe_sha'] for x in d})==1
name=d[-1]['next']; genome,variant=name.split('@')
candidate=dict(policy='Navigator',implementation='src/navigator.rs',entrypoint='Navigator::decide_variant',variant=int(variant),genes=list(map(int,genome.split(','))),scope='local recommendation; not deployed',series_binary_sha256=d[0]['exe_sha'])
(R/'candidate.json').write_text(json.dumps(candidate,indent=2)+'\n')
rows=[r for i in range(1,4) for r in csv.DictReader(open(R/f'cycle-{i}.csv'))];assert len(rows)==525
with (R/'teams.csv').open('w') as f:
 w=csv.DictWriter(f,fieldnames=rows[0]);w.writeheader();w.writerows(rows)
for i,x in enumerate(d,1):
 print(i,x['roster'][0],x['next'],[(k,v['total'],v['successful'],v['wins']) for k,v in x['teams'].items()][:4])
(R/'summary.json').write_text(json.dumps(dict(games=75,teams_per_game=7,turns=900,selected=name,series=d),indent=2)+'\n')

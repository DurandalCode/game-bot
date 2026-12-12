"""Cross-check Pack under both opponent modes on each seed."""
import concurrent.futures
import json
from pathlib import Path
from statistics import mean
import subprocess
import sys


def cross(row):
    roam = not row.get('roam', False)
    out = subprocess.check_output([sys.argv[1], str(row['seed']), 'pack', str(row['fighters']),
                                   *(['roam'] if roam else [])])
    return json.loads(out)


root = Path(__file__).parent
base = [json.loads(line) for name in ['matches.jsonl', 'roam.jsonl']
        for line in (root / name).read_text().splitlines() if json.loads(line)['policy'] == 'pack']
assert len(base) == 40
path = root / 'cross.jsonl'
if len(sys.argv) > 1:
    with concurrent.futures.ThreadPoolExecutor(5) as pool:
        extra = list(pool.map(cross, base))
    path.write_text(''.join(json.dumps(r) + '\n' for r in extra))
else:
    extra = [json.loads(line) for line in path.read_text().splitlines()]
pairs = {}
for r in base + extra:
    assert r['policy'] == 'pack' and r['invalid'] == 0
    pairs.setdefault((r['seed'], r['fighters']), {})[r.get('roam', False)] = r['score']
assert len(pairs) == 40 and all(len(p) == 2 for p in pairs.values())
for roam in [False, True]:
    scores = [p[roam] for p in pairs.values()]
    print('roam', roam, 'mean', mean(scores), '>=20', sum(v >= 20 for v in scores))
diff = [p[False] - p[True] for p in pairs.values()]
print('delta', mean(diff), 'W/D/L', sum(d > 0 for d in diff), diff.count(0), sum(d < 0 for d in diff))

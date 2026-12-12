"""Summarize saved matches paired by seed and opponent count."""
import json
from pathlib import Path
from statistics import mean, median

for filename, size in [('matches.jsonl', 120), ('roam.jsonl', 80)]:
    rows = [json.loads(line) for line in Path(__file__).with_name(filename).read_text().splitlines()]
    assert len(rows) == size
    print(filename, 'total invalid', sum(r['invalid'] for r in rows), 'evac', sum(r['evac'] for r in rows))
    groups = {}
    for row in rows:
        key = (row['seed'], row['fighters'])
        pairs = groups.setdefault(row['policy'], {})
        assert key not in pairs
        pairs[key] = row
        assert row['score'] == row['kills'] + row['evac'] + 15 * row['coins'] - row['penalties']
    print('policy mean median min max vs5 vs9 kills penalties lost recalls seen% dashes positive')
    for policy, pairs in groups.items():
        assert pairs.keys() == groups['pack'].keys() and len(pairs) == 20
        g = list(pairs.values())
        scores = [r['score'] for r in g]
        print(policy, mean(scores), median(scores), min(scores), max(scores),
              *(mean(r['score'] for r in g if r['fighters'] == f) for f in [5, 9]),
              *(round(mean(r[k] for r in g), 2) for k in ['kills', 'penalties', 'lost', 'recalls']),
              round(sum(r['seen'] for r in g) * 100 / sum(r['live'] for r in g), 1),
              mean(r['dashes'] for r in g), sum(s > 0 for s in scores))
    for other in ['surveyor', 'hunt', 'cycle']:
        diff = [r['score'] - groups[other][k]['score'] for k, r in groups['pack'].items()]
        print('pack vs', other, 'W/D/L', sum(d > 0 for d in diff), diff.count(0), sum(d < 0 for d in diff), 'delta', mean(diff))

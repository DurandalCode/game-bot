"""Rescore local runs against published top 50 in test rounds 15, 16, 17."""
from pathlib import Path
from statistics import mean, median
from collections import Counter
import json
import random

root = Path(__file__).parent
cutoffs = [[tuple(map(int, x.split('/'))) for x in line.split()]
           for line in (root / 'thresholds.txt').read_text().splitlines()]
award = [150, 114, 89, 69, 58, 50] + list(range(44, 0, -1)) + [0]
assert len(cutoffs) == 3 and all(len(row) == 50 and sorted(row, reverse=True) == row for row in cutoffs)
assert len(award) == 51
modes = ['Pack','Ring','Split','Adaptive','Rush']


def points(player, board, scale=1):
    # Tied in score and kills loses the tie. Only the measured player is inserted.
    key = (round(scale * player['score']), round(scale * player['kills']))
    return award[sum(other >= key for other in board)]


def summary(matches, modes=modes):
    for match in matches:
        assert (match['turns'], match['teams'], match['size']) == (900,101,823)
        assert Counter(p['policy'] for p in match['players']) == {m:4 for m in modes}
        for p in match['players']:
            assert p['score'] == p['kills'] + p['coins'] * 15 + p['evac'] - p['penalties']
    rows = [p for match in matches for p in match['players']]
    scale = 27 / mean(p['score'] for p in rows if p['policy']=='Pack')
    print('maps',len(matches),'stress scale',round(scale,3))
    scores = {}
    for mode in modes:
        team = [p for p in rows if p['policy']==mode]
        scenarios = [points(p,board) for p in team for board in cutoffs]
        scores[mode] = [mean(points(p,b) for p in m['players'] if p['policy']==mode for b in cutoffs) for m in matches]
        print(mode, 'n',len(team), 'mean', {k:round(mean(p[k] for p in team),2) for k in ('score','kills','penalties','lost','distance','dashes','recalls')},
              'avg points',round(mean(scenarios),2),'zero',scenarios.count(0),'of',len(scenarios),
              'score range', (min(p['score'] for p in team),median(p['score'] for p in team),max(p['score'] for p in team)),
              'contact%',round(100*sum(p['seen'] for p in team)/sum(p['live'] for p in team),1),
              'invalid',sum(p['invalid'] for p in team),'evac',sum(p['evac'] for p in team),
              'carried',sum(p['loaded']>0 for p in team),'nearest',min(p['closest'] for p in team),
              'median near',median(p['closest'] for p in team), 'stress points',round(mean(points(p,b,scale) for p in team for b in cutoffs),2))
    rng = random.Random(20261211)
    for mode in modes[1:]:
        diff = [a-b for a,b in zip(scores[mode],scores['Pack'])]
        boot = sorted(mean(rng.choices(diff,k=len(matches))) for _ in range(5000))
        print(mode,'vs Pack per map', [round(v,1) for v in diff], '95% bootstrap',round(boot[125],2),round(boot[4874],2))


if __name__ == '__main__':
    for first,count in [(8700,8),(8800,4),(8900,4)]:
        matches = [json.loads((root / f'{s}.json').read_text()) for s in range(first,first+count)]
        if first != 8900:
            summary(matches)
        else:
            group = ['Pack','Ring','Split','Research','Burst']
            summary(matches,group)
            for mode in group:
                players = [p for m in matches for p in m['players'] if p['policy']==mode]
                print(mode, 'all cells / inner cells / best approach / median closest',
                      round(mean(p['mapped'] for p in players)), round(mean(p['inner'] for p in players)),
                      min(p['closest'] for p in players), median(p['closest'] for p in players))
    if all((root / f'{s}.json').exists() for s in range(9000,9004)):
        customs = [json.loads((root / f'{s}.json').read_text()) for s in range(9000,9004)]
        summary(customs, ['Pack', 'Ring', 'Split', 'Customs', 'HitAndLoot'])

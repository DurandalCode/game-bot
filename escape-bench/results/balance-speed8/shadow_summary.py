"""Compact table of `escape shadow` reports (one JSON per round and profile).

    python3 shadow_summary.py sh-49-speed8.json sh-49-7x8.json ...
For every field: checked, matched, explained by a concrete unseen cause
(fog with a witness), unspecific (enemy in view, unseen attacker, revealed
cell without a witness) and unexplained. Writes nothing; print only.
"""
import json
import sys

FIELDS = ['speed', 'position', 'facing', 'moves.steps', 'moves.completed', 'moves.requested',
          'dashCooldown', 'immunityTurns', 'hp', 'alive', 'equipment', 'pocket']


def main():
    print('| report | pairs | field | checked | matched | concrete cause | unspecific | unexplained |')
    print('|---|---:|---|---:|---:|---:|---:|---:|')
    for path in sys.argv[1:]:
        rep = list(json.load(open(path)).values())[0]
        for f in FIELDS:
            x = rep['fields'].get(f)
            if not x:
                continue
            unspecific = sum(x.get('unspecific_causes', {}).values())
            print(f"| {path.rsplit('/', 1)[-1]} | {rep['pairs']} | {f} | {x['checked']} | {x['matched']} | "
                  f"{x['explained_by_fog']} | {unspecific} | {x['unexplained']} |")


if __name__ == '__main__':
    main()

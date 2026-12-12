"""Использовать те же параметры arena и сводки, что для 2.2."""
from pathlib import Path
import importlib.util
import statistics as st
import csv
import sys

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('study22', HERE.parent/'customs-22'/'study.py')
study = importlib.util.module_from_spec(spec)
spec.loader.exec_module(study)
study.HERE = HERE
study.PHASES = {
    'select': (range(23101,23104), ['customs22','tempo23','recover23','approach23','all23'], 2),
    'control': (range(23201,23211), ['customs22','customs23'], 4),
}


def compare():
    for phase in study.PHASES:
        path = HERE/(phase+'-pairs.csv')
        if not path.exists():
            continue
        with path.open(encoding='utf8') as stream:
            rows = list(csv.DictReader(stream))
        for name in sorted({r['strategy'] for r in rows}):
            for key in ('tournament_points','score','kills','deaths','penalties'):
                v = [float(r[key]) for r in rows if r['strategy']==name]
                avg,sd = st.mean(v),st.stdev(v)
                margin = 2.262*sd/len(v)**.5
                print(phase,name,key,f'{sum(x>0 for x in v)}/{len(v)}',
                      f'mean={avg:.3f} median={st.median(v):.3f} sd={sd:.3f}',
                      f'range=[{min(v):.3f},{max(v):.3f}]',
                      f'95%=[{avg-margin:.3f},{avg+margin:.3f}]' if len(v)==10 else '')


if __name__ == '__main__':
    if sys.argv[1:]==['compare']:
        compare()
    else:
        study.main()

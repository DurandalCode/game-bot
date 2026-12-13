"""Ротации и индивидуальные таблицы арены с теми же проверками, что в 2.6."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import argparse
import hashlib
import sys
HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/'customs-26'))
import trials as t
t.previous.HERE = t.base.HERE = HERE

PHASES = {
    'select': (range(27101,27104),['customs26']+[f'm27-{1<<i}' for i in range(7)],2),
}


def finalists():
    base,*children = t.previous.read('select-models')
    assert base['strategy']=='customs26'
    def rank(row):
        return (int(row['invalid_orders'])==0 and float(row['score'])>=float(base['score'])
                and float(row['tournament_points_q25'])>=float(base['tournament_points_q25'])-1,
                float(row['tournament_points']),float(row['score']))
    best = [int(x['strategy'].split('-')[1]) for x in sorted(children,key=rank,reverse=True)]
    a,b,c = best[:3]
    # Two independent follow-ups to the initial analysis, then combinations.
    masks = list(dict.fromkeys([a,128,256,a|b,a|128,a|b|128|4,a|b|c|128|4,127,255]))
    assert len(masks)>=7
    return ['customs26']+[f'm27-{i}' for i in masks[:7]]


def run(phase,jobs,compare):
    if phase=='combine':
        PHASES['combine'] = (range(27201,27204),finalists(),2)
    if phase in ('control','stress'):
        tables = t.previous.read('combine-models')
        assert [x['strategy'] for x in tables] == finalists()
        parent = tables[0]
        safe = [x for x in tables[1:] if int(x['invalid_orders'])==0 and
                float(x['tournament_points_q25'])>=float(parent['tournament_points_q25']) and
                float(x['score'])>=float(parent['score'])]
        assert safe, 'no finalist'
        winner = max(safe,key=lambda x:(float(x['tournament_points']),float(x['score']),int(x['top10'])))
        assert winner['strategy']==(HERE/'frozen.txt').read_text(encoding='ascii').strip()
        first = 27301 if phase=='control' else 27401
        PHASES[phase]=(range(first,first+10),['customs26',winner['strategy']],6 if phase=='control' else 1)
    seeds,names,copies = PHASES[phase]
    if not compare:
        lineup = [name for name in names for _ in range(copies)]
        tasks = [(s,r,lineup) for s in seeds for r in range(0,len(lineup),copies)]
        if phase=='stress':
            tasks = [(s,0,[name]) for s in seeds for name in names]
        sha = hashlib.sha256(t.base.BIN.read_bytes()).hexdigest()
        print(sha,flush=True)
        with ThreadPoolExecutor(jobs) as pool:
            matches = list(pool.map(t.game,tasks))
        assert hashlib.sha256(t.base.BIN.read_bytes()).hexdigest()==sha
        t.base.write(phase+'-standings',[r for table,_ in matches for r in table])
        t.base.write(phase+'-starts',[r for _,starts in matches for r in starts])
        t.base.write(phase+'-build',[dict(sha256=sha,engine='test-server-7x8-speed8',population='server-v2')])
    t.review(phase,seeds,names,copies)


if __name__=='__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('phase',choices=[*PHASES,'combine','control','stress'])
    parser.add_argument('--jobs',type=int,default=8)
    parser.add_argument('--compare',action='store_true')
    args=parser.parse_args()
    run(args.phase,args.jobs,args.compare)

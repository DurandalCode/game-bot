"""Запускать Python 3.10+ из любого каталога после сборки arena."""
import argparse
import concurrent.futures
import csv
import hashlib
import json
import os
from pathlib import Path
import statistics as st
import subprocess

HERE = Path(__file__).resolve().parent
BENCH = HERE.parents[1]
BIN = BENCH / "target/customs22/release" / ("arena.exe" if os.name == 'nt' else "arena")
TRIAL = ['customs21', 'evade22', 'support22', 'immune22', 'experiment-50', 'all22']
PHASES = {
    'select': (range(22101,22104), TRIAL, 2),
    'factorial': (range(22301,22317), ['customs21','support22','experiment-50','customs22'], 3),
    'control': (range(22201,22211), ['customs21','customs22','experiment-50'], 3),
}


def match_data(job):
    seed, rot, names, copies = job
    args = [BIN, '--engine','test-server-7x8','--population','server-v2','--teams',250,
            '--size',823,'--turns',900,'--map-seed',seed,'--world-seed',seed,
            '--rival-seed',seed+10000,'--lineup',','.join(names),'--copies',copies,'--rotation',rot]
    flags = getattr(subprocess, 'BELOW_NORMAL_PRIORITY_CLASS', 0) if len(names)>3 else 0
    data = json.loads(subprocess.check_output(list(map(str,args)), creationflags=flags))
    assert [data[k] for k in ('squad_size','immunity_turns','recall_threshold','size','turns')] == [7,8,2,823,900]
    assert len(data['seats']) == len(names)*copies
    assert [s['strategy'] for s in data['seats']] == [names[(i+rot)%len(names)] for i in range(len(names)*copies)]
    return data


def run(job):
    seed, rot, _, _ = job
    data = match_data(job)
    print(seed,rot,round(data['simulation_time']['total_s'],1),flush=True)
    return [dict(seed=seed,rotation=rot,**s) for s in data['seats']]


def regression(data):
    data.pop('simulation_time')
    for seat in data['seats']:
        seat.pop('submitted_orders',None)
        seat.pop('invalid_orders',None)
    digest = hashlib.sha256(json.dumps(data,sort_keys=True).encode()).hexdigest()
    print(digest)
    assert digest == '6b3c2c63394dc5416b5fb2f7575c81b17c5951a10fc1483cf68877dc970894c0'


def write(name, rows):
    with open(HERE/(name+'.csv'),'w',newline='',encoding='utf8') as out:
        w = csv.DictWriter(out,fieldnames=list(rows[0]),lineterminator='\n')
        w.writeheader()
        w.writerows(rows)


def summary(rows):
    x = {}
    for key in ['tournament_points','score','kills','deaths','recalled','lost','penalties','distance']:
        v = [r[key] for r in rows]
        x[key] = round(st.mean(v),3)
        if key in ['tournament_points','score']:
            x[key+'_median'] = st.median(v)
            x[key+'_q25'] = st.quantiles(v,method='inclusive')[0]
    for k in (10,20):
        x['top'+str(k)] = sum(r['rank']<=k for r in rows)
    for k in ['invalid_orders','submitted_orders']:
        x[k] = sum(r[k] for r in rows)
    x['invalid_share'] = x['invalid_orders']/x['submitted_orders']
    return x


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('phase',choices=[*PHASES,'regression'])
    parser.add_argument('--jobs',type=int,default=5)
    opts = parser.parse_args()
    if opts.phase == 'regression':
        return regression(match_data((22000,0,['customs21'],1)))
    seeds,names,copies = PHASES[opts.phase]
    sha = hashlib.sha256(BIN.read_bytes()).hexdigest()
    print(sha,flush=True)
    jobs = [(s,r,names,copies) for s in seeds for r in range(len(names))]
    with concurrent.futures.ThreadPoolExecutor(opts.jobs) as pool:
        rows = [r for result in pool.map(run,jobs) for r in result]
    assert hashlib.sha256(BIN.read_bytes()).hexdigest()==sha
    write(opts.phase, rows)
    by_name = {n:[r for r in rows if r['strategy']==n] for n in names}
    totals = [dict(strategy=n,n=len(v),**summary(v)) for n,v in by_name.items()]
    write(opts.phase+'-summary',totals)
    for t in totals:
        print(t)
    pairs = []
    for s in seeds:
        group = {n:sorted((r for r in v if r['seed']==s),key=lambda r:r['seat']) for n,v in by_name.items()}
        for n,v in group.items():
            assert [r['seat'] for r in v]==list(range(len(names)*copies))
            if n==names[0]:
                continue
            delta = {k:st.mean(b[k]-a[k] for a,b in zip(group[names[0]],v))
                     for k in ['tournament_points','score','kills','deaths','recalled','penalties']}
            pairs.append(dict(seed=s,strategy=n,**delta))
    write(opts.phase+'-pairs',pairs)


if __name__ == '__main__':
    main()

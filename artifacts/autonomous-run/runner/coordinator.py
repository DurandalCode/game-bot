import argparse, json, os, sys
from pathlib import Path
from run_experiment import run_match

p=argparse.ArgumentParser(); p.add_argument('--out',required=True); p.add_argument('--stop-after',type=int,default=0); p.add_argument('--inject-once',action='store_true'); p.add_argument('--recommendation'); a=p.parse_args()
out=Path(a.out).resolve(); out.mkdir(parents=True,exist_ok=True); logs=out/'logs'; logs.mkdir(exist_ok=True)
journal=out/'results.jsonl'; events=out/'events.jsonl'; report=out/'summary.md'
plan=[(s,k) for s in (101,102) for k in ('low','full')]
def load():
 rows=[json.loads(x) for x in journal.read_text().splitlines()] if journal.exists() else []
 ids=[r['match_id'] for r in rows]
 if len(ids)!=len(set(ids)): raise ValueError('duplicate match IDs')
 return rows
def event(x):
 with events.open('a') as f: f.write(json.dumps(x)+'\n'); f.flush(); os.fsync(f.fileno())
def summary(rows):
 lines=['# Изолированный smoke: локальная змейка','',f'Матчей: {len(rows)}/4. Контроль: low; кандидат: full.', '']
 for seed in (101,102):
  pair=[r for r in rows if r['seed']==seed]
  lines.append(f"- seed {seed}: "+(', '.join(f"{r['profile']} = {r['points']}" for r in pair) or 'ожидается')+(' (пара завершена)' if len(pair)==2 else ' (пара не завершена)'))
 lines += ['', 'Баллы — очки локального симулятора, не DatsEscape.', 'План: два AB-блока; при отсутствии рекомендации следующий блок выполняется по плану.']
 temp=report.with_suffix('.tmp'); temp.write_text('\n'.join(lines)+'\n'); os.replace(temp,report)
rows=load(); summary(rows); count=0
for seed,kind in plan:
 mid=f'compact-logical-{seed}-AB-{kind}-none'
 if any(r['match_id']==mid for r in rows): continue
 if kind == 'low':
  choice={'action':'next', 'reason':'fallback: predefined plan'}
  if a.recommendation:
   try:
    candidate=json.loads(Path(a.recommendation).read_text())
    if set(candidate) != {'action','reason'} or candidate['action'] not in ('next','repeat') or not isinstance(candidate['reason'],str) or not candidate['reason'].strip() or len(candidate['reason'])>500: raise ValueError('invalid recommendation')
    choice=candidate
   except (OSError,ValueError,TypeError) as e: event({'event':'recommendation_fallback','error':str(e)})
  event({'event':'decision','seed':seed,'control':'low','choice':choice,'execution':'AB pair on fresh seed; repeat and next share the fixed smoke plan'})
 for attempt in (1,2):
  try:
   marker=out/'fault-injected'
   if a.inject_once and seed==102 and kind=='low' and not marker.exists():
    marker.write_text('injected once\n'); raise OSError('injected transient failure before match')
   r=run_match(('compact',seed,'AB',kind,20,'logical',30,'none',logs))
   if r['match_id']!=mid or not isinstance(r['points'],(int,float)) or not (logs/r['raw_log']).is_file(): raise ValueError('invalid result')
   with journal.open('a') as f: f.write(json.dumps(r,ensure_ascii=False)+'\n'); f.flush(); os.fsync(f.fileno())
   rows.append(r); summary(rows); event({'event':'completed','id':mid,'attempt':attempt}); count+=1
   break
  except OSError as e:
   event({'event':'temporary_failure','id':mid,'attempt':attempt,'error':str(e)})
   if attempt==2: raise
 if a.stop_after and count>=a.stop_after:
  event({'event':'controlled_stop','after_new_matches':count}); sys.exit(0)
event({'event':'finished','matches':len(rows)})

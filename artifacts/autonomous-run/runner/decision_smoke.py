"""One short local paired test selected by validated model recommendation."""
import argparse, json, os
from pathlib import Path
from run_experiment import run_match

p=argparse.ArgumentParser(); p.add_argument('--out',required=True); p.add_argument('--recommendation', required=True); p.add_argument('--dry-run', action='store_true'); a=p.parse_args()
out=Path(a.out).resolve(); out.mkdir(parents=True,exist_ok=True)
def atomic(path, value):
 tmp=path.with_suffix('.tmp'); tmp.write_text(json.dumps(value,ensure_ascii=False,indent=2)+'\n'); os.replace(tmp,path)
base={'scenario':'AB','control':'low','reason':'predefined fallback plan'}
try:
 obj=json.loads(Path(a.recommendation).read_text())
 if not isinstance(obj,dict) or set(obj)!={'scenario','reason'} or obj['scenario'] not in ('AB','BA') or not isinstance(obj['reason'],str) or not 1<=len(obj['reason'].strip())<=500: raise ValueError('expected scenario AB or BA and nonempty reason, no extra fields')
 decision={'scenario':obj['scenario'],'control':{'AB':'low','BA':'high'}[obj['scenario']],'reason':obj['reason']}
 status='accepted'
except (OSError,ValueError,TypeError) as e:
 decision=base; status='fallback'; error=str(e)
record={'status':status,'decision':decision,'seed':9011,'roster':'strong-heavy','turns':20,'clock':'logical','budget_matches':2,'source':a.recommendation}
if status=='fallback': record['error']=error
decision_path=out/'decision.json'
if decision_path.exists():
 previous=json.loads(decision_path.read_text())
 if previous['decision'] != record['decision']: raise ValueError('existing decision differs; use a new output directory')
else: atomic(decision_path,record)
if a.dry_run:
 print(json.dumps(record,ensure_ascii=False)); raise SystemExit
raw=out/'logs';raw.mkdir(exist_ok=True)
rows=[]
for kind in (decision['control'],'full'):
 path=out/(kind+'.json')
 if path.exists(): row=json.loads(path.read_text())
 else:
  row=run_match(('strong-heavy',9011,decision['scenario'],kind,20,'logical',30,'none',raw))
  if row['scenario']!=decision['scenario'] or row['profile']!=kind or not isinstance(row['points'],(int,float)) or not (raw/row['raw_log']).is_file(): raise ValueError('invalid result')
  atomic(path,row)
 rows.append(row)
if rows[0]['start_fingerprint'] != rows[1]['start_fingerprint'] or rows[0]['prefix_fingerprint'] != rows[1]['prefix_fingerprint']: raise ValueError('pair mismatch')
atomic(out/'results.json',rows)
(out/'report.md').write_text(f"# Выбранный локальный smoke\n\nСценарий {decision['scenario']}, strong-heavy, seed 9011, 20 ходов, logical. Контроль {decision['control']}: {rows[0]['points']}; full: {rows[1]['points']}. Разность: {rows[1]['points']-rows[0]['points']}.\n\nОбоснование: {decision['reason']}\n")

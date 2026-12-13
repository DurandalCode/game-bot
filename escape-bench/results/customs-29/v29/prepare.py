"""Specialize the existing offline runner without touching the parent study."""
from pathlib import Path
here=Path(__file__).resolve().parent
def read(n): return (here.parent/n).read_text(encoding='utf-8')
def write(n,s): (here/n).write_text(s,encoding='utf-8')
run=read('run.py').replace("TRIAL = [BASE,'wide28','early28']", "TRIAL = [BASE,'customs29']")
run=run.replace("    table = d['players']", """    if phase=='stress':
        assert sum(r['strategy']==BASE for r in d['field'])>=48
    table = d['players']""")
run=run[:run.index("    if phase=='select'")]+"""    if phase not in ('control','stress'): raise ValueError(phase)
    seeds,field=(range(29601,29607),'') if phase=='control' else (range(29701,29704),'customs28:48')
    return [(phase,s,r,TRIAL,6,field) for s in seeds for r in (0,6)]
"""+run[run.index("if __name__"):]
write('run.py',run)
write('check-base.json',read('check-base.json'))
v=read('review.py')
v=v[:v.index('def eligible')]+v[v.index('def fmt'):]
v=v.replace("if phase!='select':","if phase=='stress':").replace('select-models','control-models')
v=v.replace("names=TRIAL if phase=='select' else [BASE,(ROOT/'pick.txt').read_text().strip()]","names=TRIAL")
write('review.py',v.replace("    if phase=='select':freeze(models)",""))
v=read('audit.py')
v=v[:v.index('def check_candidate')]+v[v.index('def audit'):]
write('audit.py',v[:v.index('for block in sys.argv')] .replace('wide28','customs29').replace('wide_only','candidate_only')+'for block in sys.argv[1:]: audit(block)\n')

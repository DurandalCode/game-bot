#!/usr/bin/env python3
import argparse, asyncio, fcntl, json, os, socket, subprocess, sys, time, urllib.request, urllib.error
from pathlib import Path
from http.server import BaseHTTPRequestHandler, HTTPServer
sys.path.insert(0,str(Path(__file__).resolve().parent/'vendor'))
from game_bot.arena import Arena, ArenaAdapter, ArenaRules
from game_bot.domain import Observation, Strategy, choose_move
from game_bot.rust_planner import RustPlanner
from game_bot.strategy_config import SearchSettings

p=argparse.ArgumentParser();p.add_argument('--data',required=True);p.add_argument('--serve',action='store_true');p.add_argument('--port',type=int,default=0);p.add_argument('--hold-lock',type=float,default=0);p.add_argument('--fault-test',action='store_true');a=p.parse_args();d=Path(a.data).resolve();d.mkdir(parents=True,exist_ok=True)
def put(path,obj):
 tmp=path.with_suffix('.tmp');tmp.write_text(json.dumps(obj,ensure_ascii=False)+'\n');os.replace(tmp,path)
def append(path,obj):
 with path.open('a') as f: f.write(json.dumps(obj,ensure_ascii=False)+'\n');f.flush();os.fsync(f.fileno())
def event(**obj):append(d/'client-events.jsonl',obj)
if a.serve:
 arena=Arena('local-round-1',771,8);adapter=ArenaAdapter(arena,ArenaRules()); attempts=[];accepted=[]; lost=False
 class H(BaseHTTPRequestHandler):
  def log_message(self,*args):pass
  def send(self,x,status=200):
   b=json.dumps(x).encode();self.send_response(status);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(b)));self.end_headers();self.wfile.write(b)
  def do_GET(self):
   if self.path!='/state':return self.send({'error':'unknown'},404)
   ob=asyncio.run(adapter.observe());self.send({'round':ob.round_id,'tick':ob.tick,'finished':ob.finished,'game':ob.state,'accepted':accepted,'attempts':attempts,'points':arena.snakes['player'].points})
  def do_POST(self):
   global lost
   if self.path!='/move':return self.send({'error':'unknown'},404)
   x=json.loads(self.rfile.read(int(self.headers['Content-Length'])));tick=x['tick'];attempts.append(tick);append(d/'server-events.jsonl',{'event':'attempt','tick':tick})
   if tick!=arena.tick:return self.send({'error':'stale','consumed':False},409)
   asyncio.run(adapter.submit(f'{arena.round_id}:{tick}',x['action']));accepted.append(tick);append(d/'server-events.jsonl',{'event':'accepted','tick':tick,'action':x['action']})
   if a.fault_test and tick==2 and not lost:
    lost=True;append(d/'server-events.jsonl',{'event':'response_dropped','tick':tick});self.connection.shutdown(socket.SHUT_RDWR);self.connection.close();return
   self.send({'accepted':True,'tick':tick})
 server=HTTPServer(('127.0.0.1',a.port),H);put(d/'server.json',{'port':server.server_port,'pid':os.getpid()});server.serve_forever();sys.exit()
lock=(d/'slot.lock').open('a+')
try:fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
except BlockingIOError: print('SLOT_BUSY: another sender owns this data directory',file=sys.stderr);sys.exit(3)
event(event='lock_acquired',pid=os.getpid())
if a.hold_lock: time.sleep(a.hold_lock)
mode_file=d/'mode.json'
if mode_file.exists() and json.loads(mode_file.read_text())['fault_test'] != a.fault_test: raise RuntimeError('mode differs from existing run')
if not mode_file.exists(): put(mode_file,{'fault_test':a.fault_test})
server_file=d/'server.json'
if not server_file.exists():
 subprocess.Popen([sys.executable,str(Path(__file__).resolve()),'--data',str(d),'--serve'] + (['--fault-test'] if a.fault_test else []),stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=(d/'server-stderr.log').open('a'),start_new_session=True)
 for i in range(100):
  if server_file.exists():break
  time.sleep(.05)
 if not server_file.exists():raise RuntimeError('server did not start')
port=json.loads(server_file.read_text())['port'];base=f'http://127.0.0.1:{port}'
def get():
 with urllib.request.urlopen(base+'/state',timeout=2) as r:return json.load(r)
def report():
 rows=[json.loads(s) for s in (d/'rounds.jsonl').read_text().splitlines()] if (d/'rounds.jsonl').exists() else []
 ids=[r['round'] for r in rows]
 if len(ids)!=len(set(ids)):raise ValueError('duplicate round')
 tmp=d/'report.tmp';tmp.write_text('# Отчёт локального запуска\n\n'+''.join(f"- {r['round']}: {r['points']} очков, ходов {r['accepted']}\n" for r in rows));os.replace(tmp,d/'report.md');event(event='report_rebuilt',rounds=len(rows))
report(); rules=ArenaRules();strategy=Strategy(reward_weight=1.3,collision_weight=2,mobility_weight=.5,search=SearchSettings(depth=6,width=32,budget_ms=28,workers=1));planner=RustPlanner(Path(__file__).resolve().parent/'vendor/game-bot-rust-analyst',6,32,28)
event(event='llm_default',reason='recommendation unavailable; no wait',profile='rust-depth')
try:
 while True:
  s=get();rid=s['round'];tick=s['tick']
  if s['finished']:
   rows=[json.loads(x) for x in (d/'rounds.jsonl').read_text().splitlines()] if (d/'rounds.jsonl').exists() else []
   if not any(x['round']==rid for x in rows):
    append(d/'rounds.jsonl',{'round':rid,'points':s['points'],'accepted':len(s['accepted']),'attempts':len(s['attempts'])});event(event='round_journaled',round=rid)
    marker=d/'crash-injected'
    if a.fault_test and not marker.exists():marker.write_text('once\n');event(event='injected_stop_before_report');os._exit(75)
   report();event(event='done',attempts=len(s['attempts']),accepted=len(s['accepted']),rust_successes=planner.successes,rust_failures=planner.failures);break
  ob=Observation(rid,tick,s['game']);fallback,_=choose_move(rules,ob,strategy)
  before=planner.failures; original_path=planner.path
  if a.fault_test and tick==0: planner.path=original_path.parent/'injected-missing-planner'
  started=time.monotonic();choice=planner.plan(ob,strategy,fallback);elapsed_ms=round((time.monotonic()-started)*1000,3);planner.path=original_path
  if planner.failures>before: event(event='planner_fallback',tick=tick,action=fallback,elapsed_ms=elapsed_ms,injected=bool(a.fault_test and tick==0))
  else: event(event='planner_result',tick=tick,action=choice.action,elapsed_ms=elapsed_ms,stop_reason=choice.stop_reason)
  body=json.dumps({'tick':tick,'action':choice.action}).encode();event(event='send',tick=tick,action=choice.action)
  try:
   req=urllib.request.Request(base+'/move',data=body,headers={'Content-Type':'application/json'},method='POST')
   with urllib.request.urlopen(req,timeout=2) as r:reply=json.load(r)
   if reply.get('accepted') is not True:raise RuntimeError('command rejected')
   event(event='confirmed',tick=tick)
  except (OSError,urllib.error.URLError) as e:
   after=get()
   if tick in after['accepted'] and after['tick']>tick:event(event='reconciled_accepted',tick=tick,arbiter_tick=after['tick'])
   elif after['tick']>tick or after['finished']:event(event='uncertain_advanced',tick=tick,arbiter_tick=after['tick'],error=str(e))
   else:event(event='uncertain_stop',tick=tick,error=str(e));raise RuntimeError('unconfirmed move and no later turn: stopping safely')
finally:planner.close()

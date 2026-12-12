"""Generate a standalone, offline leaderboard from simulated standings."""
import csv
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent


def series(name):
    with (HERE/(name+'-standings.csv')).open(encoding='utf8') as f:
        games = {}
        for r in csv.DictReader(f):
            key = r['seed']+' / '+r['rotation']
            row = [int(r[k]) for k in ('rank','player_id','seat','tournament_points','score',
                                      'kills','deaths','recalled','penalties','distance')]
            games.setdefault(key,[]).append([*row,r['strategy']])
    assert len(games)==20
    for rows in games.values():
        assert [x[0] for x in rows]==list(range(1,251))
        assert sorted(x[1] for x in rows)==list(range(1,251))
    return games


PAGE = r"""<!doctype html>
<html lang="ru"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Личный зачёт · Таможня 2.5</title>
<style>
*{box-sizing:border-box}body{margin:0;color:#162e39;background:#f4f6f7;font:15px/1.5 system-ui,sans-serif;font-variant-numeric:tabular-nums}
main{max-width:1280px;margin:auto;padding:36px 26px}header{display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap}
h1{font-size:clamp(28px,4vw,48px);line-height:1.15;letter-spacing:-.04em;margin:8px 0}
small{font-size:12px;font-weight:650;letter-spacing:.11em;text-transform:uppercase;color:#44616c}
p{color:#48616b;margin:10px 0 20px}.tag{border:1px solid #9db4b7;padding:7px 12px;border-radius:20px;font-size:13px;font-weight:600}
nav{display:flex;gap:14px;align-items:end;flex-wrap:wrap;margin:24px 0 16px}
label{display:grid;gap:5px;font-size:13px;font-weight:600}input,select,button{font:inherit;background:white;border-radius:7px;border:1px solid #c6d3d8;padding:10px 14px;color:inherit}
button,select{cursor:pointer}input{width:190px}.frame{border:1px solid #d6e0e3;border-radius:12px;background:white;overflow:auto;max-height:70vh}
table{width:100%;border-collapse:separate;border-spacing:0;font-size:14px;text-align:right;white-space:nowrap}th,td{padding:10px 13px;border-bottom:1px solid #ebeff0}
th{position:sticky;top:0;z-index:2;background:#213e4a;color:white;font-size:12px;font-weight:600}
th:first-child,td:first-child{width:45px;color:#57717a}th:first-child{color:#daebef}td:nth-child(2),th:nth-child(2){text-align:left}
td:nth-child(2){font-weight:620}tbody tr:last-child td{border-bottom:0}tbody tr:hover{background:#f1f8fb}
.chip{display:inline-block;font:600 13px monospace;padding:4px 7px;border-radius:5px;background:#eef2f4;margin-right:8px}
.new .chip{background:#cdf2e2;color:#006953}.old .chip{background:#e2e8ff;color:#344aaf}
.spark{display:flex;align-items:end;height:28px;gap:2px}.spark i{background:#5369ca;width:5px;border-radius:1px}.new .spark i{background:#039674}
.tot{font-weight:750}.notice{font-size:13px;display:flex;gap:14px;justify-content:space-between;color:#55727a;margin:9px 0}
@media(max-width:600px){main{padding:20px 12px}nav{gap:9px}td,th{padding:7px}input{width:155px}}
</style>
<main><header><div><small>DatsEscape / Локальная арена</small><h1>Личный зачёт</h1></div>
<span class="tag">250 игроков · 7 мышей · скорость 8</span></header>
<p>Каждый участник играет своим отрядом. При обмене стартами он сохраняет номер. Цвет обозначает версию политики.</p>
<nav><label>Серия<select id="series"><option value="speed8">По 6 игроков каждой версии</option><option value="solo8">По 1 игроку каждой версии</option></select></label>
<label>Карта и ротация<select id="game"></select></label><label>Поиск по игроку или политике<input type="search" id="search" placeholder="P003 или customs25"></label>
<button id="reset">Сбросить</button></nav>
<div class="notice"><span id="heading"></span><span id="count" aria-live="polite"></span></div>
<div class="frame"><table><thead></thead><tbody></tbody></table></div><p id="note"></p>
<small>Тестовая модель 7×8 · 823×823 · 900 ходов · server-v2</small>
</main>
<script>
const data=__DATA__;
const $=id=>document.getElementById(id);
const pid=n=>'P'+String(n).padStart(3,'0');
const fmt=(x,n=0)=>x.toLocaleString('ru-RU',{maximumFractionDigits:n});
function cell(row,tag,value,cls=''){
 const td=document.createElement(tag);td.textContent=value;td.className=cls;row.append(td);return td
}
function setGames(){
 $('game').replaceChildren(new Option('Зачёт за 20 матчей',''));
 for(const key of Object.keys(data[$('series').value]))$('game').add(new Option(key,key));
 draw()
}
function draw(){
 const games=data[$('series').value], chosen=$('game').value, q=$('search').value.trim().toLowerCase();
 const n=$('series').value=='speed8'?12:2, summary=!chosen;
 const body=document.querySelector('tbody'),head=document.querySelector('thead');
 head.replaceChildren();body.replaceChildren();
 let rows;
 if(summary){
  rows=Array.from({length:n},(_,i)=>{
   const group=Object.values(games).map(rs=>rs.find(r=>r[1]==i+1));
   const sum=k=>group.reduce((v,r)=>v+r[k],0);
   return [0,i+1,group.map(r=>r[3]),sum(3),...[4,5,6,7,8,9].map(k=>sum(k)/group.length),group[0][10]]
  }).sort((a,b)=>b[3]-a[3]||a[1]-b[1]);
  rows.forEach((r,i)=>r[0]=i+1)
 }else rows=games[chosen];
 const labels=['№','Игрок',summary?'Баллы по матчам':'Старт',summary?'Σ турн.':'Турн.',...(summary?['Ср. турн.']:[]),'Игровые','Убито','Смерти','Отозвано','Штраф','Дистанция'];
 const tr=head.insertRow();labels.forEach(t=>cell(tr,'th',t));
 for(const [rank,id,start,total,score,k,d,rec,pen,dist,name] of rows){
  if(!(pid(id)+' '+name).toLowerCase().includes(q))continue;
  const row=body.insertRow();row.className=name=='customs25'?'new':name=='customs24'?'old':'';
  cell(row,'td',rank);const who=cell(row,'td','');cell(who,'span',pid(id),'chip');who.append(name);
  if(summary){
   const spark=cell(cell(row,'td',''),'span','','spark');
   start.forEach((v,i)=>{const bar=cell(spark,'i','');bar.style.height=Math.max(1,28*v/150)+'px';bar.title=Object.keys(games)[i]+' · '+v})
  }else cell(row,'td',start);
  cell(row,'td',fmt(total),'tot');
  if(summary)cell(row,'td',fmt(total/20,2));
  [score,k,d,rec,pen,dist].forEach(v=>cell(row,'td',fmt(v,2)))
 }
 $('count').textContent=body.rows.length+' из '+rows.length;
 $('heading').textContent=summary?'Участники сравнения · 10 карт × 2 старта':'Общее поле · карта и ротация '+chosen;
 $('note').textContent=summary?'Место в серии определяется суммой турнирных баллов. Остальные показатели даны в среднем за матч. При равной сумме порядок по ID. Выберите матч, чтобы увидеть всех соперников.':'Места рассчитаны среди всех игроков матча. При равенстве игровых очков использована фиксированная жеребьёвка по карте и старту. Порядок при ничьих на сервере неизвестен.';
 document.querySelector('.frame').scrollTop=0
}
$('series').onchange=setGames;$('game').onchange=draw;$('search').oninput=draw;
$('reset').onclick=()=>{$('search').value='';$('game').value='';draw()};setGames()
</script></html>"""

if __name__ == '__main__':
    payload = json.dumps({s:series(s) for s in ('speed8','solo8')},separators=(',',':'))
    (HERE/'standings.html').write_text(PAGE.replace('__DATA__',payload.replace('<',r'\u003c')),encoding='utf8')

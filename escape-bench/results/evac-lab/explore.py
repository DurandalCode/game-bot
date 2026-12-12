"""Generate a standalone map comparison. Run league.py for both series first."""
import csv
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
LABELS = {
    "cartographer": "Картограф", "caravan": "Караван", "courier2": "Курьер 2",
    "convoy-switch": "Конвой", "economist": "Экономист", "economist-pvp": "PvP · experiment-50",
    "customs21": "Таможня 2.1",
}


def tables(name, *, folder=HERE, labels=LABELS, count=None, per_map=12):
    """Keep only additive counts per map and strategy. Rotations stay together."""
    with (folder / (name + ".csv")).open(encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    out = {}
    for r in rows:
        counts = out.setdefault(r["seed"], {}).setdefault(labels[r["strategy"]], {})
        coins, points, rank = (int(r[k]) for k in ("coins_delivered", "tournament_points", "rank"))
        for k, v in dict(n=1, points=points, score=int(r["score"]), gold=rank == 1, top=rank <= 3,
                         zero=points == 0, delivered=coins > 0, big=coins >= 14, coins=coins,
                         pair=int(r["largest_group"]) >= 2, full=int(r["full_pair"])).items():
            counts[k] = counts.get(k, 0) + v
    for series in out.values():
        assert len(series) == (count or (6 if name == "league" else 3))
        assert all(t["n"] == per_map for t in series.values())
    return out


HTML = """<!doctype html><html lang="ru"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>DatsEscape · Сравнение стратегий</title>
<style>
*{box-sizing:border-box}body{margin:0 auto;padding:clamp(16px,4vw,48px);max-width:1180px;background:#f6f7f3;
color:#172e35;font:16px/1.5 system-ui,sans-serif;font-variant-numeric:tabular-nums}
header{color:#08665e;letter-spacing:.14em;font-size:.8rem;font-weight:700}
h1{font-size:clamp(25px,4vw,42px);line-height:1.1;margin:.3em 0;letter-spacing:-.04em}
h2{font-size:1.2rem;margin:1.6em 0 .4em}p{color:#485d63;max-width:88ch;font-size:.91rem}
nav{display:flex;flex-wrap:wrap;gap:14px;margin:24px 0 16px}
select{display:block;color:inherit;font:inherit;padding:9px 12px;background:white;border:1px solid #c1cecc;border-radius:8px;max-width:100%}
label{font-size:14px;color:#23464c}section{overflow:auto;background:white;border-radius:12px;border:1px solid #dfe5e3}
table{width:100%;border-collapse:collapse;font-size:.91rem;white-space:nowrap}td,th{text-align:right;padding:12px}
th:first-child{text-align:left;position:sticky;left:0;background:white;z-index:1}
thead th,thead th:first-child{background:#e6eeec;color:#39565b;font-size:.8rem}
tr+tr{border-top:1px solid #edf0ef}td.bar{min-width:132px;background:linear-gradient(to right,#b5e8d9 var(--w),transparent var(--w));font-weight:700}
small{font-size:13px;color:#486268}strong{color:#08665e}
</style>
<header>DATSESCAPE · RUST ARENA</header>
<h1>Эвакуация и PvP</h1>
<p>MATCHES В каждом матче 250 команд и 900 ходов. В отряде 7 мышей, иммунитет длится 8 ходов.</p>
<nav><label>Серия<select id="series">SERIES_OPTIONS</select></label>
<label>Карта<select id="seed"></select></label><label>Сортировка<select id="metric">
<option value="points">Турнирные баллы</option><option value="score">Игровой счёт</option>
<option value="gold">Первые места</option><option value="top">Топ-3</option>
<option value="delivered">Доставки</option><option value="big">14+ монет</option></select></label></nav>
<p aria-live="polite" id="summary"></p>
<section><table><thead><tr><th>Стратегия</th><th>Баллы</th><th>Счёт</th><th>1-е место</th><th>Топ-3</th><th>Ноль баллов</th><th>С доставкой</th><th>14+ монет</th></tr></thead><tbody id="main"></tbody></table></section>
<p>Баллы за место и игровой счёт усреднены по стартам. Остальные столбцы показывают число стартов. Длина полосы показывает долю от максимальных 150 баллов.</p>
<h2>Как вывозили монеты</h2>
<section><table><thead><tr><th>Стратегия</th><th>Всего монет</th><th>Монет за старт</th><th>2+ с грузом</th><th>7 + 7</th></tr></thead><tbody id="cargo"></tbody></table></section>
<p>В двух последних столбцах считаются старты, где за одну вылазку спаслись хотя бы две мыши с грузом или хотя бы две мыши с семью и более монетами каждая. В верхней таблице 14 монет можно собрать за несколько вылазок.</p>
<small>Сравнивайте стратегии внутри одной серии. При равном счёте симулятор присваивает одинаковое место. Реальный состав соперников и поведение у центра могут отличаться.</small>
<script>
const data=DATA_JSON;
const el=id=>document.getElementById(id);
const fmt=x=>x.toLocaleString("ru-RU",{minimumFractionDigits:2,maximumFractionDigits:2});
function draw(){
 const maps=data[el("series").value], seed=el("seed").value, sort=el("metric").value;
 const totals={};
 for(const map of (seed?[maps[seed]]:Object.values(maps))){
  for(const [name,row] of Object.entries(map)){
   const current=totals[name]??={};
   for(const [key,value] of Object.entries(row)) current[key]=(current[key]||0)+value;
  }
 }
 const list=Object.entries(totals).sort((a,b)=>b[1][sort]-a[1][sort]);
 el("summary").textContent="Стартов у каждой стратегии — "+list[0][1].n+". Для всех использованы одинаковые стартовые комнаты.";
 el("main").innerHTML=list.map(([name,r])=>
  `<tr><th>${name}</th><td class="bar" style="--w:${100*r.points/r.n/150}%">${fmt(r.points/r.n)}</td>
  <td>${fmt(r.score/r.n)}</td><td>${r.gold}</td><td>${r.top}</td><td>${r.zero}</td><td>${r.delivered}</td><td>${r.big}</td></tr>`).join("");
 el("cargo").innerHTML=list.map(([name,r])=>
  `<tr><th>${name}</th><td>${r.coins}</td><td>${fmt(r.coins/r.n)}</td><td>${r.pair}</td><td>${r.full}</td></tr>`).join("");
}
function reset(){
 const s=el("seed");
 s.replaceChildren(new Option("Все карты",""));
 for(const seed of Object.keys(data[el("series").value]))s.add(new Option(seed,seed));
 s.value=""; draw();
}
el("series").onchange=reset; el("seed").onchange=el("metric").onchange=draw; reset();
</script></html>"""


def render(data, names, matches, destination):
    payload = json.dumps(data, ensure_ascii=False, separators=(",", ":")).replace("<", "\\u003c")
    options = "".join(f'<option value="{k}">{names[k]}</option>' for k in data)
    page = HTML.replace("SERIES_OPTIONS", options).replace("MATCHES", matches)
    destination.write_text(page.replace("DATA_JSON", payload), encoding="utf-8")


if __name__ == "__main__":
    data = {n: tables(n) for n in ("league", "control")}
    render(data, {"league": "Общая · 120 матчей", "control": "Проверка PvP · 30 матчей"},
           "150 матчей на 30 картах.", HERE / "results.html")

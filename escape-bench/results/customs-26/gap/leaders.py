"""Срез публичного табло скорости 8. Сравнение 51-го использует заранее выбранную пару."""
import argparse
import csv
from datetime import datetime
import gzip
import json
from pathlib import Path
import runpy
import statistics as st
import urllib.request

HERE = Path(__file__).resolve().parent
SITE = runpy.run_path(str(HERE.parents[1] / "customs-22" / "site.py"))
US = SITE["US"]


def fetch():
    req = urllib.request.Request(SITE["URL"], headers={
        "Accept": "application/json", "Accept-Encoding": "gzip"
    })
    with urllib.request.urlopen(req, timeout=120) as response:
        raw = response.read()
    return json.loads(gzip.decompress(raw) if raw.startswith(b"\x1f\x8b") else raw)


def table(data, n):
    realm, = [v for v in data["realms"].values()
              if v["realm"] == f"dats-escape-test-{n}" and v["game"] == "ratrace"]
    players = realm["players"]
    if not players or max(p["score"] for p in players) != 150:
        raise SystemExit(f"Раунд {n} без итогового зачёта. Выходные файлы оставлены без изменений.")
    rows = SITE["scores"](data, n)
    dt = lambda s: datetime.fromisoformat(s.replace("Z", "+00:00"))
    end = rows[US]["end"]
    pvp = []
    for row in rows.values():
        if row["kills"] and not row["coins"]:
            pvp.append(row["team"])
        row.update(pvp_rank=len(pvp) if row["team"] in pvp else None,
                   cost=row["kills"]-row["points"] if not row["coins"] and not row["evac"] else None,
                   start=realm["startedAt"], seconds=int((dt(end)-dt(realm["startedAt"])).total_seconds()))
    return rows, pvp


def near(t, name):
    return name in t and 0.9 <= t[name]["distance"] / t[US]["distance"] <= 1.1


def aggregate(rows):
    if not rows:
        return ["—"]*8
    distance = sum(r["distance"] for r in rows)
    fields = ["distance", "kills", "deaths", "cost", "points", "tournament"]
    values = [st.mean(r[k] for r in rows) if all(r[k] is not None for r in rows) else None
              for k in fields]
    values += [1000*sum(r[k] for r in rows)/distance if distance else None for k in ["kills","deaths"]]
    return ["—" if v is None else f"{v:.2f}".replace(".",",") for v in values]


def save(name, rows):
    with (HERE/name).open("w", encoding="utf8", newline="") as out:
        writer = csv.DictWriter(out, fieldnames=list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--include-51", action="store_true")
    args = parser.parse_args()
    data = fetch()
    ids = [49,50] + ([51] if args.include_51 else [])
    tabs = {n:table(data,n) for n in ids}
    leaders = set.intersection(*(set(tabs[n][1][:20]) for n in [49,50])) - {US}
    control = {name for name in leaders if all(near(tabs[n][0],name) for n in [49,50])}
    lines = ["# Скорость 8. Завершённые раунды", "",
             "| Раунд | Версия | Команд | Секунд¹ | Место | Место PvP | Турн. | Игр. | Топ-10/20 поля | Топ-10/20 PvP |",
             "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    details = []
    for n,(t,pvp) in tabs.items():
        field = list(t.values())
        r = t[US]
        version = "2.5" if n==51 else "2.4"
        lines.append(f"| {n} | {version} | {len(t)} | {r['seconds']} | {r['rank']} | {r['pvp_rank'] or '—'} "
                     f"| {r['tournament']} | {r['points']} | {field[9]['points']}/{field[19]['points']} "
                     f"| {t[pvp[9]]['points']}/{t[pvp[19]]['points']} |")
        for name in sorted(leaders | {US}):
            if name in t:
                details.append(dict(**t[name], our_version=version, near=int(near(t,name)),
                                    fixed_peer=int(name in control)))
    lines += ["","¹ Интервал startedAt–endedAt общий для раунда. Фактическое участие команд неизвестно.",
              "", "## Сопоставление за 49–50", "",
              "| Команда | Дистанция | Убито | Погибло | Остаток | Игр. | Турн. | Убито/1000 | Погибло/1000 |",
              "|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    def add(name, rows):
        lines.append("| " + " | ".join([name, *aggregate(rows)]) + " |")
    for team in [US,*sorted(control)]:
        add(team, [tabs[n][0][team] for n in [49,50]])
    add(f"Близкая дистанция ({len(control)})", [tabs[n][0][name] for n in [49,50] for name in control])
    add(f"Все устойчивые ({len(leaders)})", [tabs[n][0][name] for n in [49,50] for name in leaders])
    if args.include_51:
        t,pvp = tabs[51]
        lines += ["","## Раунд 51 отдельно", "",
                  "| Команда | Дистанция | Убито | Погибло | Остаток | Игр. | Турн. | Убито/1000 | Погибло/1000 |",
                  "|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
        add(US,[t[US]])
        for name in sorted(control):
            if name not in t:
                add(name + " (нет записи)", [])
                continue
            flags = [label for label,valid in [("вне ±10%",near(t,name)),("вне PvP",name in pvp)] if not valid]
            add(name + (" ("+", ".join(flags)+")" if flags else ""),[t[name]])
        xs = [t[name] for name in control if name in pvp and near(t,name)]
        add(f"Остались сопоставимы ({len(xs)})",xs)
        lines += ["",f"Из {len(leaders)} устойчивых в 49–50 снова в топ-20 PvP попали {len(leaders & set(pvp[:20]))}."]
    lines += ["","Порог дан в игровых очках. Остаток равен убийствам за вычетом игровых очков при нуле эвакуаций. "
              "Устойчивость определяется на 49–50. Методика в [отчёте](report.md)."]
    save("peers.csv",details)
    text = "\n".join(lines)+"\n"
    (HERE/"summary.md").write_text(text, encoding="utf8")
    print(text)


if __name__=="__main__":
    main()

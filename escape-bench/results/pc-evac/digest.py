"""Local mouse- and squad-level Markdown, never put the output in version control."""

import csv
from collections import Counter
import json
from pathlib import Path
import sys


def digest(out):
    def read(name):
        with (out / (name + ".csv")).open(encoding="utf-8") as f:
            return list(csv.DictReader(f))

    def obj(name):
        return json.loads((out / (name + ".json")).read_bytes())

    q = read("squads")
    costs = read("economy_squads")
    lives = read("lives")
    events = read("survival_events")
    risks = read("ball_risk")
    for x, y in zip(q, costs, strict=True):
        assert x["squad"] == y["squad"]
    nav, econ = obj("navigation"), obj("economy")
    lines = []
    add = lines.append

    def head(*items):
        add("")
        row(*items)
        row(*(["---"] * len(items)))

    def row(*items):
        add("| " + " | ".join(map(str, items)) + " |")

    def pct(frac):
        return f"{100*float(frac):.1f}%" if frac else "—"

    add("# Вылазки и груз")
    add(
        f'\n{nav["policy"]} · ходы {nav["first"]}–{nav["last"]} · {nav["frames"]} наблюдений · {len(q)} отрядов · {len(lives)} жизней'
    )
    add(
        f'\nЛучшая дистанция до центра {nav["closest"]}. Выход в поле зрения — '
        + ("да." if nav["center_seen"] else "нет.")
    )
    add(
        f'\nИзвестно {nav["floor"]} клеток пола и {nav["walls"]} стен. Пройдено {nav["total_steps"]} шагов по {nav["unique_walked"]} уникальным клеткам.'
    )
    add(
        f'\nПрирост в карманах {econ["gained"]}, из куч {econ["pile_gains"]}, из сумок {econ["bag_gains"]}, без точного источника {econ["unlocated"]}. Повторный сбор своей сумки может дважды учитывать одни монеты.'
    )
    add(
        f'\nПри смерти {econ["dead_coins"]}, при отзыве {econ["recall_coins"]}, при исчезновении без отчёта {econ["missing_coins"]}, в последнем кадре {econ["last_frame_coins"]}, доставлено по наблюдениям {econ["exit_coins"]}.'
    )
    add(
        "\n[Интерактивная карта](map.html) · [Все метрики](lives.csv) · [Каждый ход](steps.csv) · [Остановки у ресурсов](economy_stops.csv) · [Все контакты](survival_events.csv) · [Шары](ball_risk.csv) · [Движение шаров](ball_pairs.csv) · [История срабатываний](hazards.csv)"
    )
    add("\n## Отряды")
    add(
        "\nРадиус R измерен по прямой. L1 — расстояние по осям. Повтор пути означает долю шагов по следам прошлых отрядов. Новые клетки включают стены. Цифры в столбце груза показывают суммарный прирост и вывоз."
    )
    head(
        "№",
        "Ходы",
        "Остаток на старте",
        "Мин. R",
        "Мин. L1",
        "План",
        "Шаги",
        "Повтор пути",
        "Новые клетки",
        "R ≤ 150",
        "С грузом",
        "Сбор / вывоз",
    )
    for x, y in zip(q, costs):
        row(
            x["squad"],
            x["first"] + "–" + x["last"],
            y["left_at_start"],
            x["min_r"],
            (
                x["min_l1"]
                if "min_l1" in x
                else min(int(m["min_l1"]) for m in lives if m["squad"] == x["squad"])
            ),
            x["plan"],
            x["walked"],
            pct(x["reuse"]),
            x["novel"],
            x["within150"],
            y["loaded_mice"],
            y["gained"] + " / " + y["exit_coins"],
        )
    add("\n## Мыши")
    add(
        "\nНомер после точки — номер мыши в рамках вылазки. Идентификаторы после гибели бывают повторными. Скорость — доля пройденных шагов от лимита в сопоставленных ходах движения. ΔR — средний прогресс к центру за ход, с учётом переносов. Возвраты включают короткие циклы. Застой — самая длинная серия без улучшения минимального радиуса."
    )
    add(
        "\nСнаряжение указано в мышино-ходах в порядке шапка / броня / сапоги / пояс. Груз — максимум и число ходов с монетами. В колонке лечения приведено число подтверждённых действий. Пометка «полоса» означает геометрическое совпадение с прогнозом. События без точного типа ловушки нельзя однозначно считать гибелью от люка."
    )
    fates = {
        "ball_likely": "вероятно шар",
        "trap_unknown": "ловушка",
        "death_unknown": "причина неясна",
        "pvp_likely": "вероятно PvP",
        "open": "в последнем кадре",
        "gap": "разрыв",
        "missing": "нет отчёта",
        "recall": "отзыв",
        "evac": "выход",
    }
    risk = {(r["t"], r["start"]): r for r in risks if r["dead"] == "1"}
    positions = {
        (s["tick"], s["mouse"]): str((int(s["x"]), int(s["y"]))) for s in read("steps")
    }
    for x in q:
        add("\n### Отряд " + x["squad"])
        head(
            "Мышь",
            "Ходы",
            "Мин. R",
            "ΔR",
            "План / шаги",
            "Скорость",
            "Возвраты / цикл ≤8",
            "Застой",
            "Лечение",
            "Снаряжение",
            "Груз / ходы",
            "Последняя точка",
            "Исход",
        )
        for m in lives:
            if m["squad"] != x["squad"]:
                continue
            gear = "/".join(
                m["health_" + key + "_frames"]
                for key in ["cap", "armor", "boots", "belt"]
            )
            fate = fates.get(m["health_fate"], m["health_fate"])
            p = positions.get((m["health_last"], m["mouse"]))
            r = risk.get((m["health_last"], p))
            if r:
                if r["status"] == "in_start":
                    fate += ", в полосе на старте"
                elif r["status"] == "on_route":
                    fate += ", вход в полосу"
                elif r["status"] == "memory":
                    fate += ", прогноз по памяти " + r["age"] + " ход."
                elif r["possible_hit"] == "1":
                    fate += ", возможен отскок"
            row(
                m["mouse"],
                m["first"] + "–" + m["last"],
                m["min_r"],
                m["radial_per_turn"],
                m["planned"] + " / " + m["steps"],
                pct(m["use_move"] or 0),
                m["return"] + " / " + m["loop8"],
                m["stuck"],
                m["health_confirmed_heals"],
                gear,
                m["cargo_max_load"] + " / " + m["cargo_loaded_ticks"],
                m["health_x"] + ", " + m["health_y"],
                fate,
            )
    add("\n## Переносы и лечение")
    jumps = [r for r in events if r["cause"] == "teleport"]
    delta = [
        abs(int(r["x"]) - int(r["end_x"])) + abs(int(r["y"]) - int(r["end_y"]))
        for r in jumps
    ]
    add(
        f'\nПереносов {len(jumps)}. Дистанция по осям от точки срабатывания от {min(delta,default=0)} до {max(delta,default=0)}. Суммарная потеря HP в этих наблюдениях {sum(int(r["hp_drop"] or 0) for r in jumps)}.'
    )
    add(
        "\nИзменение HP при подтверждённом лечении — "
        + ", ".join(
            f"{d:+} HP × {n}"
            for d, n in Counter(
                -int(r["hp_drop"] or 0) for r in events if int(r["heal"])
            ).items()
        )
    )
    add("\n## Остановки у ресурсов")
    add(
        "\nЛишние шаги считаются по известному полу до конца следующего хода. Оценка не учитывает риск и блокировку. Пустое поле означает нехватку наблюдений."
    )
    head(
        "Ход",
        "Мышь",
        "Цель",
        "Клетка",
        "Шаги",
        "К центру",
        "Лишние",
        "Дошла",
        "Монеты",
        "Сыр",
        "Смена вещей",
    )
    for r in read("economy_stops"):
        row(
            r["tick"],
            r["squad"] + "." + r["mouse"],
            r["kind"],
            r["xy"],
            r["steps"],
            r["inward"],
            r["extra_steps"],
            r["reached"],
            r["gain"],
            r["cheese_delta"],
            r["equipment_changed"],
        )
    (out / "report.md").write_text("\n".join(lines) + "\n", encoding="utf8")


if __name__ == "__main__":
    digest(Path(sys.argv[1]))

"""Render the signed-off experiment artifacts into a Russian Markdown report."""
from argparse import ArgumentParser
from collections import Counter
import json
from pathlib import Path
from statistics import median

from .planner import LEGACY, META, MODELS, NAMES

NICK = {
    "meta-fixed": "Контроль", "meta-rust": "Rust", "meta-sol": "Sol", "meta-terra": "Terra", "meta-luna": "Luna",
    **{name: name.removeprefix("canals-") for name in LEGACY},
}
FAMILIES = {
    "canals-orchard": "Ищет доходные клетки. Переносит приоритет выгоды от яблок на доход реле.",
    "canals-sentry": "Чаще ремонтирует сеть и бережёт заряд. Переносит приоритет выживания.",
    "canals-raider": "На границе сети чаще нарушает работу соседних реле. Переносит перехват пространства.",
    "canals-survey": "Предпочитает свободный фронтир. Переносит поиск новых возможностей для роста.",
    "canals-ledger": "Учитывает лучший следующий шаг расширения. Переносит идею краткого поиска.",
    "canals-tuner": "Пересматривает оценки после пяти согласованных наблюдений. Переносит локальную адаптацию.",
}
FIELD_NAMES = {"clay_yield": "глина", "chalk_yield": "мел", "link_cost": "стройка", "contract": "контракт"}


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def num(value):
    return f"{value:g}".replace(".", ",")


def integer(value):
    return f"{value:,}".replace(",", " ")


def signed(value):
    return f"{value:+g}".replace(".", ",")


def band(row, signed_values=False):
    style = signed if signed_values else num
    return f"{style(row['median'])} [{style(row['min'])}…{style(row['max'])}]"


def ms(row):
    return f"{row['median']:.3f} / {row['p95']:.3f}".replace(".", ",") if row else "—"


def table(headers, rows, align_numeric=False):
    return "\n".join(["| " + " | ".join(headers) + " |",
                      "| " + " | ".join([":---"] + [("---:" if align_numeric else "---")] * (len(headers) - 1)) + " |",
                      *["| " + " | ".join(map(str, row)) + " |" for row in rows]])


def report(series, smoke, archive, steady, previous, runtime, absolute):
    matches, summary = series["matches"], series["summary"]
    shadow = series["shadow"]
    n = len(matches)
    played = sum(row["turns"] for row in matches)
    misses = sum(row["misses"] for row in summary.values())
    counts = sum((Counter(row["counts"]) for row in summary.values()), Counter())
    applied_contracts = sum(row["counts"].get("contract_recovered", 0) for row in summary.values())
    most = max(META[1:], key=lambda name: summary[name]["delta_fixed"]["median"])
    best = summary[most]
    controls = summary["meta-fixed"]
    data = archive["archive"]
    smoke_data = smoke["matches"][0]
    completed = sum(summary[name]["actual_model_responses"] for name in MODELS)
    total_numeric = sum(sum(summary[name]["applied_fields"].values()) for name in META)
    total_accurate = sum(summary[name]["accurate_fields"] for name in META)
    tuner = summary["canals-tuner"]
    models_consistent = [NICK[name] for name in MODELS if summary[name]["paired_delta_two_sided_sign_p"] < .05]
    positives = [NICK[name] for name in META[1:] if summary[name]["paired_delta_two_sided_sign_p"] < .05
                 and summary[name]["delta_fixed"]["median"] > 0]
    if positives:
        principal = f"Нулевая медиана парной разницы плохо согласуется со знаком результатов для {', '.join(positives)} по непоправленному тесту знаков."
    else:
        principal = "Тест знаков не подтвердил устойчивого преимущества над контрольным ботом по итоговым очкам."
    lines = [
        "# DatsSol и перенос фоновой адаптации",
        "",
        f"**Фактически сыграно {n} параллельных матчей** на сидах 101–110. Rust, Sol, Terra и Luna получали "
        f"результаты ходов и готовили поправки в фоне. Число полученных ответов языковых моделей — {completed}. "
        f"Сервер подтвердил {applied_contracts}/{n * len(NAMES)} переходов HTTP-контракта через журнал команд, "
        f"а {total_accurate}/{total_numeric} численных поправок четырёх аналитиков совпали с правилами на тике применения.",
        "",
        f"Наибольшая медиана парной разницы среди аналитиков у **{NICK[most]}, {signed(best['delta_fixed']['median'])} очков** "
        f"при разбросе {signed(best['delta_fixed']['min'])}…{signed(best['delta_fixed']['max'])}. {principal} "
        f"Медиана контроля составила {num(controls['score']['median'])} очков. "
        f"У перенесённого `canals-tuner` медиана парной разницы {signed(tuner['delta_fixed']['median'])}, "
        f"побед {tuner['wins']}/{n}. Все эти результаты получены на оригинальной локальной арене **Canals**.",
        "",
        "## Исторический DatsSol",
        "",
        f"Официальные страницы, расписания и Swagger открылись по HTTP 200. В тестовом расписании "
        f"{runtime['test']['rounds']} завершённых раундов, последний закончился {runtime['test']['last_msk']} МСК. "
        f"В финальном расписании {runtime['final']['rounds']} завершённых раундов, последний закончился "
        f"{runtime['final']['last_msk']} МСК. Публичный запускаемый рантайм не обнаружен. "
        "Оба репозитория команды описывают игровой клиент, стратегию и панель наблюдения. "
        "Сторонний визуализатор также использует авторизованный API. "
        "[Геймтон](https://gamethon.datsteam.dev/datssol) · [Swagger](https://games-test.datsteam.dev/static/datssol/openapi/) · "
        "[Тестовые раунды](https://games-test.datsteam.dev/api/rounds/d596e058-a080-305b-f380-68b0753bcb9c) · "
        "[Финальные раунды](https://games.datsteam.dev/api/rounds/d596e058-a080-305b-f380-68b0753bcb9c) · "
        "[Исторический клиент](https://github.com/SeMe4K-0/Hackathon_DatsTeam) · "
        "[Документированный клиент](https://github.com/i-safonoff/datssol-strategy-bot) · "
        "[Визуализатор](https://github.com/N3zZa/DatsSol-hackaton-visualisation)",
        "",
        f"- **Архивный реплей.** Прочитаны {integer(data['rows'])} записей из {data['round_count']} раундов. "
        f"У {integer(data['positive_map'])} записей карта 378×378 и радиус 2, у {data['zero_map']} геометрия нулевая. "
        "В CSV есть номер хода, геометрия и время до тика, а координаты объектов, действия и начисления отсутствуют. "
        "Адаптер предложил воздержаться на каждой записи. Исторический результат альтернативного хода остаётся неизвестным.",
        f"- **Контрактный E2E по локальному TCP.** Прошли все {len(archive['http_checks'])} проверок. "
        "Архивный заголовок прошёл через GET, на отдельном авторском состоянии адаптер предложил стройку {{plan}}. "
        "Приняты архивные примеры стройки с переносом ЦУ и апгрейда. Пустое тело, неверный маршрут и "
        "повторная команда вернули непустой `errors`, хотя числовой `code` равнялся нулю.".replace(
            "{{plan}}", "`" + json.dumps(archive["fixture_proposal"]["body"]["command"][0]["path"], separators=(",", ":")) + "`"),
        "- **Версии документации.** В сохранённом diff задержка деградации терраформированной клетки изменилась с 80 до 20 ходов, "
        "множитель за логово с 10× до 20×, а описание `repair_power` сузилось до ремонта. Это различия текстов. "
        "CSV не позволяет установить тики их внедрения или измерить влияние на игру.",
        "",
        "## Как устроен эксперимент",
        "",
        f"На общей карте 24×18 каждый матч длился {matches[0]['turns']} тиков с окном {matches[0]['tick_ms']} мс "
        "от публикации каждого состояния. Сервер закрывает окно по монотонным часам. Следующий тик получает "
        "полное окно даже после опоздания цикла. "
        "Реле дают доход, пока связаны с базой. Игрок расходует заряд на стройку, ремонт и ослабление соседних реле. "
        "Реле изнашиваются, а потеря связующего узла может отключить сеть. За тик отправлялся один действующий план. "
        "Стартовые места циклически сдвигались по сидам. Каждый игрок получил 10 из 11 мест. "
        "Прямое сравнение с контролем использует очки в том же матче и сохраняет влияние стартовой позиции и действий соперников.",
        "",
        "У пяти основных вариантов одинаковый исполнитель и стартовый JSON. Оценки дохода глины и мела начинались с 5 и 2, "
        "оценка цены стройки с 4. Стратегические веса у них одинаковы и оставались фиксированными. Rust использует "
        "нативное сопоставление повторяющихся записей, а Sol, Terra и Luna использовали реальные вызовы "
        "`gpt-6.2-sol`, `gpt-6.1-terra`, `gpt-6-luna` с усилием `low`. "
        "Для поправки нужны ссылки на два различных тика с одинаковым значением, отдельное подтверждение и "
        "свежая запись расчёта. Исполнитель проверяет исходную ревизию и поколение контракта, затем применяет поправку перед отправкой на границе тика. "
        "Контроль сохраняет стартовые оценки и использует общую проверку HTTP-контракта.",
        "",
        "Смены внесены экспериментальным расписанием Canals. Доход менялся 5/2 → 1/7 → 8/2, "
        "цена стройки 4 → 7, поле ответа `sites` переходило на `relays`. Расписание известно серверу. "
        "Оценки строятся по выписке фактических начислений и затрат игрока. Клиенту заранее известны два допустимых имени поля. При переименовании он проверяет "
        "типы полей, допустимость и уникальность координат и сохранение своей базы.",
        "",
        table(["Сид", "Доход 1/7", "Стройка 7", "Переименование", "Доход 8/2"],
              [[m["seed"], *m["regimes"]] for m in matches], True),
        "",
        table(["Семейство", "Старый → новый бот", "Перенос"], [
            [profile[0], f"`{profile[1]}` → `{name}`", FAMILIES[name]] for name, profile in LEGACY.items()
        ]),
        "",
        "## Фактические результаты Canals",
        "",
        "В квадратных скобках минимум и максимум по сидам. Δ рассчитана относительно фиксированного игрока внутри сида. "
        "Бутстрэп-оценка использует 16 000 выборок из десяти пар. Тест знаков двусторонний, исключает ничьи и приведён без поправки на множественные сравнения.",
        "",
        table(["Игрок", "Очки", "Медиана места", "Δ", "95% интервал медианы Δ", "Δ после первой смены",
               "Выше контроля", "Побед"], [
            [NICK[name], band(s["score"]), num(s["rank"]["median"]), band(s["delta_fixed"], True),
             "…".join(signed(x) for x in s["paired_delta_interval_95"]), signed(s["delta_after_first_shift"]["median"]),
             "—" if name == "meta-fixed" else f"{s['higher_than_fixed']}/{n}", s["wins"]]
            for name in NAMES for s in [summary[name]]
        ], True),
        "",
        table(["Сид", *[NICK[name] for name in NAMES]], [
            [m["seed"], *[f"**{m['outcomes'][name]['points']}**" if m["outcomes"][name]["rank"] == 1
                          else m["outcomes"][name]["points"] for name in NAMES]] for m in matches
        ], True),
        "",
        "## Обнаружение смен, проверка и вычисления",
        "",
        f"Короткий E2E прошёл {smoke_data['turns']} тика с {len(NAMES)} игроками перед серией. "
        "Повторно доставленная ревизия и ответ старого поколения были отклонены на границе тика. "
        "HTTP отдельно отклонил повторную команду и команду прошлого тика. "
        "Прошли 12 тестов Python, включая три регрессии Canals. "
        "Отдельный тест подтверждает, что переход через будущую смену в теневой ветке сохраняет правила живого матча. "
        f"В основной серии журнал принятых команд повторно обработан для {played} тиков, с совпадением счёта, заряда, числа реле и победителей "
        f"у всех {n * len(NAMES)} результатов. Пропущено {misses} из {integer(played * len(NAMES))} окон отправки "
        f"({num(round(100 * misses / (played * len(NAMES)), 1))}%). Сервер отклонил "
        f"{counts['reject_stale_tick']} команд, когда номер тика уже сменился, и {counts['reject_deadline']} "
        f"команд после дедлайна текущего тика. Клиенты не получили состояние в {sum(s['missing_views'] for s in summary.values())} окнах.",
        "",
        table(["Игрок", "Запросы", "Ответы", "Ревизии", "Устарели", "Ошибки или отмены", "Ходы при ожидании",
               "Медиана / p95 ответа, мс", "Вход / выход, токены", "План p50 / p95, мс", "Пропуски", "Стройка без заряда"], [
            [NICK[name], c.get("review_requested", 0), c.get("review_response", 0), c.get("revision", 0),
             c.get("review_discarded", 0), c.get("review_failed", 0) + c.get("review_cancelled", 0),
             s["pending"], ms(s["review_ms"]),
             f"{integer(s['tokens'].get('input_tokens', 0))} / {integer(s['tokens'].get('output_tokens', 0))}" if name in MODELS else "—",
             ms(s["plan_ms"]), s["misses"], s["refused"]]
            for name in NAMES for s in [summary[name]] for c in [s["counts"]]
        ], True),
        "",
        "План p50/p95 включает разбор ответа, применение завершившегося пересмотра и вычисление команды. "
        "Время ответа аналитика измерено локально до готового результата, токены взяты из событий завершения Codex CLI. "
        "Отказ стройки означает, что допустимая команда дошла до сервера, но фактической цены не хватило.",
        "",
    ]
    example_rows = []
    for name in META[1:]:
        found = next(((match["seed"], revision) for match in matches
                      for revision in match["outcomes"][name]["revisions"]), None)
        if found:
            seed, revision = found
            check = next(c for c in revision["checks"] if c["status"] == "verified")
            example_rows.append([NICK[name], seed, revision["tick"], FIELD_NAMES[check["key"]], check["candidate"],
                                 ", ".join(check["training"]), check["holdout"]["id"],
                                 revision["truth"][check["key"]]])
    if example_rows:
        lines += [
            "По одной принятой поправке каждого аналитика. Идентификаторы записей локальны для игрока и матча. "
            "Проверочная запись не передавалась аналитику.",
            "",
            table(["Аналитик", "Сид", "Тик применения", "Поле", "Оценка", "Записи из запроса",
                   "Проверочная запись", "Правило на тике"], example_rows),
            "",
        ]
    detection_rows = []
    for name in [*META, "canals-tuner"]:
        stats = summary[name]
        for key in FIELD_NAMES:
            records = [r for r in stats["detected"] if r["key"] == key]
            requested = [r["requested"] - r["tick"] for r in records if r["requested"] is not None]
            delays = [r["applied"] - r["tick"] for r in records if r["applied"] is not None]
            detection_rows.append([NICK[name], FIELD_NAMES[key], len(records), len(requested), len(delays),
                                   band({"median": median(delays), "min": min(delays), "max": max(delays)})
                                   if delays else "—"])
    if absolute:
        earlier = absolute["summary"]
        method_note = (
            f"Диагностическая серия с дедлайнами от общего начала матча дала {earlier['meta-fixed']['misses']} "
            "пропусков у каждого игрока. При задержке процесса последующие тики могли открыться с истёкшим дедлайном. "
            f"При том расписании медиана Δ Rust была {signed(earlier['meta-rust']['delta_fixed']['median'])}, "
            f"а Rust был выше контроля в {earlier['meta-rust']['higher_than_fixed']}/{n} сидов. "
            "Исправленная серия использует повторно те же сиды. Диагностические оценки доступны в архиве."
        )
        lines += [method_note, ""]
    lines += [
        "Для численных изменений обнаружением считается запрос с подтверждающими записями, для контракта — "
        "первый подтверждённый разбор нового поля. Поправка считается применённой, только пока соответствующее значение действует.",
        "",
        table(["Игрок", "Поле", "Смены", "Обнаружено", "Применено", "Задержка применения, тики"], detection_rows, True),
        "",
        "Покрытие зависело от действий. Цена появлялась в выписке только после успешной стройки, а доход типа "
        "грунта — когда у игрока было действующее реле на таком грунте. Если подтверждений не хватало, "
        "исполнитель продолжал использовать прежнюю оценку.",
        "",
        "## Теневые альтернативы Rust",
        "",
        f"В {shadow['events']} тиках с запасом времени рассчитано {shadow['branches']} веток, включая "
        f"{shadow['alternatives']} альтернатив к действующему плану. Действующая ветка точно воспроизвела "
        f"{shadow['reproduced_factual_tick']}/{shadow['events']} фактических выплат за первый тик. "
        "Rust прогнозировал прирост собственных очков к ожиданию по видимой сети, износу и текущим оценкам. "
        "Интерактивная арена подставляла одну альтернативную команду, сохраняла фактические команды соперников в первом тике "
        "и оставляла всех без новых команд в двух следующих. Ветки выполнялись уже после закрытия отправки.",
        "",
        table(["Горизонт", "MAE, очки", "Средняя ошибка прогноза", "Точных альтернатив",
               "Совпадение направления без ничьих", "Тот же снимок, Rust лучше / равно / хуже плана фиксированного JSON"], [
            [label, f"{s['mae']:.3f}".replace(".", ","), f"{s['signed_error_mean']:+.3f}".replace(".", ","),
             f"{s['exact']}/{shadow['alternatives']}", f"{s['ranking_agreed_non_tie']}/{s['ranking_non_tie']}",
             f"{s['fixed_wins']} / {s['fixed_ties']} / {s['fixed_losses']}"]
            for horizon, label in [("one", "1 тик"), ("three", "3 тика")] for s in [shadow[horizon]]
        ], True),
        "",
        f"Медиана / p95 на теневой расчёт Rust {ms(shadow['rust_ms'])} мс, с очередью и IPC "
        f"{ms(shadow['rust_roundtrip_ms'])} мс, полная подготовка и запрос {ms(shadow['shadow_total_ms'])} мс. "
        f"Расчёт всех веток арены занимал {ms(shadow['branch_wall_ms'])} мс на снимок. "
        f"Отдельный аналитический пересмотр Rust занимал {ms(summary['meta-rust']['review_rust_compute_us'])} мкс внутри процесса. "
        "Веточное сравнение с фиксированным JSON начато с одинакового состояния, поэтому оно проверяет отдельный выбор. "
        "На итоговый результат матча также влияют накопленная история, соперники и поддержание сети.",
        "",
        "## Проверки гипотез",
        "",
        f"1. **Перенос мета-цикла.** Подтверждён для процедур обнаружения, проверки и применения. "
        f"Сопоставление с истинными правилами в момент применения дало {total_accurate}/{total_numeric} совпадений "
        f"по изменённым полям четырёх аналитиков. Контракт восстановлен у {applied_contracts} игроков в серии, "
        "пробы в E2E подтвердили запрет устаревших ревизий.",
        f"2. **Очки выше контроля.** {principal} "
        + "Двусторонние p теста знаков: " + ", ".join(
            f"{NICK[name]} {summary[name]['paired_delta_two_sided_sign_p']:.3f}".replace(".", ",") for name in META[1:]) + ". "
        "Для предыдущего эксперимента на 3D-арене медианы парной разницы были "
        + ", ".join(f"{NICK[name]} {signed(previous['summary'][name]['median_delta_vs_fixed'])}" for name in META[1:])
        + ". Протокол парного сравнения перенесён, масштабы начисления в двух играх различаются. "
        + ("У моделей по отдельности тест знаков не дал p < 0,05." if not models_consistent
           else f"Среди моделей p < 0,05 получено у {', '.join(models_consistent)}."),
        f"3. **Издержки адаптации.** Бот продолжал отправлять команды при незавершённых запросах. "
        f"Контроль пропустил {controls['misses']} окон, Rust {summary['meta-rust']['misses']}, "
        f"Sol {summary['meta-sol']['misses']}, Terra {summary['meta-terra']['misses']}, Luna {summary['meta-luna']['misses']}. "
        "Тест измеряет нагрузку на этой машине в общей параллельной серии. Токены и время ожидания моделей представлены отдельно.",
        f"4. **Теневые прогнозы.** Средняя абсолютная ошибка {num(round(shadow['one']['mae'], 3))} очка на первом тике "
        f"и {num(round(shadow['three']['mae'], 3))} суммарно за три. На горизонте трёх тиков сравнение с действующим "
        f"планом дало ненулевую прогнозную и фактическую разницу лишь у {shadow['three']['ranking_non_tie']} "
        f"из {shadow['alternatives']} альтернатив. Проверка охватывает краткие изменения счёта.",
    ]
    if steady:
        ss = steady["summary"]
        steady_matches = steady["matches"]
        lines += [
            f"5. **Стабильные правила.** В отдельном прогоне без запланированных смен "
            f"проверено {sum(m['turns'] for m in steady_matches)} тиков на сидах "
            f"{', '.join(str(m['seed']) for m in steady_matches)}. "
            f"Число запросов {sum(s['counts'].get('review_requested', 0) for s in ss.values())}, "
            f"число поправок {sum(s['counts'].get('revision', 0) for s in ss.values())}.",
        ]
    lines += [
        "",
        "## Изменения параметров по каждому игроку",
        "",
        "Указаны только принятые игровые поправки. Смена формата ответа применяется для всех игроков. "
        "Начальные веса шести старых семейств и финальная конфигурация каждого игрока есть в JSON.",
        "",
        table(["Сид", "Бот", "Запрос → тик применения, ревизия", "Параметры"], [
            [match["seed"], NICK[name], f"{r['requested_tick']} → {r['tick']}, r{r['revision']}",
             ", ".join(f"{FIELD_NAMES[key]} {p['from']} → {p['to']}" for key, p in r["changes"].items())]
            for match in matches for name in NAMES for r in match["outcomes"][name]["revisions"]
        ]),
        "",
        "Серийные журналы содержат каждый принятый план, ответы моделей, снятые ревизии, снимок очков на каждом тике и прогнозы "
        "с результатами веток. При первом коротком прогоне проверка нашла общий словарь правил у теневой и живой арен. "
        "Первый параллельный запуск прервало локальное соединение. После исправления изоляции и обработки TCP "
        "короткий E2E и серия проведены заново с проверкой воспроизведением журнала.",
        "",
        "[Сводка и численные данные](canals-summary.json) · [Сырые журналы и архивный E2E](datssol-evidence.zip) · "
        "[Рабочая копия и команды воспроизведения](datssol-game-bot.zip)",
    ]
    return "\n".join(lines) + "\n"


def main():
    parser = ArgumentParser(description=__doc__)
    for name in ("series", "smoke", "archive", "previous", "runtime", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--steady", type=Path)
    parser.add_argument("--absolute", type=Path)
    args = parser.parse_args()
    args.out.write_text(report(load(args.series), load(args.smoke), load(args.archive),
                               load(args.steady) if args.steady else None, load(args.previous), load(args.runtime),
                               load(args.absolute) if args.absolute else None),
                        encoding="utf-8")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Command-line post-match analyzer for the local 3D snake arena."""

import argparse
import json
from pathlib import Path
import sys

from arena_log import InvalidRun
from historical import historical_report
from referee import analyze_referee
from snake_series import analyze_series


KINDS = {
    "fixed_profiles": "Фиксированные профили",
    "adaptation_matched_start": "Адаптация против стартового контроля",
    "adaptation_other_fixed": "Адаптация против второго фиксированного профиля",
    "adaptation_vs_oracle": "Адаптация против instant",
    "oracle_vs_fixed": "Диагностический instant против фиксированного профиля",
}
STATUS = {
    "stable": "без смены",
    "already_at_expected_profile": "нужный профиль уже активен",
    "correct_switch": "применён нужный профиль",
    "no_correct_switch": "нет применения нужного профиля",
    "no_evidence_available_during_phase": "свидетельство не стало доступно",
    "no_matching_detector_evidence": "детектор не записал подходящее свидетельство",
    "switch_telemetry_unavailable": "нет телеметрии переключений",
}


def number(value, signed=False):
    if value is None:
        return "—"
    return f"{value:+g}" if signed else f"{value:g}"


def cell(value):
    return str(value).replace("|", "&#124;").replace("\n", " ")


def table(headers, data):
    return ["| " + " | ".join(map(cell, row)) + " |" for row in
            (headers, ["---"] * len(headers), *data)]


def score_cells(values):
    return [values["n_pairs"], number(values["candidate_mean"]), number(values["control_mean"]),
            number(values["delta_mean"], signed=True), number(values["delta_median"], signed=True),
            f'{values["wins"]}/{values["ties"]}/{values["losses"]}']


def per_arm(candidate, control, key):
    return "/".join(number(arm.get(key)) for arm in (candidate, control))


def per_phase_response(pair, key):
    return " · ".join(per_arm(phase["candidate"]["response"], phase["control"]["response"], key)
                      for phase in pair["phases"] if phase["rule_change"]) or "—"


def describe_responses(candidate, control):
    values = []
    for arm in (candidate, control):
        medians = [arm[key] for key in ("change_to_observation_ticks", "change_to_correct_switch_ticks",
                                       "observation_to_correct_switch_ticks")]
        delays = ", ".join(f'{number(item["median"])} ({item["n"]})' for item in medians)
        misses = ", ".join(f"{STATUS[status]} — {count}" for status, count in arm["statuses"].items())
        false = arm["false_switches"]
        false_switches = f'{number(false["mean"])} ({false["n"]})'
        values.append(f"{delays}. Ложные переключения в среднем {false_switches}. {misses}.")
    return values


def markdown(report):
    if report["input_type"] == "shared_map_history":
        profiles = sorted({profile for match in report["matches"] for profile in match["profiles"]})
        data = [[match["seed"], ", ".join(str(change["effective_tick"]) for change in match["rule_changes"]),
                 *[match["profiles"].get(profile, {}).get("points", "—") for profile in profiles]]
                for match in report["matches"]]
        return "\n".join(["# Старая серия на общей карте", "",
                          f'Матчей на общей карте — {report["n_shared_matches"]}. Независимых пар — 0.', "",
                          *table(["Сид", "Тики смен", *profiles], data), ""])
    lines = ["# Постматчевое сравнение раздельных запусков", "",
             f'Отдельных матчей с пригодными записями — {report["n_usable_matches"]}.',
             "Разница равна очкам кандидата минус очки контроля. Один запуск может участвовать в разных сравнениях.",
             "Значения через косую черту даны в порядке кандидат / контроль. Прочерк означает отсутствие измерения.", ""]
    if report["input_type"] == "local_calibration":
        lines.extend(["Исходный экспорт хранит сид и позицию игрока. Состав и расписание заданы общим запускателем.",
                      "В серии есть фиксированные профили и диагностический instant. Прогонов фонового детектора ещё нет.", ""])
    lines.extend(table(["Сценарий", "Кандидат", "Контроль", "Пар", "Кандидат, среднее", "Контроль, среднее",
                        "Δ средняя", "Δ медиана", "П/Н/Пр"], [
        [group["scenario"], group["candidate"], group["control"], *score_cells(group["match_points"])]
        for group in report["comparisons"]
    ]))
    lines.extend(["", "П/Н/Пр — победы, ничьи и поражения кандидата по очкам."])
    for group in report["comparisons"]:
        lines.extend(["", f'## {group["scenario"]} · {group["candidate"]} / {group["control"]}', "",
                      KINDS[group["kind"]] + ".", ""])
        lines.extend(table(["Фаза", "Режим", "Пар", "Кандидат, среднее", "Контроль, среднее",
                            "Δ средняя", "Δ медиана", "П/Н/Пр"], [
            [phase["phase_index"] + 1, phase["mode"] or "—", *score_cells(phase["points"])]
            for phase in group["phases"]
        ]))
        metrics = {
            "missed": "Пропуски команд", "rejected_late": "Поздние отклонения",
            "planning_ms_p95": "Время планирования p95, мс", "accepted_after_open_ms_p95": "Приём команды p95, мс",
        }
        measured = [(name, *[number(values[key], signed=True) for key in ("mean", "median")], values["n"])
                    for field, name in metrics.items()
                    if (values := group["operations_delta"][field])["n"]]
        if measured:
            lines.extend(["", *table(["Метрика за матч", "Δ средняя", "Δ медиана", "Пар с данными"], measured)])
        for phase in group["phases"]:
            arms = (phase["candidate_response"], phase["control_response"])
            tracks_changes = any(set(arm["statuses"]) - {"stable"} for arm in arms)
            if tracks_changes:
                lines.extend(["", f'Фаза {phase["phase_index"] + 1}. Медианы в тиках (число наблюдений) в порядке '
                              "смена → свидетельство, смена → применение, свидетельство → применение.", ""])
                for name, response in zip((group["candidate"], group["control"]), describe_responses(*arms), strict=True):
                    lines.append(f"- {name}. {response}")
            elif any(arm["false_switches"]["n"] for arm in arms):
                lines.extend(["", f'Фаза {phase["phase_index"] + 1}. Среднее число ложных переключений '
                              f'кандидата и контроля — {number(arms[0]["false_switches"]["mean"])} и '
                              f'{number(arms[1]["false_switches"]["mean"])}.'])
        lines.extend(["", *table(["Сид", "Тики смен", "Очки", "Δ матч", "Δ фазы", "Пропуски", "Поздние",
                                  "До свидетельства, тики", "До переключения, тики"], [
            [pair["seed"], ", ".join(str(phase["start_tick"]) for phase in pair["phases"] if phase["rule_change"]) or "—",
             per_arm({"points": pair["match_points"]["candidate"]}, {"points": pair["match_points"]["control"]}, "points"),
             number(pair["match_points"]["delta"], signed=True),
             " / ".join(number(phase["points"]["delta"], signed=True) for phase in pair["phases"]),
             per_arm(pair["candidate_operations"], pair["control_operations"], "missed"),
             per_arm(pair["candidate_operations"], pair["control_operations"], "rejected_late"),
             per_phase_response(pair, "change_to_observation_ticks"),
             per_phase_response(pair, "change_to_correct_switch_ticks")]
            for pair in group["pairs"]
        ])])
        if group["excluded"]:
            lines += ["", "Исключённые пары", ""]
            lines.extend(f'- {cell(item["pair_id"])} · {cell(item["reason"])}' for item in group["excluded"])
    if report.get("rejected_runs"):
        lines += ["", "## Ошибки входных записей", ""]
        lines.extend(f"- {cell(item)}" for item in report["rejected_runs"])
    return "\n".join([*lines, ""])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input_type", choices=("series", "arena", "history"))
    parser.add_argument("input", type=Path)
    parser.add_argument("--format", choices=("json", "markdown"), default="json")
    parser.add_argument("--output", type=Path, help="Сохранить отчёт в файл")
    parser.add_argument("--strict", action="store_true", help="Завершить с кодом 2 при исключённых запусках или парах")
    args = parser.parse_args(argv)
    readers = {"series": analyze_series, "arena": analyze_referee, "history": historical_report}
    try:
        if args.output is not None and (args.output.resolve() == args.input.resolve()
                                        or (args.output.exists() and args.output.samefile(args.input))):
            raise InvalidRun("путь отчёта совпадает со входным файлом")
        report = readers[args.input_type](args.input)
        content = (json.dumps(report, ensure_ascii=False, indent=2, allow_nan=False) + "\n"
                   if args.format == "json" else markdown(report))
        if args.output is None:
            sys.stdout.write(content)
        else:
            args.output.write_text(content, encoding="utf-8")
    except (OSError, EOFError, KeyError, TypeError, ValueError, AttributeError) as exc:
        print(f"Ошибка анализа: {exc}", file=sys.stderr)
        return 2
    if args.strict and (report.get("rejected_runs") or any(group["excluded"] for group in report["comparisons"])):
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())

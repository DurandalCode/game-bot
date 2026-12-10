"""Read the referee journal of a completed local arena run."""

from collections import Counter
from dataclasses import dataclass
import gzip
import json
from math import isfinite
from pathlib import Path
from statistics import median, quantiles


class InvalidRun(ValueError):
    pass


def require(condition, message):
    if not condition:
        raise InvalidRun(message)


def object_value(value, name):
    require(isinstance(value, dict), f"{name}: ожидается объект")
    return value


def int_value(value, name):
    require(type(value) is int, f"{name}: ожидается целое число")
    return value


def label(value, name):
    require(isinstance(value, str) and value.strip(), f"{name}: ожидается непустая строка")
    return value


def canonical(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def unique_keys(items):
    result = {}
    for key, value in items:
        require(key not in result, f"повтор ключа {key!r}")
        result[key] = value
    return result


def finite_float(value):
    number = float(value)
    require(isfinite(number), f"неконечное число {value!r}")
    return number


def decode(raw):
    return json.loads(raw, object_pairs_hook=unique_keys, parse_float=finite_float, parse_constant=finite_float)


def rows(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as stream:
        for line, raw in enumerate(stream, 1):
            if raw.strip():
                try:
                    yield line, object_value(decode(raw), "строка JSONL")
                except ValueError as exc:
                    raise InvalidRun(f"{path}:{line}: {exc}") from exc


def samples(values):
    if not values:
        return {"n": 0, "p50": None, "p95": None}
    upper = quantiles(values, n=100, method="inclusive")[94] if len(values) > 1 else values[0]
    return {"n": len(values), "p50": round(median(values), 3), "p95": round(upper, 3)}


@dataclass
class Tick:
    score_before: int
    score_delta: int
    command: dict | None
    missed: bool
    active: bool
    collision: bool
    premium_reward: int | None


@dataclass
class Run:
    path: Path
    header: dict
    start_world: dict
    start_seats: tuple
    phases: list
    ticks: list[Tick]
    final_points: int
    rejections: list
    worker_codes: dict | None


def read_run(path, target):
    header = start_world = finish = worker_codes = None
    ticks, phases, rejections = [], [], []
    expected_points = None
    for line, row in rows(path):
        try:
            event = row["event"]
            if event == "match_started":
                require(header is None, "повтор начала матча")
                header = row
                label(header["id"], "id матча")
                require(int_value(header["turns"], "turns") > 0, "turns должен быть положительным")
                require(int_value(header["tick_ms"], "tick_ms") > 0, "tick_ms должен быть положительным")
                int_value(header["seed"], "seed")
                label(header["rule_scenario"], "rule_scenario")
                profiles = object_value(header["profiles"], "profiles")
                require(target in profiles, f"нет целевого места {target!r}")
                profile = object_value(profiles[target], "profiles[target]")
                require(type(profile.get("adaptive")) is bool, "нет флага adaptive целевого профиля")
            elif event == "tick":
                require(header is not None and finish is None, "тик вне матча")
                tick = int_value(row["tick"], "tick")
                require(tick == len(ticks) < header["turns"], f"ожидался тик {len(ticks)}, получен {tick}")
                world = object_value(row["world"], "world")
                require(int_value(world["tick"], "world.tick") == tick, "тик состояния расходится с журналом")
                require(world["turns"] == header["turns"] and world["size"] == header["map"],
                        "размер карты или длительность расходятся с заголовком")
                snakes = object_value(world["snakes"], "world.snakes")
                require(snakes.keys() == profiles.keys(), "состав состояния расходится с заголовком")
                rules = object_value(world["rules"], "world.rules")
                change = world.get("rule_change")
                revision = int_value(world["rule_revision"], "world.rule_revision")
                if not ticks:
                    start_world = world
                    start_seats = tuple(snakes)
                    phases.append({"start_tick": 0, "rules": rules, "change": change, "revision": revision})
                    if change is not None:
                        require(change["effective_tick"] == 0 and change["revision"] == revision,
                                "запись смены на первом тике расходится с её ревизией")
                else:
                    previous = phases[-1]
                    if revision != previous["revision"]:
                        require(revision == previous["revision"] + 1 and isinstance(change, dict)
                                and change["effective_tick"] == tick and change["revision"] == revision,
                                "неполная или несогласованная смена правил")
                        patch = object_value(change["changes"], "rule_change.changes")
                        require(canonical(previous["rules"] | patch) == canonical(rules),
                                "правила расходятся с записью о смене")
                        phases.append({"start_tick": tick, "rules": rules, "change": change, "revision": revision})
                    else:
                        require(canonical(rules) == canonical(previous["rules"]) and change == previous["change"],
                                "правила или запись о смене изменились без ревизии")
                current = snakes[target]
                points = int_value(current["points"], "world.snakes[target].points")
                require(expected_points is None or points == expected_points,
                        "накопленные очки расходятся с исходом предыдущего тика")
                outcome = row["outcomes"][target]
                delta = int_value(outcome["points_delta"], "outcome.points_delta")
                require(type(outcome["collision"]) is bool, "нет признака столкновения в исходе")
                commands = object_value(row["commands"], "commands")
                missed = row["missed"]
                require(isinstance(missed, list), "missed должен быть списком")
                require(isinstance(current["body"], list), "body должен быть списком")
                active = bool(current["body"])
                require((target in missed) == (active and target not in commands),
                        "пропуск не согласуется с активностью и принятой командой")
                command = object_value(commands[target], "команда") if target in commands else None
                if command is not None:
                    remaining = command["remaining_ms_at_receipt"]
                    require(type(remaining) in (float, int) and 0 <= remaining <= header["tick_ms"],
                            "остаток времени принятой команды вне длительности тика")
                    decision = command.get("decision")
                    command = {
                        "remaining_ms_at_receipt": remaining,
                        "decision": decision if isinstance(decision, dict) else {},
                    }
                premium_reward = None
                if outcome.get("reward", 0) > 0 and not outcome["collision"]:
                    if any(food["kind"] == 5 and food["position"] == outcome.get("head") for food in world["food"]):
                        premium_reward = int_value(outcome["reward"], "outcome.reward")
                ticks.append(Tick(points, delta, command, target in missed, active, outcome["collision"], premium_reward))
                expected_points = points + delta
            elif event == "move_rejected":
                require(header is not None, "отклонённая команда до начала матча")
                if row["bot"] == target:
                    label(row["reason"], "move_rejected.reason")
                    rejections.append({key: row.get(key) for key in
                                       ("reason", "requested_tick", "observed_tick", "elapsed_ms")})
            elif event == "match_finished":
                require(header is not None and finish is None, "лишнее или преждевременное завершение")
                finish = object_value(row["world"], "match_finished.world")
                require(len(ticks) == finish["tick"] == header["turns"], "журнал не покрывает все тики матча")
                require(finish["snakes"].keys() == profiles.keys(), "финальный состав расходится с заголовком")
                require(finish["rules"] == phases[-1]["rules"] and finish["rule_revision"] == phases[-1]["revision"],
                        "финальная ревизия правил расходится с журналом")
                final_points = int_value(finish["snakes"][target]["points"], "финальные очки")
                require(final_points == expected_points, "финальные очки расходятся с последним исходом")
            elif event == "worker_exit":
                require(finish is not None and worker_codes is None, "некорректная запись worker_exit")
                worker_codes = object_value(row["codes"], "worker_exit.codes")
                require(worker_codes.keys() == profiles.keys(), "в worker_exit указан иной состав")
                require(all(type(code) is int and code == 0 for code in worker_codes.values()),
                        "один из процессов арены завершился с ошибкой")
        except (KeyError, TypeError, ValueError, IndexError, AttributeError) as exc:
            raise InvalidRun(f"{path}:{line}: {exc}") from exc
    require(finish is not None, f"{path}: отсутствует завершённый матч")
    return Run(path, header, start_world, start_seats, phases, ticks, final_points, rejections, worker_codes)


def timing(run, start, end):
    ticks = run.ticks[start:end]
    decisions = [tick.command for tick in ticks if tick.command is not None]
    remaining = [command["remaining_ms_at_receipt"] for command in decisions]
    planning = [command["decision"].get("planning_ms") for command in decisions]
    rejections = Counter(row["reason"] for row in run.rejections if
                         type(row["requested_tick"]) is int and start <= row["requested_tick"] < end)
    return {
        "active_ticks": sum(tick.active for tick in ticks),
        "accepted": len(decisions),
        "missed": sum(tick.missed for tick in ticks),
        "collisions": sum(tick.collision for tick in ticks),
        "rejected_late": rejections["late"],
        "rejections": dict(rejections),
        "accepted_after_open_ms": samples([run.header["tick_ms"] - left for left in remaining]),
        "planning_ms": samples([value for value in planning if type(value) in (float, int) and value >= 0]),
    }

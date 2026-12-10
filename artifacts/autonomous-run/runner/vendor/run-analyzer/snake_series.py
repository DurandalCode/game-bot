"""Analyze compact separate-run exports from the local 3D snake experiment."""

from collections import defaultdict
from math import isfinite
from pathlib import Path

from arena_log import InvalidRun, canonical, decode, int_value, label, object_value, require, rows
from report import pair_result, phase_response, summarize


TYPES = {
    "fixed_profiles": ("fixed", "fixed"),
    "adaptation_matched_start": ("adaptive", "fixed"),
    "adaptation_other_fixed": ("adaptive", "fixed"),
    "adaptation_vs_oracle": ("adaptive", "oracle"),
    "oracle_vs_fixed": ("oracle", "fixed"),
}


def read_series(path):
    if path.name.endswith((".jsonl", ".jsonl.gz")):
        stream = (row for _, row in rows(path))
        header = next(stream, None)
        require(header is not None and header.get("event") == "experiment", "JSONL должен начинаться с experiment")
        return header, list(stream), False
    data = object_value(decode(path.read_text(encoding="utf-8")), "входной JSON")
    if "experiment" in data:
        return object_value(data["experiment"], "experiment"), data["runs"], False
    header, runs = calibration_header(data)
    return header, runs, True


def calibration_header(original):
    """The historical launcher fixes the opponents and rules before creating the runs."""
    name = "snake-rule-switch-calibration"
    turns = int_value(original["turns"], "turns")
    midpoint = turns // 2
    roster = {"safe": "arena:safe", "greedy": "arena:greedy", "balanced": "arena:balanced"}
    if not original["opponents"]:
        roster = {}  # Kept distinct from the multiplayer series.
    expected = {"A": "low", "B": "high"}
    rewards = {"A": original["premium_reward_low"], "B": original["premium_reward_high"]}
    scenarios = {}
    for scenario in sorted({run["scenario"] for run in original["runs"]}):
        require(scenario in ("AA", "BB", "AB", "BA"), f"неизвестный сценарий калибровки {scenario!r}")
        phases = []
        for tick, mode in zip((0, midpoint), scenario, strict=True):
            rules = {"regular_reward": original["regular_reward"], "premium_reward": rewards[mode],
                     "collision_penalty": 5, "respawn_delay": 3, "horizontal_wrap": False}
            phases.append({"start_tick": tick, "mode": mode, "rules": rules, "expected_profile": expected[mode],
                           "rule_change": {"visibility": "hidden", "changes": {"premium_reward": rewards[mode]}}
                           if tick and scenario[0] != mode else None})
        fixed = ("high", "low") if scenario == "BB" else ("low", "high")
        comparisons = [{"kind": "fixed_profiles", "candidate": fixed[0], "control": fixed[1]}]
        if scenario[0] != scenario[1]:
            comparisons.extend({"kind": "oracle_vs_fixed", "candidate": "instant", "control": profile}
                               for profile in ("low", "high"))
        scenarios[scenario] = {"phases": phases, "comparisons": comparisons}
    header = {"schema_version": 1, "series": name, "turns": turns, "seeds": original["seeds"],
              "target": "player", "roster": roster, "scenarios": scenarios,
              "profiles": {"low": "fixed", "high": "fixed", "instant": "oracle"}}
    return header, original["runs"]


def phase_definition(phases, turns):
    require(isinstance(phases, list) and phases, "нужна хотя бы одна фаза")
    starts = [int_value(phase["start_tick"], "start_tick") for phase in phases]
    require(starts[0] == 0 and starts == sorted(set(starts)) and starts[-1] < turns,
            "фазы должны начинаться с нуля и идти по возрастанию внутри матча")
    previous_rules = None
    for start, end, phase in zip(starts, starts[1:] + [turns], phases, strict=True):
        label(phase["mode"], "mode")
        label(phase["expected_profile"], "expected_profile")
        rules = object_value(phase["rules"], "rules")
        change = phase.get("rule_change")
        if change is not None:
            patch = object_value(object_value(change, "rule_change")["changes"], "changes")
            require(patch and all(key in rules and canonical(rules[key]) == canonical(value)
                                 for key, value in patch.items()), "смена расходится с правилами фазы")
            if previous_rules is not None:
                require(canonical(previous_rules | patch) == canonical(rules), "смена не объясняет новые правила")
        elif previous_rules is not None:
            require(canonical(previous_rules) == canonical(rules), "правила изменились без смены")
        previous_rules = rules
        yield {**phase, "start_tick": start, "end_tick": end, "rule_change": phase.get("rule_change")}


def event_list(run, field, tick_key, turns):
    events = run.get(field)
    if events is None:
        return None
    require(isinstance(events, list), f"{field}: ожидается список или null")
    seen = set()
    for event in events:
        object_value(event, field)
        tick = int_value(event[tick_key], tick_key)
        require(0 <= tick < turns and tick not in seen, f"{field}: недопустимый или повторный тик {tick}")
        seen.add(tick)
    return sorted(events, key=lambda event: event[tick_key])


def detector_events(run, turns):
    events = event_list(run, "detector_evidence", "observed_tick", turns)
    if events is not None:
        for event in events:
            int_value(event["reward"], "detector_evidence.reward")
            int_value(event["old_estimate"], "detector_evidence.old_estimate")
            detection = int_value(event.get("detected_tick", event["observed_tick"]), "detected_tick")
            require(event["observed_tick"] <= detection <= turns, "detected_tick вне матча или раньше наблюдения")
    return events


def read_result(row, header, phases, legacy):
    seed = int_value(row["seed"], "seed")
    profile = label(row["profile"], "profile")
    scenario = label(row["scenario"], "scenario")
    turns = header["turns"]
    run_id = f"{seed}-{scenario}-{profile}" if legacy else label(row["match_id"], "match_id")
    start_fingerprint = None if legacy else label(row["start_fingerprint"], "start_fingerprint")
    require(isinstance(row["spawn"], list) and len(row["spawn"]) == 3
            and all(type(value) is int for value in row["spawn"]), "spawn: ожидаются три целые координаты")
    if not legacy or row.get("roster") is not None:
        require(canonical(row["roster"]) == canonical(header["roster"]), "состав запуска расходится с серией")
    points = int_value(row["points"], "points")
    phase_points = row["phase_points"]
    require(isinstance(phase_points, list) and len(phase_points) == len(phases), "не хватает очков по фазам")
    start_points = 0 if legacy else int_value(row.get("start_points", 0), "start_points")
    require(start_points + sum(int_value(value, "phase_points") for value in phase_points) == points,
            "очки матча расходятся с очками фаз")
    changes = [phase["start_tick"] for phase in phases if phase["rule_change"] is not None]
    actual_changes = row["change_ticks"] if not legacy else ([] if row["change_tick"] is None else [row["change_tick"]])
    require(isinstance(actual_changes, list) and canonical(actual_changes) == canonical(changes),
            "фактические тики смены расходятся со сценарием")
    collections = event_list(row, "premium_events", "tick", turns)
    switches = event_list(row, "profile_transitions", "tick", turns)
    detector = detector_events(row, turns)
    role = header["profiles"][profile]
    require(role in {"fixed", "adaptive", "oracle"}, f"недопустимый тип профиля {role!r}")
    initial = (phases[0]["expected_profile"] if role == "oracle" else profile) if legacy else label(
        row["initial_profile"], "initial_profile")
    if switches is not None:
        for switch in switches:
            label(switch["profile"], "profile_transitions.profile")
    if role == "fixed":
        require(not switches, "зафиксировано переключение у фиксированного профиля")
        require(initial == profile, "фиксированный запуск начался с другого профиля")
        switches = []
    if collections is not None:
        for event in collections:
            int_value(event["reward"], "premium_events.reward")
    events = [{"kind": "profile_switch", **switch} for switch in switches or ()]
    match_operations = validate_operations(row.get("operations", {}))
    if legacy:
        match_operations = {"collisions": int_value(row["collisions"], "collisions")}
    phase_operations = row.get("phase_operations", [{} for _ in phases])
    require(isinstance(phase_operations, list) and len(phase_operations) == len(phases)
            and all(isinstance(item, dict) for item in phase_operations), "phase_operations расходится с фазами")
    results = []
    for index, phase in enumerate(phases):
        start, end = phase["start_tick"], phase["end_tick"]
        reward = phase["rules"].get("premium_reward")
        changed = phase["rule_change"] is not None
        # The outcome of move t first appears in observation t + 1.
        opportunities = None if collections is None else [
            event["tick"] + 1 for event in collections
            if start <= event["tick"] < end - 1 and event["reward"] == reward and event.get("clean", True) is True
        ]
        annotated = None if detector is None else [
            {**event, "matches_change": bool(changed and start < event["observed_tick"] < end
                                            and event["reward"] == reward
                                            and event["old_estimate"] != reward
                                            and (opportunities is None or event["observed_tick"] in opportunities))}
            for event in detector if start <= event["observed_tick"] < end
        ]
        response = phase_response(start, end, changed, phase["expected_profile"], initial,
                                  events, opportunities, annotated, switches)
        response["profile_at_start"] = next((switch["profile"] for switch in reversed(switches or [])
                                             if switch["tick"] <= start), initial)
        results.append({**phase, "points": phase_points[index], "response": response,
                        "operations": validate_operations(phase_operations[index])})
    return {"id": run_id, "initial_profile": initial, "points": points, "operations": match_operations,
            "phases": results, "spawn": row["spawn"], "start_fingerprint": start_fingerprint}


def validate_operations(operations):
    object_value(operations, "operations")
    for key in ("active_ticks", "accepted", "missed", "collisions", "rejected_late"):
        if operations.get(key) is not None:
            require(int_value(operations[key], key) >= 0, f"{key} должен быть неотрицательным")
    for key in ("planning_ms", "accepted_after_open_ms"):
        if operations.get(key) is not None:
            timing = object_value(operations[key], key)
            for name in ("p50", "p95"):
                value = timing.get(name)
                require(value is None or (type(value) in (float, int) and isfinite(value) and value >= 0),
                        f"{key}.{name}: ожидается неотрицательное время или null")
    return operations


def analyze_series(path):
    header, data, legacy = read_series(path)
    require(header["schema_version"] == 1, "неподдерживаемая версия контракта")
    series = label(header["series"], "series")
    require(int_value(header["turns"], "turns") > 0, "turns должен быть положительным")
    label(header["target"], "target")
    object_value(header["roster"], "roster")
    configured = object_value(header["scenarios"], "scenarios")
    require(configured and any(config["comparisons"] for config in configured.values()), "план сравнений пуст")
    phases = {name: list(phase_definition(config["phases"], header["turns"])) for name, config in configured.items()}
    seeds = [int_value(seed, "seed") for seed in header["seeds"]]
    require(seeds and len(seeds) == len(set(seeds)), "в списке запланированных сидов есть дубликаты или он пуст")
    runs, identifiers, rejected = {}, set(), []
    by_key = defaultdict(list)
    for position, row in enumerate(data, 1):
        try:
            require(row.get("event", "run") == "run", "ожидается запись run")
            key = (row["scenario"], int_value(row["seed"], "seed"), row["profile"])
            require(key[1] in seeds, "сид отсутствует в плане серии")
            by_key[key].append((position, row))
        except (KeyError, TypeError, ValueError, AttributeError) as exc:
            rejected.append({"record": position, "reason": str(exc)})
    id_counts = defaultdict(int)
    for entries in by_key.values():
        for _, row in entries:
            if isinstance(row.get("match_id"), str):
                id_counts[row["match_id"]] += 1
    for key, entries in by_key.items():
        try:
            require(len(entries) == 1, "дубликат (сценарий, сид, профиль)")
            _, row = entries[0]
            if not legacy:
                require(id_counts.get(row.get("match_id")) == 1, "повтор или отсутствие id матча")
            result = read_result(row, header, phases[key[0]], legacy)
            require(result["id"] not in identifiers, "повтор id матча")
            runs[key] = result
            identifiers.add(result["id"])
        except (KeyError, TypeError, ValueError, AttributeError) as exc:
            rejected.append({"scenario": key[0], "seed": key[1], "profile": key[2], "reason": str(exc)})
    groups = []
    for scenario, config in configured.items():
        seen = set()
        for comparison in config["comparisons"]:
            kind, candidate, control = (comparison[field] for field in ("kind", "candidate", "control"))
            require(candidate != control and (kind, candidate, control) not in seen, "дубликат сравнения")
            require((header["profiles"][candidate], header["profiles"][control]) == TYPES[kind],
                    "типы сравниваемых профилей расходятся с планом")
            seen.add((kind, candidate, control))
            pairs, excluded = [], []
            for seed in seeds:
                first, second = runs.get((scenario, seed, candidate)), runs.get((scenario, seed, control))
                try:
                    require(first is not None and second is not None, "нет одного или обоих запусков")
                    require(first["spawn"] == second["spawn"], "разные стартовые позиции")
                    require(first["start_fingerprint"] == second["start_fingerprint"], "разное начальное состояние")
                    require(kind != "adaptation_matched_start" or first["initial_profile"] == second["initial_profile"],
                            "адаптация и контроль начали с разных профилей")
                    require(kind != "adaptation_other_fixed" or first["initial_profile"] != second["initial_profile"],
                            "адаптация и второй фиксированный профиль начали с одного профиля")
                    pairs.append(pair_result(f"{scenario}/{seed}", seed, first, second, {
                        "spawn": first["spawn"], "target": header["target"], "opponents": header["roster"],
                        "start_fingerprint": first["start_fingerprint"],
                    }))
                except InvalidRun as exc:
                    excluded.append({"pair_id": f"{scenario}/{seed}", "seed": seed, "reason": str(exc)})
            groups.append(summarize({"series": series, "scenario": scenario, "kind": kind, "candidate": candidate,
                                     "control": control, "pairs": pairs, "excluded": excluded}))
    return {"schema_version": 1, "source": str(Path(path).resolve()),
            "input_type": "local_calibration" if legacy else "separate_runs",
            "verification": "spawn_and_series_roster" if legacy else "recorded_start_fingerprint_and_series_roster",
            "n_usable_matches": len(identifiers),
            "rejected_runs": rejected, "comparisons": groups}

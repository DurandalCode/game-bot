"""Pair separate arena referee logs using an explicit comparison plan."""

from collections import Counter
import hashlib

from arena_log import canonical, decode, int_value, label, read_run, require, rows, timing
from report import pair_result, phase_response, summarize
from snake_series import TYPES, detector_events


def fingerprint(value):
    return hashlib.sha256(canonical(value).encode("utf-8")).hexdigest()


def arm(run, target, phase_labels, sidecar):
    events, switches, revision = [], [], None
    target_profile = run.header["profiles"][target]
    observed_profiles = []
    for tick, record in enumerate(run.ticks):
        if record.command is None:
            continue
        decision = record.command["decision"]
        measurements = decision.get("measurements") or []
        for measurement in measurements:
            events.append({"kind": "rule_measurement", "tick": tick, "measurement": measurement})
            if isinstance(measurement, dict) and measurement.get("switch"):
                events.append({"kind": "estimator_switch", "tick": tick, "measurement": measurement})
        if decision.get("learned"):
            events.append({"kind": "learned_rule", "tick": tick, "measurement": decision["learned"]})
        if decision.get("strategy_revision") is not None and decision["strategy_revision"] != revision:
            if revision is not None or decision["strategy_revision"] != 1:
                events.append({"kind": "accepted_strategy_revision", "tick": tick,
                               "revision": decision["strategy_revision"], "strategy": decision.get("strategy")})
            revision = decision["strategy_revision"]
        active = decision.get("active_profile")
        if isinstance(active, str):
            observed_profiles.append((tick, active))
    initial = target_profile.get("initial_profile")
    if sidecar is not None:
        for record in sidecar.get("meta_reviews", []):
            events.append({"kind": "review", **record})
        for record in sidecar.get("strategy_updates", []):
            events.append({"kind": "strategy_update", **record})
        if "profile_transitions" in sidecar:
            switches = sorted(sidecar["profile_transitions"], key=lambda item: int_value(item["tick"], "tick"))
            initial = sidecar.get("initial_profile", initial)
        else:
            switches = None
    else:
        switches = None
    if switches is None and observed_profiles and isinstance(initial, str):
        switches = []
        previous = initial
        for tick, active in observed_profiles:
            if active != previous:
                switches.append({"tick": tick, "profile": active, "source": "accepted_command"})
                previous = active
    if switches is not None:
        require(isinstance(initial, str), "нет начального профиля для журнала переключений")
        switch_ticks = [int_value(item["tick"], "тики переключений") for item in switches]
        require(switch_ticks == sorted(set(switch_ticks)) and all(0 <= tick < len(run.ticks) for tick in switch_ticks),
                "повтор или невозможный тик переключения")
        for item in switches:
            label(item["profile"], "profile")
            events.append({"kind": "profile_switch", **item})
    events = sorted((item for item in events if type(item.get("tick")) is int), key=lambda item: item["tick"])
    results = []
    ends = [phase["start_tick"] for phase in run.phases[1:]] + [len(run.ticks)]
    detector = detector_events(sidecar or {}, len(run.ticks))
    for index, (phase, end) in enumerate(zip(run.phases, ends, strict=True)):
        start = phase["start_tick"]
        mode, expected = phase_labels[index].get("mode"), phase_labels[index].get("expected_profile")
        changed = phase["change"] is not None
        change = phase["change"]
        tracks_reward = changed and "premium_reward" in change["changes"]
        reward = phase["rules"].get("premium_reward")
        opportunities = [
            tick + 1 for tick in range(start, end - 1) if run.ticks[tick].premium_reward == reward
        ] if tracks_reward else None
        evidence = None if detector is None else [
            {**event, "matches_change": bool(tracks_reward and event["observed_tick"] in opportunities
                                            and event["reward"] == reward and event["old_estimate"] != reward)}
            for event in detector if start <= event["observed_tick"] < end
        ]
        response = phase_response(start, end, changed, expected, initial, events, opportunities, evidence, switches)
        results.append({"start_tick": start, "end_tick": end, "mode": mode, "expected_profile": expected,
                        "rules": phase["rules"], "rule_change": phase["change"], "response": response,
                        "operations": timing(run, start, end),
                        "points": sum(t.score_delta for t in run.ticks[start:end])})
    operations = timing(run, 0, len(run.ticks))
    operations["rejections"] = dict(Counter(item["reason"] for item in run.rejections))
    operations["rejected_late"] = operations["rejections"].get("late", 0)
    operations["rejection_events"] = run.rejections
    return {"id": run.header["id"], "points": run.final_points, "phases": results, "operations": operations}


def role(profile):
    if profile.get("profile_role") == "oracle":
        return "oracle"
    return "adaptive" if profile["adaptive"] else "fixed"


def sidecar(item, path, target, base):
    source = base / item["telemetry"] if "telemetry" in item else path.with_name(f"{target}.json")
    if "telemetry" not in item and not source.is_file():
        return None
    return decode(source.read_text(encoding="utf-8"))


def read_pair(raw, base):
    target = label(raw["target"], "target")
    scenario = label(raw["scenario"], "scenario")
    arms = [raw["candidate"], raw["control"]]
    paths = [(base / item["log"]).resolve() for item in arms]
    require(paths[0] != paths[1], "один и тот же журнал в обеих частях пары")
    first, second = [read_run(path, target) for path in paths]
    a, b = first.header, second.header
    seed = int_value(raw["seed"], "seed")
    require(a["id"] != b["id"], "один id матча в обеих частях пары")
    require(a["seed"] == b["seed"] == seed, "сиды не совпадают с парой")
    require(a["rule_scenario"] == b["rule_scenario"] == scenario, "сценарии не совпадают с парой")
    for field in ("map", "turns", "tick_ms", "lives", "rules_shuffled"):
        require(canonical(a.get(field)) == canonical(b.get(field)), f"различается {field}")
    require(first.start_seats == second.start_seats, "различается порядок мест")
    require(canonical(first.start_world) == canonical(second.start_world), "различается стартовое состояние")
    require(canonical(first.phases) == canonical(second.phases), "различается фактическое расписание правил")
    opponents = {name: profile for name, profile in a["profiles"].items() if name != target}
    require(canonical(opponents) == canonical({name: profile for name, profile in b["profiles"].items() if name != target}),
            "различаются соперники или их настройки")
    target_a, target_b = a["profiles"][target], b["profiles"][target]
    kind = raw["kind"]
    require((role(target_a), role(target_b)) == TYPES[kind], "роли в журнале расходятся с планом")
    if kind == "adaptation_matched_start":
        for key in ("strategy", "search", "backend", "delay_ms", "spike_probability", "initial_profile"):
            require(canonical(target_a.get(key)) == canonical(target_b.get(key)),
                    f"адаптация и контроль различаются на старте по {key}")
        require("strategy" in target_a and "strategy" in target_b, "стартовая стратегия недоступна")
    phases = raw.get("phases")
    if phases is None:
        phases = [{"mode": scenario} if len(first.phases) == 1 else {} for _ in first.phases]
    else:
        require([item["start_tick"] for item in phases] == [item["start_tick"] for item in first.phases],
                "фазы плана расходятся с фактическими тиками")
    results = [arm(run, target, phases, sidecar(item, path, target, base))
               for run, item, path in zip((first, second), arms, paths, strict=True)]
    require(all(role(profile) != "fixed" or not any(
        entry["kind"] in {"accepted_strategy_revision", "profile_switch", "strategy_update"}
        for phase in result["phases"] for entry in phase["response"]["events"])
        for profile, result in zip((target_a, target_b), results, strict=True)),
        "у фиксированного профиля изменилась стратегия")
    body = first.start_world["snakes"][target]["body"]
    conditions = {"start_fingerprint": fingerprint(first.start_world), "spawn": body[0] if body else None,
                  "target": target, "opponents": opponents, "tick_ms": a["tick_ms"], "turns": a["turns"]}
    group_config = canonical([target, a["map"], a["turns"], a["tick_ms"], a["lives"],
                              a.get("rules_shuffled"), opponents, target_a, target_b])
    return pair_result(raw["pair_id"], seed, *results, conditions), group_config


def analyze_referee(path):
    groups, rejected = {}, []
    for line, raw in rows(path):
        try:
            candidate, control = [label(raw[field]["profile"], field) for field in ("candidate", "control")]
            require(candidate != control, "нужны разные имена профилей")
            key = tuple(label(raw[field], field) for field in ("series", "scenario", "kind")) + (candidate, control)
            pair_id = label(raw["pair_id"], "pair_id")
            seed = int_value(raw["seed"], "seed")
        except (KeyError, TypeError, ValueError, AttributeError) as exc:
            rejected.append({"record": line, "reason": str(exc)})
            continue
        groups.setdefault(key, []).append((line, pair_id, seed, raw))
    require(groups or rejected, "план пар пуст")
    comparisons, used = [], set()
    for (series, scenario, kind, candidate, control), inputs in groups.items():
        seeds = Counter(seed for _, _, seed, _ in inputs)
        pair_names = Counter(name for _, name, _, _ in inputs)
        valid, excluded = [], []
        for line, name, seed, raw in inputs:
            try:
                require(seeds[seed] == pair_names[name] == 1, "дубликат сида или id пары в сравнении")
                pair, config = read_pair(raw, path.parent)
                valid.append((line, pair, config))
            except (OSError, EOFError, KeyError, TypeError, ValueError, AttributeError) as exc:
                excluded.append({"record": line, "pair_id": name, "seed": seed, "reason": str(exc)})
        config_set = {config for _, _, config in valid}
        ids = Counter(pair[arm] for _, pair, _ in valid for arm in ("candidate_run", "control_run"))
        pairs = []
        for line, pair, _ in valid:
            if ids[pair["candidate_run"]] > 1 or ids[pair["control_run"]] > 1 or len(config_set) != 1:
                why = ("журнал использован в нескольких парах одного сравнения"
                       if ids[pair["candidate_run"]] > 1 or ids[pair["control_run"]] > 1
                       else "изменились конфигурации внутри сравнения")
                excluded.append({"record": line, "pair_id": pair["pair_id"], "seed": pair["seed"], "reason": why})
            else:
                pairs.append(pair)
                used.update((pair["candidate_run"], pair["control_run"]))
        comparisons.append(summarize({"series": series, "scenario": scenario, "kind": kind, "candidate": candidate,
                                      "control": control, "pairs": pairs, "excluded": excluded}))
    return {"schema_version": 1, "source": str(path.resolve()), "input_type": "local_arena_referee",
            "verification": "full_start_state_and_logged_rules",
            "n_usable_matches": len(used), "rejected_runs": rejected, "comparisons": comparisons}

"""Calculate descriptive statistics over confirmed pairs."""

from collections import Counter
from statistics import mean, median

from arena_log import canonical


def difference(candidate, control):
    return {"candidate": candidate, "control": control,
            "delta": None if candidate is None or control is None else candidate - control}


def distribution(values):
    return {"n": len(values), "mean": round(mean(values), 3) if values else None,
            "median": median(values) if values else None}


def score_comparison(items):
    values = [item["delta"] for item in items]
    return {
        "n_pairs": len(items),
        "candidate_mean": distribution([item["candidate"] for item in items])["mean"],
        "control_mean": distribution([item["control"] for item in items])["mean"],
        "delta_mean": distribution(values)["mean"],
        "delta_median": median(values) if values else None,
        "wins": sum(value > 0 for value in values),
        "ties": values.count(0),
        "losses": sum(value < 0 for value in values),
    }


RESPONSE_METRICS = (
    "change_to_observation_ticks", "change_to_detector_ticks", "change_to_correct_switch_ticks",
    "observation_to_correct_switch_ticks", "detector_to_correct_switch_ticks",
    "false_switches", "unexpected_detector_signals",
)


def arm_summary(arms):
    response = {}
    for field in RESPONSE_METRICS:
        values = [arm["response"][field] for arm in arms if arm["response"].get(field) is not None]
        response[field] = distribution(values)
    response["statuses"] = dict(Counter(arm["response"]["status"] for arm in arms))
    return response


def paired_operations(items):
    results = {}
    for metric, stat in (
        ("active_ticks", None), ("accepted", None), ("missed", None), ("rejected_late", None),
        ("collisions", None), ("planning_ms", "p95"), ("accepted_after_open_ms", "p95"),
    ):
        deltas = []
        for candidate, control in items:
            first, second = candidate.get(metric), control.get(metric)
            if stat is not None:
                first, second = (first or {}).get(stat), (second or {}).get(stat)
            if first is not None and second is not None:
                deltas.append(round(first - second, 3))
        results[metric if stat is None else f"{metric}_{stat}"] = distribution(deltas)
    return results


def summarize(group):
    pairs = group["pairs"]
    by_phase = {}
    for pair in pairs:
        for index, phase in enumerate(pair["phases"]):
            key = canonical([index, phase["mode"], phase["rules"], phase["expected_profile"]])
            bucket = by_phase.setdefault(key, (index, []))
            bucket[1].append(phase)
    phases = [
        {"phase_index": index, "mode": items[0]["mode"], "rules": items[0]["rules"],
         "expected_profile": items[0]["expected_profile"],
         "points": score_comparison([item["points"] for item in items]),
         "operations_delta": paired_operations([(item["candidate"]["operations"], item["control"]["operations"])
                                                for item in items]),
         "candidate_response": arm_summary([item["candidate"] for item in items]),
         "control_response": arm_summary([item["control"] for item in items])}
        for index, items in by_phase.values()
    ]
    return {**group, "n_pairs": len(pairs),
            "match_points": score_comparison([pair["match_points"] for pair in pairs]),
            "operations_delta": paired_operations([(pair["candidate_operations"], pair["control_operations"])
                                                   for pair in pairs]),
            "phases": phases}


def pair_result(pair_id, seed, candidate, control, conditions):
    pair_phases = []
    for first, second in zip(candidate["phases"], control["phases"], strict=True):
        pair_phases.append({
            **{field: first[field] for field in
               ("start_tick", "end_tick", "rule_change", "mode", "rules", "expected_profile")},
            "points": difference(first["points"], second["points"]),
            "candidate": {field: first[field] for field in ("operations", "response")},
            "control": {field: second[field] for field in ("operations", "response")},
        })
    return {
        "pair_id": pair_id,
        "seed": seed,
        "conditions": conditions,
        "candidate_run": candidate["id"],
        "control_run": control["id"],
        "match_points": difference(candidate["points"], control["points"]),
        "candidate_operations": candidate["operations"],
        "control_operations": control["operations"],
        "phases": pair_phases,
    }


def phase_response(start, end, changed, expected, initial, events, opportunities, detector, mode_switches):
    """Distinguish a fact that was available, one that was logged, and a profile applied."""
    phase_events = [event for event in events if start <= event["tick"] < end]
    available_ticks = None if opportunities is None else [tick for tick in opportunities if start <= tick < end]
    detected = None if detector is None else [
        event for event in detector if start <= event["observed_tick"] < end]
    false_switches = None if mode_switches is None or expected is None else 0
    correct_tick, profile_before_start = None, initial
    if mode_switches is not None and expected is not None:
        previous = initial
        for switch in mode_switches:
            if switch["tick"] >= end:
                break
            if switch["tick"] < start:
                profile_before_start = switch["profile"]
            else:
                if not changed or switch["profile"] != expected or previous == expected:
                    false_switches += 1
                elif correct_tick is None:
                    correct_tick = switch["tick"]
            previous = switch["profile"]
    observed = next(iter(available_ticks or ()), None)
    detected_tick = min((item.get("detected_tick", item["observed_tick"]) for item in detected or ()
                         if item["matches_change"] and item.get("detected_tick", item["observed_tick"]) < end),
                        default=None)

    def delay(from_tick, to_tick):
        return to_tick - from_tick if from_tick is not None and to_tick is not None and to_tick >= from_tick else None

    if not changed:
        status = "stable"
    elif mode_switches is None or expected is None:
        status = "switch_telemetry_unavailable"
    elif correct_tick is not None:
        status = "correct_switch"
    elif profile_before_start == expected and not false_switches:
        status = "already_at_expected_profile"
    elif available_ticks == []:
        status = "no_evidence_available_during_phase"
    elif detected is not None and detected_tick is None:
        status = "no_matching_detector_evidence"
    else:
        status = "no_correct_switch"
    return {
        "status": status, "events": phase_events,
        "available_evidence_ticks": available_ticks, "detector_evidence": detected,
        "first_correct_switch_tick": correct_tick,
        "change_to_observation_ticks": delay(start, observed) if changed else None,
        "change_to_detector_ticks": delay(start, detected_tick) if changed else None,
        "change_to_correct_switch_ticks": delay(start, correct_tick) if changed else None,
        "observation_to_correct_switch_ticks": delay(observed, correct_tick) if changed else None,
        "detector_to_correct_switch_ticks": delay(detected_tick, correct_tick) if changed else None,
        "switch_before_observation": (correct_tick < observed if correct_tick is not None and observed is not None else None),
        "false_switches": false_switches,
        "unexpected_detector_signals": None if detected is None else sum(not event["matches_change"] for event in detected),
    }

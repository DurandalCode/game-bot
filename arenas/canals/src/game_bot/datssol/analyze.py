"""Recompute the benchmark from the accepted wire plans and summarize outcomes."""
from argparse import ArgumentParser
from collections import Counter, defaultdict
from copy import deepcopy
import json
from math import comb
from pathlib import Path
from random import Random
from statistics import median, quantiles

from .arena import Arena
from .planner import LEGACY, META, MODELS, NAMES


def interval(values):
    rng = Random(1721)
    draws = sorted(median(rng.choices(values, k=len(values))) for _ in range(16000))
    return [draws[400], draws[15599]]


def sign_p(values):
    wins, losses = sum(x > 0 for x in values), sum(x < 0 for x in values)
    return min(1., 2 * sum(comb(wins + losses, i) for i in range(min(wins, losses) + 1))
               / (2 ** (wins + losses)))


def spread(values):
    return {"count": len(values), "median": median(values), "min": min(values), "max": max(values)}


def duration(values):
    if not values:
        return None
    return {**spread(values), "p95": quantiles(values, n=100, method="inclusive")[94] if len(values) > 1 else values[0]}


def audit(data):
    names, seed, turns = data["names"], data["seed"], data["turns"]
    schedule = {int(tick): patch for tick, patch in data["schedule"].items()}
    assert data["names"] == NAMES
    world = Arena(seed, names, turns, shifts=data["kind"] != "steady", smoke=data["kind"] == "smoke")
    assert world.schedule == schedule
    assert {name: list(p) for name, p in world.home.items()} == data["spawns"]
    events = defaultdict(lambda: defaultdict(list))
    accepted, sent, journal = defaultdict(dict), defaultdict(dict), defaultdict(list)
    for event in data["events"]:
        kind, name = event["event"], event["bot"]
        events[name][kind].append(event)
        if kind in {"http_accept", "turn", "contract_recovered", "revision"}:
            journal[event["tick"]].append(event)
        if kind == "http_accept":
            assert name not in accepted[event["tick"]]
            accepted[event["tick"]][name] = event
        if kind == "turn":
            assert name not in sent[event["tick"]]
            sent[event["tick"]][name] = event

    assert len(data["frames"]) == turns
    seen_revision = dict.fromkeys(names, 1)
    seen_contract = dict.fromkeys(names, 1)
    strategy = {name: deepcopy(data["base_strategy"]) for name in names}
    for name in LEGACY:
        strategy[name]["weights"].update(LEGACY[name][2])
    s0 = min(schedule) if schedule else None
    outcomes = {}
    regimes = {}
    for tick, frame in enumerate(data["frames"]):
        world.start_tick(tick)
        plans = accepted[tick]
        assert frame["tick"] == tick and set(frame["accepted"]) == plans.keys()
        if tick in schedule:
            regimes[tick] = {"patch": schedule[tick], "scores_before": world.points.copy()}
        for event in journal[tick]:
            name = event["bot"]
            if event["event"] == "contract_recovered":
                assert event["revision"] == seen_contract[name] + 1 == world.contract
                seen_contract[name] = event["revision"]
            if event["event"] == "revision":
                assert event["base_contract"] == seen_contract[name] == world.contract
                assert event["base_revision"] == seen_revision[name]
                assert event["requested_tick"] < tick
                checks = {row["key"]: row for row in event["checks"]}
                for key, patch in event["changes"].items():
                    assert strategy[name]["estimates"][key] == patch["from"]
                    strategy[name]["estimates"][key] = patch["to"]
                    assert checks[key]["status"] == "verified"
                    assert checks[key]["holdout"]["value"] == patch["to"]
                    assert checks[key]["holdout"]["id"] not in checks[key]["training"]
                    assert checks[key]["latest"]["value"] == patch["to"]
                assert event["revision"] == seen_revision[name] + 1
                seen_revision[name] = event["revision"]
            if event["event"] in {"turn", "http_accept"}:
                assert event["strategy_revision"] == seen_revision[name]
                assert event["contract_revision"] == seen_contract[name] == world.contract
        prior = world.points.copy()
        for name, event in plans.items():
            assert event["remaining_ms"] > 0 and (sent[tick][name]["submitted"] or sent[tick][name].get("submission_uncertain"))
            assert world.validate(name, event["plan"])
        world.settle({name: row["plan"] for name, row in plans.items()})
        assert world.points == frame["points"] and world.charge == frame["charge"]
        assert Counter(relay.owner for relay in world.relays.values()) == frame["relays"]
        if tick in schedule:
            regimes[tick]["first_tick_score"] = {name: world.points[name] - prior[name] for name in names}
    assert world.points == data["final_scores"]
    for name in names:
        rows = events[name]
        rejection = Counter(r["status"] for r in rows["http_rejection"])
        counts = Counter({kind: len(values) for kind, values in rows.items()})
        counts.update({f"reject_{key}": count for key, count in rejection.items()})
        result = {
            "points": world.points[name], "rank": 1 + sum(other > world.points[name] for other in world.points.values()),
            "delta_fixed": world.points[name] - world.points["meta-fixed"],
            "points_after_first_shift": world.points[name] - regimes[s0]["scores_before"][name] if s0 else None,
            "deadline_misses": turns - counts["http_accept"],
            "missing_view": turns - counts["turn"],
            "refused": sum(name in frame["refused"] for frame in data["frames"]),
            "contested": sum(name in frame["contested"] for frame in data["frames"]),
            "counts": counts, "spawns": data["spawns"][name], "final_strategy": strategy[name],
            "pending_turns": sum(r["review_pending"] for r in rows["turn"]),
            "planning_ms": [r["planning_ms"] for r in rows["turn"]],
            "review_response": rows["review_response"],
            "review_failures": rows["review_failed"] + rows["review_cancelled"] + rows["review_after_finish"],
            "review_discarded": rows["review_discarded"], "review_retained": rows["review_retained"],
            "contract_transitions": rows["contract_recovered"],
            "revisions": rows["revision"],
        }
        for rev in result["revisions"]:
            truth = deepcopy(data["base_strategy"]["estimates"])
            for at, patch in schedule.items():
                if at <= rev["tick"]:
                    truth.update({k: v for k, v in patch.items() if k != "contract"})
            rev["truth"] = {key: truth[key] for key in rev["changes"]}
        outcomes[name] = result
    assert not outcomes["meta-fixed"]["revisions"]
    return {
        "seed": seed, "turns": turns, "tick_ms": data["tick_ms"], "outcomes": outcomes,
        "regimes": regimes, "shadow": events["meta-rust"]["shadow_settled"],
        "shadow_other": {key: value for key, value in outcomes["meta-rust"]["counts"].items()
                         if key.startswith("shadow_") and key != "shadow_settled"},
        "start_spacing_ms": duration([r["since_start_ms"] - r["tick"] * data["tick_ms"] for r in data["frames"]]),
        "close_lateness_ms": duration([r["close_lateness_ms"] for r in data["frames"]]),
    }


def shadow_stats(matches):
    rows = [r for m in matches for r in m["shadow"]]
    options = [opt for row in rows for opt in row["cases"] if opt["plan"] != row["cases"][0]["plan"]]
    truth = {"events": len(rows), "branches": sum(len(r["cases"]) for r in rows),
             "alternatives": len(options), "reproduced_factual_tick": len(rows),
             "rust_ms": duration([r["worker_us"] / 1000 for r in rows]),
             "rust_total_ms": sum(r["worker_us"] / 1000 for r in rows),
             "rust_roundtrip_ms": duration([r["worker_roundtrip_ms"] for r in rows]),
             "shadow_total_ms": duration([r["shadow_total_ms"] for r in rows]),
             "branch_wall_ms": duration([r["branch_wall_ms"] for r in rows]),
             "branch_wall_total_ms": sum(r["branch_wall_ms"] for r in rows),
             "skips": dict(sum((Counter(m["shadow_other"]) for m in matches), Counter()))}
    for horizon in ("one", "three"):
        measured = [(case[f"predicted_{horizon}"], case[f"actual_{horizon}"])
                    for case in options]
        absolute_errors = [abs(pred - actual) for pred, actual in measured]
        comparisons = []
        fixed = []
        for row in rows:
            active = row["cases"][0]
            alternatives = row["cases"][1:]
            if not alternatives:
                continue
            for alt in alternatives:
                forecast = alt[f"predicted_{horizon}"] - active[f"predicted_{horizon}"]
                actual = alt[f"actual_{horizon}"] - active[f"actual_{horizon}"]
                comparisons.append((forecast, actual))
            other = next(case for case in row["cases"] if case["plan"] == row["fixed_plan"])
            if other["plan"] != active["plan"]:
                fixed.append(active[f"actual_{horizon}"] - other[f"actual_{horizon}"])
        agreed = sum((forecast > 0) == (actual > 0) for forecast, actual in comparisons if forecast and actual)
        informative = sum(bool(forecast and actual) for forecast, actual in comparisons)
        truth[horizon] = {
            "mae": sum(absolute_errors) / len(absolute_errors),
            "signed_error_mean": sum(pred - actual for pred, actual in measured) / len(measured),
            "exact": sum(pred == actual for pred, actual in measured),
            "ranking_agreed_non_tie": agreed, "ranking_non_tie": informative,
            "fixed_different_plan": len(fixed), "fixed_deltas": spread(fixed) if fixed else None,
            "fixed_wins": sum(x > 0 for x in fixed), "fixed_ties": sum(x == 0 for x in fixed),
            "fixed_losses": sum(x < 0 for x in fixed),
        }
    return truth


def detection(matches, name):
    results = []
    for match in matches:
        outcome = match["outcomes"][name]
        transitions = list(match["regimes"].items())
        for shift, (tick, regime) in enumerate(transitions):
            for key, value in regime["patch"].items():
                if key == "contract":
                    observed = next((r["tick"] for r in outcome["contract_transitions"] if r["tick"] >= tick), None)
                    results.append(dict(seed=match["seed"], tick=tick, key=key, expected=value, requested=observed,
                                        applied=observed))
                    continue
                until = next((t for t, r in transitions[shift + 1:] if key in r["patch"]), match["turns"])
                request = next((r["tick"] for r in outcome["_requests"] if tick <= r["tick"] < until and
                                any(row["key"] == key and row["value"] == value for row in r["evidence"].values())), None)
                applied = next((r["tick"] for r in outcome["revisions"] if tick <= r["tick"] < until
                                and r["changes"].get(key, {}).get("to") == value), None)
                results.append(dict(seed=match["seed"], tick=tick, key=key, expected=value,
                                    requested=request, applied=applied))
    return results


def overview(matches, name):
    rows = [m["outcomes"][name] for m in matches]
    deltas = [r["delta_fixed"] for r in rows]
    after = [r["points_after_first_shift"] - m["outcomes"]["meta-fixed"]["points_after_first_shift"]
             for r, m in zip(rows, matches, strict=True)] if rows[0]["points_after_first_shift"] is not None else []
    responses = [response for entry in rows for response in entry["review_response"]]
    revisions = [revision for entry in rows for revision in entry["revisions"]]
    usage = Counter()
    for response in responses:
        usage.update(response.get("usage", {}))
    keys = [(key, change["to"] == rev["truth"][key]) for rev in revisions for key, change in rev["changes"].items()]
    return {
        "score": spread([r["points"] for r in rows]),
        "rank": spread([r["rank"] for r in rows]),
        "delta_fixed": spread(deltas), "paired_delta_interval_95": interval(deltas),
        "paired_delta_two_sided_sign_p": sign_p(deltas),
        "delta_after_first_shift": spread(after) if after else None,
        "higher_than_fixed": sum(x > 0 for x in deltas), "ties_fixed": sum(x == 0 for x in deltas),
        "wins": sum(r["rank"] == 1 for r in rows),
        "misses": sum(r["deadline_misses"] for r in rows), "missing_views": sum(r["missing_view"] for r in rows),
        "refused": sum(r["refused"] for r in rows), "contested": sum(r["contested"] for r in rows),
        "counts": dict(sum((Counter(r["counts"]) for r in rows), Counter())),
        "pending": sum(r["pending_turns"] for r in rows),
        "plan_ms": duration([ms for r in rows for ms in r["planning_ms"]]),
        "review_ms": duration([r["wall_ms"] for r in responses if "wall_ms" in r]),
        "review_rust_compute_us": duration([r["worker_us"] for r in responses if "worker_us" in r]),
        "actual_model_responses": len(responses) if name in MODELS else 0,
        "tokens": usage,
        "applied_fields": Counter(key for key, _ in keys), "accurate_fields": sum(ok for _, ok in keys),
        "detected": detection(matches, name),
    }


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--suite", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--kind", choices=("smoke", "series", "steady"), required=True)
    args = parser.parse_args()
    matches = []
    initial = None
    for path in sorted(args.suite.glob("seed-*.json")):
        data = json.loads(path.read_text())
        assert data["kind"] == args.kind
        if initial is None:
            initial = data["base_strategy"]
        assert data["base_strategy"] == initial
        info = audit(data)
        for name in NAMES:
            info["outcomes"][name]["_requests"] = [row for row in data["events"]
                                                   if row["bot"] == name and row["event"] == "review_requested"]
        matches.append(info)
    assert matches
    if args.kind == "series":
        assert [m["seed"] for m in matches] == list(range(101, 111))
        assert all(len({tuple(m["outcomes"][name]["spawns"]) for m in matches}) == 10 for name in NAMES)
    if args.kind == "smoke":
        rust = matches[0]["outcomes"]["meta-rust"]
        assert {r["status"] for r in rust["review_discarded"] if r["probe"]} == {"stale_revision", "stale_contract"}
        assert rust["counts"]["reject_stale_tick"] == rust["counts"]["reject_duplicate"] == 1
        assert matches[0]["shadow"]
    summary = {name: overview(matches, name) for name in NAMES}
    for match in matches:
        for record in match["outcomes"].values():
            record.pop("_requests")
            record.pop("planning_ms")
    result = {"source": "observed Canals loopback matches, checked by replaying the accepted plan journal",
              "kind": args.kind, "start_strategy": initial, "matches": matches, "summary": summary, "shadow": shadow_stats(matches),
              "legacy": {name: {"family": profile[0], "source": profile[1], "weights": profile[2]}
                         for name, profile in LEGACY.items()},
              "meta": META}
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"{args.kind}: audited {len(matches)} matches, {sum(m['turns'] for m in matches)} ticks; {args.out}")


if __name__ == "__main__":
    main()

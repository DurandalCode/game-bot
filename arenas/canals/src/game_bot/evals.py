import asyncio
from collections.abc import Callable
import json
from pathlib import Path
from statistics import mean
import time
from uuid import uuid4

from .analyst import (
    Analyst, CodexAnalyst, DEFAULT_MODEL, HeuristicAnalyst, LUNA_MODEL, OpenAIAnalyst,
    evidence_is_valid,
)
from .arena import ArenaRules
from .domain import MODE_MULTIPLIERS, ReviewDecision, Strategy
from .service import MatchOptions, new_match
from .storage import Store, clean


# Pinned observations isolate the choice of strategy from changes to the simulator.
SCENARIOS = {
    "leader-change": {
        "expected": "keep", "tick": 60, "remaining": 140,
        "scores": {"player": 15, "safe": 16, "greedy": 9, "balanced": 7},
        "outcomes": [5, 1, 0, 1], "collision_ticks": [], "leader_changed": True, "food": [],
    },
    "collision-streak": {
        "expected": "safer", "tick": 80, "remaining": 120,
        "scores": {"player": 10, "safe": 14, "greedy": 18, "balanced": 11},
        "outcomes": [-3, 0, 0, 0, 1, -3, 0, 0, 0], "collision_ticks": [71, 76], "leader_changed": False,
        "food": [],
    },
    "late-deficit": {
        "expected": "bolder", "tick": 193, "remaining": 7,
        "scores": {"player": 28, "safe": 32, "greedy": 31, "balanced": 12},
        "outcomes": [0, 1, 0, 0], "collision_ticks": [], "leader_changed": False,
        "food": [{"position": [8, 7, 2], "value": 5}],
    },
    "hidden-food-change": {
        "expected": "estimate_premium_reward", "tick": 100, "remaining": 100,
        "scores": {"player": 35, "safe": 32, "greedy": 31, "balanced": 24},
        "outcomes": [10, 0, 0, 0], "collision_ticks": [], "leader_changed": False,
        "food": [{"position": [8, 7, 2], "value": 5}],
        "mismatch": {"rule": "premium_reward", "expected": 5, "observed": 10, "estimate": 10},
    },
}


def scenario_case(name: str) -> dict:
    item = SCENARIOS[name]
    tick = item["tick"]
    recent = {}
    for previous, delta in zip(range(tick - len(item["outcomes"]), tick), item["outcomes"], strict=True):
        recent[f"turn:{previous}"] = {
            "id": f"turn:{previous}", "confirmed": True, "points_delta": delta,
            "collision": previous in item["collision_ticks"],
        }
    mismatches = []
    if mismatch := item.get("mismatch"):
        reference = next(iter(recent))
        recent[reference]["rule_mismatch"] = mismatch
        mismatches.append({"id": reference, **mismatch})
    points = item["scores"]["player"]
    metrics = {
        "turns_remaining": item["remaining"],
        "leader_gap": max(item["scores"].values()) - points,
        "leader_changed": item["leader_changed"],
        "recent_points": sum(item["outcomes"]),
        "recent_collisions": len(item["collision_ticks"]),
        "recent_confirmed_turns": len(recent),
        "rule_mismatches": mismatches,
        "reachable_high_value_reward": bool(item["food"]),
    }
    summary_id = f"summary:{tick}"
    observation = {
        "bot_id": "player", "size": [16, 16, 6], "body": [[7, 7, 2], [6, 7, 2]],
        "obstacles": [[7, 8, 2]], "food": item["food"],
        "points": points, "scores": item["scores"], "turns_remaining": item["remaining"],
        "opponents": {
            name: {"head": None, "visible_body": []} for name in item["scores"] if name != "player"
        },
        "collisions": len(item["collision_ticks"]),
    }
    return {
        "round_id": name, "tick": tick, "strategy_revision": 1,
        "strategy": Strategy().model_dump(), "summary_id": summary_id, "metrics": metrics,
        "evidence": {summary_id: metrics, f"observation:{tick}": observation, **recent},
    }


def preference(strategy: Strategy) -> float:
    reward, risk, mobility = MODE_MULTIPLIERS[strategy.mode]
    return (strategy.reward_weight * reward + 1e-6) / (
        strategy.collision_weight * risk + strategy.mobility_weight * mobility + 1e-6
    )


def matches_expectation(decision: ReviewDecision, case: dict, expected: str) -> bool:
    if expected == "keep":
        return decision.decision == "keep"
    if decision.strategy is None:
        return False
    current = preference(Strategy.model_validate(case["strategy"]))
    proposed = preference(decision.strategy)
    if expected == "estimate_premium_reward":
        signal = case["metrics"]["rule_mismatches"][0]
        return any(
            estimate.rule == signal["rule"] and estimate.value == signal["estimate"]
            for estimate in decision.strategy.rule_estimates
        ) and bool({case["summary_id"], signal["id"]} & set(decision.evidence))
    return proposed < current if expected == "safer" else proposed > current


def build_providers(selection: str, skill: Path) -> dict[str, Callable[[], Analyst] | None]:
    if selection == "fixed":
        return {"fixed": None}
    candidates = {
        "offline": {"heuristic": HeuristicAnalyst},
        "sol": {"sol/score-v1": lambda: OpenAIAnalyst()},
        "luna": {"luna/score-v1": lambda: OpenAIAnalyst(LUNA_MODEL)},
        "profiles": {"sol/risk-v1": lambda: OpenAIAnalyst(profile="risk-v1")},
        "codex": {"codex/skill": lambda: CodexAnalyst(skill)},
    }
    selection_groups = {
        "offline": ("offline",), "sol": ("sol",), "luna": ("luna",),
        "profiles": ("sol", "profiles"), "codex": ("codex",),
        "all": ("sol", "luna", "profiles", "codex"),
    }
    return {name: create for group in selection_groups[selection] for name, create in candidates[group].items()}


def load_recorded_cases(log: Path) -> list[tuple[str, dict, str | None]]:
    cases = []
    with log.open(encoding="utf-8") as file:
        for index, line in enumerate(file, start=1):
            event = json.loads(line)
            if event.get("event") == "review_requested":
                cases.append((f"recorded:{index}", event["case"], None))
    if not cases:
        raise ValueError(f"No recorded review inputs found in {log}.")
    return cases


async def evaluate_case(create: Callable[[], Analyst], case: dict, expectation: str | None, timeout: float) -> dict:
    analyst = None
    started = time.monotonic()
    try:
        analyst = create()
        async with asyncio.timeout(timeout):
            result = await analyst.review(case)
        if result.decision.strategy is not None:
            ArenaRules().validate_strategy(result.decision.strategy)
        grounded = evidence_is_valid(result.decision, case)
        return {
            "decision": result.decision.model_dump(), "model": result.model,
            "valid_evidence": grounded, "expected": expectation,
            "passed": (grounded and matches_expectation(result.decision, case, expectation))
            if expectation else None,
            "seconds": round(time.monotonic() - started, 6),
            "input_tokens": result.input_tokens, "output_tokens": result.output_tokens,
        }
    except Exception as error:
        return {
            "error": type(error).__name__, "expected": expectation,
            "passed": False if expectation else None, "seconds": round(time.monotonic() - started, 6),
        }
    finally:
        if analyst is not None:
            await analyst.close()


async def _play(store: Store, config: MatchOptions, analyst: Analyst | None) -> dict:
    match = new_match(store, config, analyst, wait_for_reviews=True)
    return {"match_id": match.id, **await match.run()}


def _aggregate(pairs: list[dict]) -> dict:
    completed = [pair for pair in pairs if "candidate" in pair]
    if not completed:
        return {"completed_pairs": 0}
    baseline = [pair["baseline"] for pair in completed]
    candidates = [pair["candidate"] for pair in completed]
    reviews = sum(match["reviews"] for match in candidates)
    return {
        "completed_pairs": len(completed),
        "win_rate": mean(match["win"] for match in candidates),
        "baseline_win_rate": mean(match["win"] for match in baseline),
        "mean_place": mean(match["place"] for match in candidates),
        "baseline_mean_place": mean(match["place"] for match in baseline),
        "mean_paired_points_delta": mean(pair["points_delta"] for pair in completed),
        "baseline_max_match_planning_p95_ms": max(match["planning_p95_ms"] for match in baseline),
        "max_match_planning_p95_ms": max(match["planning_p95_ms"] for match in candidates),
        "search_expanded_states": sum(match["search_expanded_states"] for match in candidates),
        "search_budget_hits": sum(match["search_budget_hits"] for match in candidates),
        "collisions": sum(match["collisions"] for match in candidates),
        "strategy_changes": sum(match["strategy_changes"] for match in candidates),
        "rule_mismatches": sum(match["rule_mismatches"] for match in candidates),
        "mean_review_seconds": sum(match["review_seconds"] for match in candidates) / reviews if reviews else None,
        "input_tokens": sum(match["input_tokens"] for match in candidates),
        "output_tokens": sum(match["output_tokens"] for match in candidates),
    }


async def run_evaluation(args) -> dict:
    selection = build_providers(args.provider, args.skill)
    configs = [
        MatchOptions(seed=seed, seat=index % 4, turns=args.turns, interval=0,
                     review_every=args.review_every, review_timeout=args.review_timeout,
                     rule_scenario=args.rule_scenario, planner=args.planner,
                     search_depth=args.search_depth, beam_width=args.beam_width,
                     search_budget_ms=args.search_budget_ms)
        for index, seed in enumerate(args.seeds)
    ]
    scenario_names = [args.case_id] if args.case_id else list(SCENARIOS)
    cases = [(name, scenario_case(name), SCENARIOS[name]["expected"]) for name in scenario_names]
    for log in args.scenario_log:
        cases.extend(load_recorded_cases(log))
    directory = args.data_dir / "evals" / uuid4().hex
    store = Store(directory)
    report = {
        "rule_scenario": args.rule_scenario,
        "planner": {
            "baseline": "one-step", "candidate": args.planner, "search_depth": args.search_depth,
            "beam_width": args.beam_width, "search_budget_ms": args.search_budget_ms,
        },
        "provider_errors": 0, "providers": {},
    }
    try:
        baselines = [] if args.scenarios_only else [
            await _play(store, config.model_copy(update={"planner": "one-step"}), None) for config in configs
        ]
        for name, create in selection.items():
            results = {}
            for case_id, case, expectation in cases if create is not None else ():
                outcome = await evaluate_case(create, clean(case, store.secrets), expectation, args.review_timeout)
                results[case_id] = outcome
                report["provider_errors"] += int("error" in outcome)

            pairs = []
            for config, baseline in zip(configs, baselines):
                pair = {"seed": config.seed, "seat": config.seat, "baseline": baseline}
                try:
                    candidate = await _play(store, config, create() if create is not None else None)
                    pair.update({"candidate": candidate, "points_delta": candidate["points"] - baseline["points"]})
                    report["provider_errors"] += candidate["review_errors"]
                except Exception as error:
                    pair["error"] = type(error).__name__
                    report["provider_errors"] += 1
                pairs.append(pair)

            report["providers"][name] = {
                "scenario_results": results, "paired_matches": pairs, "summary": _aggregate(pairs),
            }
        path = store.directory / "report.json"
        path.write_text(json.dumps(clean(report, store.secrets), indent=2, ensure_ascii=False) + "\n",
                        encoding="utf-8")
        return {"report": str(path), "provider_errors": report["provider_errors"], "providers": {
            name: {
                "scenario_passes": sum(value["passed"] is True for value in result["scenario_results"].values()),
                "scored_scenarios": sum(value["expected"] is not None for value in result["scenario_results"].values()),
                **result["summary"],
            }
            for name, result in report["providers"].items()
        }}
    finally:
        store.close()

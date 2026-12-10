from collections import Counter
import gzip
import json
from pathlib import Path
from statistics import median, quantiles

from .arena import DIRECTIONS, add


def p95(values):
    return round(quantiles(values, n=100, method="inclusive")[94], 3) if len(values) > 1 else next(iter(values), None)


def analyze_target(directory: Path, name: str) -> dict:
    path = directory / "targets" / name / "matches" / f"{name}.jsonl"
    reviews, revisions, checks = [], [], {}
    native = None
    requested_ticks = []
    accepted_pending = 0
    accepted_revision = []
    outcomes = 0
    with path.open(encoding="utf-8") as file:
        for line in file:
            row = json.loads(line)
            kind = row["event"]
            if kind == "review_requested":
                requested_ticks.append(row["tick"])
            elif kind == "review_verification":
                checks[row["requested_tick"]] = row["verification"]
            elif kind == "review_result":
                reviews.append({
                    **{key: row[key] for key in ("requested_tick", "tick", "disposition",
                                                 "elapsed_seconds", "input_tokens", "output_tokens")},
                    "verification": checks.get(row["requested_tick"]),
                })
            elif kind == "strategy":
                revisions.append({key: row[key] for key in ("tick", "strategy_revision", "strategy", "reason")})
            elif kind == "turn" and row["submission"] == "accepted" and row["action"] != "wait":
                accepted_pending += int(row["review_pending"])
                if row["strategy_revision"] > 1:
                    accepted_revision.append(row["tick"])
            elif kind == "turn_outcome":
                outcomes += 1
            elif kind == "native_planner":
                native = {"successes": row["successes"], "failures": row["failures"]}
    return {
        "log": str(path), "requested_ticks": requested_ticks, "reviews": reviews,
        "revisions": revisions, "native_planner": native, "reconciled_outcomes": outcomes,
        "accepted_while_review_pending": accepted_pending,
        "accepted_with_updated_strategy": len(accepted_revision),
        "first_accepted_with_updated_strategy": next(iter(accepted_revision), None),
    }


def summarize(path: Path) -> dict:
    directory = path.parent
    counts = {}
    first, finished = None, None
    ticks = 0
    arrivals, overruns = [], []
    reasons = Counter()
    rejections = Counter()
    examples = {}
    rule_changes = []
    exit_codes = {}
    selector_switches = []

    with gzip.open(path, "rt", encoding="utf-8") as log:
        for line in log:
            row = json.loads(line)
            kind = row["event"]
            if kind == "match_started":
                first = row
                counts = {name: Counter() for name in row["profiles"]}
            elif kind == "match_finished":
                finished = row
            elif kind == "worker_exit":
                exit_codes = row["codes"]
            elif kind == "move_rejected":
                rejections[row["reason"]] += 1
                counts[row["bot"]][f"rejected_{row['reason']}"] += 1
                if row["reason"] == "late":
                    examples.setdefault("late_command", row)
            elif kind == "tick":
                tick = row["tick"]
                if tick != ticks or set(row["applied"]) != counts.keys():
                    raise ValueError(f"Tick {tick} is missing from the shared match log.")
                if any(command["remaining_ms_at_receipt"] < 0 for command in row["commands"].values()):
                    raise ValueError(f"Tick {tick} accepted a command after the deadline.")
                ticks += 1
                overruns.append(row["close_overrun_ms"])
                change = row["world"]["rule_change"]
                if change and change["effective_tick"] == tick:
                    rule_changes.append(change)
                missed = set(row["missed"])
                for name, stats in counts.items():
                    before, outcome = row["world"]["snakes"][name], row["outcomes"][name]
                    alive = bool(before["body"])
                    stats["active_ticks"] += alive
                    stats["accepted"] += name in row["commands"]
                    stats["missed"] += name in missed
                    stats["food_points"] += outcome["reward"]
                    if outcome["collision"]:
                        collision_causes = row["collision_causes"].get(name, [])
                        reasons.update(collision_causes)
                        stats["before_change" if not row["world"]["rule_revision"] else "after_change"] += 1
                        details = {"tick": tick, "bot": name, "action": row["applied"][name],
                                   "target": row["targets"][name], "causes": collision_causes}
                        if name in missed:
                            examples.setdefault("fallback_collision", details)
                        if "same_target" in collision_causes:
                            examples.setdefault("simultaneous_target", {
                                **details, "bots": [bot for bot, target in row["targets"].items()
                                                    if target == row["targets"][name]],
                            })
                        if before["collisions"] + 1 == first["lives"]:
                            stats["eliminated_tick"] = tick
                            examples.setdefault("elimination", details)
                    if alive:
                        action = row["applied"][name]
                        target = row["targets"][name]
                        nominal = add(tuple(before["body"][0]), DIRECTIONS[action])
                        if tuple(target) != nominal:
                            stats["wrapped_moves"] += 1
                            if not outcome["collision"]:
                                stats["successful_wraps"] += 1
                                examples.setdefault("successful_wrap", {
                                    "tick": tick, "bot": name, "from": before["body"][0],
                                    "action": action, "nominal": nominal, "actual": target,
                                    "fallback": name in missed,
                                })
                    if name in row["commands"]:
                        command = row["commands"][name]
                        arrivals.append(command["remaining_ms_at_receipt"])
                        stats["native_failures"] += bool((command.get("decision") or {}).get("native_failure"))
                        learned = (command.get("decision") or {}).get("learned")
                        if learned:
                            stats["learned"] += 1
                            examples.setdefault("learned_rule", {"tick": tick, "bot": name, "signal": learned})
                        for sample in (command.get("decision") or {}).get("measurements", ()):
                            if sample.get("switch"):
                                selector_switches.append({"bot": name, "accepted_tick": tick, **sample})

    if first is None or finished is None or ticks != first["turns"]:
        raise ValueError("The live match log does not contain a complete match.")
    if set(exit_codes) != counts.keys() or any(exit_codes.values()):
        raise ValueError("One or more live match workers failed to exit cleanly.")
    change_tick = rule_changes[0]["effective_tick"] if rule_changes else None
    standings = []
    for name, stats in counts.items():
        snake = finished["world"]["snakes"][name]
        standings.append({
            "bot": name, "family": first["profiles"][name]["family"], "points": snake["points"],
            "backend": first["profiles"][name].get("backend", "python"),
            "model": first["profiles"][name].get("model"),
            "collisions": snake["collisions"], "lives_left": first["lives"] - snake["collisions"],
            "survived": snake["collisions"] < first["lives"], "on_board": bool(snake["body"]),
            "eliminated_tick": stats.get("eliminated_tick"),
            **{key: stats[key] for key in ("active_ticks", "accepted", "missed", "food_points",
                                          "before_change", "after_change", "wrapped_moves",
                                          "successful_wraps", "learned", "rejected_late", "native_failures")},
        })
    standings.sort(key=lambda row: (-row["points"], row["collisions"], row["bot"]))
    for rank, row in enumerate(standings, start=1):
        row["rank"] = rank
    report_file = directory / "report.json"
    report = {
        "match_id": first["id"], "seed": first["seed"], "map": first["map"], "bots": len(counts),
        "turns": ticks, "tick_ms": first["tick_ms"], "elapsed_seconds": finished["elapsed_seconds"],
        "rule_scenario": first.get("rule_scenario"), "rules_shuffled": first.get("rules_shuffled", False),
        "lives": first["lives"], "change_tick": change_tick, "rule_changes": rule_changes,
        "survivors": sum(row["survived"] for row in standings), "on_board": sum(row["on_board"] for row in standings),
        "commands_accepted": sum(row["accepted"] for row in standings), "commands_missing": sum(row["missed"] for row in standings),
        "rejected": dict(rejections), "collision_causes": dict(reasons),
        "collisions": sum(row["collisions"] for row in standings),
        "successful_wraps": sum(row["successful_wraps"] for row in standings),
        "learned_bots": [row["bot"] for row in standings if row["learned"]],
        "median_remaining_ms": round(median(arrivals), 3) if arrivals else None,
        "close_overrun_p95_ms": p95(overruns), "standings": standings,
        "target_bots": {row["bot"]: analyze_target(directory, row["bot"])
                        for row in standings if row["model"] and row["backend"] != "native-meta"},
        "e2e_examples": examples, "log": str(path), "report": str(report_file),
    }
    if "rust-selector" in counts:
        report["rust_selector"] = {
            **json.loads((directory / "rust-selector.json").read_text(encoding="utf-8")),
            "observed_switches": selector_switches,
        }
    if "meta-fixed" in counts:
        report["initial_strategy"] = first["profiles"]["meta-fixed"]["strategy"]
        report["meta_agents"] = {
            row["bot"]: json.loads((directory / f'{row["bot"]}.json').read_text(encoding="utf-8"))
            for row in standings if row["backend"] == "native-meta"
        }
    report_file.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return report

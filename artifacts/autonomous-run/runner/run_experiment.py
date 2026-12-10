"""Run separate paired matches on the local 3D snake arena with an actual background pipeline."""
import argparse
from collections import Counter
from concurrent.futures import ProcessPoolExecutor, as_completed
from dataclasses import asdict, replace
from gzip import open as gzip_open
from hashlib import sha256
from itertools import product
import json
from pathlib import Path
from random import Random
import sys
from time import perf_counter, perf_counter_ns, sleep
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent
VENDOR = ROOT / "vendor"
for path in (VENDOR, VENDOR / "rule-detector", VENDOR / "profile-adviser"):
    sys.path.insert(0, str(path))

from arena_input import project
from pipeline import Background, ProfileController
from game_bot import planning
from game_bot.arena import Arena, ArenaRules, OPPONENTS, RuleSet
from game_bot.arena_config import RulePatch, ScheduledRules
from game_bot.domain import RuleEstimate, Strategy, choose_move
from game_bot.live_bot import BotProfile, Policy, roster
from game_bot.live_match import SharedArena, legal_moves
from game_bot.rust_planner import RustPlanner
from game_bot.strategy_config import SearchSettings
from large_arena import LargeArena, MIXES, depth_profile, select

PLAYER = "player"
VALUES = {"A": 2, "B": 12}
LABELS = {"A": "low", "B": "high"}
TYPES = {"low": "fixed", "high": "fixed", "full": "adaptive", "depth": "rust-fixed-game-profile"}
STRATEGIES = {LABELS[key]: Strategy(rule_estimates=(RuleEstimate(rule="premium_reward", value=value),))
              for key, value in VALUES.items()}
CONFIGS = {"compact": tuple(OPPONENTS), "expanded": (
    "sugar", "rush", "coast", "perimeter", "ledger", "auditor", "lookout", "rust-grazer",
    "rust-guard", "rust-risk", "rust-frontier", "rust-depth",
)}
POLICY_FILE = VENDOR / "profile-adviser/snake-policy.json"
RUST = VENDOR / "game-bot-rust-analyst"


def encoded(row):
    return json.dumps(row, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def fingerprint(row):
    return sha256(encoded(row).encode()).hexdigest()


def clock_for_python_opponents():
    nodes = 0

    def now():
        nonlocal nodes
        nodes += 1
        return nodes / (2 ** 14)

    planning.time = SimpleNamespace(monotonic=now)


def arena_rules(mode):
    return RuleSet(regular_reward=3, premium_reward=VALUES[mode], collision_penalty=5, respawn_delay=3)


def profile_roster(which):
    if which in MIXES:
        return select(which)
    if which == "compact":
        return OPPONENTS
    standard = roster(mixed=True)
    selected = {}
    for name in CONFIGS[which]:
        profile = standard[name]
        if name == "rust-depth":
            strat = Strategy.model_validate_json((VENDOR / "rust-depth.json").read_bytes())
            profile = replace(profile, strategy=strat, depth=strat.search.depth, width=strat.search.width,
                              search_ms=strat.search.budget_ms)
        elif profile.backend == "rust":
            search = SearchSettings(depth=profile.depth, width=profile.width, budget_ms=profile.search_ms, workers=1)
            profile = replace(profile, strategy=profile.strategy.model_copy(update={"search": search}))
        selected[name] = profile
    return selected


def roster_versions(which, profiles):
    if which == "compact":
        return {name: fingerprint(strategy.model_dump()) for name, strategy in profiles.items()}
    return {name: fingerprint({**asdict(profile), "strategy": profile.strategy.model_dump()})
            for name, profile in profiles.items()}


def configure_match(match_id, seed, scenario, turns, which, profiles, fixture=None):
    if which in MIXES:
        names = [PLAYER, *profiles]
        Random(seed ^ 10011).shuffle(names)
        arena = LargeArena(match_id, seed, turns, names)
    elif which == "compact":
        arena = Arena(match_id, seed, turns, seat=seed % 4)
    else:
        names = [PLAYER, *profiles]
        Random(seed ^ 10011).shuffle(names)
        arena = SharedArena(match_id, seed, turns, names, "apples-and-collisions")
        arena.scheduled.clear()
    if fixture is not None:
        world = {
            "start_positions": {name: list(snake.body[0]) for name, snake in arena.snakes.items()},
            "size": arena.size, "obstacles": sorted(arena.obstacles),
            "food": sorted(arena.food.items()),
        }
        if world["start_positions"] != fixture["start_positions"] or fingerprint(world) != fixture["world_sha256"]:
            raise ValueError(f"Arena does not match the manifest for map seed {seed}")
        arena.rules = arena.public_rules = RuleSet.model_validate(fixture["arbiter"]["initial_rules"], strict=True)
        for event in fixture["arbiter"]["events"]:
            arena.schedule_rules(ScheduledRules.model_validate(event, strict=True))
        return arena
    arena.rules = arena.public_rules = arena_rules(scenario[0])
    if scenario[0] != scenario[1]:
        arena.schedule_rules(ScheduledRules(
            effective_tick=turns // 2, changes=RulePatch(premium_reward=VALUES[scenario[1]]),
            visibility="hidden", reason="The premium apple reward changed.",
        ))
    return arena


def opponent_move(which, name, view, outcome, profiles, policies, native, api):
    if which == "compact":
        return choose_move(api, view, profiles[name])[0]
    policy = policies[name]
    if not view.state["body"]:
        policy.learn(view.tick, outcome)
        policy.previous = view
        return "wait"
    if policy.profile.backend != "rust":
        return policy.choose(view, outcome)[0]
    policy.learn(view.tick, outcome)
    policy.previous = view
    fallback, _ = choose_move(policy.rules, view, policy.strategy)
    result = native.plan(view, policy.strategy, fallback)
    if result.stop_reason == "time_budget":
        raise RuntimeError(f"Opponent {name} hit wall-clock native search cap at tick {view.tick}")
    return result.action


def percentile(values, proportion):
    ranked = sorted(values)
    return ranked[min(len(ranked) - 1, int(proportion * len(ranked)))] if ranked else None


def timing(values):
    return {"n": len(values), "p50": percentile(values, .5), "p95": percentile(values, .95)}


def observed_events(path):
    with gzip_open(path, "rt", encoding="utf-8") as file:
        for line in file:
            row = json.loads(line)
            if row["event"] == "background_result":
                yield row


def run_match(task, fixture=None):
    which, seed, scenario, kind, turns, clock, interval_ms, fault, directory = task
    started = perf_counter()
    if clock == "logical":
        clock_for_python_opponents()
    match_id = f"{which}-{clock}-{seed}-{scenario}-{kind}-{fault}"
    if fixture is None:
        profiles = profile_roster(which)
    elif which == "compact":
        profiles = {row["slot"]: Strategy.model_validate(row["policy"]) for row in fixture["opponents"]}
    else:
        profiles = {row["slot"]: BotProfile(**{
            **row["policy"], "strategy": Strategy.model_validate(row["policy"]["strategy"]),
        }) for row in fixture["opponents"]}
    versions = roster_versions(which, profiles)
    arena = configure_match(match_id, seed, scenario, turns, which, profiles, fixture)
    phase_tick = turns // 2 if fixture is None else fixture["phase_tick"]
    strategies = STRATEGIES if fixture is None else {
        name: Strategy.model_validate(config) for name, config in fixture["candidates"].items()
    }
    planned_rules = arena.rules
    initial = LABELS[scenario[0]] if kind in ("full", "instant") else ("rust-depth" if kind == "depth" else kind)
    policy_rev = json.loads(POLICY_FILE.read_bytes())["policy_revision"]
    controller = ProfileController(match_id, PLAYER, initial, policy_rev)
    background = Background(controller, POLICY_FILE, turns, clock, fault) if kind == "full" else None
    api = ArenaRules()
    policies = {name: Policy(profile, seed) for name, profile in profiles.items()} if which != "compact" else {}
    native = RustPlanner(RUST, 6, 32, 28) if which != "compact" else None
    target_depth = Policy(depth_profile(PLAYER), seed) if kind == "depth" else None
    depth_updates = []
    contested = 0
    boundaries = sorted(arena.scheduled)
    rules_seen = []
    first_world = arena.snapshot()
    setup_hash = fingerprint({"world": first_world, "seats": list(arena.snakes), "roster": versions,
                              "schedule": [event.model_dump() for event in arena.scheduled.values()]})
    prefix_hash = sha256()
    tail_hash = sha256()
    phase_points = [0, 0]
    phase_counts = [Counter(), Counter()]
    phase_ms = [[], []]
    switches = []
    pickups = []
    enabled_ticks = Counter()
    last = {}
    headings = {}
    missed_while_pending = 0
    path = directory / f"{match_id}.jsonl.gz"
    staging = path.with_suffix(".tmp")
    try:
        with gzip_open(staging, "wt", encoding="utf-8", compresslevel=3) as journal:
            def emit(row):
                journal.write(encoded(row) + "\n")

            emit({"event": "match_started", "id": match_id, "scenario": scenario, "seed": seed, "roster": versions,
                  "phase_tick": phase_tick, "fixture": fixture and {
                      key: fixture[key] for key in ("manifest_sha256", "world_sha256", "split", "executor_sha256")
                  },
                  "clock": clock, "turns": turns, "wall_tick_ms": interval_ms if clock == "wall" else None,
                  "arm": kind, "initial_profile": initial, "initial_world": first_world,
                  "start_fingerprint": setup_hash, "seats": list(arena.snakes)})
            origin = perf_counter_ns()
            for tick in range(turns):
                mid = int(tick >= phase_tick)
                release = origin + tick * interval_ms * 1_000_000
                if clock == "wall":
                    delay = (release - perf_counter_ns()) / 1e9
                    if delay > 0:
                        sleep(delay)
                arena.activate_rules()
                if fixture is not None:
                    if tick in boundaries:
                        planned_rules = planned_rules.model_copy(update=fixture["arbiter"]["events"][0]["changes"])
                    if arena.rules != planned_rules or arena.public_rules.model_dump() != fixture["arbiter"]["initial_rules"]:
                        raise ValueError(f"Rules on tick {tick} differ from manifest for seed {seed}")
                if arena.last_rule_change and arena.last_rule_change["effective_tick"] == tick:
                    rules_seen.append(tick)
                    emit({"event": "private_rule_change", **arena.last_rule_change})
                arena.observed_tick = tick
                if kind == "instant" and tick in boundaries:
                    controller.active = LABELS[scenario[1]]
                    controller.generation += 1
                    switches.append({"tick": tick, "profile": controller.active,
                                     "revision": controller.generation, "source": "simulator_oracle"})
                    emit({"event": "oracle_application", **switches[-1]})
                if background:
                    switches.extend(background.poll(tick, emit))
                world = arena.snapshot()
                view = arena.observe(PLAYER, world)
                began = perf_counter_ns()
                if target_depth:
                    learned = target_depth.learn(tick, last.get(PLAYER))
                    if learned:
                        depth_updates.append({"tick": tick, **learned})
                    target_depth.previous = view
                    estimate = target_depth.strategy
                    fallback, choices = choose_move(api, view, estimate)
                    result = native.plan(view, estimate, fallback) if view.state["body"] else None
                    if result is not None and result.stop_reason == "time_budget":
                        raise RuntimeError(f"target rust-depth exceeded native search budget at tick {tick}")
                    action = result.action if result is not None else fallback
                else:
                    estimate = strategies[controller.active]
                    action, choices = choose_move(api, view, estimate)
                submitted = perf_counter_ns()
                phase_ms[mid].append((submitted - began) / 1e6)
                alive = bool(view.state["body"])
                late = clock == "wall" and alive and submitted >= release + interval_ms * 1_000_000
                if alive:
                    phase_counts[mid]["active_ticks"] += 1
                    enabled_ticks[controller.active] += 1
                    phase_counts[mid]["missed" if late else "accepted"] += 1
                if late:
                    allowed = legal_moves(view.state["body"])
                    action_applied = headings.get(PLAYER)
                    if action_applied not in allowed:
                        action_applied = allowed[0]
                    missed_while_pending += bool(background and background.pending)
                else:
                    action_applied = action
                contested += any(row["action"] == action_applied and row["components"]["collision"] < 0 for row in choices)
                actions = {name: action_applied if name == PLAYER else opponent_move(
                    which, name, arena.observe(name, world), last.get(name), profiles, policies, native, api,
                ) for name in arena.snakes}
                headings.update(actions)
                outcomes = arena.advance(actions)
                phase_points[mid] += outcomes[PLAYER]["points_delta"]
                phase_counts[mid]["collisions"] += outcomes[PLAYER]["collision"]
                premium = next((item for item in view.state["food"] if item["kind"] == 5
                                and item["position"] == outcomes[PLAYER]["head"]), None)
                if alive and not late and premium and outcomes[PLAYER]["reward"] > 0 and not outcomes[PLAYER]["collision"]:
                    pickups.append({"tick": tick, "reward": outcomes[PLAYER]["reward"], "clean": True})
                confirmed = project(match_id, PLAYER, tick, action_applied, view.state, outcomes[PLAYER]) if alive and not late else None
                if background and confirmed:
                    background.submit(confirmed)
                last = {name: {"tick": tick, "action": value, "outcome": outcomes[name]}
                        for name, value in actions.items()}
                signature = encoded({"actions": actions, "outcomes": outcomes, "profile": controller.active})
                (prefix_hash if tick < phase_tick else tail_hash).update(signature.encode())
                emit({"event": "tick", "tick": tick, "applied_profile": controller.active,
                      "profile_generation": controller.generation, "submitted": action, "actions": actions,
                      "outcomes": outcomes, "confirmed_player_turn": confirmed, "target_late": late,
                      "planning_ms": phase_ms[mid][-1],
                      "submission_after_open_ms": (submitted-release)/1e6 if clock == "wall" else None})
                if background:
                    background.logical_fence(tick + 1)
            if background:
                background.close()
                background.poll(turns, emit, finished=True)
            ranking = sorted(arena.snakes, key=lambda n: (-arena.snakes[n].points, arena.snakes[n].collisions, n))
            rank = ranking.index(PLAYER) + 1
            player = arena.snakes[PLAYER]
            assert sum(phase_points) == player.points and boundaries == rules_seen
            if native:
                assert native.failures == 0
            emit({"event": "match_finished", "id": match_id, "rank": rank, "points": player.points,
                  "phase_points": phase_points, "transitions": switches,
                  "standing": [{"name": n, "points": arena.snakes[n].points,
                                "collisions": arena.snakes[n].collisions} for n in ranking]})
        staging.replace(path)
    finally:
        if background:
            background.close()
        if native:
            native.close()
    evidence = []
    monitor = Counter(background.counters if background else {})
    worker_ms = []
    for raw in observed_events(path):
        worker_ms.append(raw["worker_ms"])
        for event in raw["events"]:
            if event["food_kind"] != 5:
                continue
            monitor[event["event"]] += 1
            if event["event"] == "rule_change":
                status = event["status"]
                monitor[f"premium_{status}"] += 1
                real_switch = bool(boundaries and event["tick"] >= boundaries[0]
                                   and event["new_value"] == VALUES[scenario[1]])
                if status in ("suspected", "confirmed"):
                    monitor["false_detector_events"] += not real_switch
                if event["available_at_tick"] < turns:
                    evidence.append({"observed_tick": event["available_at_tick"], "detected_tick": raw["received_tick"],
                                     "reward": event["new_value"], "old_estimate": event["old_value"], "status": status})
        for hint in raw["hints"]:
            if hint["action"] == "switch":
                monitor["false_recommendations"] += not bool(
                    boundaries and hint["at_tick"] > boundaries[0]
                    and hint["recommended_profile"]["name"] == LABELS[scenario[1]]
                )
    monitor["false_applications"] = sum(not bool(boundaries and transition["tick"] >= boundaries[0]
                                                   and transition["profile"] == LABELS[scenario[1]])
                                        for transition in switches if kind == "full")
    if clock == "logical":
        assert not missed_while_pending and not any(count["missed"] for count in phase_counts)
    for counts in phase_counts:
        counts["rejected_late"] = counts["missed"]
    ops = phase_counts[0] + phase_counts[1]
    operations = {**ops, "missed": ops["missed"] if clock == "wall" else None,
                  "rejected_late": ops["rejected_late"] if clock == "wall" else None,
                  "planning_ms": timing(phase_ms[0] + phase_ms[1])}
    coverage = None
    if fixture is not None or which in MIXES:
        changed = scenario[0] != scenario[1]
        coverage = {
            "initial_premium_pickups": sum(event["tick"] < phase_tick for event in pickups),
            "actionable_post_change_pickups": sum(phase_tick <= event["tick"] < turns - 1 for event in pickups)
                 if changed else None,
            "final_tick_premium_pickup": any(event["tick"] == turns - 1 for event in pickups),
        }
        coverage["insufficient_initial_pickups"] = coverage["initial_premium_pickups"] < 2 if changed else None
        coverage["no_actionable_post_change_witness"] = coverage["actionable_post_change_pickups"] == 0 if changed else None
        coverage["no_confirmed_change"] = not bool(monitor["premium_confirmed"]) if changed and background else None
    return {"event": "run", "match_id": match_id, "scenario": scenario, "seed": seed, "profile": kind,
            "phase_tick": phase_tick, "evidence_coverage": coverage,
            "fixture": fixture and {key: fixture[key] for key in ("manifest_sha256", "world_sha256", "split", "executor_sha256")},
            "initial_profile": initial, "final_profile": controller.active, "spawn": first_world["snakes"][PLAYER]["body"][0],
            "start_fingerprint": setup_hash, "prefix_fingerprint": prefix_hash.hexdigest(),
            "tail_fingerprint": tail_hash.hexdigest(), "roster": versions, "change_ticks": rules_seen,
            "points": player.points, "rank": rank, "phase_points": phase_points, "premium_events": pickups,
            "detector_evidence": evidence if background else [], "profile_transitions": switches,
            "operations": operations, "phase_operations": [
                {**count, "missed": count["missed"] if clock == "wall" else None,
                 "rejected_late": count["rejected_late"] if clock == "wall" else None,
                 "planning_ms": timing(values)} for count, values in zip(phase_counts, phase_ms, strict=True)
            ], "monitor": dict(monitor), "profile_ticks_alive": dict(enabled_ticks),
            "worker_ms_on_events": timing(worker_ms), "missed_while_worker_pending": missed_while_pending,
            "clock": clock, "wall_tick_ms": interval_ms if clock == "wall" else None, "fault": fault,
            "contested_moves": contested, "depth_rule_updates": depth_updates, "board_size": arena.size,
            "participants": len(arena.snakes), "strong_opponents": (len(MIXES[which]) - (19 if which == "cheap-heavy" else 15)) if which in MIXES else 0,
            "elapsed_s": perf_counter() - started, "raw_log": path.name}


def header(which, clock, turns, seeds, scenarios, *, phase_tick=None):
    config = {}
    phase_tick = turns // 2 if phase_tick is None else phase_tick
    for scenario in scenarios:
        initial, other = ("low", "high") if scenario[0] == "A" else ("high", "low")
        compares = [{"kind": "adaptation_matched_start", "candidate": "full", "control": initial},
                    {"kind": "adaptation_other_fixed", "candidate": "full", "control": other},
                    {"kind": "fixed_profiles", "candidate": initial, "control": other}]
        if scenario[0] != scenario[1]:
            compares.extend([{"kind": "adaptation_vs_oracle", "candidate": "full", "control": "instant"},
                             {"kind": "oracle_vs_fixed", "candidate": "instant", "control": initial},
                             {"kind": "oracle_vs_fixed", "candidate": "instant", "control": other}])
        config[scenario] = {"phases": [
            {"start_tick": start, "mode": mode, "expected_profile": LABELS[mode], "rules": arena_rules(mode).model_dump(),
             "rule_change": {"visibility": "hidden", "changes": {"premium_reward": VALUES[mode]}}
             if start and scenario[0] != mode else None}
            for start, mode in zip((0, phase_tick), scenario, strict=True)
        ], "comparisons": compares}
    return {"event": "experiment", "schema_version": 1, "series": f"{which}-{clock}-premium-v1", "turns": turns,
            "seeds": seeds, "target": PLAYER, "roster": roster_versions(which, profile_roster(which)),
            "profiles": TYPES, "scenarios": config, "clock": clock, "roster_name": which}


def validate_pairs(rows, clock):
    sets = {}
    for row in rows:
        sets.setdefault((row["seed"], row["scenario"]), {})[row["profile"]] = row
    for (seed, scenario), group in sets.items():
        assert len({row["start_fingerprint"] for row in group.values()}) == 1, (seed, scenario, "fixture")
        fixed = group[LABELS[scenario[0]]]
        assert group["full"]["initial_profile"] == fixed["initial_profile"]
        if clock == "logical":
            for name in ("full", "instant"):
                if name in group:
                    assert group[name]["prefix_fingerprint"] == fixed["prefix_fingerprint"], (seed, scenario, name, "prefix")
            if scenario[0] == scenario[1]:
                assert group["full"]["tail_fingerprint"] == fixed["tail_fingerprint"], (seed, scenario, "stable tail")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--roster", choices=CONFIGS, required=True)
    p.add_argument("--clock", choices=("logical", "wall"), required=True)
    p.add_argument("--ticks-ms", type=int, default=30)
    p.add_argument("--turns", type=int, default=240)
    p.add_argument("--seeds", type=int, nargs="+", required=True)
    p.add_argument("--scenarios", choices=("AA", "AB", "BA", "BB"), nargs="+", default=("AA", "AB", "BA", "BB"))
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--jobs", type=int, default=6)
    p.add_argument("--fault", choices=("none", "drop", "delay"), default="none")
    a = p.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    raw = a.out / "logs"
    raw.mkdir(exist_ok=True)
    tasks = [(a.roster, seed, scene, kind, a.turns, a.clock, a.ticks_ms, a.fault, raw)
             for seed, scene in product(a.seeds, a.scenarios)
             for kind in (TYPES if scene[0] != scene[1] else ("low", "high", "full"))
             if a.fault == "none" or kind == "full"]
    failures = []
    rows = []
    with ProcessPoolExecutor(a.jobs) as pool:
        running = {}
        for task in tasks:
            match_id = f"{task[0]}-{task[5]}-{task[1]}-{task[2]}-{task[3]}-{task[7]}"
            sidecar = a.out / f"{match_id}.json"
            if sidecar.exists():
                row = json.loads(sidecar.read_bytes())
                assert (a.out / "logs" / row["raw_log"]).is_file()
                rows.append(row)
            else:
                running[pool.submit(run_match, task)] = sidecar
        for pending in as_completed(running):
            sidecar = running[pending]
            try:
                row = pending.result()
            except Exception as err:
                failures.append(sidecar.stem)
                print(f"FAIL {sidecar.stem} {err!r}", flush=True)
                continue
            sidecar.write_text(encoded(row) + "\n")
            rows.append(row)
            if row["profile"] == "full":
                print(row["match_id"], row["points"], "switches", row["profile_transitions"], flush=True)
    rows.sort(key=lambda row: (row["seed"], row["scenario"], row["profile"]))
    if failures:
        raise SystemExit(f"Failed: {failures}")
    assert len(rows) == len(tasks)
    if a.fault == "none":
        validate_pairs(rows, a.clock)
    (a.out / "series.json").write_text(json.dumps({
        "experiment": header(a.roster, a.clock, a.turns, a.seeds, a.scenarios), "runs": rows,
    }, ensure_ascii=False, indent=2) + "\n")
    print(f"COMPLETE {a.out} {len(rows)} matches", flush=True)


if __name__ == "__main__":
    main()

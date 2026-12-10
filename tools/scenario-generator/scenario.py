#!/usr/bin/env python3
"""Build paired local arena scenarios and replay them without network services."""

import argparse
from contextlib import contextmanager, nullcontext
from hashlib import sha256
from importlib import import_module
import json
from pathlib import Path
from random import Random
import sys
from tempfile import NamedTemporaryFile


SCHEMA = 1
VARIANTS = ("AA", "BB", "AB", "BA")
SPLITS = ("diagnostic", "verification")


def json_line(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)


def digest(value):
    return sha256(json_line(value).encode("utf-8")).hexdigest()


def read_json(path):
    def unique_keys(items):
        result = {}
        for key, value in items:
            if key in result:
                raise ValueError(f"{path}: duplicate key {key!r}")
            result[key] = value
        return result

    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)


@contextmanager
def output_file(path):
    with NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent, delete=False) as handle:
        scratch = Path(handle.name)
        try:
            yield handle
            handle.close()
            scratch.replace(path)
        finally:
            scratch.unlink(missing_ok=True)


def write_json(path, value):
    with output_file(path) as handle:
        json.dump(value, handle, ensure_ascii=False, sort_keys=True, indent=2, allow_nan=False)
        handle.write("\n")


def fields(value, expected, label):
    if not isinstance(value, dict) or set(value) != set(expected.split()):
        raise ValueError(f"{label} must have these fields: {expected}")
    return value


def int_at_least(value, minimum, label):
    if type(value) is not int or value < minimum:
        raise ValueError(f"{label} must be an integer >= {minimum}")
    return value


def source_for(arena, root):
    if arena not in ("snake", "canals"):
        raise ValueError("arena must be snake or canals")
    source = (root / "src").resolve()
    if not (source / "game_bot" / "__init__.py").is_file():
        raise ValueError(f"{root} must be the arena project root containing src/game_bot")
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(source))
    return import_module(f"{arena}_adapter"), source


def provenance(adapter, source, opponents):
    files = {path: sha256((source / "game_bot" / path).read_bytes()).hexdigest()
             for path in adapter.SOURCE_FILES}
    version = {
        "upstream_sha256": digest(files),
        "adapter_sha256": sha256(Path(adapter.__file__).read_bytes()).hexdigest(),
        "python": sys.version.split()[0],
        "dependencies": adapter.DEPENDENCIES,
    }
    roster = [{"slot": name, "version": digest([version, config]), "policy": config}
              for name, config in opponents.items()]
    return version, roster


def compile_suite(plan, adapter, source):
    fields(plan, "arena turns seeds schedule_seed switch rules candidates", "plan")
    turns = int_at_least(plan["turns"], 2, "turns")
    schedule_seed = int_at_least(plan["schedule_seed"], 0, "schedule_seed")
    switch = fields(plan["switch"], "tick jitter", "switch")
    center = int_at_least(switch["tick"], 1, "switch.tick")
    jitter = int_at_least(switch["jitter"], 0, "switch.jitter")
    if center - jitter < 1 or center + jitter >= turns:
        raise ValueError(f"whole switch window must fit in ticks 1..{turns - 1}")

    splits = fields(plan["seeds"], "diagnostic verification", "seeds")
    seed_groups = {}
    for split in SPLITS:
        if not isinstance(splits[split], list) or not splits[split]:
            raise ValueError(f"seeds.{split} must be a non-empty array")
        for value in splits[split]:
            seed = int_at_least(value, 0, f"seeds.{split}")
            if seed in seed_groups:
                raise ValueError(f"map seed {seed} is repeated; seed groups must be disjoint")
            seed_groups[seed] = split

    rules = fields(plan["rules"], "common A B", "rules")
    if any(not isinstance(value, dict) for value in rules.values()):
        raise ValueError("rules.common, rules.A and rules.B must be objects")
    varied = rules["A"].keys()
    if not varied or varied != rules["B"].keys() or varied & rules["common"].keys():
        raise ValueError("A and B must specify the same non-empty fields, separate from common")
    regimes = {label: adapter.validate_rules({**rules["common"], **rules[label]})
               for label in "AB"}
    if any(regimes["A"][key] == regimes["B"][key] for key in varied):
        raise ValueError("each field in the A/B rule set must change")
    if not isinstance(plan["candidates"], dict) or not plan["candidates"]:
        raise ValueError("candidates must be a non-empty object")
    for name, config in plan["candidates"].items():
        if not name.strip():
            raise ValueError("candidate names must be non-empty")
        adapter.candidate(config)

    opponents = adapter.opponents()
    version, roster = provenance(adapter, source, opponents)
    maps = []
    for seed, split in seed_groups.items():
        rng = Random(digest([schedule_seed, seed]))
        tick = center + rng.randint(-jitter, jitter)
        arena = adapter.make_arena(seed, turns)
        world = adapter.initial_world(arena)
        variants = {}
        for label in VARIANTS:
            start, end = label
            changes = {key: regimes[end][key] for key in sorted(varied)}
            events = [] if start == end else [
                {"effective_tick": tick, "changes": changes, "visibility": "hidden"}
            ]
            variants[label] = {"initial_rules": regimes[start], "events": events}
        maps.append({
            "map_seed": seed,
            "split": split,
            "start_positions": world["start_positions"],
            "initial_world_sha256": digest(world),
            "arbiter": variants,
        })
    return {"schema": SCHEMA, "plan": plan, "arena_version": version, "opponents": roster, "maps": maps}


def replay(adapter, arena, arbiter, pair, config, trace_id, write_observation):
    history = []
    rule_fields = pair["AA"]["initial_rules"].keys()
    baseline = pair["AA"]["initial_rules"]
    alternate = pair["BB"]["initial_rules"]
    varied = {key for key in rule_fields if baseline[key] != alternate[key]}
    evidence = {key: {"supported": key in adapter.OBSERVABLE,
                      "before": {"count": 0, "first": None},
                      "after": {"count": 0, "first": None}} for key in sorted(varied)}
    expected = arbiter["initial_rules"].copy()
    events = {entry["effective_tick"]: entry["changes"] for entry in arbiter["events"]}
    change_tick = next(iter(events), None)
    if write_observation is not None:
        context = adapter.public_context(arena)
        if context:
            write_observation({"trace_id": trace_id, "context": context})

    for turn in adapter.play(arena, arbiter, config):
        if turn.tick != len(history) or turn.tick >= arena.turns:
            raise ValueError(f"arena returned an unexpected tick {turn.tick}")
        expected.update(events.get(turn.tick, {}))
        if turn.rules != expected:
            raise ValueError(f"arena rule mismatch at tick {turn.tick}: {turn.rules} != {expected}")
        history.append(turn.rules)
        for sample in turn.samples:
            if sample.rule not in varied:
                continue
            if not 0 <= sample.action_tick <= turn.tick:
                raise ValueError(f"invalid evidence tick {sample.action_tick} at {turn.tick}")
            if sample.value != sample.predicted(history[sample.action_tick]):
                raise ValueError(f"{sample.rule} evidence disagrees with arena tick {sample.action_tick}")
            if sample.predicted(baseline) == sample.predicted(alternate):
                continue
            phase = "after" if change_tick is not None and sample.action_tick >= change_tick else "before"
            record = evidence[sample.rule][phase]
            record["count"] += 1
            if record["first"] is None:
                record["first"] = {"action_tick": sample.action_tick, "observed_tick": turn.tick,
                                   "value": sample.value}

        if write_observation is not None:
            row = {"trace_id": trace_id, "tick": turn.tick, "observation": turn.observation,
                   "action": turn.action}
            if turn.reply is not None:
                row["reply"] = turn.reply
            write_observation(row)

    if len(history) != arena.turns:
        raise ValueError("arena stopped before completing the match")
    for record in evidence.values():
        first = record["after"]["first"]
        if first is not None:
            record["after"]["delay_ticks"] = first["observed_tick"] - change_tick
    applied = [{"effective_tick": tick, "rules": rules} for tick, rules in enumerate(history)
               if tick == 0 or rules != history[tick - 1]]
    return {"trace_id": trace_id, "applied_rules": applied, "evidence": evidence,
            "points": adapter.player_points(arena)}


def run_suite(suite, adapter, source, split, trace_file):
    fields(suite, "schema plan arena_version opponents maps", "suite")
    if json_line(suite) != json_line(compile_suite(suite["plan"], adapter, source)):
        raise ValueError("suite differs from its plan or current arena version; regenerate or use pinned sources")

    def write_observation(row):
        trace_file.write(json_line(row) + "\n")

    matches = []
    plan = suite["plan"]
    for entry in suite["maps"]:
        if entry["split"] != split:
            continue
        pair = entry["arbiter"]
        for label in VARIANTS:
            for name, config in sorted(plan["candidates"].items()):
                arena = adapter.make_arena(entry["map_seed"], plan["turns"])
                world_sha = digest(adapter.initial_world(arena))
                if world_sha != entry["initial_world_sha256"]:
                    raise ValueError(f"initial world mismatch for map seed {entry['map_seed']}")
                row = replay(adapter, arena, pair[label], pair, config, len(matches) + 1,
                             write_observation if trace_file is not None else None)
                matches.append({"map_seed": entry["map_seed"], "variant": label, "candidate": name,
                                "initial_world_sha256": world_sha, **row})
    return {"schema": SCHEMA, "arena": plan["arena"], "suite_sha256": digest(suite),
            "split": split, "matches": matches}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name, path in (("generate", "plan"), ("run", "suite")):
        command = commands.add_parser(name)
        command.add_argument(path, type=Path)
        command.add_argument("--arena-src", type=Path, required=True, help="arena project root")
        command.add_argument("--out", type=Path, required=True)
    commands.choices["run"].add_argument("--split", choices=SPLITS, required=True)
    commands.choices["run"].add_argument("--observations", type=Path, help="bot-only JSONL")
    args = parser.parse_args()
    try:
        if args.command == "generate":
            if args.plan.resolve() == args.out.resolve():
                raise ValueError("plan and output must use different paths")
            plan = read_json(args.plan)
            fields(plan, "arena turns seeds schedule_seed switch rules candidates", "plan")
            adapter, source = source_for(plan["arena"], args.arena_src)
            write_json(args.out, compile_suite(plan, adapter, source))
        else:
            paths = [args.suite, args.out]
            if args.observations is not None:
                paths.append(args.observations)
            if len({path.resolve() for path in paths}) != len(paths):
                raise ValueError("suite, report and observations must use different paths")
            suite = read_json(args.suite)
            fields(suite, "schema plan arena_version opponents maps", "suite")
            fields(suite["plan"], "arena turns seeds schedule_seed switch rules candidates", "plan")
            adapter, source = source_for(suite["plan"]["arena"], args.arena_src)
            trace = output_file(args.observations) if args.observations is not None else nullcontext()
            with trace as handle:
                write_json(args.out, run_suite(suite, adapter, source, args.split, handle))
    except (ValueError, ImportError, OSError) as exc:
        parser.exit(2, f"error: {exc}\n")


if __name__ == "__main__":
    main()

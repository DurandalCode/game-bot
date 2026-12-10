"""Adapter for Canals with its original arena and deterministic Python planners."""

from copy import deepcopy
import json
from math import isfinite
from pathlib import Path

from arena_types import Sample, Turn
from game_bot.datssol import arena as native
from game_bot.datssol.planner import Contract, LEGACY, NAMES, candidates


SOURCE_FILES = ("__init__.py", "datssol/__init__.py", "datssol/arena.py", "datssol/planner.py")
DEPENDENCIES = {}
PLAYER = "meta-fixed"
DEFAULT_RULES = {**native.BASE_RULES, "contract": 1}
OBSERVABLE = set(DEFAULT_RULES)
STRATEGY_PATH = Path(native.__file__).resolve().parents[3] / "examples" / "datssol-strategy.json"
BASE_STRATEGY = json.loads(STRATEGY_PATH.read_text(encoding="utf-8"))


def validate_rules(rules):
    for key, value in rules.items():
        if key not in DEFAULT_RULES:
            raise ValueError(f"unknown Canals rule {key!r}")
        if type(value) is not int or value < 0:
            raise ValueError(f"Canals rule {key} must be a non-negative integer")
        if key == "contract" and value not in (1, 2):
            raise ValueError("Canals contract must be 1 or 2")
    return {**DEFAULT_RULES, **rules}


def candidate(config):
    strategy = deepcopy(BASE_STRATEGY)
    if not isinstance(config, dict) or config.keys() - strategy.keys():
        raise ValueError("Canals candidate accepts estimates and weights")
    for group, values in config.items():
        if not isinstance(values, dict) or values.keys() - strategy[group].keys():
            raise ValueError(f"unknown Canals candidate field in {group}")
        for key, value in values.items():
            if group == "estimates" and (type(value) is not int or value < 0):
                raise ValueError(f"Canals estimate {key} must be a non-negative integer")
            if group == "weights" and (type(value) not in (int, float) or not isfinite(value)):
                raise ValueError(f"Canals weight {key} must be a finite number")
        strategy[group].update(values)
    return strategy


def opponents():
    versions = {}
    for name in NAMES:
        if name == PLAYER:
            continue
        strategy = deepcopy(BASE_STRATEGY)
        if name in LEGACY:
            strategy["weights"].update(LEGACY[name][2])
        versions[name] = {"planner": "ledger" if name == "canals-ledger" else "one-move",
                          "strategy": strategy}
    return versions


def make_arena(seed, turns):
    return native.Arena(seed, NAMES, turns, shifts=False)


def initial_world(arena):
    return {
        "start_positions": {name: list(point) for name, point in arena.home.items()},
        "charge": arena.charge.copy(),
        "home_integrity": native.MAX_INTEGRITY,
        "terrain": arena.terrain(),
    }


def public_context(arena):
    return {"terrain": arena.terrain()}


def player_points(arena):
    return arena.points[PLAYER]


def ledger_bonus(option, land, estimates):
    if option["plan"]["action"] != "link":
        return 0
    point = tuple(option["plan"]["at"])
    return .5 * max((estimates[f"{land[p][0]}_yield"] for p in native.neighbors(point) if p in land),
                    default=0)


def play(arena, arbiter, config):
    arena.rules = arbiter["initial_rules"].copy()
    arena.contract = arena.rules.pop("contract")
    arena.schedule = {event["effective_tick"]: event["changes"] for event in arbiter["events"]}

    policies = opponents()
    strategies = {name: policy["strategy"] for name, policy in policies.items()}
    strategies[PLAYER] = candidate(config)
    contracts = {name: Contract() for name in NAMES}

    for tick in range(arena.turns):
        arena.start_tick(tick)
        actual = {**arena.rules, "contract": arena.contract}
        views = {name: arena.snapshot(name) for name in NAMES}
        plans = {}
        for name, view in views.items():
            relays, _ = contracts[name].parse(view, name, arena.land)
            strategy = strategies[name]
            options = candidates(name, view, arena.land, relays, strategy)
            if name in policies and policies[name]["planner"] == "ledger":
                options.sort(key=lambda row: row["utility"] +
                             ledger_bonus(row, arena.land, strategy["estimates"]), reverse=True)
            plan = options[0]["plan"]
            if not arena.validate(name, plan):
                raise ValueError(f"invalid Canals action for {name} at tick {tick}: {plan}")
            plans[name] = plan

        player_view = views[PLAYER]
        samples = [Sample(row["key"], row["tick"], row["value"])
                   for row in player_view["ledger"] if row["key"] in OBSERVABLE]
        samples.append(Sample("contract", tick, 1 if "sites" in player_view else 2))
        arena.settle(plans)
        yield Turn(tick, actual, player_view, plans[PLAYER], samples)

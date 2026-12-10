"""Adapter for the local 3D snake arena and its one-move planner."""

from importlib.metadata import version

from arena_types import Sample, Turn
from game_bot.arena import Arena, ArenaRules, OPPONENTS
from game_bot.arena_config import RuleSet, ScheduledRules
from game_bot.domain import Strategy, choose_move


SOURCE_FILES = (
    "__init__.py", "arena.py", "arena_config.py", "domain.py", "field_paths.py",
    "motion_config.py", "reward_config.py", "strategy_config.py",
)
DEPENDENCIES = {package: version(package) for package in ("pydantic", "pydantic-core")}
OBSERVABLE = {"premium_reward", "regular_reward", "collision_penalty"}


def validate_rules(rules):
    return RuleSet.model_validate(rules, strict=True).model_dump()


def candidate(config):
    strategy = Strategy.model_validate(config)
    ArenaRules().validate_strategy(strategy)
    return strategy


def opponents():
    return {name: strategy.model_dump(mode="json") for name, strategy in OPPONENTS.items()}


def make_arena(seed, turns):
    return Arena(f"local-{seed}", seed, turns, seat=seed % 4)


def initial_world(arena):
    return {
        "start_positions": {name: list(snake.body[0]) for name, snake in arena.snakes.items()},
        "size": arena.size,
        "obstacles": sorted(arena.obstacles),
        "food": [(point, kind) for point, kind in sorted(arena.food.items())],
    }


def public_context(arena):
    return None


def player_points(arena):
    return arena.snakes["player"].points


def play(arena, arbiter, config):
    arena.rules = RuleSet.model_validate(arbiter["initial_rules"], strict=True)
    arena.public_rules = arena.rules
    for event in arbiter["events"]:
        arena.schedule_rules(ScheduledRules.model_validate(event, strict=True))

    planner = ArenaRules()
    strategies = {"player": candidate(config), **OPPONENTS}
    for tick in range(arena.turns):
        frame = arena.observe("player")
        world = arena.snapshot()
        actual = arena.rules.model_dump()
        frames = {name: arena.observe(name, world) for name in OPPONENTS}
        frames["player"] = frame
        actions = {name: choose_move(planner, frames[name], strategies[name])[0]
                   for name in arena.snakes}
        outcome = arena.advance(actions)["player"]
        samples = []
        if outcome["collision"]:
            samples.append(Sample("collision_penalty", tick, -outcome["points_delta"],
                                  cap=frame.state["points"]))
        if outcome["reward"]:
            food = next((item for item in frame.state["food"] if item["position"] == outcome["head"]), None)
            if food is not None:
                rule = "premium_reward" if food["kind"] == 5 else "regular_reward"
                samples.append(Sample(rule, tick, outcome["reward"]))
        yield Turn(tick, actual, frame.state, actions["player"], samples, reply=outcome)
